"""Experiment 1, phase A: three isolated Syncthing instances on one host.
Usage: python3 -I harness.py SYNCTHING_BINARY WORKDIR ORDER   (ORDER: mac-first | xps-first | together)"""
import sys, os, json, time, subprocess, urllib.request, secrets, shutil, hashlib, glob
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from merge import merge

BIN, WORK, ORDER = sys.argv[1], sys.argv[2], sys.argv[3]
NODES = {"strix": 0, "mac": 1, "xps": 2}
KEY = secrets.token_hex(16)
procs, ids = {}, {}

def api(node, method, path, body=None):
    req = urllib.request.Request(f"http://127.0.0.1:{28401 + NODES[node]}{path}", method=method,
                                 data=None if body is None else json.dumps(body).encode(),
                                 headers={"X-API-Key": KEY, "Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        data = r.read()
        return json.loads(data) if data else None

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

def folder(node): return os.path.join(WORK, node, "folder")

def start():
    env = dict(os.environ, STNOUPGRADE="1")
    for n, i in NODES.items():
        home = os.path.join(WORK, n, "home"); os.makedirs(folder(n), exist_ok=True)
        subprocess.run([BIN, "generate", f"--home={home}", "--no-port-probing"], check=True, capture_output=True)
        ids[n] = subprocess.run([BIN, "device-id", f"--home={home}"], check=True, capture_output=True, text=True).stdout.strip()
        harden(home, f"tcp://127.0.0.1:{28411 + i}")
        procs[n] = subprocess.Popen([BIN, "serve", f"--home={home}", "--no-browser", "--no-restart",
                                     f"--gui-address=http://127.0.0.1:{28401 + i}", f"--gui-apikey={KEY}",
                                     f"--log-file={home}/log.txt"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for n in NODES:
        for _ in range(100):
            try: api(n, "GET", "/rest/system/ping"); break
            except Exception: time.sleep(0.2)
    for n, i in NODES.items():
        api(n, "PATCH", "/rest/config/options", {
            "listenAddresses": [f"tcp://127.0.0.1:{28411 + i}"], "globalAnnounceEnabled": False,
            "localAnnounceEnabled": False, "relaysEnabled": False, "natEnabled": False,
            "urAccepted": -1, "autoUpgradeIntervalH": 0, "reconnectionIntervalS": 1,
            "crashReportingEnabled": False})
        others = [m for m in NODES if m != n]
        api(n, "PUT", "/rest/config/devices", [{"deviceID": ids[m], "name": m,
             "addresses": [f"tcp://127.0.0.1:{28411 + NODES[m]}"]} for m in NODES])
        api(n, "PUT", "/rest/config/folders", [{"id": "x1", "label": "x1", "path": folder(n),
             "devices": [{"deviceID": ids[m]} for m in NODES], "fsWatcherEnabled": True,
             "fsWatcherDelayS": 1, "rescanIntervalS": 3600}])

def tree(n):
    out = {}
    for p in glob.glob(folder(n) + "/**/*.md", recursive=True):
        out[os.path.relpath(p, folder(n))] = hashlib.sha256(open(p, "rb").read()).hexdigest()[:12]
    return out

def connected(n, m):
    c = api(n, "GET", "/rest/system/connections")["connections"].get(ids[m], {})
    return c.get("connected", False)

def settle(nodes, timeout=90):
    """Wait until the given nodes are connected, idle and hold identical trees."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            ok = all(connected(a, b) for a in nodes for b in nodes if a != b)
            for n in nodes: api(n, "POST", "/rest/db/scan?folder=x1")
            idle = all(api(n, "GET", "/rest/db/status?folder=x1")["state"] == "idle" for n in nodes)
            trees = [tree(n) for n in nodes]
            if ok and idle and all(t == trees[0] for t in trees):
                time.sleep(2)
                if all(tree(n) == trees[0] for n in nodes): return True
        except Exception: pass
        time.sleep(1)
    return False

def offline(n):
    for m in NODES:
        if m != n: api(n, "POST", f"/rest/system/pause?device={ids[m]}"); api(m, "POST", f"/rest/system/pause?device={ids[n]}")

def online(n):
    for m in NODES:
        if m != n: api(n, "POST", f"/rest/system/resume?device={ids[m]}"); api(m, "POST", f"/rest/system/resume?device={ids[n]}")

def card(title, tags, body="Original body.\n", extra=""):
    return ("---\ntype: Note\ntitle: %s\n%stags:\n%s---\n\n%s" %
            (title, extra, "".join(f"  - {t}\n" for t in tags), body))

# Each scenario: initial file, Mac's change, XPS's change, expected final (or "review").
S = {
 "s1-add-add":      (card("S1", ["a"]), card("S1", ["a", "m"]), card("S1", ["a", "x"]), card("S1", ["a", "m", "x"])),
 "s2-add-remove":   (card("S2", ["a", "b"]), card("S2", ["a", "b", "m"]), card("S2", ["a"]), card("S2", ["a", "m"])),
 "s3-remove-keep":  (card("S3", ["a", "b"]), card("S3", ["a"]), card("S3", ["a", "b", "x"]), card("S3", ["a", "x"])),
 "s4-tags-body":    (card("S4", ["a"]), card("S4", ["a", "m"]), card("S4", ["a"], "XPS body.\n"), card("S4", ["a", "m"], "XPS body.\n")),
 "s5-body-body":    (card("S5", ["a"]), card("S5", ["a"], "Mac body.\n"), card("S5", ["a"], "XPS body.\n"), "review"),
 "s6-title-tags":   (card("S6", ["a"]), card("S6 renamed", ["a"]), card("S6", ["a", "x"]), card("S6 renamed", ["a", "x"])),
 "s7-delete-edit":  (card("S7", ["a"]), None, card("S7", ["a", "x"]), "observe"),
 "s8-same-change":  (card("S8", ["a"]), card("S8", ["a", "z"]), card("S8", ["a", "z"]), card("S8", ["a", "z"])),
 "s9-mac-only":     (card("S9", ["a"]), card("S9", ["a", "m"]), card("S9", ["a"]), card("S9", ["a", "m"])),
 "s10-unknown-field": (card("S10", ["a"], extra="custom: kept\n"), card("S10", ["a", "m"], extra="custom: kept\n"),
                       card("S10", ["a", "x"], extra="custom: kept\n"), card("S10", ["a", "m", "x"], extra="custom: kept\n")),
}

report = {"order": ORDER}
try:
    start()
    assert settle(list(NODES)), "initial connection failed"
    for name, (init, *_rest) in S.items():
        open(os.path.join(folder("strix"), name + ".md"), "w").write(init)
    assert settle(list(NODES)), "initial sync failed"
    base = os.path.join(WORK, "strix-base"); shutil.copytree(folder("strix"), base, ignore=shutil.ignore_patterns(".stfolder"))

    offline("mac"); offline("xps"); time.sleep(3)
    for name, (init, mac, xps, _) in S.items():
        p = os.path.join(folder("mac"), name + ".md")
        if mac is None: os.remove(p)
        elif mac != init: open(p, "w").write(mac)
    time.sleep(1.5)  # distinct modification times
    for name, (init, mac, xps, _) in S.items():
        if xps != init: open(os.path.join(folder("xps"), name + ".md"), "w").write(xps)
    for n in ("mac", "xps"): api(n, "POST", "/rest/db/scan?folder=x1")
    time.sleep(3)

    steps = {"mac-first": [["mac"], ["xps"]], "xps-first": [["xps"], ["mac"]], "together": [["mac", "xps"]]}[ORDER]
    merges, up = [], ["strix"]
    for group in steps:
        for n in group: online(n)
        up += group
        report.setdefault("settled", []).append(settle(up))
        merges += merge(folder("strix"), base)
        report.setdefault("settled_after_merge", []).append(settle(up))
    report["merge_results"] = sorted(merges)
    report["conflict_files_left"] = sorted(p for p in tree("strix") if ".sync-conflict-" in p)
    report["trees_identical"] = tree("strix") == tree("mac") == tree("xps")
    checks = {}
    for name, (init, mac, xps, expect) in S.items():
        p = os.path.join(folder("strix"), name + ".md")
        actual = open(p).read() if os.path.exists(p) else None
        if expect == "review": checks[name] = "review-pending" if any(r == (name + ".md", "review: body") for r in merges) else f"UNEXPECTED: {actual!r}"
        elif expect == "observe": checks[name] = f"observed: {'present' if actual else 'deleted'}: {actual!r}"
        else:
            from merge import parse
            norm = lambda t: (lambda d: (sorted(d["tags"]), {k: v for k, v in d["blocks"].items() if k != "tags"}, d["body"]))(parse(t)) if t else None
            checks[name] = ("ok" if actual == expect else "ok (tag order differs)") if norm(actual) == norm(expect) else f"MISMATCH: {actual!r}"
    report["checks"] = checks
finally:
    for p in procs.values(): p.terminate()
    for p in procs.values():
        try: p.wait(10)
        except Exception: p.kill()
print(json.dumps(report, indent=1))
