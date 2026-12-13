"""Minimal Python 3 client for the Heddly v2 local process API."""
import json
import os
import subprocess
import tempfile
from pathlib import Path


class HeddlyError(Exception):
    """The caller should keep pending edits and offer to reload or retry."""


class Client:
    def __init__(self, executable="heddly", db=None, timeout=10):
        self.argv = [os.fspath(executable)]
        if db is not None:
            self.argv.extend(["--db", os.fspath(db)])
        self.argv.append("api")
        self.timeout = timeout

    def request(self, op, **fields):
        payload = json.dumps({"version": 2, "op": op, **fields}, ensure_ascii=False).encode("utf-8")
        if len(payload) > 65536:
            raise HeddlyError("Request exceeds 64 KiB")
        try:
            proc = subprocess.run(self.argv, input=payload, capture_output=True, timeout=self.timeout)
        except subprocess.TimeoutExpired as exc:
            raise HeddlyError("Timed out. Refresh tags before retrying.") from exc
        except OSError as exc:
            raise HeddlyError("Cannot start Heddly") from exc
        try:
            reply = json.loads(proc.stdout)
        except (ValueError, UnicodeError) as exc:
            raise HeddlyError("Missing or invalid response. Refresh before retrying.") from exc
        if not isinstance(reply, dict) or reply.get("version") != 2:
            raise HeddlyError("Unsupported Heddly response")
        if proc.returncode != 0 or reply.get("ok") is not True:
            raise HeddlyError(reply.get("error", "Heddly request failed"))
        return reply

    def tags(self, kind, target):
        return self.request("get", kind=kind, target=target)["tags"]

    def edit(self, kind, target, *, add=(), remove=()):
        return self.request("edit", kind=kind, target=target,
                            add=list(add), remove=list(remove))


def demo():
    # Use a private scratch library. Integrated applications use the user's library.
    with tempfile.TemporaryDirectory() as tmp:
        db = Path(tmp) / "demo.db"
        subprocess.run(["heddly", "--db", db, "init"], check=True)
        client = Client(db=db)
        target = "org.example.calendar:personal/event-42"
        client.request("create", name="Today")
        saved = client.edit("app", target, add=["Today", "Home/Kitchen"])
        assert client.edit("app", target, add=["today"]) == saved
        client.request("rename", old="Today", new="Next")
        assert client.tags("app", target) == ["Home/Kitchen", "Next"]
        result = client.edit("app", target, add=["Review"], remove=["Next"])
        assert result["tags"] == ["Home/Kitchen", "Review"]
        initial = client.request("get", kind="app", target=target, query="today", limit=5)
        assert initial["exact"] == "Next" and initial["suggestions"] == ["Next"]
        assert client.tags("app", target) == ["Home/Kitchen", "Review"]
        assert client.tags("app", "org.example.notes:personal/event-42") == []
        print(client.request("tags")["tags"])


if __name__ == "__main__":
    demo()
