"""Disposable OpenAI-shaped endpoint. No live settings, drafts or external network."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

calls = []

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        calls.append(body)
        model = body["model"]
        if model == "redirect":
            self.send_response(302)
            self.send_header("Location", "/embeddings")
            self.end_headers()
            return
        if model == "denied":
            self.send_error(401)
            return
        if "slow sample" in body["input"]:
            time.sleep(1.5)
        vectors = []
        for i, text in enumerate(body["input"]):
            v = [3, 0] if text in ("Finance", "slow sample", "invoice") else [0, 2]
            if model == "zero":
                v = [0, 0]
            if model == "invalid":
                v = [1, float("nan")]
            if model == "wrong-width" and text == "example":
                v = [1]
            vectors.append(dict(index=i, embedding=v))
        data = json.dumps(dict(model=model, data=vectors[::-1])).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        try:
            self.wfile.write(data)
        except BrokenPipeError:
            pass

with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
    endpoint = f"http://127.0.0.1:{server.server_port}/v1/embeddings"
    if sys.argv[1] == "--serve":
        print(endpoint, flush=True)
        server.serve_forever()
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory() as tmp:
        env = dict(os.environ, HOME=tmp, XDG_DATA_HOME=tmp, XDG_CONFIG_HOME=tmp, HEDDLY_DB=tmp+"/db")
        env.pop("HEDDLY_REVIEW_HELPER", None)

        def run(*args, req=None, ok=True):
            result = subprocess.run([sys.argv[1], *args], input=json.dumps(req), text=True,
                                    env=env, capture_output=True, timeout=25)
            assert (result.returncode == 0) == ok, result.stderr
            return result.stdout

        def settings(op, ok=True, **params):
            return run("settings", req=dict(op=op, **params), ok=ok)

        def api(op, **params):
            return json.loads(run("api", req=dict(version=2, op=op, **params)))

        run("init")
        for name in ("Finance", "travel"):
            api("create", name=name)
        config = dict(endpoint=endpoint, model="fixture", documents=False, roles=True)
        for bad in ["http://192.168.0.1/v1/embeddings", endpoint+"?token=x", endpoint.replace("127.", "a:b@127.")]:
            settings("test", False, server=dict(config, endpoint=bad))
        settings("enable", False, server=config, share_tags_and_queries=False)
        assert not calls
        for model in ("invalid", "zero", "wrong-width", "redirect", "denied"):
            settings("test", False, server=dict(config, model=model))
        settings("test", server=config)
        assert run("semantic").strip() == "off"
        assert all(set(c["input"]) <= {"example", "synthetic sample"} for c in calls)
        settings("enable", server=config, share_tags_and_queries=True)
        assert api("recommend", query="invoice")["suggestions"] == ["Finance"]
        assert [c["input_type"] for c in calls[-2:]] == ["query","document"]
        before = len(calls)
        assert not api("recommend", context={"text":"private"})["available"]
        assert len(calls) == before
        settings("enable", server=dict(config, documents=True), share_tags_and_queries=True)
        assert api("recommend", context={"text":"invoice"})["suggestions"] == ["Finance"]
        assert [c["input_type"] for c in calls[-2:]] == ["document","query"]
        server.shutdown()
        server.server_close()
        assert not api("recommend", query="invoice")["available"]
        assert api("suggest", query="Fin")["suggestions"] == ["Finance"]
        run("semantic","off")
        helper = Path(tmp)/".local/bin/omarchy-masterhub-heddly"
        helper.parent.mkdir(parents=True)
        helper.touch(mode=0o700)
        settings("keypad", enabled=True)
        settings("keypad", enabled=False)
        file = Path(tmp)/"heddly/review-helper"
        file.write_text("/custom/helper")
        for enabled in (True,False):
            settings("keypad",False,enabled=enabled)
        assert file.read_text() == "/custom/helper"
        print("Server consent, synthetic probe, validation, ranking, fallback and helper preservation passed")
