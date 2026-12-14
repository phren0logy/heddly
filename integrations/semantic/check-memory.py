"""Exercise the installed CPU model with a private settings and runtime directory."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

def installed():
    """The user's installed model folder, as Heddly's default_path() finds it."""
    if os.getenv("XDG_DATA_HOME"):
        return Path(os.environ["XDG_DATA_HOME"]) / "heddly/semantic"
    if sys.platform == "darwin":
        return Path.home() / "Library/Application Support/Heddly/semantic"
    return Path.home() / ".local/share/heddly/semantic"


source = installed()
binary = sys.argv[1] if len(sys.argv) > 1 else "heddly"
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp)
    root = home/"heddly/semantic"
    root.mkdir(parents=True)
    for name in ("lightweight",):
        (root/name).symlink_to(source/name)
    env = dict(os.environ, HOME=tmp, XDG_RUNTIME_DIR=tmp, XDG_DATA_HOME=tmp,
               XDG_CONFIG_HOME=tmp, HEDDLY_DB=tmp+"/test.db")

    def run(*args, request=None, ok=True):
        ret = subprocess.run([binary, *args], input=json.dumps(request), env=env,
                             text=True, capture_output=True, timeout=100)
        assert (ret.returncode == 0) == ok, ret.stderr
        return ret.stdout.strip()

    def settings(**request):
        return json.loads(run("settings", request=request))["memory"]

    def choose(mode, **options):
        memory = dict(mode=mode, **options)
        assert settings(op="memory", memory=memory) == memory

    def loaded():
        return any(home.glob("heddly-*.sock"))

    def worker():
        # Only inspect the worker whose socket lives in this private fixture.
        rows = subprocess.run(["ps", "-axo", "pid=,args="], capture_output=True, text=True).stdout
        for row in rows.splitlines():
            pid, _, args = row.strip().partition(" ")
            if "semantic-worker" in args and tmp in args:
                return int(pid)
        raise AssertionError("No encoder in the private profile")

    def memory(pid, mapped):
        if sys.platform == "linux":
            maps = Path(f"/proc/{pid}/maps").read_text()
        else:
            maps = subprocess.run(["lsof", "-p", str(pid), "-Fn"], capture_output=True, text=True).stdout
        assert ("text_model.onnx.data" in maps) == mapped
        rss = subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True).stdout
        return int(rss) // 1024

    def query():
        result = json.loads(run("api", request=dict(version=2, op="recommend", query="car repair")))
        assert result["available"] and result["suggestions"] == ["personal/vehicle/maintenance"]

    try:
        default = dict(mode="balanced", seconds=60)
        assert settings(op="show") == default
        for n in (0, 3601, -1, 3.5):
            run("settings", request=dict(op="memory", memory=dict(mode="balanced", seconds=n)), ok=False)
        assert settings(op="show") == default
        run("semantic", "lightweight")
        run("semantic", "login")
        assert not loaded()
        choose("on_demand")
        run("semantic", "login")
        run("semantic", "warmup", ok=False)
        assert not loaded()
        run("init")
        run("api", request=dict(version=2, op="create", name="personal/vehicle/maintenance"))
        query()
        assert not loaded()
        print("On demand released after inference", flush=True)
        choose("balanced", seconds=4)
        query()
        proc = worker()
        full = memory(proc, True)
        for _ in range(3):
            time.sleep(2)
            idle = memory(proc, False)
            start = time.monotonic()
            query()
            elapsed = (time.monotonic() - start) * 1000
            memory(proc, True)
            print(f"Balanced {full} MiB active, {idle} MiB idle, {elapsed:.0f} ms reload + query", flush=True)
        time.sleep(5)
        assert not loaded()
        print("Balanced timer reset and idle shutdown passed", flush=True)
        choose("always_ready")
        assert loaded()
        run("semantic", "off")
        assert not loaded()
        run("semantic", "login")
        assert not loaded()
        # Simulate the next login with lightweight still selected.
        (root/"profile").write_text("lightweight")
        run("semantic", "login")
        assert loaded()
        inode = next(home.glob("heddly-*.sock")).stat().st_ino
        run("semantic", "login")
        if "--idle" in sys.argv:
            time.sleep(62)
        assert next(home.glob("heddly-*.sock")).stat().st_ino == inode
        query()
        time.sleep(2)
        memory(worker(), True)
        print("Always ready preload and reuse passed", flush=True)

        # Test a real provider switch while the local model is resident.
        fixture = Path(__file__).with_name("check-server.py")
        with subprocess.Popen([sys.executable, fixture, "--serve"], env=env,
                              stdout=subprocess.PIPE, text=True) as server:
            try:
                config = dict(endpoint=server.stdout.readline().strip(), model="fixture",
                              roles=True, documents=False)
                settings(op="test", server=config)
                assert loaded()
                assert settings(op="enable", server=config, share_tags_and_queries=True) == dict(mode="always_ready")
                assert not loaded()
                run("semantic", "login")
                run("semantic", "warmup", ok=False)
                assert not loaded()
                request = dict(version=2, op="recommend", query="car repair")
                assert json.loads(run("api", request=request))["available"]
            finally:
                server.terminate()
        assert not json.loads(run("api", request=request))["available"]
        assert not loaded()
        run("semantic", "lightweight")
        assert loaded()
        choose("on_demand")
        assert not loaded()
        print("Server released the local model, skipped fallback and preserved local settings")
    finally:
        run("semantic", "off")
