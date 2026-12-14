"""Disposable OpenAI-shaped endpoint for the Omarchy desktop check. Prints its URL, then serves."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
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
    print(f"http://127.0.0.1:{server.server_port}/v1/embeddings", flush=True)
    server.serve_forever()
