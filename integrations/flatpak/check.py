"""Smoke-test a local bundle with an isolated Flatpak user install and terminal."""
import json
import os
from pathlib import Path
import pty
import select
import subprocess
import sys
import tempfile
import termios

APP = "io.github.phren0logy.Heddly"
bundle = Path(sys.argv[1]).resolve(strict=True)
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp)
    env = dict(os.environ, HOME=tmp, XDG_CONFIG_HOME=tmp + "/config",
               XDG_CACHE_HOME=tmp + "/cache", XDG_DATA_HOME=tmp + "/share",
               FLATPAK_USER_DIR=tmp + "/share/flatpak")
    env.pop("HEDDLY_DB", None)
    (home / "config").mkdir()
    (home / "config/user-dirs.dirs").write_text('XDG_DOCUMENTS_DIR="$HOME/Documents"\n')
    (home / "Documents").mkdir()
    sample = home / "Documents/Quote α.txt"
    sample.write_text("sample")
    outside = home / "private.txt"
    outside.write_text("outside")

    def flatpak(*args, data=None):
        return subprocess.check_output(["flatpak", *args], env=env, input=data, timeout=300)

    def run(*args, data=None):
        return flatpak("run", "--user", APP, *args, data=data)

    flatpak("remote-add", "--user", "flathub", "https://dl.flathub.org/repo/flathub.flatpakrepo")
    flatpak("install", "--user", "--noninteractive", "--no-related", "flathub",
            "org.freedesktop.Platform//25.08")
    flatpak("install", "--user", "--noninteractive", "--no-related", "--bundle", bundle)
    exports = home / "share/flatpak/exports/share"
    assert (exports / f"applications/{APP}.desktop").is_file()
    assert (exports / f"icons/hicolor/scalable/apps/{APP}.svg").is_file()
    master, slave = pty.openpty()
    try:
        termios.tcsetwinsize(slave, (32, 100))
        proc = subprocess.Popen(["flatpak", "run", "--user", APP], env=env,
                                stdin=slave, stdout=slave, stderr=slave)
        try:
            screen = b""
            while b"Esc Cancel" not in screen:
                assert select.select([master], [], [], 10)[0], screen
                screen += os.read(master, 8192)
            assert b"Tag a file or link" in screen and b"Dashtext" not in screen
            os.write(master, b"\x1b")
            assert proc.wait(timeout=10) == 0
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
    finally:
        os.close(master)
        os.close(slave)
    caps = json.loads(run("api", data=b'{"version":2,"op":"capabilities"}'))
    assert set(caps["features"]) == {"add_existing", "find", "find_kind"}
    item = run("tag", "file", sample, "renovation/quotes").decode().strip()
    assert json.loads(run("find", "renovation"))["id"] == item
    run("tag", "url", "https://example.org/sample", "renovation")
    assert len(run("find", "renovation").splitlines()) == 2
    flatpak("run", "--user", "--command=sh", APP, "-c",
            'test ! -e "$1" && test ! -w "$2" && test -r "$2"', "sh", outside, sample)
    print("PASS desktop entry, icon, first launch, Escape, capabilities, file and URL tags, sandbox")
