"""Benchmark a cold picker process and warm searches against disposable search indexes."""
import json
from pathlib import Path
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time

binary = Path(__file__).resolve().parents[2] / "target/release/heddly"


def measure(db, target):
    start = time.perf_counter_ns()
    with subprocess.Popen([binary, "--db", db, "overlay"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as proc:
        def request(**args):
            print(json.dumps(args), file=proc.stdin, flush=True)
            result = json.loads(proc.stdout.readline())
            assert "error" not in result, result
            return (time.perf_counter_ns() - start) / 1e6

        opened = request(op="begin", kind="file", target=str(target))
        suggestions = request(op="query", text="")
        start = time.perf_counter_ns()
        filtered = request(op="query", text="tag9")
        proc.stdin.close()
        return opened, suggestions, filtered


with tempfile.TemporaryDirectory() as tmp:
    target = Path(tmp) / "sample"
    target.touch()
    for count in (100, 10000):
        db = Path(tmp) / f"{count}.db"
        subprocess.run([binary, "--db", db, "init"], check=True)
        # Synthetic read-only index fixture. Never mutate a real library.
        con = sqlite3.connect(db)
        with con:
            con.executemany("INSERT INTO labels VALUES(?,?,?,1)",
                            ((str(i), f"tag{i}", f"tag{i}") for i in range(count)))
            con.executemany("INSERT INTO links VALUES(?,?,?)",
                            ((str(i), str(i), str(i)) for i in range(count)))
        con.close()
        samples = [measure(db, target) for _ in range(30)]
        for name, times in zip(("begin", "first suggestions", "warm query"), zip(*samples)):
            print(f"{count:5d} labels {name:18} median {statistics.median(times):.2f} ms "
                  f"p95 {sorted(times)[28]:.2f} ms")


def search_benchmark(db, preview=False, repeats=1, pinned=False):
    start = time.perf_counter_ns()
    with subprocess.Popen([binary, "--db", db, "overlay"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as proc:
        def search(text):
            request = dict(op="search", text=text, tags=["project"] if preview else [],
                           scope="preview" if preview else "items")
            print(json.dumps(request), file=proc.stdin, flush=True)
            result = json.loads(proc.stdout.readline())
            assert 0 < len(result["rows"]) <= 50, result
            return (time.perf_counter_ns() - start) / 1e6

        if pinned:
            print(json.dumps(dict(op="search", text="", tags=["project"])), file=proc.stdin, flush=True)
            assert json.loads(proc.stdout.readline())["rows"]
            start = time.perf_counter_ns()
        cold = search("")
        samples = []
        for query in ("k", "ktch", "qts", "rpt", "fin rpt") * repeats:
            start = time.perf_counter_ns()
            samples.append(search(query))
        memory = next(line.split()[1] for line in Path(f"/proc/{proc.pid}/status").read_text().splitlines()
                      if line.startswith("VmHWM:"))
        proc.stdin.close()
        return cold, samples, int(memory)


with tempfile.TemporaryDirectory() as tmp:
    for count in (100, 10000):
        db = Path(tmp) / "search.db"
        subprocess.run([binary, "--db", db, "init"], check=True)
        con = sqlite3.connect(db)
        with con:
            for key in ("quotes", "finance", "home/kitchen", "travel"):
                con.execute("INSERT INTO labels VALUES(?,?,?,1)", (key, key, key))
            con.executemany("INSERT INTO items VALUES(?, 'file', 1)", ((str(i),) for i in range(count)))
            con.executemany("INSERT INTO bindings VALUES(?, 'file', ?, '')",
                            ((str(i), f"/sample/Documents/Report {i}.pdf") for i in range(count)))
            con.executemany("INSERT INTO links VALUES(?,?,?)",
                            ((str(i), str(i), ("quotes","finance","home/kitchen","travel")[i%4])
                             for i in range(count)))
        con.close()
        results = [search_benchmark(db) for _ in range(10)]
        cold, warm, memory = zip(*results)
        queries = sorted(t for sample in warm for t in sample)
        print(f"{count:5d} items  first results median {statistics.median(cold):.2f} ms  "
              f"warm median {statistics.median(queries):.2f} ms  p95 {queries[47]:.2f} ms  "
              f"peak worker RSS {max(memory)} KiB")
        con = sqlite3.connect(db)
        with con:
            con.execute("INSERT INTO labels VALUES('project','project','project',1)")
            con.executemany("INSERT INTO links VALUES(?,?,?)",
                            (("p" + str(i),str(i),"project") for i in range(count)))
        con.close()
        previews = [search_benchmark(db, True) for _ in range(10)]
        cold, warm, memory = zip(*previews)
        queries = sorted(t for sample in warm for t in sample)
        print(f"{count:5d} items  first preview median {statistics.median(cold):.2f} ms  "
              f"warm median {statistics.median(queries):.2f} ms  p95 {queries[47]:.2f} ms  "
              f"peak worker RSS {max(memory)} KiB")
        transitions = [search_benchmark(db, True, pinned=True)[0] for _ in range(10)]
        print(f"{count:5d} items  pinned to preview median {statistics.median(transitions):.2f} ms")
        db.unlink()

if "--large" in sys.argv:
    with tempfile.TemporaryDirectory() as tmp:
        db = Path(tmp) / "large.db"
        subprocess.run([binary, "--db", db, "init"], check=True)
        con = sqlite3.connect(db)
        keys = ["project", "quotes", "finance", "home/kitchen", "travel"]
        keys.extend(f"topic/{i}" for i in range(995))
        with con:
            con.executemany("INSERT INTO labels VALUES(?,?,?,1)", ((k, k, k) for k in keys))
            con.executemany("INSERT INTO items VALUES(?, 'file', 1)", ((str(i),) for i in range(100000)))
            con.executemany("INSERT INTO bindings VALUES(?, 'file', ?, '')",
                            ((str(i), f"/sample/Documents/Report {i}.pdf") for i in range(100000)))
            con.executemany("INSERT INTO links VALUES(?,?,?)",
                            ((f"{i}-{j}", str(i), key) for i in range(100000)
                             for j, key in enumerate(["project", keys[1+i%4],
                                                      *(keys[5+(i+k)%995] for k in range(3))])))
        con.close()
        cold, queries, memory = search_benchmark(db, preview=True, repeats=20)
        print(f"100000 items  first preview {cold:.2f} ms  warm median {statistics.median(queries):.2f} ms  "
              f"p95 {sorted(queries)[94]:.2f} ms  peak worker RSS {memory} KiB")
        transition, _, _ = search_benchmark(db, preview=True, pinned=True)
        print(f"100000 items  pinned to preview {transition:.2f} ms")
        # Include process startup and JSON encoding. Compare broad, narrow and absent labels.
        for tag in ("project", "topic/994", "absent"):
            request = json.dumps(dict(version=2, op="find", tags=[tag]))
            start = time.perf_counter()
            reply = subprocess.check_output([binary, "--db", db, "api"], input=request, text=True)
            elapsed = 1000 * (time.perf_counter() - start)
            assert len(json.loads(reply)["items"]) == (0 if tag == "absent" else 20)
            print(f"100000 items  find {tag} {elapsed:.2f} ms  {len(reply.encode())} bytes")
