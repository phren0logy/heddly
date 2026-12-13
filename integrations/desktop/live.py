"""Opt-in desktop smoke test. Never send system-wide input or start a resident app."""
import contextlib
import ctypes
import hashlib
import json
import os
from pathlib import Path
import platform
import secrets
import shutil
import signal
import subprocess as sp
import sys
import tempfile
import time

OS = platform.system()
WINDOWS = OS == "Windows"
MAC = OS == "Darwin"
RELEASE = Path.cwd() / "target/release"
# build.sh signs the bundled helper after copying Cargo's output.
CLI = RELEASE / ("Heddly.app/Contents/Helpers/heddly" if MAC else "heddly.exe" if WINDOWS else "heddly")
QUIET = dict(stdout=sp.DEVNULL, stderr=sp.DEVNULL, stdin=sp.DEVNULL)
started = time.monotonic()
stage = "preflight"
build = "unbuilt"


def report(result, step):
    print(f"{result} {OS} {build[:12]} {step} ({time.monotonic()-started:.1f}s)", flush=True)


def require(ok):
    if not ok:
        raise RuntimeError(stage)


class RehearsalStop(KeyboardInterrupt):
    """Exercise the interruption path without sending a signal to the desktop."""


def account():
    if WINDOWS:
        name = ctypes.create_unicode_buffer(257)
        size = ctypes.c_ulong(len(name))
        require(ctypes.windll.advapi32.GetUserNameW(name, ctypes.byref(size)))
        return name.value.lower()
    import pwd
    return pwd.getpwuid(os.geteuid()).pw_name


def run(*args, env=None, timeout=12):
    return sp.run(args, env=env, check=True, timeout=timeout, stdin=sp.DEVNULL,
                  stdout=sp.PIPE, stderr=sp.DEVNULL).stdout


@contextlib.contextmanager
def child(args, env):
    # Each child owns a private process tree, including its Rust worker.
    options = dict(creationflags=sp.CREATE_NEW_PROCESS_GROUP) if WINDOWS else dict(start_new_session=True)
    p = sp.Popen(args, env=env, **options, **QUIET)
    try:
        yield p
    finally:
        if WINDOWS:
            if p.poll() is None:
                sp.run(["taskkill", "/T", "/F", "/PID", str(p.pid)], timeout=8, **QUIET)
        else:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(p.pid, signal.SIGTERM)
        try:
            p.wait(4)
        except sp.TimeoutExpired:
            p.kill()
            p.wait(4)
        if not WINDOWS:
            # Check for orphaned workers even if the panel already exited.
            for attempt in range(80):
                try:
                    os.killpg(p.pid, signal.SIGKILL if attempt == 20 else 0)
                except ProcessLookupError:
                    break
                time.sleep(.025)
            else:
                raise RuntimeError("process cleanup")


def wait(p, condition):
    end = time.monotonic() + 10
    while not condition():
        require(p.poll() is None and time.monotonic() < end)
        time.sleep(.05)


def linux(root, env, live, stack):
    shell = root / "shell"
    for folder in ("Ui", "Commons", "services"):
        shutil.copytree(Path("/usr/share/omarchy/shell") / folder, shell / folder)
    shutil.copytree("integrations/omarchy/local.heddly", shell / "plugin")
    shutil.copyfile("integrations/desktop/live.qml", shell / "shell.qml")
    (root / "default").symlink_to("/usr/share/omarchy/default")
    env.update(HOME=str(root), OMARCHY_PATH=str(root), QT_QPA_PLATFORM="wayland",
               QT_QUICK_BACKEND="software", LC_ALL="C.UTF-8", PATH=f"{root}:/usr/bin")
    for key in ("SWAYSOCK", "I3SOCK", "DISPLAY", "WAYLAND_SOCKET", "OMARCHY_LANGUAGE_FILE"):
        env.pop(key, None)
    if not live:
        for key in ("WAYLAND_DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "DBUS_SESSION_BUS_ADDRESS"):
            env.pop(key, None)
        env.update(XDG_RUNTIME_DIR=str(root), WLR_BACKENDS="headless",
                   WLR_RENDERER="pixman", WLR_LIBINPUT_NO_DEVICES="1")
        conf = root / "sway.conf"
        conf.write_text("output * resolution 1280x800\n")
        sway = stack.enter_context(child(["sway", "-c", conf], env))
        wait(sway, lambda: any(x.is_socket() for x in root.glob("wayland-*")))
        env["WAYLAND_DISPLAY"] = str(next(x for x in root.glob("wayland-*") if x.is_socket()))
    return ["qs", "-p", shell]


def exercise(root, live, interrupt):
    global stage
    env = os.environ.copy()
    for name in list(env):
        if name.startswith("HEDDLY_") or name in ("DASHTEXT_BIN", "FLATPAK_ID"):
            del env[name]
    db = root / "test.db"
    token = secrets.token_hex(16)
    env.update(HEDDLY_DB=str(db), PANEL_TEST_DIR=str(root), HEDDLY_PROBE=token,
               HEDDLY_WINDOW="visible" if live else "private", **{
                   f"XDG_{k}_HOME": str(root / k) for k in ("CONFIG", "DATA", "CACHE", "STATE")})
    stage = "stage test build"
    if MAC:
        app = root / "Heddly.app"
        run("ditto", RELEASE / "Heddly.app", app)
        gui = app / "Contents/MacOS/Heddly"
        cli = app / "Contents/Helpers/heddly"
        shutil.copyfile(RELEASE / "PanelTest", gui)
        run("codesign", "--force", "--sign", "-", app)
        run("codesign", "--verify", "--deep", "--strict", app)
    else:
        cli = root / ("heddly.exe" if WINDOWS else "heddly")
        shutil.copy2(CLI, cli)
        if WINDOWS:
            gui = root / "PanelTest.exe"
            shutil.copy2(RELEASE / gui.name, gui)
    require(hashlib.sha256(cli.read_bytes()).hexdigest() == build)
    stage = "private library and sync policy"
    run(cli, "init", env=env)
    run(cli, "sync", "off", env=env)
    fixture = root / (token + ".txt")
    fixture.write_text("synthetic")
    run(cli, "tag", "file", fixture, "desktop", env=env)
    policy = root / "test.db.sync.json"
    require(json.loads(policy.read_bytes())["enabled"] is False)
    before = run(cli, "find", env=env)
    require(json.loads(before)["target"] == str(fixture))
    with contextlib.ExitStack() as stack:
        stage = "start picker"
        native = WINDOWS or MAC
        if native:
            document = root / "Café & 100% 範例.txt"
            document.write_text("synthetic")
            args = [gui, "--file", document]
        else:
            args = linux(root, env, live, stack)
        p = stack.enter_context(child(args, env))
        stage = "verify receiving picker"
        if native:
            wait(p, lambda: (root / "ready").exists())
            require((root / "ready").read_text() == token)
        else:
            def ipc(method):
                return run("qs", "ipc", "-n", "-p", root / "shell", "call", "probe", method,
                           env=env, timeout=3).strip()
            def ready():
                try:
                    return ipc("ready") == token.encode()
                except sp.CalledProcessError:
                    return False
            wait(p, ready)
        require(json.loads(policy.read_bytes())["enabled"] is False)
        if interrupt:
            raise RehearsalStop
        stage = "focused search and dismissal" if live else "private search and dismissal"
        if native:
            for action in ("cancel", "save"):
                if action == "save":
                    for marker in ("ready", "go", "passed"):
                        (root / marker).unlink()
                    p = stack.enter_context(child(args, env))
                    wait(p, lambda: (root / "ready").exists())
                    require((root / "ready").read_text() == token)
                stage = "file handoff, resume edit and " + action
                require(json.loads(policy.read_bytes())["enabled"] is False)
                (root / "next").write_text(action)
                (root / "next").rename(root / "go")
                require(p.wait(timeout=15) == 0 and (root / "passed").is_file())
                after = run(cli, "find", env=env)
                if action == "cancel":
                    require(after == before)
                else:
                    rows = [json.loads(line) for line in after.splitlines()]
                    require(len(rows) == 2 and json.loads(before) in rows)
                    saved, = [row for row in rows if os.path.samefile(row["target"], document)]
                    require(saved["status"] == "present" and saved["tags"] == ["desktop"])
                report("PASS", stage)
        else:
            require(ipc("exercise") == b"ok")
            wait(p, lambda: ipc("result") == b"ok")
            require(run(cli, "find", env=env) == before)
            report("PASS", stage)


def rollback(previous):
    """Stage production packages without installing them into the current desktop."""
    global stage
    import plistlib
    with tempfile.TemporaryDirectory(dir="/private/tmp" if MAC else None) as tmp:
        root = Path(tmp).resolve()
        dest = root / "installed"
        backup = root / "backup"
        env = dict(os.environ, HEDDLY_DB=str(root / "test.db"))
        document = root / "Café & 100% 範例.txt"
        document.write_text("synthetic")
        for step, release in (("install", previous / "target/release"),
                              ("upgrade", RELEASE), ("rollback", previous / "target/release")):
            stage = "private " + step
            if step == "upgrade":
                dest.rename(backup)
            if step == "rollback":
                shutil.rmtree(dest)
                backup.rename(dest)
            elif MAC:
                run("ditto", release / "Heddly.app", dest / "Heddly.app")
            else:
                dest.mkdir()
                for name in ("heddly.exe", "HeddlyPicker.exe"):
                    shutil.copy2(release / name, dest / name)
            if MAC:
                app = dest / "Heddly.app"
                contents = app / "Contents"
                run("codesign", "--verify", "--deep", "--strict", app)
                info = plistlib.loads((contents / "Info.plist").read_bytes())
                require((contents / "Resources" / info["CFBundleIconFile"]).stat().st_size > 0)
                require([s["NSMessage"] for s in info["NSServices"]] == ["tagFile"])
                run(contents / "MacOS/Heddly", "--smoke-test",
                    env=dict(env, HEDDLY_DB=str(root / (step + ".db"))))
                require((contents / "MacOS/Heddly").read_bytes() ==
                        (release / "Heddly.app/Contents/MacOS/Heddly").read_bytes())
            else:
                require((dest / "HeddlyPicker.exe").read_bytes() == (release / "HeddlyPicker.exe").read_bytes())
                run("powershell.exe", "-NoProfile", "-NonInteractive", "-File",
                    "integrations/windows/check-install.ps1", dest / "HeddlyPicker.exe", env=env)
            cli = dest / CLI.relative_to(RELEASE)
            require(cli.read_bytes() == (release / CLI.relative_to(RELEASE)).read_bytes())
            if step == "install":
                run(cli, "init", env=env)
                run(cli, "sync", "off", env=env)
                run(cli, "tag", "file", document, "desktop", env=env)
                original = json.loads(run(cli, "find", env=env))
            row = json.loads(run(cli, "find", env=env))
            require(row["id"] == original["id"] and row["tags"] == ["desktop"] and
                    row["status"] == "present" and os.path.samefile(row["target"], document))
            require(json.loads(run(cli, "sync", "status", env=env))["enabled"] is False)
            report("PASS", stage)
        stage = "private uninstall"
        shutil.rmtree(dest)
        require(not dest.exists() and not backup.exists())
    require(not root.exists())
    report("PASS", stage)


def main(live, previous=None):
    global build, stage
    if previous is not None and (not (MAC or WINDOWS) or previous == Path.cwd()
                                 or not (previous / CLI.relative_to(Path.cwd())).is_file()):
        report("BLOCKED", "provide a different previously built checkout")
        return 2
    if live and account() != "heddly-test":
        report("BLOCKED", "use the dedicated heddly-test login")
        return 2
    if live and MAC and os.stat("/dev/console").st_uid != os.geteuid():
        report("BLOCKED", "log in to the test account on the Mac desktop")
        return 2
    if live and WINDOWS and not ctypes.windll.user32.GetForegroundWindow():
        report("BLOCKED", "interactive Windows desktop required")
        return 2
    if OS == "Linux":
        if live:
            runtime = Path(os.environ.get("XDG_RUNTIME_DIR", ""))
            display = runtime / os.environ.get("WAYLAND_DISPLAY", "")
            if not (runtime.is_absolute() and display.is_socket() and display.stat().st_uid == os.geteuid()
                    and display.resolve().parent == runtime.resolve()):
                report("BLOCKED", "test login Wayland socket required")
                return 2
        if not Path("/usr/share/omarchy/shell").is_dir() or not shutil.which("qs") or (
                live and not (os.environ.get("HYPRLAND_INSTANCE_SIGNATURE") and os.environ.get("WAYLAND_DISPLAY"))
                or not live and not shutil.which("sway")):
            report("BLOCKED", "Omarchy with Hyprland (live) or Sway (private) required")
            return 2
    if not shutil.which("cargo"):
        report("BLOCKED", "Cargo is missing from PATH")
        return 2
    stage = "build"
    if MAC:
        run("bash", "integrations/macos/build.sh", timeout=600)
        run("xcrun", "swiftc", "-D", "PANEL_TEST", "-parse-as-library", "-swift-version", "5",
            "integrations/macos/Worker.swift", "integrations/macos/main.swift",
            "-o", RELEASE / "PanelTest", timeout=120)
    elif WINDOWS:
        run("powershell.exe", "-NoProfile", "-NonInteractive", "-File",
            "integrations/windows/build.ps1", "-Probe", timeout=600)
    else:
        run("cargo", "build", "--locked", "--release", timeout=600)
    build = hashlib.sha256(CLI.read_bytes()).hexdigest()
    report("PASS", stage)
    for interrupt in ([False] if live else [True, False]):
        with tempfile.TemporaryDirectory(dir="/private/tmp" if MAC else None) as tmp:
            root = Path(tmp).resolve()
            try:
                exercise(root, live, interrupt)
            except RehearsalStop:
                if not interrupt:
                    raise
            else:
                require(not interrupt)
        stage = "interruption cleanup" if interrupt else "cleanup"
        require(not root.exists())
        report("PASS", stage)
    if previous is not None:
        rollback(previous)
    return 0


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    try:
        if len(sys.argv) == 3 and sys.argv[1] == "--previous":
            sys.exit(main(False, Path(sys.argv[2]).resolve()))
        if len(sys.argv) != 2 or sys.argv[1] not in ("--live", "--check-live"):
            sys.exit(2)
        sys.exit(main(sys.argv[1] == "--live"))
    except KeyboardInterrupt:
        report("INTERRUPTED", stage)
        sys.exit(130)
    except sp.CalledProcessError as error:
        report("FAIL", f"{stage} (exit {error.returncode})")
        sys.exit(1)
    except sp.TimeoutExpired:
        report("FAIL", stage + " timed out")
        sys.exit(1)
    except PermissionError:
        report("BLOCKED", stage + " permission denied")
        sys.exit(2)
    except Exception:
        report("FAIL", stage)
        sys.exit(1)
