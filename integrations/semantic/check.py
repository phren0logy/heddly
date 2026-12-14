"""Exercise the real installed local model using a synthetic Dashtext-style library."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import statistics
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time

binary = sys.argv[1] if len(sys.argv) > 1 and not sys.argv[1].startswith("--") else "heddly"
def installed():
    """The user's installed model folder, as Heddly's default_path() finds it."""
    if os.getenv("XDG_DATA_HOME"):
        return Path(os.environ["XDG_DATA_HOME"]) / "heddly/semantic"
    if sys.platform == "darwin":
        return Path.home() / "Library/Application Support/Heddly/semantic"
    return Path.home() / ".local/share/heddly/semantic"


source = installed()
with tempfile.TemporaryDirectory() as temp:
    home = Path(temp)
    env = dict(os.environ, HOME=temp, XDG_DATA_HOME=temp, XDG_RUNTIME_DIR=temp)
    env.pop("HEDDLY_DB", None)
    root = home / "heddly/semantic"
    root.mkdir(parents=True)
    for name in ["lightweight"]:
        (root / name).symlink_to(source / name, target_is_directory=True)

    def run(*args, data=None):
        out = subprocess.run([binary, *args], input=data, text=True, env=env,
                             capture_output=True, check=True, timeout=100)
        return out.stdout

    def api(op, **args):
        return json.loads(run("api", data=json.dumps(dict(version=2, op=op, **args))))

    run("init")
    draft = dict(kind="draft", target="default:01234567-89ab-4cde-8fab-0123456789ab")
    api("edit", **draft, add=["inbox"])
    for name in ["home/kitchen/renovation", "home/garden", "finance/taxes", "personal/vehicle/maintenance"]:
        api("create", name=name)
    before = api("get", **draft)
    assert before["tags"] == ["inbox"]
    assert api("recommend", query="car repair")["available"] is False

    def cold_query(request):
        # Use a separate picker process on the same disposable library.
        with ThreadPoolExecutor(max_workers=1) as pool, subprocess.Popen(
            [shutil.which(binary), "--db", home / "heddly/library.db", "overlay"], env=dict(env, PATH="/nonexistent"),
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
        ) as picker:
            job = pool.submit(api, "recommend", limit=5, **request)
            samples = []
            while not samples or not job.done():
                start = time.monotonic()
                print(json.dumps(dict(op="search", text="inbox"[:len(samples) % 6], tags=[])),
                      file=picker.stdin, flush=True)
                reply = json.loads(picker.stdout.readline())
                while "event" in reply:
                    reply = json.loads(picker.stdout.readline())
                assert "rows" in reply, reply
                samples.append(1000 * (time.monotonic() - start))
                time.sleep(.025)
            peak = Path(f"/proc/{picker.pid}/status").read_text().split("VmHWM:")[1].split()[0]
            picker.stdin.close()
            print(f"{len(samples)} searches during cold inference, "
                  f"p95 {sorted(samples)[int(.95 * len(samples))]:.2f} ms, "
                  f"max {max(samples):.2f} ms, peak picker {peak} KiB")
            return job.result()

    run("semantic", "lightweight")
    for index, (request, expected) in enumerate([
        (dict(context=dict(title="Estimate", text="Replacement cabinets and countertops")), ["home/kitchen/renovation"]),
        (dict(context=dict(text="Practice Bach cello suites before the recital")), []),
        (dict(query="car repair"), ["personal/vehicle/maintenance"]),
    ]):
        start = time.monotonic()
        if index == 0 and "--load" in sys.argv:
            response = cold_query(request)
        else:
            response = api("recommend", limit=5, **request)
        print(round(time.monotonic() - start, 2), response, flush=True)
        assert response["available"] and response["suggestions"] == expected
        assert api("get", **draft) == before
    cache, = root.glob("*.sqlite")
    with sqlite3.connect(cache) as db:
        assert db.execute("SELECT count(*),min(length(vector)),max(length(vector)) FROM vectors").fetchone() == (10,4096,4096)
    socket, = home.glob("heddly-*.sock")
    assert not socket.stat().st_mode & 0o077
    samples = []
    for _ in range(10):
        start = time.monotonic()
        r = api("recommend",context={"text":"Replacement cabinets and countertops"})
        samples.append(round((time.monotonic()-start)*1000))
        assert r["suggestions"] == ["home/kitchen/renovation"]
    print("Warm ms", samples, "median", statistics.median(samples), flush=True)
    if "--idle" in sys.argv:
        time.sleep(62)
        assert not socket.exists()
        assert run("semantic","warmup").strip() == "ready"
        assert socket.is_socket()
    run("semantic", "off")
    for _ in range(100):
        if not socket.exists():
            break
        time.sleep(0.02)
    assert not socket.exists()
    assert api("recommend",query="car repair")["available"] is False
    for file in [cache, home / "heddly/library.db"]:
        assert b"Replacement cabinets" not in file.read_bytes()
    print("Semantic pilot passed with unchanged draft tags")
