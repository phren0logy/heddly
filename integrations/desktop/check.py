"""Exercise the actual terminal UI on a disposable Linux pseudo-terminal."""
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import tempfile
import termios
import time

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / "target/debug/heddly"
FOLIO = ROOT / "integrations/folio/heddly"
SAVE = b"\x13"


class Picker:
    def __init__(self, *args):
        self.master, self.slave = pty.openpty()
        self.before = termios.tcgetattr(self.slave)
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 125, 0, 0))
        self.child = subprocess.Popen([BIN, *args], env=env, stdin=self.slave,
                                      stdout=self.slave, stderr=self.slave)
        self.buf = b""

    def expect(self, marker):
        deadline = time.monotonic() + 5
        while marker not in self.buf:
            if time.monotonic() > deadline or not select.select([self.master], [], [], 5)[0]:
                self.child.kill()
                self.child.wait()
                raise AssertionError((marker, self.buf[-500:]))
            self.buf += os.read(self.master, 65536)
        self.buf = self.buf.split(marker, 1)[1]

    def send(self, keys):
        os.write(self.master, keys)

    def finish(self):
        assert self.child.wait(timeout=5) == 0
        assert termios.tcgetattr(self.slave) == self.before
        os.close(self.master)
        os.close(self.slave)


with tempfile.TemporaryDirectory() as d:
    root = Path(d)
    env = dict(os.environ, HOME=d, XDG_DATA_HOME=d, XDG_CONFIG_HOME=d,
               XDG_STATE_HOME=d, XDG_RUNTIME_DIR=d, XDG_CACHE_HOME=d,
               HEDDLY_DB=str(root / "library.db"), TERM="xterm-256color",
               PATH=f"{root}:{BIN.parent}:{os.environ['PATH']}", DISPLAY="", WAYLAND_DISPLAY="")

    def cli(*args):
        return subprocess.check_output([BIN, *args], env=env, timeout=5, text=True).strip()

    cli("init")
    file = root / "quote with spaces.txt"
    ui = Picker("prompt")
    ui.expect(b"Paste one path")
    ui.send(b"\x1b[200~" + file.as_uri().encode() + b"\x1b[201~\r")
    ui.expect(b"New file")
    ui.send(b"home/kitchen" + SAVE)
    ui.expect(b"Save the file first")
    assert not file.exists() and cli("tags") == ""
    file.write_text("unchanged")
    ui.send(SAVE)
    ui.finish()
    ui = Picker("pick", "file", file)
    ui.expect(b"[x] home/kitchen")
    cli("tag", "file", file, "external")
    ui.send(b"\x1b[B new" + SAVE)
    ui.finish()
    assert json.loads(cli("find"))["tags"] == ["external", "new"]
    ui = Picker("pick", "file", file)
    ui.expect(b"[x] external")
    ui.send(b"discarded\r\x03")
    ui.finish()
    assert not cli("find", "discarded")
    assert file.read_text() == "unchanged"
    assert json.loads(subprocess.check_output([FOLIO/"details", file], env=env)) == [["Heddly", "external, new"]]
    opener = root / "xdg-open"
    opener.write_text('#!/bin/sh\nprintf "%s" "$1" > "$HOME/opened"\n')
    opener.chmod(0o700)
    ui = Picker("browse")
    ui.expect(b"Find items")
    ui.send(b"external" + SAVE)
    ui.expect(b"choose an item to open")
    ui.send(b"\r")
    ui.finish()
    assert (root/"opened").read_text() == str(file)
    clip = root / "wl-copy"
    clip.write_text('#!/bin/sh\ncat > "$HOME/clipboard"\n')
    clip.chmod(0o700)
    ui = Picker("menu")
    ui.expect(b"Copy folder path")
    ui.send(b"folder\r")
    ui.expect(b"Find items")
    ui.send(b"external" + SAVE)
    ui.expect(b"Copy folder path for Save As")
    ui.send(b"\r")
    ui.finish()
    assert (root/"clipboard").read_text() == d + "/"
    launcher = root / "omarchy-launch-tui"
    launcher.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n')
    launcher.chmod(0o700)
    # Never contact a real shell, even if the overlay is installed on PATH.
    shell = root / "omarchy-shell"
    shell.write_text('#!/bin/sh\necho unknown\n')
    shell.chmod(0o700)
    launch = ROOT / "integrations/desktop/heddly-desktop"
    args = subprocess.check_output([launch, file], text=True, env=env).splitlines()
    assert args[-5:] == ["heddly", "pick", "file", "--", str(file)]
    launcher.rename(root / "xdg-terminal-exec")
    fallback = subprocess.check_output([launch], text=True, env=dict(env, PATH=str(root)))
    assert fallback.splitlines() == ["-e", "heddly", "menu"]
    if "DASHTEXT_BIN" in os.environ:
        (root / "bin").mkdir()
        env["PATH"] = str(root / "bin") + ":" + env["PATH"]
        (root / "bin" / "dashtext").symlink_to(Path(os.environ["DASHTEXT_BIN"]).resolve(strict=True))
        def dash(*args):
            return subprocess.check_output([root/"bin/dashtext", *args], env=env, text=True, timeout=8).strip()
        draft = dash("new", "--tags", "native", "Disposable note")
        before = dash("list", "--json")
        ui = Picker("dashtext")
        ui.expect(b"Disposable note")
        ui.send(b"\r")
        ui.expect("Dashtext · native".encode())
        ui.send(b"personal" + SAVE)
        ui.finish()
        row = json.loads(cli("find", "personal"))
        assert row["target"] == "default:" + draft and row["tags"] == ["personal"]
        assert dash("list", "--json") == before
        for action in (ROOT / "integrations/dashtext").glob("*.action.json"):
            dash("actions", "check", action)
        print("Dashtext metadata, native suggestions and action files passed")
    print("Picker, pending save, concurrent edit, cancellation, Folio, folder copy and launcher passed")
