"""Run only against a named, trusted SSH host with the same Linux ABI."""
import json
import os
import pathlib
import shlex
import sqlite3
import subprocess as sp
import sys
import tempfile
import time
import uuid

host = sys.argv[1]
binary = pathlib.Path(os.environ.get("HEDDLY_SYNC_BINARY", "target/release/heddly")).resolve()
# Optional builds for each machine, to test mixed versions.
remote_binary = pathlib.Path(os.environ.get("HEDDLY_SYNC_REMOTE_BINARY", binary)).resolve()
scope = str(uuid.uuid4())
ssh = ["ssh", "--", host]


def remote(*args):
    return ssh + [shlex.join(args)]


def output(cmd):
    return sp.check_output(cmd, text=True, timeout=35).strip()


def identity(prefix):
    return json.loads(output(prefix + ["tailscale", "status", "--json"]))["Self"]["ID"]


def wait_for(condition):
    for _ in range(80):
        if condition():
            return
        time.sleep(.25)
    raise RuntimeError("timed out waiting for automatic sync")


def denied(cmd):
    result = sp.run(cmd, capture_output=True, timeout=25)
    assert result.returncode and result.returncode != 255, result


def restore_check(cmd):
    # Use a different path and never start a runner on a copy of a writer.
    restored = cmd[2] + ".restored"
    with sqlite3.connect(cmd[2]) as original, sqlite3.connect(restored) as copy:
        original.backup(copy)
        assert copy.execute("pragma integrity_check").fetchone() == ("ok",)
    original.close()
    copy.close()
    pathlib.Path(restored + ".sync.json").write_bytes(pathlib.Path(cmd[2] + ".sync.json").read_bytes())
    recovered = [cmd[0], "--db", restored]
    assert json.loads(output(recovered + ["sync"]))["enabled"] is False
    before = output(cmd + ["find", "strasse"])
    assert before and output(recovered + ["find", "strasse"]) == before
    output(recovered + ["reindex"])
    assert output(recovered + ["find", "strasse"]) == before


def during_transfer(cmd, transfer):
    samples = []
    with sp.Popen(cmd + ["overlay"], stdin=sp.PIPE, stdout=sp.PIPE, text=True,
                  env={"PATH": "/nonexistent"}) as picker:
        with sp.Popen(transfer, stdout=sp.PIPE, text=True) as exchange:
            start = time.monotonic()
            while exchange.poll() is None:
                if time.monotonic() - start > 60:
                    exchange.kill()
                    raise TimeoutError("initial sync")
                t = time.monotonic()
                print(json.dumps(dict(op="search", text="work"[:len(samples) % 5], tags=[])),
                      file=picker.stdin, flush=True)
                response = json.loads(picker.stdout.readline())
                while "event" in response:
                    response = json.loads(picker.stdout.readline())
                assert "rows" in response, response
                samples.append(1000 * (time.monotonic() - t))
                time.sleep(.025)
            assert exchange.returncode == 0 and json.loads(exchange.stdout.read())["applied"] > 0
            rss = pathlib.Path(f"/proc/{picker.pid}/status").read_text().split("VmHWM:")[1].split()[0]
            print(f"First exchange {time.monotonic()-start:.2f}s, {len(samples)} searches, "
                  f"p95 {sorted(samples)[int(.95*len(samples))]:.1f} ms, worst {max(samples):.1f} ms, "
                  f"picker peak {rss} KiB")
        picker.stdin.close()


local_id, remote_id = identity([]), identity(ssh)
assert local_id and remote_id and local_id != remote_id
with tempfile.TemporaryDirectory() as local:
    folder = output(remote("mktemp", "-d", "/tmp/heddly-sync.XXXXXXXX"))
    assert pathlib.Path(folder).parent == pathlib.Path("/tmp") and folder.startswith("/tmp/heddly-sync.")
    exe = folder + "/heddly"
    a = [str(binary), "--db", local + "/library.db"]
    b = [exe, "--db", folder + "/library.db"]
    sync = ["sync", "--collection", scope, "--port", "49375"]
    now = remote(*b, *sync, "now", local_id)
    worker = None
    try:
        with remote_binary.open("rb") as src:
            sp.run(ssh + ["umask 077; cat > " + shlex.quote(exe)], stdin=src, check=True)
        output(remote("chmod", "700", exe))
        output(a + ["init"])
        output(remote(*b, "init"))
        item = output(a + ["tag", "app", "demo:first", "work"])
        output(remote(*b, "tag", "app", "demo:second", "garden"))
        draft = "default:" + str(uuid.uuid4())
        output(a + ["tag", "draft", draft, "Straße"])
        output(remote(*b, "tag", "url", "https://example.test/quote", "STRASSE"))
        sample = pathlib.Path(local) / "quote.txt"
        sample.write_text("Synthetic estimate")
        output(a + ["tag", "file", str(sample), "kitchen/quotes"])
        output(a + ["tag", "draft", draft, "kitchen/quotes"])
        shared = "https://example.test/independent?case=A"
        left = output(a + ["tag", "url", shared, "local-side"])
        right = output(remote(*b, "tag", "url", shared, "peer-side"))
        assert left != right
        if "--load" in sys.argv:
            seed = """import subprocess, sys
for n in range(1024):
    subprocess.run([*sys.argv[1:], "tag", "app", f"sample:{n}", "loadtest"],
                   check=True, stdout=subprocess.DEVNULL)
"""
            sp.run(remote("python3", "-c", seed, *b), check=True, timeout=120)
        worker = sp.Popen(a + sync + ["run", "--peer", remote_id])
        wait_for(lambda: json.loads(output(a + ["sync"]))["tailnet"])
        time.sleep(.3)
        if "--load" in sys.argv:
            during_transfer(a, now)
            assert len(output(a + ["find", "loadtest"]).splitlines()) == 1024
        else:
            assert json.loads(output(now))["applied"] > 0
        assert json.loads(output(now))["applied"] == 0
        for command, expected in [(a + ["find", "local-side"], left),
                                  (remote(*b, "find", "peer-side"), right)]:
            combined = json.loads(output(command))
            assert combined["id"] == expected and combined["target"] == shared
            assert combined["tags"] == ["local-side", "peer-side"]
        output(a + ["untag", left, "peer-side"])
        output(now)
        assert json.loads(output(remote(*b, "find", "local-side")))["tags"] == ["local-side"]
        hit = json.loads(output(remote(*b, "find", "work")))
        assert hit["id"] == item and hit["target"] == "demo:first"
        # Real picker worker with a disposable Dashtext command on the peer.
        # No calls to the installed Dashtext and no launch requests.
        probe = pathlib.Path(__file__).with_name("preview.py").read_text()
        output(["python3", "-c", probe, *a, draft.split(":")[1], "present"])
        output(remote("python3", "-c", probe, *b, draft.split(":")[1], "unbound"))
        # Repair on one device must never replace the original hint on its peer.
        def quote(cmd):
            return next(h for h in map(json.loads, output(cmd).splitlines()) if h["kind"] == "file")

        original = quote(remote(*b, "find", "kitchen/quotes"))
        assert original["hint"] == str(sample)
        moved = sample.rename(sample.with_name("moved estimate.txt"))
        sp.run(a + ["repair", original["id"], str(moved)], input="repair\n", text=True, check=True)
        repaired = quote(a + ["find", "kitchen/quotes"])
        assert repaired["target"] == str(moved) and repaired["id"] == original["id"]
        output(now)
        assert quote(remote(*b, "find", "kitchen/quotes")) == original
        assert json.loads(output(a + ["sync"]))["last_sync"][remote_id]
        assert json.loads(output(remote(*b, "sync")))["last_sync"][local_id]
        output(a + ["sync", "exclude", remote_id])
        denied(now)
        output(a + ["sync", "include", remote_id])
        output(a + ["sync", "off"])
        denied(now)
        restore_check(a)
        hits = [json.loads(row) for row in output(a + ["find", "strasse"]).splitlines()]
        assert len(hits) == 2
        assert {h["target"] for h in hits} == {draft, "https://example.test/quote"}
        names = [next(t for t in h["tags"] if t.casefold().startswith("strasse ")) for h in hits]
        assert len(set(names)) == 2
        output(a + ["merge", *names])
        output(remote(*b, "tag", "app", "demo:offline", names[0]))
        output(a + ["rename", "work", "café"])
        output(remote(*b, "rename", "garden", "home/garden"))
        # A one-shot listener must be ready before each wake-up. Otherwise
        # re-enabling can race listener startup or absorb the following edit.
        def automatic_exchange(trigger):
            with sp.Popen(remote("timeout", "40", *b, *sync, "listen", local_id),
                          stdout=sp.PIPE, text=True) as listener:
                assert listener.stdout.readline().strip() == "listening"
                output(a + trigger)
                assert listener.wait(timeout=45) == 0

        automatic_exchange(["sync", "on"])
        assert output(a + ["tags"]) == output(remote(*b, "tags"))
        automatic_exchange(["tag", "app", "demo:third", "fresh"])
        assert json.loads(output(remote(*b, "find", "fresh")))["target"] == "demo:third"
        assert output(a + ["tags"]) == output(remote(*b, "tags"))
        for rows in (output(a + ["find", "strasse"]), output(remote(*b, "find", "strasse"))):
            items = [json.loads(row) for row in rows.splitlines()]
            assert len(items) == 3
            assert all("strasse" in {t.casefold() for t in h["tags"]} for h in items)
            assert any("kitchen/quotes" in h["tags"] for h in items)
        assert json.loads(output(now))["applied"] == 0
        assert json.loads(output(a + ["sync"]))["last_sync"][remote_id]
        assert worker.poll() is None
        print("PASS restore, last confirmed exchange, project preview, delayed draft, remote file, automatic exchange, replay, portable references, duplicate merge, late addition, exclusion, off, offline edits, reconnect")
    finally:
        if worker:
            worker.terminate()
            worker.wait(timeout=10)
        output(remote("rm", "-r", "--", folder))
