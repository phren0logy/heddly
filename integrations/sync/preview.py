"""Exercise the real overlay worker with a draft arriving after its tags."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

exe, flag, db, uuid, file_status = sys.argv[1:]
assert flag == "--db"
with tempfile.TemporaryDirectory() as temp:
    root = Path(temp)
    fake = root / "dashtext"
    fake.write_text('#!/bin/sh\n[ "$1" = list ] || exit 1\n/bin/cat "$HOME/drafts"\n')
    fake.chmod(0o700)
    with subprocess.Popen([exe, flag, db, "overlay"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True,
                          env=dict(os.environ, PATH=temp, HOME=temp)) as proc:
        for present in (False, True):
            rows = [dict(id=uuid, title="Synthetic draft", folder="inbox", tags=[])] if present else []
            (root / "drafts").write_text(json.dumps(rows))
            req = dict(op="search", scope="preview", text="", tags=["kitchen"], refresh=True)
            for attempt in range(3):
                print(json.dumps(req), file=proc.stdin, flush=True)
                req["refresh"] = False
                res = json.loads(proc.stdout.readline())
                if res.get("event") == "titles":
                    res = json.loads(proc.stdout.readline())
                states = {r["kind"]: r["availability"] for r in res["rows"]}
                if states["draft"] != "checking":
                    break
                assert json.loads(proc.stdout.readline())["event"] == "titles"
            assert states == {"file": file_status, "draft": "present" if present else "missingDraft"}, states
        proc.stdin.close()
