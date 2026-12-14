"""Private Perplexity 0.6B CPU encoder (ONNX export). Only numeric positions leave this process."""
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


def prepare(texts, query):
    # Mirror the checkpoint's own encode_queries and encode for single strings:
    # queries prepend "[Q] " and pool every token; documents prepend "[D] " and
    # pool only the tokens that overlap the text itself.
    prefix = "" if query else "[D] "
    rows = tokenizer.encode_batch([prefix + text for text in texts])
    size = max(len(row.ids) for row in rows) + int(query)
    ids = np.full((len(rows), size), PAD, dtype=np.int64)
    attention = np.zeros_like(ids)
    pool = np.zeros_like(ids)
    for i, (text, row) in enumerate(zip(texts, rows, strict=True)):
        tokens = row.ids
        if query:
            tokens = [QUERY, *tokens]
            pool[i, :len(tokens)] = 1
        else:
            start, end = len(prefix), len(prefix) + len(text)
            span = [j for j, (a, b) in enumerate(row.offsets) if b > a and a < end and b > start]
            if not span:
                raise ValueError("Document produced no tokens")
            pool[i, span[0]:span[-1] + 1] = 1
        ids[i, :len(tokens)] = tokens
        attention[i, :len(tokens)] = 1
    return {"input_ids": ids, "attention_mask": attention, "pool_mask": pool}


def encode(texts, query):
    return unit(session.run(None, prepare(texts, query))[0])


def inputs(text, query):
    if query:
        return encode([text], True)
    # Bound CPU attention memory. A long excerpt becomes independent passages.
    ids = tokenizer.encode(text, add_special_tokens=False).ids
    if not ids or len(ids) > 2048:
        raise ValueError("Invalid excerpt size")
    if len(ids) <= 256:
        return encode([text], False)
    return np.vstack([encode([tokenizer.decode(ids[i:i+256], skip_special_tokens=False)], False)
                      for i in range(0, len(ids), 256)])


def load():
    options = ort.SessionOptions()
    options.intra_op_num_threads = min(4, os.cpu_count() or 1)
    options.log_severity_level = 3
    # Prepacking copies every weight at load. Skipping it cuts a Balanced
    # reload from about 700 ms to 120 ms for a few milliseconds per query.
    options.add_session_config_entry("session.disable_prepacking", "1")
    return ort.InferenceSession(str(folder / "text_model.onnx"), options,
                                providers=["CPUExecutionProvider"])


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
                                (key, revision)).fetchone()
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
                                  (key, revision, vector.astype("<f4").tobytes()))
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
    # Cached tag vectors belong to one checkpoint and one runtime build.
    revision = f"{spec['revision']}/{spec['build']}"
    folder = root / "lightweight"
    for name, checksum in spec["files"].items():
        path = folder / name
        # The installer hashed the 2 GB weights. Recheck the graph and tokenizer.
        if not path.is_file() or (name.endswith((".onnx", ".json")) and
                hashlib.sha256(path.read_bytes()).hexdigest() != checksum):
            raise ValueError("Model files changed")
    os.environ["TOKENIZERS_PARALLELISM"] = "false"
    import numpy as np
    import onnxruntime as ort
    from tokenizers import Tokenizer

    tokenizer = Tokenizer.from_file(str(folder / "tokenizer.json"))
    tokenizer.encode_special_tokens = True
    tokenizer.no_padding()
    tokenizer.no_truncation()
    QUERY, PAD = tokenizer.token_to_id("[Q] "), tokenizer.token_to_id("<|endoftext|>")
    if (QUERY, PAD) != (248077, 248044):
        raise ValueError("Unexpected tokenizer")
    session = load()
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
                    session = None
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
            if session is None:
                # Reuse the verified tokenizer and graph path. Never resolve a
                # new path from a follow-up request.
                session = load()
            result = rank(request)
            idle = request["idle"]
            del request
    finally:
        if path.exists() and path.stat().st_ino == inode:
            path.unlink()
