"""Phase B coordinator on Strix. Standard library only.
Usage: PHASEB_HOST_IP=... PHASEB_MAC_IP=... PHASEB_SECOND_IP=... [PHASEB_SECOND=win] python3 -I coordinator.py SYNCTHING_BINARY WORKDIR
(or PHASEB_LOCAL=1 to run both nodes on this host over loopback)
Serves node.py and commands on Strix's Tailscale address to the Mac and XPS only."""
import sys, os, json, time, queue, threading, subprocess, secrets, hashlib, shutil, urllib.request, traceback
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import merge2

BIN, WORK = sys.argv[1], sys.argv[2]
HERE = os.path.dirname(os.path.abspath(__file__))
LOCAL = os.environ.get("PHASEB_LOCAL") == "1"
B = os.environ.get("PHASEB_SECOND", "xps")  # name of the second laptop: xps or win
# PHASEB_HOST_IP: Strix's Tailscale address. PHASEB_MAC_IP, PHASEB_SECOND_IP: the only addresses allowed to connect.
TS_IP, PORT, ST_PORT = ("127.0.0.1" if LOCAL else os.environ["PHASEB_HOST_IP"]), 28500, 28510
ALLOW = {"127.0.0.1": "local"} if LOCAL else {os.environ["PHASEB_MAC_IP"]: "mac", os.environ["PHASEB_SECOND_IP"]: B}
FOLDER, HOME = os.path.join(WORK, "strix", "folder"), os.path.join(WORK, "strix", "home")
HIST, BACKUP = os.path.join(WORK, "history"), os.path.join(WORK, "backups")
KEY, FID = secrets.token_hex(16), "heddly-phaseb"
cmds, results, nodes = {"mac": queue.Queue(), B: queue.Queue()}, {}, {}
events, lock, merge_log, reviewed = {}, threading.Lock(), [], set()
report = {"started": time.strftime("%Y-%m-%d %H:%M:%S %Z"), "scenarios": {}, "notes": []}
hook = {"armed": set(), "fired": []}
merger_on = threading.Event(); merger_on.set()

def log(*a): print(time.strftime("%H:%M:%S"), *a, flush=True)

def api(method, path, body=None):
    req = urllib.request.Request(f"http://127.0.0.1:28501{path}", method=method, data=None if body is None else json.dumps(body).encode(),
                                 headers={"X-API-Key": KEY, "Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        d = r.read(); return json.loads(d) if d else None

class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def reply(self, obj, code=200, raw=None):
        data = raw if raw is not None else json.dumps(obj).encode()
        self.send_response(code); self.send_header("Content-Length", str(len(data))); self.end_headers(); self.wfile.write(data)
    def do_GET(self):
        if self.client_address[0] not in ALLOW: return self.reply({"error": "forbidden"}, 403)
        if self.path == "/node.py": return self.reply(None, raw=open(os.path.join(HERE, "node.py"), "rb").read())
        self.reply({"error": "not found"}, 404)
    def do_POST(self):
        who = ALLOW.get(self.client_address[0])
        if not who: return self.reply({"error": "forbidden"}, 403)
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"{}")
        if self.path == "/register":
            name = body["name"]
            if name != who and not LOCAL: return self.reply({"error": "name does not match address"}, 403)
            nodes[name] = body; log("register", name, body["platform"], body["device_id"][:7])
            add_device(name, body["device_id"])
            return self.reply({"strix_id": STRIX_ID, "strix_addr": f"tcp://{TS_IP}:{ST_PORT}", "folder_id": FID})
        if self.path.startswith("/cmd"):
            name = self.path.split("name=")[1]
            if name != who and not LOCAL: return self.reply({"error": "name mismatch"}, 403)
            try: return self.reply(cmds[name].get(timeout=25))
            except queue.Empty: return self.reply({"op": "noop"})
        if self.path == "/result":
            with lock: results[body["id"]] = body; events.setdefault(body["id"], threading.Event()).set()
            return self.reply({})
        self.reply({"error": "not found"}, 404)

def node(name, op, timeout=120, **args):
    cid = secrets.token_hex(6)
    with lock: ev = events.setdefault(cid, threading.Event())
    cmds[name].put({"id": cid, "op": op, "args": args})
    if not ev.wait(timeout): raise TimeoutError(f"{name} {op}")
    r = results.pop(cid)
    if "error" in r: raise RuntimeError(f"{name} {op}: {r['error']}")
    return r["result"]

def harden(home, listen):
    """Lock the network options in config.xml before Syncthing first starts."""
    import xml.etree.ElementTree as ET
    path = os.path.join(home, "config.xml"); tree = ET.parse(path); opts = tree.getroot().find("options")
    for e in opts.findall("listenAddress"): opts.remove(e)
    la = ET.SubElement(opts, "listenAddress"); la.text = listen
    for k, v in {"globalAnnounceEnabled": "false", "localAnnounceEnabled": "false", "relaysEnabled": "false",
                 "natEnabled": "false", "urAccepted": "-1", "autoUpgradeIntervalH": "0", "crashReportingEnabled": "false",
                 "startBrowser": "false"}.items():
        e = opts.find(k)
        if e is None: e = ET.SubElement(opts, k)
        e.text = v
    tree.write(path)
    o = ET.parse(path).getroot().find("options")
    assert [e.text for e in o.findall("listenAddress")] == [listen] and o.find("relaysEnabled").text == "false" \
        and o.find("globalAnnounceEnabled").text == "false" and o.find("localAnnounceEnabled").text == "false" \
        and o.find("natEnabled").text == "false", "config not hardened"

def start_strix():
    os.makedirs(FOLDER, exist_ok=True)
    subprocess.run([BIN, "generate", f"--home={HOME}", "--no-port-probing"], check=True, capture_output=True)
    sid = subprocess.run([BIN, "device-id", f"--home={HOME}"], check=True, capture_output=True, text=True).stdout.strip()
    harden(HOME, f"tcp://{TS_IP}:{ST_PORT}")
    p = subprocess.Popen([BIN, "serve", f"--home={HOME}", "--no-browser", "--no-restart", "--no-upgrade",
                          "--gui-address=http://127.0.0.1:28501", f"--gui-apikey={KEY}", f"--log-file={HOME}/log.txt"],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(150):
        try: api("GET", "/rest/system/ping"); break
        except Exception: time.sleep(0.2)
    api("PATCH", "/rest/config/options", {"listenAddresses": [f"tcp://{TS_IP}:{ST_PORT}"], "globalAnnounceEnabled": False,
        "localAnnounceEnabled": False, "relaysEnabled": False, "natEnabled": False, "urAccepted": -1,
        "autoUpgradeIntervalH": 0, "reconnectionIntervalS": 2, "crashReportingEnabled": False})
    api("PUT", "/rest/config/folders", [{"id": FID, "label": "phaseb", "path": FOLDER, "devices": [{"deviceID": sid}],
        "fsWatcherEnabled": True, "fsWatcherDelayS": 1, "rescanIntervalS": 3600}])
    return p, sid

def add_device(name, did):
    devs = api("GET", "/rest/config/devices")
    if not any(d["deviceID"] == did for d in devs):
        api("PUT", "/rest/config/devices", devs + [{"deviceID": did, "name": name, "addresses": ["dynamic"]}])
    f = api("GET", f"/rest/config/folders/{FID}")
    if not any(d["deviceID"] == did for d in f["devices"]):
        f["devices"].append({"deviceID": did}); api("PUT", f"/rest/config/folders/{FID}", f)

def local_tree():
    out = {}
    for d, dirs, files in os.walk(FOLDER):
        dirs[:] = [x for x in dirs if not x.startswith(".")]
        for f in files:
            if f.startswith(".") or not f.endswith(".md"): continue
            p = os.path.join(d, f); out[os.path.relpath(p, FOLDER)] = hashlib.sha256(open(p, "rb").read()).hexdigest()[:16]
    return out

def before_write(rel):
    if rel in hook["armed"]:
        hook["armed"].discard(rel)
        p = os.path.join(FOLDER, rel); text = open(p, newline="").read()
        doc = merge2.parse(text); open(p, "w", newline="").write(merge2.render(doc, doc["tags"] + ["z"]))
        hook["fired"].append(rel); log("hook: edited", rel, "during merge")

def merger():
    os.makedirs(HIST, exist_ok=True)
    while True:
        if merger_on.is_set():
            try:
                merge2.record(FOLDER, HIST)
                for r in merge2.merge(FOLDER, HIST, BACKUP, before_write):
                    if r[1].startswith("review"):
                        if r in reviewed: continue
                        reviewed.add(r)
                    merge_log.append((time.strftime("%H:%M:%S"),) + r); log("merge", *r)
            except Exception: log("merger error", traceback.format_exc().splitlines()[-1])
        time.sleep(0.5)

def converge(names, timeout=300):
    """Wait for identical trees on the given nodes (strix always included), stable for 4 s."""
    t0, last, stable_since = time.time(), None, None
    while time.time() - t0 < timeout:
        try:
            trees = [local_tree()] + [node(n, "tree") for n in names]
        except Exception as e:
            log("converge poll", e); time.sleep(2); continue
        same = all(t == trees[0] for t in trees)
        if same and trees[0] == last:
            if stable_since and time.time() - stable_since >= 4: return round(time.time() - t0, 1)
        else: stable_since = time.time() if same else None
        last = trees[0] if same else None
        time.sleep(1.5)
    return None

def card(title, tags, body="Original body.\n", extra="", flow=False):
    t = ("tags: [" + ", ".join(tags) + "]\n") if flow else ("tags:\n" + "".join(f"  - {x}\n" for x in tags))
    return f"---\ntype: Note\ntitle: {title}\n{extra}{t}---\n\n{body}"

def write_local(rel, text):
    with open(os.path.join(FOLDER, rel), "w", newline="") as f: f.write(text)

def check(expect):
    out = {}
    for rel, exp in expect.items():
        p = os.path.join(FOLDER, rel)
        text = open(p, newline="").read() if os.path.exists(p) else None
        copies = sorted(f for f in os.listdir(FOLDER) if f.startswith(rel[:-3] + ".sync-conflict-"))
        if exp == "review":
            out[rel] = "ok: left for review" if copies else f"UNEXPECTED: no conflict copy kept; text={text!r}"
        elif exp == "observe":
            out[rel] = f"observed: {'present' if text else 'absent'}, copies={len(copies)}, text={text!r}"
        else:
            if text is None: out[rel] = "MISSING"; continue
            d = merge2.parse(text)
            got = {"tags": sorted(d["tags"]), "title": d["fields"].get("title"), "body": d["body"]}
            want = {"tags": sorted(exp["tags"]), "title": exp.get("title", got["title"]), "body": exp.get("body", got["body"])}
            out[rel] = ("ok" if got == want else f"MISMATCH got={got} want={want}") + (f" (copies left: {len(copies)})" if copies else "")
    return out

def scenario(name, fn):
    log("=== scenario", name)
    try: report["scenarios"][name] = fn()
    except Exception as e: report["scenarios"][name] = {"error": repr(e), "trace": traceback.format_exc()[-800:]}
    log("result", name, json.dumps(report["scenarios"][name])[:600])

def offline(*names):
    for n in names: node(n, "st_stop")
def online(*names):
    for n in names: node(n, "st_start")

def s_pairs(order):
    P = f"p{order[0][0]}-"
    S = {
     "add-add":       (card("A1", ["a"]), card("A1", ["a", "m"]), card("A1", ["a", "x"]), {"tags": ["a", "m", "x"]}),
     "add-remove":    (card("A2", ["a", "b"]), card("A2", ["a", "b", "m"]), card("A2", ["a"]), {"tags": ["a", "b", "m"]}),
     "tags-body":     (card("A3", ["a"]), card("A3", ["a", "m"]), card("A3", ["a"], "XPS body.\n"), {"tags": ["a", "m"], "body": "\nXPS body.\n"}),
     "title-tags":    (card("A4", ["a"]), card("A4 renamed", ["a"]), card("A4", ["a", "x"]), {"tags": ["a", "x"], "title": "A4 renamed"}),
     "body-body":     (card("A5", ["a"]), card("A5", ["a"], "Mac body.\n"), card("A5", ["a"], "XPS body.\n"), "review"),
     "same-change":   (card("A6", ["a"]), card("A6", ["a", "z"]), card("A6", ["a", "z"]), {"tags": ["a", "z"]}),
     "flow-style":    (card("A7", ["a"], flow=True), card("A7", ["a", "m"], flow=True), card("A7", ["a", "x"], flow=True), {"tags": ["a", "m", "x"]}),
     "status-body":   (card("A8", ["a"], extra="status: draft\n"), card("A8", ["a"], extra="status: stable\n"), card("A8", ["a"], "Edited.\n", extra="status: draft\n"), "review"),
     "scalar-tags":   ("---\ntype: Note\ntitle: A9\ntags: one, two\n---\nB\n", "---\ntype: Note\ntitle: A9\ntags: one, two, m\n---\nB\n",
                       "---\ntype: Note\ntitle: A9\ntags: one, two, x\n---\nB\n", "review"),
     "delete-edit":   (card("A10", ["a"]), None, card("A10", ["a", "x"]), "observe"),
    }
    for k, (init, *_r) in S.items(): write_local(P + k + ".md", init)
    t = converge(["mac", B]); assert t is not None, "initial convergence failed"
    offline("mac", B)
    for k, (init, mac, xps, _e) in S.items():
        if mac is None: node("mac", "delete", path=P + k + ".md")
        elif mac != init: node("mac", "write", path=P + k + ".md", text=mac)
    time.sleep(2)
    for k, (init, mac, xps, _e) in S.items():
        if xps != init: node(B, "write", path=P + k + ".md", text=xps)
    first, second = order
    online(first); t1 = converge([first]); online(second); t2 = converge(["mac", B])
    return {"order": f"{first} then {second}", "seconds_to_converge": [t1, t2], "checks": check({P + k + ".md": v[3] for k, v in S.items()})}

def s_misleading_base():
    write_local("m1.md", card("M1", ["a"])); write_local("m2.md", card("M2 original", ["a"]))
    assert converge(["mac", B]) is not None
    offline(B)
    node("mac", "write", path="m1.md", text=card("M1", ["a", "b"]))
    node("mac", "write", path="m2.md", text=card("M2 renamed", ["a"]))
    t = converge(["mac"])
    hist = sorted(os.listdir(os.path.join(HIST, "m1.md.d")))
    node(B, "write", path="m1.md", text=card("M1", ["a", "c"]))
    node(B, "write", path="m2.md", text=card("M2 original", ["a", "x"]))
    online(B); t2 = converge(["mac", B])
    return {f"strix_history_versions_m1_before_{B}": len(hist), "seconds": [t, t2],
            "checks": check({"m1.md": {"tags": ["a", "b", "c"]}, "m2.md": {"tags": ["a", "x"], "title": "M2 renamed"}})}

def s_three_way():
    write_local("t1.md", card("T1", ["a"])); write_local("t2.md", card("T2", ["a"]))
    assert converge(["mac", B]) is not None
    offline("mac", B)
    merger_on.clear()
    write_local("t1.md", card("T1", ["a", "s"])); write_local("t2.md", card("T2", ["a"], "Strix body.\n"))
    time.sleep(3); merge2.record(FOLDER, HIST); merger_on.set()
    node("mac", "write", path="t1.md", text=card("T1", ["a", "m"])); node("mac", "write", path="t2.md", text=card("T2", ["a"], "Mac body.\n"))
    time.sleep(1.5)
    node(B, "write", path="t1.md", text=card("T1", ["a", "x"])); node(B, "write", path="t2.md", text=card("T2", ["a"], "XPS body.\n"))
    online("mac", B); t = converge(["mac", B])
    copies = sorted(f for f in os.listdir(FOLDER) if f.startswith("t2.sync-conflict-"))
    return {"seconds": t, "t2_distinct_copies_kept": len(copies),
            "checks": check({"t1.md": {"tags": ["a", "s", "m", "x"]}, "t2.md": "review"})}

def s_cache_rebuild():
    write_local("r1.md", card("R1 original", ["a"]))
    assert converge(["mac", B]) is not None
    offline(B)
    node("mac", "write", path="r1.md", text=card("R1 renamed", ["a", "b"]))
    t = converge(["mac"])
    merger_on.clear(); time.sleep(1); shutil.rmtree(os.path.join(HIST, "r1.md.d"), ignore_errors=True)
    merge2.record(FOLDER, HIST); merger_on.set()  # rebuilt history only knows the current version
    node(B, "write", path="r1.md", text=card("R1 original", ["a", "c"]))
    online(B); t2 = converge(["mac", B])
    return {"seconds": [t, t2], "expected": "tags safe; title has no evidence after rebuild, so review",
            "checks": check({"r1.md": "review"}), "tags_now": merge2.parse(open(os.path.join(FOLDER, "r1.md")).read())["tags"]}

def s_edit_during_cleanup():
    write_local("e1.md", card("E1", ["a"]))
    assert converge(["mac", B]) is not None
    offline("mac", B)
    node("mac", "write", path="e1.md", text=card("E1", ["a", "m"])); time.sleep(1.5)
    node(B, "write", path="e1.md", text=card("E1", ["a", "x"]))
    hook["armed"].add("e1.md")
    online("mac", B); t = converge(["mac", B])
    retries = [e for e in merge_log if e[1] == "e1.md" and e[2].startswith("retry")]
    return {"seconds": t, "hook_fired": hook["fired"].count("e1.md"), "merge_retries": len(retries),
            "checks": check({"e1.md": {"tags": ["a", "m", "x", "z"]}})}

def s_latency():
    out = {}
    write_local("lat.md", card("L", ["a"])); assert converge(["mac", B]) is not None
    for src, i in (("mac", 1), (B, 2), ("strix", 3)):
        text = card("L", ["a", f"v{i}"]); want = hashlib.sha256(text.encode()).hexdigest()[:16]
        t0 = time.time()
        if src == "strix": write_local("lat.md", text)
        else: node(src, "write", path="lat.md", text=text)
        arrived = {}
        while time.time() - t0 < 120 and len(arrived) < 2:
            for n in [x for x in ("strix", "mac", B) if x != src and x not in arrived]:
                h = local_tree().get("lat.md") if n == "strix" else node(n, "tree").get("lat.md")
                if h == want: arrived[n] = round(time.time() - t0, 1)
            time.sleep(0.3)
        out[f"from_{src}"] = arrived
    return {"seconds_until_visible_without_forced_scan": out}

def s_case_names():
    # Strix (Linux) holds both names; see what each laptop does with them.
    write_local("Case.md", card("Upper", ["a"])); write_local("case.md", card("Lower", ["a"]))
    time.sleep(20)
    res = {}
    for n in ("mac", B):
        res[f"{n}_files"] = sorted(k for k in node(n, "tree") if k.lower() == "case.md")
        res[f"{n}_folder_errors"] = node(n, "status").get("errors")
    os.remove(os.path.join(FOLDER, "case.md")); time.sleep(15)
    res["strix_after_removing_lower"] = sorted(k for k in local_tree() if k.lower() == "case.md")
    for n in ("mac", B):
        res[f"{n}_after_removing_lower"] = sorted(k for k in node(n, "tree") if k.lower() == "case.md")
    res["converged_after"] = converge(["mac", B], timeout=90) is not None
    return res

def s_locked_file():
    # The second laptop keeps a card open (as an editor might) while Strix changes it.
    write_local("h1.md", card("H1", ["a"])); assert converge(["mac", B]) is not None
    node(B, "hold", path="h1.md", seconds=25)
    new = card("H1", ["a", "s"]); want = hashlib.sha256(new.encode()).hexdigest()[:16]
    t0 = time.time(); write_local("h1.md", new); time.sleep(12)
    during = {"has_new_version": node(B, "tree").get("h1.md") == want, "errors": node(B, "status").get("errors")}
    t = converge(["mac", B], timeout=180)
    return {"while_open": during, "seconds_to_converge_after_change": None if t is None else round(time.time() - t0, 1),
            "checks": check({"h1.md": {"tags": ["a", "s"]}})}

def main():
    global STRIX_ID
    proc, STRIX_ID = start_strix()
    srv = ThreadingHTTPServer((TS_IP, PORT), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    threading.Thread(target=merger, daemon=True).start()
    log("coordinator listening", f"http://{TS_IP}:{PORT}", "strix", STRIX_ID[:7])
    t0 = time.time()
    while set(nodes) != {"mac", B}:
        if time.time() - t0 > 1800: log("nodes did not register"); break
        time.sleep(2)
    try:
        if set(nodes) == {"mac", B}:
            report["nodes"] = {n: {k: v for k, v in d.items() if k != "device_id"} for n, d in nodes.items()}
            scenario("pairs mac first", lambda: s_pairs(("mac", B)))
            scenario(f"pairs {B} first", lambda: s_pairs((B, "mac")))
            scenario("misleading last-indexed base", s_misleading_base)
            scenario("three devices at once", s_three_way)
            scenario("history rebuilt between edits", s_cache_rebuild)
            scenario("edit during merge cleanup", s_edit_during_cleanup)
            scenario("propagation latency", s_latency)
            scenario("case-only name difference", s_case_names)
            scenario("file held open on the second laptop", s_locked_file)
            report["final_trees_identical"] = converge(["mac", B], timeout=120) is not None
            report["backups_kept"] = sum(len(f) for _, _, f in os.walk(BACKUP))
            report["merge_log"] = merge_log[-80:]
    finally:
        for n in list(nodes):
            try: report.setdefault("cleanup", {})[n] = node(n, "quit", timeout=60)
            except Exception as e: report.setdefault("cleanup", {})[n] = repr(e)
        proc.terminate(); proc.wait(15); srv.shutdown()
        out = os.path.join(HERE, "phaseb-report.json"); json.dump(report, open(out, "w"), indent=1)
        log("report written", out)

if __name__ == "__main__": main()
