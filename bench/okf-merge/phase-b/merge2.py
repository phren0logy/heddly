"""Prototype 2 of Heddly's merge rules for Syncthing conflict copies. Standard library only.

merge(folder, history_dir, backup_dir=None, before_write=None) -> [(relpath, result)]
history_dir holds earlier versions: either history_dir/REL (one version) or
history_dir/REL.d/*.md (several). record(folder, history_dir) adds versions.

Rules (revised after review):
- Only a strict header form is edited: LF endings, one-line `key: value` fields,
  and `tags:` as a block list of plain scalars. Anything else goes to review.
- Tags: a tag on either side is kept (add wins). Common ancestry is unknown.
- Other fields and body: equal, or take the side whose value is new when the
  other side's value appeared in an earlier version. Otherwise review.
- A status change together with any other difference goes to review, as does a
  resource change together with a tag difference.
- Before writing: back up originals, recheck that nothing changed, write, read
  back, recheck, then remove copies. Byte-identical copies are removed after backup.
"""
import os, re, hashlib, tempfile, shutil, time

CONFLICT = re.compile(r"^(?P<stem>.*)\.sync-conflict-\d{8}-\d{6}-[A-Z0-9]{7}(?P<ext>\.md)$")
KEY = re.compile(r"^([A-Za-z_][\w-]*):(?: (.*))?$")
BAD_TAG = re.compile(r"""^[-?:,\[\]{}#&*!|>'"%@`]|\s#|:\s|:$|\s$""")

class Unsupported(Exception): pass

def parse(text):
    if "\r" in text: raise Unsupported("CR line endings")
    if not text.startswith("---\n"): raise Unsupported("no header")
    end = text.find("\n---\n", 3)
    if end < 0: raise Unsupported("unclosed header")
    lines, body = text[4:end + 1].splitlines(), text[end + 5:]
    order, fields, tags, i, style = [], {}, None, 0, {}
    while i < len(lines):
        m = KEY.match(lines[i])
        if not m: raise Unsupported(f"line {i + 1}: {lines[i]!r}")
        key, value = m.group(1), m.group(2)
        if key in fields or (key == "tags" and tags is not None): raise Unsupported(f"duplicate {key}")
        order.append(key); i += 1
        if key == "tags":
            tags = []
            if value not in (None, ""):
                flow = re.match(r"^\[([^\[\]{}#'\"]*)\]$", value)
                if not flow: raise Unsupported("tags neither a block nor a simple [a, b] list")
                items = [t.strip() for t in flow.group(1).split(",")] if flow.group(1).strip() else []
                for t in items:
                    if not t or BAD_TAG.search(t): raise Unsupported(f"tag {t!r}")
                style["tags"] = "flow"; tags = items
                continue
            style["tags"] = "block"
            while i < len(lines) and lines[i].startswith("  - "):
                t = lines[i][4:]
                if not t or BAD_TAG.search(t): raise Unsupported(f"tag {t!r}")
                tags.append(t); i += 1
        else:
            if value is None or value.strip() == "": raise Unsupported(f"empty or nested {key}")
            if i < len(lines) and lines[i].startswith(" "): raise Unsupported(f"multi-line {key}")
            fields[key] = value
    return {"order": order, "fields": fields, "tags": tags or [], "body": body, "style": style.get("tags", "block")}

def render(doc, tags):
    out = ["---\n"]
    for k in doc["order"]:
        if k == "tags":
            if doc.get("style") == "flow": out.append("tags: [" + ", ".join(tags) + "]\n")
            elif tags: out.append("tags:\n" + "".join(f"  - {t}\n" for t in tags))
        else:
            out.append(f"{k}: {doc['fields'][k]}\n")
    if "tags" not in doc["order"] and tags:
        out.append("tags:\n" + "".join(f"  - {t}\n" for t in tags))
    return "".join(out) + "---\n" + doc["body"]

def digest(path):
    with open(path, "rb") as f: return hashlib.sha256(f.read()).hexdigest()

def _unused_history(history_dir, rel):
    single, multi = os.path.join(history_dir, rel), os.path.join(history_dir, rel + ".d")
    out = []
    if os.path.isfile(single): out.append(open(single, newline="").read())
    if os.path.isdir(multi):
        out += [open(os.path.join(multi, n), newline="").read() for n in sorted(os.listdir(multi))]
    return out

def record(folder, history_dir):
    """Add any version not seen before. Called on every pass of the merger."""
    for dirpath, dirs, names in os.walk(folder):
        dirs[:] = [d for d in dirs if not d.startswith(".")]
        for name in names:
            if name.startswith(".") or not name.endswith(".md") or CONFLICT.match(name): continue
            path = os.path.join(dirpath, name); rel = os.path.relpath(path, folder)
            try: text = open(path, newline="").read()
            except OSError: continue
            d = os.path.join(history_dir, rel + ".d"); os.makedirs(d, exist_ok=True)
            h = hashlib.sha256(text.encode()).hexdigest()[:16]
            if any(n.endswith(f"-{h}.md") for n in os.listdir(d)): continue
            tmp = os.path.join(d, f".{h}.tmp")
            with open(tmp, "w", newline="") as f: f.write(text)
            os.replace(tmp, os.path.join(d, f"{time.time_ns()}-{h}.md"))  # arrival order, then hash

def seen_versions(history_dir, rel):
    d = os.path.join(history_dir, rel + ".d")
    single = os.path.join(history_dir, rel)
    out = [open(single, newline="").read()] if os.path.isfile(single) else []
    if os.path.isdir(d):
        out += [open(os.path.join(d, n), newline="").read() for n in sorted(os.listdir(d)) if n.endswith(".md")]
    return out

def write_atomic(path, text):
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), prefix=".heddly-", suffix=".tmp")
    with os.fdopen(fd, "w", newline="") as f:
        f.write(text); f.flush(); os.fsync(f.fileno())
    os.replace(tmp, path)

def decide(W, L, earlier):
    """Return (merged doc, tags, problems)."""
    problems = []
    tags = W["tags"] + [t for t in L["tags"] if t not in W["tags"]]
    seen = {}
    for v in earlier:
        for k, val in v["fields"].items(): seen.setdefault(k, set()).add(val)
        seen.setdefault("\0body", set()).add(v["body"])
    def choose(key, w, l):
        if w == l: return w
        s = seen.get(key, set())
        if earlier and l in s and w not in s: return w
        if earlier and w in s and l not in s: return l
        problems.append(key if key != "\0body" else "body"); return w
    order = list(W["order"]) + [k for k in L["order"] if k not in W["order"]]
    fields = {}
    for k in order:
        if k == "tags": continue
        v = choose(k, W["fields"].get(k), L["fields"].get(k))
        if v is not None: fields[k] = v
    order = [k for k in order if k == "tags" or k in fields]
    body = choose("\0body", W["body"], L["body"])
    if W["fields"].get("status") != L["fields"].get("status") and (
            W["body"] != L["body"] or any(W["fields"].get(k) != L["fields"].get(k) for k in set(W["fields"]) | set(L["fields"]) if k != "status")):
        problems.append("status-with-other-change")
    if W["fields"].get("resource") != L["fields"].get("resource") and set(W["tags"]) != set(L["tags"]):
        problems.append("resource-with-tag-change")
    return {"order": order, "fields": fields, "body": body, "style": W.get("style", "block")}, tags, problems

def merge(folder, history_dir, backup_dir=None, before_write=None):
    backup_dir = backup_dir or os.path.join(history_dir, "..", "backups")
    groups = {}
    for dirpath, dirs, names in os.walk(folder):
        dirs[:] = [d for d in dirs if not d.startswith(".")]
        for name in names:
            m = CONFLICT.match(name)
            if m: groups.setdefault(os.path.join(dirpath, m.group("stem") + m.group("ext")), []).append(os.path.join(dirpath, name))
    results = []
    for orig, copies in sorted(groups.items()):
        rel = os.path.relpath(orig, folder)
        if not os.path.exists(orig): results.append((rel, "review: original missing")); continue
        before = {p: digest(p) for p in [orig] + copies}
        # One backup per distinct set of versions, not one per pass.
        signature = hashlib.sha256("".join(sorted(before.values())).encode()).hexdigest()[:16]
        stamp = os.path.join(backup_dir, rel + "." + signature)
        if not os.path.isdir(stamp):
            os.makedirs(stamp + ".tmp", exist_ok=True)
            for p in before: shutil.copy2(p, stamp + ".tmp")
            os.replace(stamp + ".tmp", stamp)
        # Copies identical to the original, to another copy, or to a version
        # already absorbed by an earlier merge carry nothing new.
        absorbed_dir = os.path.join(history_dir, rel + ".absorbed"); os.makedirs(absorbed_dir, exist_ok=True)
        distinct, kept = [], {before[orig]} | set(os.listdir(absorbed_dir))
        for c in sorted(copies):
            if before[c] in kept: os.remove(c); results.append((rel, "removed redundant copy"))
            else: kept.add(before[c]); distinct.append(c)
        if not distinct: continue
        try:
            texts = {p: open(p, newline="").read() for p in [orig] + distinct}
            W = parse(texts[orig]); Ls = [parse(texts[c]) for c in distinct]
            earlier = [parse(t) for t in seen_versions(history_dir, rel) if t not in texts.values()]
        except Unsupported as e:
            results.append((rel, f"review: unsupported ({e})")); continue
        doc, tags, problems = W, W["tags"], []
        for L in Ls:
            doc, tags, more = decide(dict(doc, tags=tags), L, earlier); problems += more
        if problems:
            results.append((rel, "review: " + ",".join(sorted(set(problems))))); continue
        merged = render(doc, tags)
        if before_write: before_write(rel)
        if any(digest(p) != before[p] for p in [orig] + distinct):
            results.append((rel, "retry: changed during merge")); continue
        write_atomic(orig, merged)
        if open(orig, newline="").read() != merged:
            results.append((rel, "review: readback mismatch")); continue
        if any(digest(c) != before[c] for c in distinct):
            results.append((rel, "retry: copy changed during merge")); continue
        for c in distinct:
            open(os.path.join(absorbed_dir, before[c]), "w").close(); os.remove(c)
        results.append((rel, "merged"))
    return results
