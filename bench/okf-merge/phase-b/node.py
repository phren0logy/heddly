"""Phase B node agent. Standard library only. Run: python3 -I node.py COORD_URL NAME
Downloads and verifies Syncthing 2.2.0 into a new temp directory, runs one disposable
instance (loopback GUI, loopback-only listener set before first start, no discovery/relays/NAT/reporting) that dials
only Strix, and follows commands from the Strix coordinator. Commands can only touch
.md files inside its own disposable test folder. Always removes everything on exit."""
import sys, os, json, time, shutil, signal, hashlib, platform, secrets, subprocess, tarfile, zipfile, tempfile, threading, urllib.request

COORD, NAME = sys.argv[1].rstrip("/"), sys.argv[2]
VERSION = "v2.2.0"
DEADLINE = time.time() + 80 * 60
WORK = tempfile.mkdtemp(prefix="heddly-phaseb-")
HOME, FOLDER = os.path.join(WORK, "home"), os.path.join(WORK, "folder")
OFFSET = {"mac": 0, "xps": 1, "win": 2}.get(NAME, 0)
WINDOWS = platform.system() == "Windows"
held = []
KEY, GUI = secrets.token_hex(16), f"127.0.0.1:{28601 + OFFSET}"
proc = None

def log(*a): print(time.strftime("%H:%M:%S"), *a, flush=True)

def get(url, timeout=60):
    with urllib.request.urlopen(url, timeout=timeout) as r: return r.read()

def post(path, obj, timeout=30):
    req = urllib.request.Request(COORD + path, data=json.dumps(obj).encode(), headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout) as r: return json.loads(r.read() or b"null")

def api(method, path, body=None):
    req = urllib.request.Request(f"http://{GUI}{path}", method=method, data=None if body is None else json.dumps(body).encode(),
                                 headers={"X-API-Key": KEY, "Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=30) as r:
        d = r.read(); return json.loads(d) if d else None

def install():
    system = platform.system()
    asset = {"Linux": f"syncthing-linux-amd64-{VERSION}.tar.gz", "Darwin": f"syncthing-macos-universal-{VERSION}.zip",
             "Windows": f"syncthing-windows-amd64-{VERSION}.zip"}[system]
    base = f"https://github.com/syncthing/syncthing/releases/download/{VERSION}/"
    sums = get(base + "sha256sum.txt.asc").decode()
    want = next(l.split()[0] for l in sums.splitlines() if l.endswith(" " + asset))
    data = get(base + asset, timeout=300)
    assert hashlib.sha256(data).hexdigest() == want, "checksum mismatch"
    dl = os.path.join(WORK, "dl"); os.makedirs(dl)
    path = os.path.join(dl, asset); open(path, "wb").write(data)
    if asset.endswith(".zip"): zipfile.ZipFile(path).extractall(dl)
    else: tarfile.open(path).extractall(dl, filter="data")
    exe = "syncthing.exe" if WINDOWS else "syncthing"
    binary = next(os.path.join(d, exe) for d, _, f in os.walk(dl) if exe in f)
    os.chmod(binary, 0o755)
    return binary, want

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

def start(binary):
    global proc
    proc = subprocess.Popen([binary, "serve", f"--home={HOME}", "--no-browser", "--no-restart", "--no-upgrade",
                             f"--gui-address=http://{GUI}", f"--gui-apikey={KEY}", f"--log-file={HOME}/log.txt"],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(150):
        try: api("GET", "/rest/system/ping"); return
        except Exception: time.sleep(0.2)
    raise RuntimeError("syncthing did not start")

def stop():
    global proc
    if proc and proc.poll() is None:
        try: api("POST", "/rest/system/shutdown")
        except Exception: pass
        try: proc.wait(20)
        except subprocess.TimeoutExpired:
            if WINDOWS: subprocess.run(["taskkill", "/T", "/F", "/PID", str(proc.pid)], capture_output=True)
            else: proc.terminate()
            try: proc.wait(15)
            except subprocess.TimeoutExpired: proc.kill(); proc.wait()
    proc = None

def safe(rel):
    if not rel.endswith(".md") or rel.startswith("/") or ".." in rel.split("/") or "\\" in rel: raise ValueError("bad path")
    p = os.path.realpath(os.path.join(FOLDER, rel))
    if not p.startswith(os.path.realpath(FOLDER) + os.sep): raise ValueError("outside folder")
    return p

def tree():
    out = {}
    for d, dirs, files in os.walk(FOLDER):
        dirs[:] = [x for x in dirs if not x.startswith(".")]
        for f in files:
            if f.startswith(".") or not f.endswith(".md"): continue
            p = os.path.join(d, f); out[os.path.relpath(p, FOLDER).replace(os.sep, "/")] = hashlib.sha256(open(p, "rb").read()).hexdigest()[:16]
    return out

def cleanup():
    stop()
    for f in held: f.close()
    for _ in range(10):  # Windows may hold file handles briefly after Syncthing exits
        shutil.rmtree(WORK, ignore_errors=True)
        if not os.path.exists(WORK): return True
        time.sleep(1)
    return False

def hold(path, seconds):
    """Keep a file open, as an editor might, then close it."""
    f = open(path, "rb"); held.append(f)
    def release():
        f.close()
        if f in held: held.remove(f)
    t = threading.Timer(seconds, release); t.daemon = True; t.start()

def main():
    binary, digest = install()
    os.makedirs(FOLDER)
    subprocess.run([binary, "generate", f"--home={HOME}", "--no-port-probing"], check=True, capture_output=True)
    my_id = subprocess.run([binary, "device-id", f"--home={HOME}"], check=True, capture_output=True, text=True).stdout.strip()
    harden(HOME, f"tcp://127.0.0.1:{28611 + OFFSET}")
    start(binary)
    api("PATCH", "/rest/config/options", {"listenAddresses": [f"tcp://127.0.0.1:{28611 + OFFSET}"], "globalAnnounceEnabled": False,
        "localAnnounceEnabled": False, "relaysEnabled": False, "natEnabled": False, "urAccepted": -1,
        "autoUpgradeIntervalH": 0, "reconnectionIntervalS": 2, "crashReportingEnabled": False})
    reg = post("/register", {"name": NAME, "device_id": my_id, "platform": f"{platform.system()} {platform.machine()}",
                             "syncthing_sha256": digest, "workdir": WORK})
    api("PUT", "/rest/config/devices", [{"deviceID": my_id, "name": NAME},
        {"deviceID": reg["strix_id"], "name": "strix", "addresses": [reg["strix_addr"]]}])
    api("PUT", "/rest/config/folders", [{"id": reg["folder_id"], "label": "phaseb", "path": FOLDER,
        "devices": [{"deviceID": my_id}, {"deviceID": reg["strix_id"]}], "fsWatcherEnabled": True,
        "fsWatcherDelayS": 1, "rescanIntervalS": 3600}])
    log("registered", my_id[:7])
    misses = 0
    while time.time() < DEADLINE:
        try:
            cmd = post(f"/cmd?name={NAME}", {}, timeout=40); misses = 0
        except Exception as e:
            misses += 1; log("coordinator unreachable", e)
            if misses > 60: break
            time.sleep(5); continue
        op, args, result = cmd.get("op"), cmd.get("args", {}), None
        if op == "noop": continue
        try:
            if op == "st_stop": stop(); result = "stopped"
            elif op == "st_start": start(binary); result = "started"
            elif op == "write":
                p = safe(args["path"]); os.makedirs(os.path.dirname(p), exist_ok=True)
                with open(p, "w", newline="") as f: f.write(args["text"])
                result = "written"
            elif op == "delete": os.remove(safe(args["path"])); result = "deleted"
            elif op == "read":
                p = safe(args["path"]); result = open(p, newline="").read() if os.path.exists(p) else None
            elif op == "tree": result = tree()
            elif op == "hold": hold(safe(args["path"]), min(float(args["seconds"]), 120)); result = "held"
            elif op == "status":
                result = {"running": proc is not None and proc.poll() is None}
                if result["running"]:
                    result["connected"] = any(c.get("connected") for c in api("GET", "/rest/system/connections")["connections"].values())
                    result["state"] = api("GET", f"/rest/db/status?folder={reg['folder_id']}")["state"]
                    result["errors"] = (api("GET", f"/rest/folder/errors?folder={reg['folder_id']}") or {}).get("errors")
            elif op == "quit":
                ok = cleanup(); post("/result", {"id": cmd["id"], "result": {"removed": ok, "workdir": WORK}}); log("cleaned up", ok); return
            else: raise ValueError(f"unknown op {op}")
            post("/result", {"id": cmd["id"], "result": result})
        except Exception as e:
            post("/result", {"id": cmd["id"], "error": repr(e)})
    log("deadline or coordinator lost; cleaning up")

signal.signal(signal.SIGTERM, lambda *a: sys.exit(1))
try: main()
finally: print("workdir removed:", cleanup(), WORK, flush=True)
