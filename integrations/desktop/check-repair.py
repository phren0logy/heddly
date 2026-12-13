"""Exercise the public CLI across process restarts, home storage and tmpfs."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

binary = Path(__file__).resolve().parents[2] / "target/release/heddly"
with tempfile.TemporaryDirectory(dir=Path.home()) as home, tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    source = Path(home) / "original"
    destination = Path(tmp) / "moved + edited"
    db = Path(tmp) / "test.db"

    def run(*args, answer=None, ok=True):
        result = subprocess.run([binary, "--db", db, *args], input=answer, text=True,
                                capture_output=True, timeout=10)
        assert (result.returncode == 0) == ok, result
        return result.stdout.strip()

    def check(path, status):
        hit = json.loads(run("find", "kitchen"))
        assert hit["id"] == item and hit["tags"] == ["kitchen/quotes"]
        assert hit["target"] == str(path) and hit["status"] == status, hit

    run("init")
    source.mkdir()
    old = source / "estimate"
    old.write_text("one")
    item = run("tag", "file", old, "kitchen/quotes")
    check(old, "present")
    cross_device = old.stat().st_dev != destination.parent.stat().st_dev
    shutil.move(old, destination)
    destination.write_text("edited")
    source.rmdir()
    source.touch()  # The old path now fails with ENOTDIR, not ENOENT.
    check(old, "unavailable")
    run("repair", item, destination, answer="\n")
    check(old, "unavailable")
    run("repair", item, destination, answer="repair\n")
    check(destination, "present")
    copy = Path(home) / "copy"
    shutil.copyfile(destination, copy)
    destination.rename(destination.with_suffix(".bak"))
    other = run("tag", "file", copy, "unrelated")
    run("repair", item, copy, answer="repair\n", ok=False)
    check(destination, "unavailable")
    assert json.loads(run("find", "unrelated"))["id"] == other
    copy.rename(source)
    run("repair", item, source, answer="repair\n")
    check(source, "present")
    run("reindex")
    check(source, "present")
    print("Repair across restarts, changed parent, cancellation, occupied copy and rebuild passed.",
          "Different devices:", cross_device)
