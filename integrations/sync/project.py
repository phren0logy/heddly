"""Opt-in XPS/peer acceptance test. Only the Heddly collection uses live transport."""
import argparse
import contextlib
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import signal
import subprocess as sp
import sys
import tempfile
import time
import uuid

TAG = "home/kitchen/renovation"
URL = "https://example.test/supplier?finish=oak&size=42"
TITLE = "Replacement cabinets and countertops"
NATIVE = ["personal/estimates"]
HERE = Path(__file__).resolve().parent


def run(*args, data=b"", env=None, timeout=35):
    return sp.run(args, input=data, stdout=sp.PIPE, env=env, check=True, timeout=timeout).stdout


def wait(condition, label, seconds=10):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if condition():
            return
        time.sleep(.08)
    raise TimeoutError(label)


def profile(root):
    # Construct from scratch. In particular, never inherit a display or instance socket.
    return dict(HOME=str(root), PATH=f"{root}/bin:/usr/bin", XDG_RUNTIME_DIR=str(root),
                HEDDLY_DB=str(root / "project.db"), DASHTEXT_SYNC_OFF="1", LC_ALL="C.UTF-8",
                **{f"XDG_{k}_HOME": str(root / k) for k in ("CONFIG", "DATA", "CACHE", "STATE")})


def api(env, op, **params):
    response = json.loads(run("heddly", "api", env=env,
                              data=json.dumps(dict(version=2, op=op, **params)).encode()))
    assert response["ok"], op
    return response


@contextlib.contextmanager
def process(env, *cmd):
    p = sp.Popen(cmd, env=env, stdin=sp.DEVNULL, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
    try:
        yield p
    finally:
        if p.poll() is None:
            p.terminate()
            try:
                p.wait(timeout=5)
            except sp.TimeoutExpired:
                p.kill()
                p.wait(timeout=5)


@contextlib.contextmanager
def editor(root, env, draft, model):
    # The only keyboard events go to a new, headless compositor in a private runtime.
    env.update(PROJECT_DRAFT="default:" + draft, OMARCHY_PATH=str(root),
               DASHTEXT_ALLOW_EMULATED_GPU="1", QT_QPA_PLATFORM="wayland", QT_QUICK_BACKEND="software")
    shell = root / "shell"
    for part in ("Ui", "Commons", "services"):
        shutil.copytree(Path("/usr/share/omarchy/shell") / part, shell / part)
    shutil.copytree(HERE.parent / "omarchy/local.heddly", shell / "plugin")
    shutil.copyfile(HERE / "project.qml", shell / "shell.qml")
    (root / "default").symlink_to("/usr/share/omarchy/default")
    config = root / "sway.conf"
    config.write_text("output * resolution 1280x800\n")
    with contextlib.ExitStack() as stack:
        sway = stack.enter_context(process(dict(env, WLR_BACKENDS="headless", WLR_RENDERER="pixman",
                                               WLR_LIBINPUT_NO_DEVICES="1"), "sway", "-c", config))
        socket = root / f"sway-ipc.{os.getuid()}.{sway.pid}.sock"
        wait(lambda: socket.is_socket() and any(x.is_socket() for x in root.glob("wayland-*")), "private Sway")
        env["WAYLAND_DISPLAY"] = str(next(x for x in root.glob("wayland-*") if x.is_socket()))
        # Keep a virtual keyboard attached while the individual wtype calls exit.
        stack.enter_context(process(env, "wtype", "-s", "300000"))
        stack.enter_context(process(env, "qs", "-p", shell))

        def state():
            return json.loads(run("qs", "ipc", "-n", "-p", shell, "call", "shell", "state", env=env))

        def focused(node):
            return (node.get("focused") and node.get("app_id") == "app.dashtext.Dashtext"
                    or any(focused(c) for c in node["nodes"] + node["floating_nodes"]))

        def active():
            return focused(json.loads(run("swaymsg", "-s", socket, "-r", "-t", "get_tree", env=env)))

        def press(*keys, picker=False):
            assert sway.poll() is None and socket.is_socket()
            assert state()["focus"] if picker else (not state()["opened"] and active())
            run("wtype", "-s", "150", *keys, "-s", "180", env=env, timeout=8)

        def assigned():
            return api(env, "get", kind="draft", target=env["PROJECT_DRAFT"])["tags"]

        def inbox():
            return {r["id"] for r in json.loads(run("dashtext", "list", "--json", env=env))}

        stack.enter_context(process(env, "dashtext", "open", draft))
        wait(active, "Dashtext editor")
        time.sleep(.6)
        worker = None
        for save in (False, True):
            assert active() and not state()["opened"] and sway.poll() is None and socket.is_socket()
            start = time.monotonic()
            run("wtype", "-M", "ctrl", "-M", "alt", "-M", "shift", "-k", "t",
                "-m", "shift", "-m", "alt", "-m", "ctrl", env=env, timeout=8)
            wait(lambda: state()["focus"], "picker focus")
            focused_at = time.monotonic()
            def ready():
                s = state()
                return s["review"] and s["focus"] and not s["loading"] and not s["pending"] and s["rows"]
            wait(ready, "shared review", 100)
            s = state()
            assert not s["tags"] and not s["staged"] and not assigned()
            if model:
                assert s["offered"] == [TAG], s["offered"]
                elapsed = time.monotonic() - start
                sock, = root.glob("heddly-*.sock")
                if save:
                    assert sock.stat().st_ino == worker, "model worker restarted"
                worker = sock.stat().st_ino
                label = "warm" if save else "cold"
                print(f"{label} from shortcut: focus {(focused_at-start)*1000:.0f} ms, "
                      f"suggestions {elapsed*1000:.0f} ms", flush=True)
                press("-M", "alt", "-k", "1", "-m", "alt", picker=True)
                wait(lambda: state()["staged"] == [TAG], "staging")
            else:
                press("home/kit", picker=True)
                wait(lambda: state()["rows"][:1] == [TAG], "completion")
                press("-k", "Return", picker=True)
                wait(lambda: state()["tags"] == [TAG], "typed tag")
            assert not assigned()
            press("-k", "Return" if save else "Escape", picker=True)
            wait(lambda: not state()["opened"] and active(), "return to Dashtext")
            assert assigned() == ([TAG] if save else [])
        print("PASS Dashtext → shared picker → Dashtext, cancel and save", flush=True)
        yield press, inbox
    del env["WAYLAND_DISPLAY"]


def preview(env, draft, title, file_status, launch=False):
    # Refresh the picker and wait for its asynchronous Dashtext metadata lookup.
    with sp.Popen(["heddly", "overlay"], stdin=sp.PIPE, stdout=sp.PIPE,
                  env=env, text=True) as worker:
        def send(**request):
            print(json.dumps(request), file=worker.stdin, flush=True)
            reply = json.loads(worker.stdout.readline())
            while "event" in reply:
                reply = json.loads(worker.stdout.readline())
            return reply

        for _ in range(2):
            view = send(op="search", scope="preview", text="", tags=["home/kitchen"])
            assert view["total"] == 3
            rows = {row["kind"]: row for row in view["rows"]}
            if rows["draft"]["availability"] != "checking":
                break
            assert json.loads(worker.stdout.readline())["event"] == "titles"
        states = {kind: row["availability"] for kind, row in rows.items()}
        assert states == dict(file=file_status, url="web", draft="present" if title else "missingDraft"), states
        assert rows["url"]["name"] == URL
        assert rows["draft"]["name"] == (title or "default:" + draft), rows["draft"]["name"]
        assert rows["draft"]["selectable"] == bool(title)
        assert rows["file"]["selectable"] == (file_status == "present")
        if launch:
            assert title and file_status == "present" and env.get("WAYLAND_DISPLAY")
            opened = send(op="open_project", ids=[rows[k]["id"] for k in ("draft", "file", "url")])
            assert opened == {"opened": 3, "failed": []}, opened
        worker.stdin.close()
        assert worker.wait(timeout=5) == 0


def exchange(env, ssh, remote, local_id, remote_id, scope):
    sync = ["heddly", "sync", "--collection", scope, "--port", "49375"]
    cmd = ssh + [shlex.join([*remote, "timeout", "40", *sync, "listen", local_id])]
    with sp.Popen(cmd, stdout=sp.PIPE, stdin=sp.DEVNULL, text=True) as listener:
        assert listener.stdout.readline().strip() == "listening"
        result = run(*sync, "now", remote_id, env=env)
        received = json.loads(listener.stdout.readline())
        assert listener.wait(timeout=45) == 0
        return json.loads(result)["applied"], received["applied"]


def project(root, peer, ssh, model):
    env = profile(root)
    remote_env = profile(peer)
    def remote(*args, data=b"", profile_env=remote_env):
        command = ["env", "-i", *(f"{k}={v}" for k,v in profile_env.items()), *map(str, args)]
        return run(*ssh, shlex.join(command), data=data)
    def put(name, path):
        run(*ssh, "umask 077; cat > " + shlex.quote(str(peer / name)), data=path.read_bytes())
    def dt(*args, **kwargs):
        return run("dashtext", *args, env=env, **kwargs)

    (root / "bin").mkdir()
    remote("mkdir", peer / "bin")
    for name, path in [("dashtext", Path(shutil.which("dashtext")).resolve()),
                       ("heddly", Path("target/release/heddly").resolve())]:
        (root / "bin" / name).symlink_to(path)
        put("bin/" + name, path)
        remote("chmod", "700", peer / "bin" / name)
        version = run(name, "--version", env=env)
        assert version == remote(name, "--version")
        print(version.decode().strip(), flush=True)
    put("project.py", Path(__file__))
    opener = root / "bin/xdg-open"
    opener.write_text('#!/bin/sh\nprintf "%s\\n" "$1" >> "$HOME/opened"\n')
    opener.chmod(0o700)
    run("heddly", "init", env=env)
    remote("heddly", "init")
    assert "find_kind" in api(env, "capabilities")["features"]
    draft = str(uuid.UUID(dt("new", "--verbatim", "--tags", NATIVE[0], data=TITLE.encode()).decode().strip()))
    target = "default:" + draft
    for tag in (TAG, "home/garden", "finance/taxes"):
        api(env, "create", name=tag)
    if model:
        source = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share") / "heddly/semantic"  # Linux only
        private = Path(env["XDG_DATA_HOME"]) / "heddly/semantic"
        private.mkdir(parents=True)
        for part in ("lightweight",):
            (private / part).symlink_to(source / part)
        run("heddly", "semantic", "lightweight", env=env)
    local_id = json.loads(run("tailscale", "status", "--json"))["Self"]["ID"]
    remote_id = json.loads(remote("tailscale", "status", "--json"))["Self"]["ID"]
    assert local_id and remote_id and local_id != remote_id
    scope = str(uuid.uuid4())
    def sync():
        return exchange(env, ssh, ["env", "-i", *(f"{k}={v}" for k,v in remote_env.items())],
                        local_id, remote_id, scope)
    quote = root / "Café tender & estimate.pdf"
    quote.write_bytes(run("groff", "-Tpdf", data=b"Fictional contractor estimate: 1234\n"))
    assert quote.read_bytes().startswith(b"%PDF-")
    with editor(root, env, draft, model) as (press, inbox):
        if model:
            control = api(env, "recommend", context={"text":"Practice Bach cello suites before the recital"})
            assert control["available"] and control["suggestions"] == [], control
        run("heddly", "tag", "file", quote, "home/kitchen/quotes", env=env)
        remote("heddly", "tag", "url", URL, "home/kitchen/suppliers")
        assert all(sync())
        assert sync() == (0, 0)
        found = api(env, "find", tags=["home/kitchen"], limit=5)
        assert not found["more"] and len(found["items"]) == 3
        assert {x["kind"] for x in found["items"]} == {"file", "url", "draft"}
        narrow = api(env, "find", kind="file", tags=["home/kitchen/quotes"], limit=1)
        assert not narrow["more"] and narrow["items"][0]["status"] == "present"
        # An unrelated draft with the exact title must never resolve the reference.
        remote("dashtext", "new", TITLE)
        remote("python3", peer / "project.py", "--inspect", draft, "")
        print("PASS mixed project, bounded search, delayed draft, same-title decoy and remote PDF", flush=True)

        details = json.loads(dt("get", draft, "--json"))
        assert details["tags"] == NATIVE and details["content"] == TITLE
        dt("backup", root / "drafts.backup")
        put("drafts.backup", root / "drafts.backup")
        # Restore into a new profile. Never overwrite the lookup profile or sync a cloned writer.
        arrived = dict(remote_env, XDG_DATA_HOME=str(peer / "arrival"))
        remote("dashtext", "restore", peer / "drafts.backup", profile_env=arrived)
        assert json.loads(remote("dashtext", "get", draft, "--json", profile_env=arrived))["content"] == TITLE
        remote("python3", peer / "project.py", "--inspect", draft, TITLE, profile_env=arrived)
        new_title = "Revised fitting date"
        remote("dashtext", "edit", draft, "--if-hash", details["content_hash"],
               data=new_title.encode(), profile_env=arrived)
        remote("python3", peer / "project.py", "--inspect", draft, new_title, profile_env=arrived)
        assert json.loads(remote("dashtext", "get", draft, "--json", profile_env=arrived))["tags"] == NATIVE
        assert json.loads(dt("get", draft, "--json"))["content"] == TITLE

        # Disconnected Heddly edits must merge after reconnect without a second draft.
        assert api(env, "edit", kind="draft", target=target, add=["approved"])["tags"] == ["approved", TAG]
        remote("heddly", "tag", "draft", target, "supplier")
        req = json.dumps(dict(version=2, op="get", kind="draft", target=target)).encode()
        assert json.loads(remote("heddly", "api", data=req))["tags"] == [TAG, "supplier"]
        assert all(sync())
        assert sync() == (0, 0)
        tags = sorted([TAG, "approved", "supplier"])
        assert api(env, "get", kind="draft", target=target)["tags"] == tags
        assert json.loads(remote("heddly", "api", data=req))["tags"] == tags
        remote("python3", peer / "project.py", "--inspect", draft, new_title, profile_env=arrived)
        print("PASS Dashtext snapshot arrival, rename, independent edits, reconnect and replay", flush=True)

        # Open a same-title decoy first. Prove which editor received the launch
        # by changing its flag, then verifying the exact UUID that enters Trash.
        other = dt("new", TITLE).decode().strip()
        dt("open", other)
        time.sleep(.5)
        press("-M", "ctrl", "-M", "shift", "-k", "l", "-m", "shift", "-m", "ctrl")
        wait(lambda: json.loads(dt("get", other, "--json"))["flagged"], "decoy focus")
        preview(env, draft, TITLE, "present", launch=True)
        assert (root / "opened").read_text().splitlines() == [str(quote), URL]
        trash = ("-M", "ctrl", "-M", "shift", "-k", "BackSpace", "-m", "shift", "-m", "ctrl")
        time.sleep(.5)
        press(*trash)
        wait(lambda: inbox() == {other}, "Trash")
        preview(env, draft, "", "present")
        assert api(env, "get", kind="draft", target=target)["tags"] == tags
        press("-M", "ctrl", "-k", "5", "-m", "ctrl")
        press(*trash)
        wait(lambda: inbox() == {other, draft}, "restore")
        preview(env, draft, TITLE, "present")
        assert api(env, "get", kind="draft", target=target)["tags"] == tags
        restored = json.loads(dt("get", draft, "--json"))
        assert restored["tags"] == NATIVE and restored["content_hash"] == details["content_hash"]
        print("PASS Project Preview, exact launch targets, Trash and restore without lost tags", flush=True)


def main():
    if not __debug__:
        raise SystemExit("Run without Python optimization")
    def expired(*_):
        raise TimeoutError("project run exceeded deadline")
    signal.signal(signal.SIGALRM, expired)
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    if len(sys.argv) == 4 and sys.argv[1] == "--inspect":
        assert os.environ["DASHTEXT_SYNC_OFF"] == "1" and os.environ["HEDDLY_DB"] == os.environ["HOME"] + "/project.db"
        signal.alarm(20)
        preview(os.environ, sys.argv[2], sys.argv[3], "unbound")
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("host", help="trusted Linux SSH peer on the same tailnet")
    parser.add_argument("--model", action="store_true", help="test the installed CPU model with fictional text")
    args = parser.parse_args()
    if sys.platform != "linux" or not shutil.which("dashtext"):
        parser.error("requires native Linux Dashtext on PATH")
    signal.alarm(300)
    os.umask(0o077)
    ssh = ["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "--", args.host]
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="heddly-project-") as folder:
        peer = run(*ssh, "mktemp -d /tmp/heddly-project-XXXXXXXX").decode().strip()
        assert re.fullmatch(r"/tmp/heddly-project-[a-zA-Z0-9]{8}", peer)
        try:
            try:
                project(Path(folder), Path(peer), ssh, args.model)
            finally:
                if args.model and (Path(folder) / "bin/heddly").exists():
                    run("heddly", "semantic", "off", env=profile(Path(folder)))
        finally:
            run(*ssh, "rm -rf -- " + shlex.quote(peer))


if __name__ == "__main__":
    main()
