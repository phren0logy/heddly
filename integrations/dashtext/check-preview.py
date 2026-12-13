"""Exercise the installed Dashtext CLI using private data and instance sockets."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

binary = Path(__file__).resolve().parents[2] / "target/release/heddly"
with tempfile.TemporaryDirectory() as temp:
    root = Path(temp)
    (root / "bin").mkdir()
    dashtext = shutil.which("dashtext")
    if not dashtext:
        raise SystemExit("Put the Dashtext CLI on PATH to run this check")
    (root / "bin" / "dashtext").symlink_to(Path(dashtext).resolve())
    env = dict(PATH=temp + "/bin", HOME=temp, XDG_DATA_HOME=temp + "/data",
               XDG_CONFIG_HOME=temp + "/config", XDG_RUNTIME_DIR=temp,
               XDG_STATE_HOME=temp + "/state", XDG_CACHE_HOME=temp + "/cache")
    def run(*args):
        return subprocess.check_output(args, env=env, cwd=temp, text=True, timeout=15)

    run("dashtext", "new", "--tags", "native", "Synthetic kitchen quote")
    before = json.loads(run("dashtext", "list", "--json"))
    assert len(before) == 1 and before[0]["title"] == "Synthetic kitchen quote"
    run(binary, "init")
    run(binary, "tag", "draft", "default:" + before[0]["id"], "home/kitchen")
    with subprocess.Popen([binary, "--db", root / "data/heddly/library.db", "overlay"], env=env, cwd=temp, text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        request = dict(op="search", scope="preview", tags=["home"], text="")
        for _ in range(3):
            print(json.dumps(request), file=proc.stdin, flush=True)
            result = json.loads(proc.stdout.readline())
            if result.get("event") == "titles":
                result = json.loads(proc.stdout.readline())
            row, = result["rows"]
            if row["availability"] != "checking":
                break
            assert json.loads(proc.stdout.readline())["event"] == "titles"
        assert row["selectable"] and row["name"] == before[0]["title"]
        assert row["tags"] == ["home/kitchen"]
        proc.stdin.close()
    assert json.loads(run("dashtext", "list", "--json")) == before
    print("Dashtext preview passed with synthetic draft and unchanged native tags")
