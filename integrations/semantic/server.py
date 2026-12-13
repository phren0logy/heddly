"""One request to an explicitly selected embeddings provider. No redirects or proxies."""
import ctypes
import fcntl
import http.client
import json
import math
import os
import signal
import ssl
import subprocess
import sys
from urllib.parse import urlsplit

def embed(texts, role):
    body = {"model": spec["model"], "input": texts, "encoding_format": "float"}
    if spec["roles"]:
        body["input_type"] = role
    if url.scheme == "https":
        conn = http.client.HTTPSConnection(url.hostname, url.port, timeout=5,
                                           context=ssl.create_default_context())
    elif url.scheme == "http" and url.hostname in ("127.0.0.1", "::1"):
        conn = http.client.HTTPConnection(url.hostname, url.port, timeout=5)
    else:
        raise ValueError()
    try:
        conn.request("POST", url.path, body=json.dumps(body).encode(), headers=headers)
        response = conn.getresponse()
        if response.status != 200:
            raise ValueError()
        raw = response.read(8388609)
        if len(raw) > 8388608:
            raise ValueError()
        result = json.loads(raw)
    finally:
        conn.close()
    if result.get("model", spec["model"]) != spec["model"] or len(result["data"]) != len(texts):
        raise ValueError()
    vectors = []
    for i, row in enumerate(sorted(result["data"], key=lambda r: r["index"])):
        v = row["embedding"]
        if type(row["index"]) is not int or row["index"] != i or not isinstance(v, list):
            raise ValueError()
        if not 1 <= len(v) <= 8192 or any(type(x) not in (float, int) or not math.isfinite(x) for x in v):
            raise ValueError()
        norm = math.hypot(*v)
        if not norm or not math.isfinite(norm):
            raise ValueError()
        vectors.append([x / norm for x in v])
    return vectors

def run():
    query = request["query"]
    if not query and not spec["documents"]:
        raise ValueError()
    probe, = embed([request["text"]], "query" if query else "document")
    scores = []
    # Recompute server vectors. No reuse across models, revisions or devices.
    for start in range(0, len(request["tags"]), 32):
        for v in embed(request["tags"][start:start+32], "document" if query else "query"):
            scores.append(math.fsum(a*b for a, b in zip(probe, v, strict=True)))
    floor = max(0.28, max(scores) - 0.05)
    return sorted((i for i, s in enumerate(scores) if s >= floor),
                  key=lambda i: -scores[i])[:request["limit"]]

if __name__ == "__main__":
    signal.alarm(20)
    if sys.platform == "linux":
        ctypes.CDLL(None).prctl(1, signal.SIGTERM, 0, 0, 0)
    if os.getppid() != int(sys.argv[1]):
        sys.exit(1)
    os.umask(0o077)
    lock = open("inference.lock", "a")
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    request = json.load(sys.stdin)
    spec = request["spec"]
    url = urlsplit(spec["endpoint"])
    headers = {"Content-Type": "application/json"}
    if spec["keyring"]:
        key = subprocess.check_output(["/usr/bin/secret-tool", "lookup", "heddly-endpoint",
                                       spec["endpoint"]], timeout=4).decode().strip()
        if not key or not key.isascii() or not key.isprintable():
            raise ValueError()
        headers["Authorization"] = "Bearer " + key
    print(json.dumps(run()))
