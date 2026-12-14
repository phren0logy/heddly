"""Private Perplexity 0.6B CPU encoder. Only numeric positions leave this process."""
import ctypes
import fcntl
import gc
import hashlib
import json
import os
from pathlib import Path
import select
import signal
import sqlite3
import socket
import sys
import time


def unit(raw):
    values = np.asarray(raw, dtype=np.float32)
    if values.ndim != 2 or values.shape[1] != 1024:
        raise ValueError("Unexpected embedding width")
    lengths = np.linalg.norm(values, axis=1, keepdims=True)
    if not np.all(np.isfinite(lengths) & (lengths > 0)):
        raise ValueError("Invalid embedding")
    return values / lengths


def encode(texts, query):
    method = model.encode_queries if query else model.encode
    raw = method([[text] for text in texts], normalize_embeddings=False)
    return unit(np.vstack(raw))


def inputs(text, query):
    if query:
        return encode([text], True)
    # Bound CPU attention memory. A long excerpt becomes independent passages.
    ids = model.tokenizer.encode(text, add_special_tokens=False, split_special_tokens=True)
    if not ids or len(ids) > 2048:
        raise ValueError("Invalid excerpt size")
    if len(ids) <= 256:
        return encode([text], False)
    return np.vstack([encode([model.tokenizer.decode(ids[i:i+256])], False)
                      for i in range(0, len(ids), 256)])


def rank(request):
    if request.get("warmup"):
        return []
    query = request["query"]
    probe = inputs(request["text"], query)
    role = "document" if query else "query"
    library = hashlib.sha256(request["library"].encode()).hexdigest()
    cache = sqlite3.connect(root / (library + ".sqlite"))
    cache.execute("""CREATE TABLE IF NOT EXISTS vectors(
        key BLOB PRIMARY KEY, revision TEXT NOT NULL, vector BLOB NOT NULL)""")
    scores = []
    # Cache full tag paths only. Never write a query, title, excerpt or its vector.
    for start in range(0, len(request["tags"]), 16):
        tags = request["tags"][start:start+16]
        keys = [hashlib.sha256(f"pplx-v2-context/1024/v1/{role}/{tag}".encode()).digest()
                for tag in tags]
        vectors = {}
        missing = []
        for key, tag in zip(keys, tags):
            row = cache.execute("SELECT vector FROM vectors WHERE key=? AND revision=?",
                                (key, spec["revision"])).fetchone()
            if row and len(row[0]) == 4096:
                vector = np.frombuffer(row[0], dtype="<f4")
                if abs(float(np.linalg.norm(vector)) - 1) < 0.001:
                    vectors[key] = vector
                    continue
            missing.append((key, tag))
        if missing:
            fresh = encode([tag for _, tag in missing], not query)
            with cache:
                for (key, _), vector in zip(missing, fresh, strict=True):
                    vectors[key] = vector
                    cache.execute("INSERT OR REPLACE INTO vectors VALUES(?,?,?)",
                                  (key, spec["revision"], vector.astype("<f4").tobytes()))
        scores.extend((np.stack([vectors[k] for k in keys]) @ probe.T).max(axis=1).tolist())
    cache.close()
    # Short labels used as queries against excerpts score lower than
    # natural-language searches. Avoid adding weak runners-up.
    best = max(scores)
    floor = max(0.28 if query else 0.255, best - (0.05 if query else 0.025))
    return sorted((i for i, score in enumerate(scores) if score >= floor),
                  key=lambda i: -scores[i])[:request["limit"]]


if __name__ == "__main__":
    os.umask(0o077)
    signal.alarm(90)
    if sys.platform == "linux":
        # Do not outlive a cancelled picker or a client that stopped waiting.
        ctypes.CDLL(None).prctl(1, signal.SIGTERM, 0, 0, 0)
        if os.getppid() != int(sys.argv[1]):
            sys.exit(1)
    root = Path.cwd()
    lock = (root / "inference.lock").open("a")
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    warm = len(sys.argv) > 2
    if warm:
        channel = socket.socket(fileno=0)
        request = json.load(channel.makefile("rb"))
    else:
        request = json.load(sys.stdin)
    spec = request["spec"]
    folder = root / "lightweight"
    for name, checksum in spec["files"].items():
        path = folder / name
        if not path.is_file() or (name.endswith((".py", ".json")) and
                hashlib.sha256(path.read_bytes()).hexdigest() != checksum):
            raise ValueError("Model files changed")
    os.environ.update(HF_HUB_OFFLINE="1", HF_HOME=str(root / "hf"),
                      HF_MODULES_CACHE=str(root / "hf/modules"), TOKENIZERS_PARALLELISM="false",
                      HF_HUB_DISABLE_TELEMETRY="1", TRANSFORMERS_VERBOSITY="error",
                      HF_HUB_DISABLE_PROGRESS_BARS="1")
    import numpy as np
    import torch
    from transformers import AutoModel, AutoTokenizer

    torch.set_num_threads(min(4, os.cpu_count() or 1))
    model = AutoModel.from_pretrained(str(folder), local_files_only=True, trust_remote_code=True).eval()
    model_class = type(model)
    tokenizer = AutoTokenizer.from_pretrained(str(folder), local_files_only=True, trust_remote_code=True)
    model.tokenizer = tokenizer
    result = rank(request)
    if not warm:
        # Rust waits for this one-shot child to exit. The cache is already
        # closed, so skip expensive interpreter and tensor library teardown.
        print(json.dumps(result), flush=True)
        os._exit(0)
    idle = request["idle"]
    del request
    # Only the first request can choose the model. Subsequent requests
    # contain data for rank(), never a path or executable.
    path = Path(sys.argv[2])
    listener = socket.socket(socket.AF_UNIX)
    listener.bind(str(path))
    listener.listen(1)
    inode = path.stat().st_ino
    try:
        if sys.platform == "linux":
            ctypes.CDLL(None).prctl(1, 0, 0, 0, 0)
        while True:
            fcntl.flock(lock, fcntl.LOCK_UN)
            channel.sendall(json.dumps(result).encode())
            channel.close()
            signal.alarm(0)
            # Keep bursts fast. Balanced releases the weights after a quiet
            # second, without extending the user's deadline for full exit.
            if idle > 1:
                deadline = time.monotonic() + idle
                if not select.select([listener], [], [], 1)[0]:
                    model = None
                    gc.collect()
                    trim = getattr(ctypes.CDLL(None), "malloc_trim", None)
                    if trim is not None:
                        trim(0)
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    break
                listener.settimeout(remaining)
            else:
                listener.settimeout(idle or None)
            try:
                channel, _ = listener.accept()
            except TimeoutError:
                break
            signal.alarm(90)
            channel.settimeout(2)
            with channel.makefile("rb") as reader:
                request = json.load(reader)
            if request is None:
                break
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            if model is None:
                # Reuse the verified class and tokenizer. Never resolve new
                # Python code or a checkpoint path from a follow-up request.
                model = model_class.from_pretrained(str(folder), local_files_only=True).eval()
                model.tokenizer = tokenizer
            result = rank(request)
            idle = request["idle"]
            del request
    finally:
        if path.exists() and path.stat().st_ino == inode:
            path.unlink()
