"""Prototype of Heddly's merge rules for Syncthing conflict copies of OKF documents.
merge(folder, base_dir) -> list of results. Standard library only."""
import os, re, tempfile

CONFLICT = re.compile(r"^(?P<stem>.*)\.sync-conflict-\d{8}-\d{6}-[A-Z0-9]{7}(?P<ext>\.md)$")

def parse(text):
    """Split into header key blocks (ordered), tags list, body. Returns None if not OKF."""
    if not text.startswith("---\n"): return None
    end = text.find("\n---\n", 3)
    if end < 0: return None
    header, body = text[4:end + 1], text[end + 5:]
    blocks, order, key = {}, [], None
    for line in header.splitlines(keepends=True):
        m = re.match(r"^([A-Za-z_][\w-]*):", line)
        if m:
            key = m.group(1); order.append(key); blocks[key] = line
        elif key:
            blocks[key] += line
    tags = []
    if "tags" in blocks:
        b = blocks["tags"]
        inline = re.match(r"^tags:\s*\[(.*)\]\s*$", b.strip())
        if inline:
            tags = [t.strip() for t in inline.group(1).split(",") if t.strip()]
        else:
            tags = [l.strip()[2:].strip() for l in b.splitlines()[1:] if l.strip().startswith("- ")]
    return {"order": order, "blocks": blocks, "tags": tags, "body": body}

def render(doc, tags):
    out = []
    for k in doc["order"]:
        if k == "tags":
            out.append("tags:\n" + "".join(f"  - {t}\n" for t in tags) if tags else "")
        else:
            out.append(doc["blocks"][k])
    if "tags" not in doc["order"] and tags:
        out.append("tags:\n" + "".join(f"  - {t}\n" for t in tags))
    return "---\n" + "".join(out) + "---\n" + doc["body"]

def pick(b, w, l):
    """Three-way choice for one value. None means absent. Returns (value, conflict)."""
    if w == l: return w, False
    if w == b: return l, False
    if l == b: return w, False
    return w, True

def merge_tags(b, w, l):
    if b is None:  # No base: keep every tag either side has.
        return w + [t for t in l if t not in w]
    keep = lambda t: (t in w and t in l) if t in b else (t in w or t in l)
    return [t for t in w if keep(t)] + [t for t in l if t not in w and keep(t)]

def write_atomic(path, text):
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), prefix=".heddly-", suffix=".tmp")
    with os.fdopen(fd, "w") as f: f.write(text)
    os.replace(tmp, path)

def merge(folder, base_dir):
    results = []
    for dirpath, _, names in os.walk(folder):
        if ".stfolder" in dirpath or ".stversions" in dirpath: continue
        for name in names:
            m = CONFLICT.match(name)
            if not m: continue
            copy = os.path.join(dirpath, name)
            orig = os.path.join(dirpath, m.group("stem") + m.group("ext"))
            rel = os.path.relpath(orig, folder)
            if not os.path.exists(orig):
                results.append((rel, "review: original missing")); continue
            W, L = parse(open(orig).read()), parse(open(copy).read())
            base_path = os.path.join(base_dir, rel)
            B = parse(open(base_path).read()) if os.path.exists(base_path) else None
            if W is None or L is None:
                results.append((rel, "review: not OKF")); continue
            conflicts = []
            tags = merge_tags(B["tags"] if B else None, W["tags"], L["tags"])
            merged = {"order": list(W["order"]), "blocks": dict(W["blocks"]), "body": W["body"]}
            for k in W["order"] + [k for k in L["order"] if k not in W["order"]]:
                if k == "tags": continue
                b = B["blocks"].get(k) if B else None
                v, c = pick(b, W["blocks"].get(k), L["blocks"].get(k)) if B else (
                    (W["blocks"].get(k), W["blocks"].get(k) != L["blocks"].get(k)))
                if c: conflicts.append(k)
                if v is None:
                    if k in merged["order"]: merged["order"].remove(k); merged["blocks"].pop(k, None)
                else:
                    if k not in merged["order"]: merged["order"].append(k)
                    merged["blocks"][k] = v
            body, c = pick(B["body"] if B else None, W["body"], L["body"]) if B else (W["body"], W["body"] != L["body"])
            if c: conflicts.append("body")
            merged["body"] = body
            if conflicts:
                results.append((rel, "review: " + ",".join(conflicts))); continue
            write_atomic(orig, render(merged, tags))
            os.remove(copy)
            results.append((rel, "merged"))
    return results
