"""Exercise Dashtext's action bridge without opening a desktop or any real library."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
from uuid import uuid4

HERE = Path(__file__).resolve().parent
ID = str(uuid4())
TAG = 'shelf/"brass" \\ lamp [[draft]]'
TARGET = f"default:{ID}"


def rendered(action):
    definition = json.loads((HERE / f"heddly-{action}.action.json").read_text())
    step, = definition["steps"]
    assert step["type"] == "script" and step["script"] == "heddly-action"
    return step["text"].replace("[[uuid]]", ID).replace(
        "[[prompt:tag|json_escape]]", json.dumps(TAG)[1:-1]
    )


with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp)
    db = home / "demo library.db"
    env = dict(os.environ, HEDDLY_DB=str(db), PATH=f"{tmp}:{os.environ['PATH']}")
    helper = HERE / "heddly-action"

    def tags():
        request = {"version": 2, "op": "get", "kind": "draft", "target": TARGET}
        result = subprocess.check_output(["heddly", "api"], text=True,
                                         env=env, input=json.dumps(request))
        return json.loads(result)["tags"]

    subprocess.run(["heddly", "init"], check=True, env=env)
    # Standalone invocation passes draft text and discards stdout. Even a draft
    # containing the exact JSON of a real action must have no effect.
    result = subprocess.run([helper], input=rendered("add"), text=True, env=env,
                            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    assert result.returncode != 0 and tags() == []
    for op in ["add", "add", "remove"]:
        subprocess.check_output([helper], input=rendered(op), text=True, env=env)
        assert tags() == ([] if op == "remove" else [TAG])

    # Never contact a real shell, even if the overlay is installed on PATH.
    shell = home / "omarchy-shell"
    shell.write_text('#!/bin/sh\necho unknown\n')
    shell.chmod(0o700)
    launcher = home / "omarchy"
    launcher.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n')
    launcher.chmod(0o700)
    args = subprocess.check_output([helper], input=rendered("pick"), text=True, env=env)
    assert args.splitlines() == [
        "launch", "tui", "--app-id=TUI.float", "--title=Heddly",
        "heddly", "--db", str(db), "dashtext", ID,
    ]
