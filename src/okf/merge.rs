//! Merging sync conflict copies of OKF notes, on one chosen device.
//!
//! When a note changes on two devices before either change is copied, a sync
//! tool such as Syncthing keeps one version at the note's path and saves the
//! other beside it as a conflict copy. This merges what is clearly safe and
//! leaves everything else, with every version kept, for a person:
//!
//! - Tags: a tag on either side is kept. Nobody knows the version both sides
//!   started from, so a tag is never dropped because one side lacks it.
//! - Other fields and the body: equal, or one side's value is new while the
//!   other side's value appeared in a version recorded earlier. Otherwise a
//!   person decides. Recorded versions are evidence only, never a base.
//! - A status change with any other change, and a resource change with a tag
//!   change, go to review: they depend on each other.
//! - Only a strict header layout is edited, and every result must read the
//!   same through the shared reader. Anything else goes to review.
//!
//! Nothing is written unless this device was made the merging device for the
//! folder with `heddly okf merger on`. That setting lives outside the folder,
//! so it never reaches another device.

use super::{STAGING, hex};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

/// Notes larger than this are left alone.
const FILE_LIMIT: u64 = 1024 * 1024;
/// Versions remembered per note.
const HISTORY_KEEP: usize = 32;

fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn short(s: &str) -> String {
    digest(s.as_bytes())[..16].to_owned()
}

// ---------------------------------------------------------------------------
// The merging device

fn designation_file() -> Result<PathBuf> {
    Ok(super::selection_file()?.with_file_name("okf-merger.json"))
}

fn designated() -> Result<Vec<String>> {
    match fs::read(designation_file()?) {
        Ok(bytes) => {
            let v: Value = serde_json::from_slice(&bytes).context("unreadable okf-merger.json")?;
            Ok(v["folders"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f.as_str().map(str::to_owned))
                .collect())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.into()),
    }
}

fn identity(folder: &Path) -> Result<String> {
    let canon = fs::canonicalize(folder)
        .with_context(|| format!("{} is not available", folder.display()))?;
    Ok(canon.to_string_lossy().into_owned())
}

/// `heddly okf merger [on|off]`.
pub(super) fn merger(folder: &Path, set: Option<&str>) -> Result<Value> {
    let id = identity(folder)?;
    let mut folders = designated()?;
    if let Some(set) = set {
        folders.retain(|f| f != &id);
        if set == "on" {
            folders.push(id.clone());
        }
        let file = designation_file()?;
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = file.with_extension(format!("json.{}.tmp", std::process::id()));
        fs::write(&tmp, serde_json::to_vec(&json!({"folders": folders}))?)?;
        fs::rename(&tmp, &file)?;
    }
    let on = folders.contains(&id);
    Ok(json!({
        "folder": id,
        "merging_device": on,
        "note": if on {
            "This device merges conflict copies for this folder. Turn it on for exactly one device."
        } else {
            "This device does not merge conflict copies for this folder."
        },
    }))
}

// ---------------------------------------------------------------------------
// The strict header layout

#[derive(Clone, Debug, PartialEq)]
struct Tag {
    value: String,
    /// The item exactly as written.
    raw: String,
}

#[derive(Clone, Debug)]
struct Doc {
    /// Header keys in order, `tags` included.
    order: Vec<String>,
    /// Each field's lines exactly as written, key line included.
    fields: HashMap<String, String>,
    tags: Vec<Tag>,
    /// The `tags` lines exactly as written, if there is a `tags` key.
    tags_raw: Option<String>,
    flow: bool,
    /// Block items' prefix, such as `  - `.
    indent: String,
    body: String,
}

fn key_line(line: &str) -> Option<(&str, &str)> {
    let (key, rest) = line.split_once(':')?;
    let mut chars = key.chars();
    let first = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_')
        || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    match rest {
        "" => Some((key, "")),
        _ => rest.strip_prefix(' ').map(|v| (key, v)),
    }
}

/// Can this tag be written without quotes and read back as the same text?
fn plain(tag: &str, flow: bool) -> bool {
    let Some(first) = tag.chars().next() else {
        return false;
    };
    !"-?:,[]{}#&*!|>'\"%@`".contains(first)
        && tag.trim() == tag
        && !tag.chars().any(char::is_control)
        && !tag.contains(": ")
        && !tag.contains(" #")
        && !tag.ends_with(':')
        && !(flow && tag.contains([',', '[', ']', '{', '}']))
}

fn item(token: &str, flow: bool) -> Result<Tag, String> {
    let value = if token.starts_with('"') {
        // A JSON string is a YAML double-quoted scalar. Heddly writes these.
        serde_json::from_str::<String>(token).map_err(|_| format!("tag {token}"))?
    } else if plain(token, flow) {
        token.to_owned()
    } else {
        return Err(format!("tag {token}"));
    };
    Ok(Tag {
        value,
        raw: token.to_owned(),
    })
}

fn flow_items(value: &str) -> Result<Vec<Tag>, String> {
    let inner = value
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .ok_or("tags list with something after it")?;
    if inner.trim().is_empty() {
        return Ok(vec![]);
    }
    let (mut tokens, mut current, mut quoted, mut escaped) = (vec![], String::new(), false, false);
    for c in inner.chars() {
        if quoted {
            current.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        match c {
            '"' => {
                quoted = true;
                current.push(c);
            }
            ',' => tokens.push(std::mem::take(&mut current)),
            '[' | ']' | '{' | '}' => return Err("nested tags list".into()),
            _ => current.push(c),
        }
    }
    if quoted {
        return Err("unclosed quote in tags".into());
    }
    tokens.push(current);
    tokens.iter().map(|t| item(t.trim(), true)).collect()
}

fn strict(text: &str) -> Result<Doc, String> {
    if text.starts_with('\u{feff}') {
        return Err("byte order mark".into());
    }
    if text.contains('\r') {
        return Err("CR line endings".into());
    }
    let rest = text.strip_prefix("---\n").ok_or("no header")?;
    let (mut lines, mut end) = (vec![], None);
    let mut pos = 0;
    for line in rest.split_inclusive('\n') {
        if line == "---\n" {
            end = Some(pos + line.len());
            break;
        }
        let Some(line) = line.strip_suffix('\n') else {
            break;
        };
        lines.push(line);
        pos += line.len() + 1;
    }
    let end = end.ok_or("unclosed header")?;
    let mut doc = Doc {
        order: vec![],
        fields: HashMap::new(),
        tags: vec![],
        tags_raw: None,
        flow: false,
        indent: "  - ".into(),
        body: rest[end..].to_owned(),
    };
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if line.trim_start().starts_with('#') {
            return Err("comment in header".into());
        }
        let (key, value) = key_line(line).ok_or_else(|| format!("header line {:?}", line))?;
        if doc.order.iter().any(|k| k == key) {
            return Err(format!("duplicate {key}"));
        }
        let mut raw = format!("{line}\n");
        i += 1;
        let start = i;
        while i < lines.len() && (lines[i].starts_with(' ') || lines[i].starts_with('-')) {
            raw += lines[i];
            raw.push('\n');
            i += 1;
        }
        let more = &lines[start..i];
        if key == "tags" {
            if value.starts_with('[') {
                if !more.is_empty() {
                    return Err("tags list over several lines".into());
                }
                doc.flow = true;
                doc.tags = flow_items(value)?;
            } else if value.is_empty() {
                let indent = more
                    .first()
                    .and_then(|l| l.find("- ").map(|n| l[..n + 2].to_owned()));
                for l in more {
                    let token = indent
                        .as_deref()
                        .and_then(|p| l.strip_prefix(p))
                        .ok_or("tags list in an unusual layout")?;
                    doc.tags.push(item(token, false)?);
                }
                if let Some(indent) = indent {
                    if indent.trim_start() != "- " || indent.len() > 6 {
                        return Err("tags list in an unusual layout".into());
                    }
                    doc.indent = indent;
                }
            } else {
                return Err("tags written as a single value".into());
            }
            doc.tags_raw = Some(raw);
        } else {
            doc.fields.insert(key.to_owned(), raw);
        }
        doc.order.push(key.to_owned());
    }
    Ok(doc)
}

fn unique(tags: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    tags.into_iter()
        .filter(|t| seen.insert(okf_index::fold(t)))
        .collect()
}

/// A version both readers understand the same way, or why not.
fn read(rel: &str, text: &str) -> Result<(Doc, okf_index::Metadata), String> {
    let doc = strict(text)?;
    let meta = match okf_index::parse(rel, text.as_bytes(), 0) {
        Ok(Some(meta)) => meta,
        Ok(None) => return Err("not an OKF note".into()),
        Err(e) => return Err(e.to_string()),
    };
    if unique(doc.tags.iter().map(|t| t.value.clone())) != meta.tags {
        return Err("tags read differently by the shared reader".into());
    }
    Ok((doc, meta))
}

fn standard(meta: &okf_index::Metadata, key: &str) -> Option<Option<String>> {
    Some(match key {
        "type" => Some(meta.kind.clone()),
        "title" => meta.title.clone(),
        "description" => meta.description.clone(),
        "resource" => meta.resource.clone(),
        "status" => meta.explicit_status.then(|| meta.status.clone()),
        "stale_after" => meta.stale_after.clone(),
        "superseded_by" => meta.superseded_by.clone(),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// The rules

const BODY: &str = "\0body";

struct Choice {
    order: Vec<String>,
    fields: HashMap<String, String>,
    body: String,
    /// Tags L adds to W, as L wrote them.
    added: Vec<Tag>,
    problems: Vec<String>,
}

fn decide(w: &Doc, l: &Doc, earlier: &[Doc]) -> Choice {
    let mut problems = vec![];
    let mut keys: Vec<String> = w.order.clone();
    keys.extend(l.order.iter().filter(|k| !w.order.contains(k)).cloned());
    keys.retain(|k| k != "tags");
    // What earlier versions held for each key; None means absent.
    let mut seen: HashMap<&str, HashSet<Option<&str>>> = HashMap::new();
    for e in earlier {
        for k in &keys {
            seen.entry(k)
                .or_default()
                .insert(e.fields.get(k).map(String::as_str));
        }
        seen.entry(BODY).or_default().insert(Some(&e.body));
    }
    let mut choose = |key: &str, a: Option<&str>, b: Option<&str>| -> Option<String> {
        if a == b {
            return a.map(str::to_owned);
        }
        let s = seen.get(key);
        let has = |v: Option<&str>| s.is_some_and(|s| s.contains(&v));
        if !earlier.is_empty() && has(b) && !has(a) {
            return a.map(str::to_owned);
        }
        if !earlier.is_empty() && has(a) && !has(b) {
            return b.map(str::to_owned);
        }
        problems.push(if key == BODY {
            "body".into()
        } else {
            key.to_owned()
        });
        a.map(str::to_owned)
    };
    let mut fields = HashMap::new();
    for k in &keys {
        if let Some(v) = choose(
            k,
            w.fields.get(k).map(String::as_str),
            l.fields.get(k).map(String::as_str),
        ) {
            fields.insert(k.clone(), v);
        }
    }
    let body = choose(BODY, Some(&w.body), Some(&l.body)).unwrap_or_default();
    let field = |d: &Doc, k: &str| d.fields.get(k).cloned();
    if field(w, "status") != field(l, "status")
        && (w.body != l.body
            || keys
                .iter()
                .any(|k| k != "status" && field(w, k) != field(l, k)))
    {
        problems.push("status-with-other-change".into());
    }
    let folded =
        |d: &Doc| -> HashSet<String> { d.tags.iter().map(|t| okf_index::fold(&t.value)).collect() };
    if field(w, "resource") != field(l, "resource") && folded(w) != folded(l) {
        problems.push("resource-with-tag-change".into());
    }
    let have = folded(w);
    let mut added: Vec<Tag> = vec![];
    for t in &l.tags {
        let key = okf_index::fold(&t.value);
        if !have.contains(&key) && !added.iter().any(|a| okf_index::fold(&a.value) == key) {
            added.push(t.clone());
        }
    }
    let mut order: Vec<String> = w.order.clone();
    order.extend(l.order.iter().filter(|k| !w.order.contains(k)).cloned());
    order.retain(|k| k == "tags" || fields.contains_key(k));
    Choice {
        order,
        fields,
        body,
        added,
        problems,
    }
}

fn render(w: &Doc, l: &Doc, c: &Choice) -> String {
    let tags = if c.added.is_empty() {
        w.tags_raw.clone().or_else(|| l.tags_raw.clone())
    } else if w.tags_raw.is_none() || w.tags.is_empty() && !w.flow {
        // W had no tags: write L's list as L wrote it.
        if c.added.len() == l.tags.len() {
            l.tags_raw.clone()
        } else {
            let mut s = "tags:\n".to_owned();
            for t in &c.added {
                s += &format!("{}{}\n", l.indent, t.raw);
            }
            Some(s)
        }
    } else if w.flow {
        let mut items: Vec<String> = w.tags.iter().map(|t| t.raw.clone()).collect();
        for t in &c.added {
            items.push(if t.raw.starts_with('"') || plain(&t.raw, true) {
                t.raw.clone()
            } else {
                serde_json::to_string(&t.value).unwrap_or_default()
            });
        }
        Some(format!("tags: [{}]\n", items.join(", ")))
    } else {
        let mut s = w.tags_raw.clone().unwrap_or_default();
        for t in &c.added {
            s += &format!("{}{}\n", w.indent, t.raw);
        }
        Some(s)
    };
    let mut out = "---\n".to_owned();
    let mut wrote_tags = false;
    for k in &c.order {
        if k == "tags" {
            if let Some(t) = &tags {
                out += t;
                wrote_tags = true;
            }
        } else if let Some(v) = c.fields.get(k) {
            out += v;
        }
    }
    if !wrote_tags && let Some(t) = &tags {
        out += t;
    }
    out + "---\n" + &c.body
}

/// Merge the original with each distinct copy in turn. The merged text and
/// the reasons a person must decide, if any.
fn combine(
    rel: &str,
    original: &str,
    copies: &[String],
    history: &[String],
) -> Result<String, Vec<String>> {
    let mut inputs = vec![];
    for t in std::iter::once(original).chain(copies.iter().map(String::as_str)) {
        inputs.push(read(rel, t).map_err(|e| vec![format!("unsupported: {e}")])?);
    }
    // Recorded versions are evidence only, never a base. The newest ones may
    // be the current versions themselves, recorded while they sat at the
    // note's path; drop those. An older version identical to a current one
    // stays: someone may have changed a note back, and that must not make
    // the other side look old. Unreadable versions are ignored.
    let mut history: Vec<&String> = history.iter().collect();
    while history
        .last()
        .is_some_and(|h| h.as_str() == original || copies.contains(h))
    {
        history.pop();
    }
    let earlier: Vec<Doc> = history
        .into_iter()
        .filter_map(|h| read(rel, h).ok().map(|(d, _)| d))
        .collect();
    let mut text = original.to_owned();
    let mut problems = vec![];
    for (l, _) in &inputs[1..] {
        let (w, _) = read(rel, &text).map_err(|e| vec![format!("unsupported: {e}")])?;
        let choice = decide(&w, l, &earlier);
        problems.extend(choice.problems.iter().cloned());
        text = render(&w, l, &choice);
    }
    if !problems.is_empty() {
        problems.sort();
        problems.dedup();
        if earlier.is_empty() {
            problems.push("no earlier version recorded".into());
        }
        return Err(problems);
    }
    verify(rel, &text, &inputs).map_err(|e| vec![format!("unsupported: {e}")])?;
    Ok(text)
}

/// The merged note must read, through both readers, as exactly what was
/// chosen: every tag from every version, and each other field as one input
/// had it.
fn verify(rel: &str, text: &str, inputs: &[(Doc, okf_index::Metadata)]) -> Result<(), String> {
    let (doc, meta) = read(rel, text).map_err(|e| format!("merged note: {e}"))?;
    let expected = unique(
        inputs
            .iter()
            .flat_map(|(d, _)| d.tags.iter().map(|t| t.value.clone())),
    );
    let mut got = meta.tags.clone();
    let mut want = expected.clone();
    got.sort_by_key(|t| okf_index::fold(t));
    want.sort_by_key(|t| okf_index::fold(t));
    if got.len() != want.len()
        || got
            .iter()
            .zip(&want)
            .any(|(a, b)| okf_index::fold(a) != okf_index::fold(b))
    {
        return Err("merged tags differ from the union".into());
    }
    for key in [
        "type",
        "title",
        "description",
        "resource",
        "status",
        "stale_after",
        "superseded_by",
    ] {
        let raw = doc.fields.get(key);
        let source = inputs.iter().find(|(d, _)| d.fields.get(key) == raw);
        let Some((_, m)) = source else {
            return Err(format!("merged {key} matches no version"));
        };
        if standard(&meta, key) != standard(m, key) {
            return Err(format!("merged {key} reads differently"));
        }
    }
    if !inputs.iter().any(|(d, _)| d.body == doc.body) {
        return Err("merged body matches no version".into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Files

struct Found {
    /// Original path -> its conflict copies, relative to the folder.
    groups: BTreeMap<String, Vec<String>>,
    /// Ordinary notes, for the history.
    notes: Vec<String>,
    /// Paths that differ only in case.
    collisions: Vec<Vec<String>>,
    /// Folders that could not be read.
    unreadable: Vec<String>,
}

fn walk(folder: &Path) -> Found {
    let mut found = Found {
        groups: BTreeMap::new(),
        notes: vec![],
        collisions: vec![],
        unreadable: vec![],
    };
    let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut stack = vec![String::new()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(folder.join(&dir)) else {
            found.unreadable.push(format!("{dir}/"));
            continue;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.starts_with('.') || name == STAGING {
                continue;
            }
            let rel = super::join(&dir, &name);
            names
                .entry(okf_index::fold(&rel))
                .or_default()
                .push(rel.clone());
            // Never follow links: they lead out of the folder.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(rel);
            } else if kind.is_file() && name.ends_with(".md") {
                match super::review::conflict_original(&rel) {
                    Some(original) => found.groups.entry(original).or_default().push(rel),
                    None => found.notes.push(rel),
                }
            }
        }
    }
    found.collisions = names.into_values().filter(|v| v.len() > 1).collect();
    for v in &mut found.collisions {
        v.sort();
    }
    for copies in found.groups.values_mut() {
        copies.sort();
    }
    found.notes.sort();
    found
}

/// Is every folder from the root to `rel`'s parent a real folder?
fn plain_path(folder: &Path, rel: &str) -> bool {
    let mut at = folder.to_owned();
    let parts: Vec<&str> = rel.split('/').collect();
    for part in &parts[..parts.len() - 1] {
        at.push(part);
        if !fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir()) {
            return false;
        }
    }
    true
}

/// A regular file's bytes, or why not.
fn regular(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
        Ok(m) if !m.is_file() => Err("not a regular file".into()),
        Ok(m) if m.len() > FILE_LIMIT => Err("larger than 1 MiB".into()),
        Ok(_) => fs::read(path).map(Some).map_err(|e| e.to_string()),
    }
}

fn unchanged(path: &Path, sum: &str) -> bool {
    matches!(regular(path), Ok(Some(b)) if digest(&b) == sum)
}

// ---------------------------------------------------------------------------
// State outside the folder: history, backups, merged copies, the lock

struct State {
    dir: PathBuf,
}

impl State {
    fn locate(folder: &Path, explicit: Option<&Path>) -> Result<PathBuf> {
        let dir = match explicit {
            Some(d) => std::path::absolute(d)?,
            None => super::selection_file()?
                .with_file_name("okf-merge")
                .join(short(&identity(folder)?)),
        };
        Ok(dir)
    }

    /// Never inside the folder, and the folder never inside it: Syncthing
    /// would copy backups everywhere, and merges would see their own files.
    fn check(folder: &Path, dir: &Path) -> Result<()> {
        let folder = fs::canonicalize(folder)?;
        let mut probe = dir.to_owned();
        while !probe.exists() {
            match probe.parent() {
                Some(p) => probe = p.to_owned(),
                None => break,
            }
        }
        let canon = fs::canonicalize(&probe)?;
        let full = canon.join(dir.strip_prefix(&probe).unwrap_or(Path::new("")));
        ensure!(
            !full.starts_with(&folder) && !folder.starts_with(&full),
            "the merge state folder {} must be outside the notes folder",
            full.display()
        );
        Ok(())
    }

    fn history_dir(&self, rel: &str) -> PathBuf {
        self.dir.join("history").join(short(rel))
    }

    /// Versions recorded for this note, oldest first, each checked against
    /// its name. A damaged one is ignored.
    fn history(&self, rel: &str) -> Vec<String> {
        let Ok(entries) = fs::read_dir(self.history_dir(rel)) else {
            return vec![];
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".md"))
            .collect();
        names.sort();
        names
            .into_iter()
            .filter_map(|n| {
                let text = fs::read_to_string(self.history_dir(rel).join(&n)).ok()?;
                n.ends_with(&format!("-{}.md", short(&text)))
                    .then_some(text)
            })
            .collect()
    }

    fn record(&self, rel: &str, text: &str) -> Result<()> {
        let dir = self.history_dir(rel);
        fs::create_dir_all(&dir)?;
        let tag = short(text);
        let mut names: Vec<String> = fs::read_dir(&dir)?
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".md"))
            .collect();
        names.sort();
        let suffix = format!("-{tag}.md");
        if names.last().is_some_and(|n| n.ends_with(&suffix)) {
            return Ok(());
        }
        // Seen again after other versions: it moves to the end, so the
        // history stays in the order versions were last seen.
        if let Some(i) = names.iter().position(|n| n.ends_with(&suffix)) {
            let _ = fs::remove_file(dir.join(names.remove(i)));
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let name = format!("{nanos:024}-{tag}.md");
        let tmp = dir.join(format!(".{tag}.tmp"));
        fs::write(&tmp, text)?;
        fs::rename(&tmp, dir.join(&name))?;
        fs::write(dir.join("path"), rel)?;
        names.push(name);
        names.sort();
        while names.len() > HISTORY_KEEP {
            let _ = fs::remove_file(dir.join(names.remove(0)));
        }
        Ok(())
    }

    /// One backup per distinct set of versions, not one per pass.
    fn backup(&self, folder: &Path, rel: &str, files: &[(String, Vec<u8>)]) -> Result<String> {
        let mut sums: Vec<String> = files.iter().map(|(_, b)| digest(b)).collect();
        sums.sort();
        let name = format!("{}-{}", short(rel), short(&sums.concat()));
        let dest = self.dir.join("backups").join(&name);
        if dest.is_dir() {
            return Ok(name);
        }
        let tmp = self
            .dir
            .join("backups")
            .join(format!(".{name}.{}.tmp", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp)?;
        let mut list = String::new();
        for (path, bytes) in files {
            let file = path.rsplit('/').next().unwrap_or(path);
            let mut f = fs::File::create(tmp.join(file))?;
            f.write_all(bytes)?;
            f.sync_all()?;
            list += &format!("{path}\n");
        }
        fs::write(tmp.join("paths"), format!("{}\n{list}", folder.display()))?;
        fs::rename(&tmp, &dest)?;
        Ok(name)
    }
}

// ---------------------------------------------------------------------------
// One pass

pub(super) struct Merger {
    folder: PathBuf,
    state: Option<State>,
    dry_run: bool,
    /// Size and time of each note when last recorded, to skip rereading.
    known: HashMap<String, (u64, Option<std::time::SystemTime>)>,
    _lock: Option<fs::File>,
}

fn outcome(path: &str, action: &str, reasons: &[String], copies: &[String]) -> Value {
    let mut v = json!({"path": path, "action": action});
    if !reasons.is_empty() {
        v["reasons"] = json!(reasons);
    }
    if !copies.is_empty() {
        v["copies"] = json!(copies);
    }
    v
}

impl Merger {
    /// Writes need this device to be the folder's merging device, and take
    /// a lock so local runs never overlap. A dry run reads only.
    pub(super) fn new(folder: &Path, state: Option<&Path>, dry_run: bool) -> Result<Self> {
        let folder = fs::canonicalize(folder)
            .with_context(|| format!("{} is not available", folder.display()))?;
        let dir = State::locate(&folder, state)?;
        State::check(&folder, &dir)?;
        if dry_run {
            let state = dir.is_dir().then_some(State { dir });
            return Ok(Self {
                folder,
                state,
                dry_run,
                known: HashMap::new(),
                _lock: None,
            });
        }
        ensure!(
            designated()?.contains(&folder.to_string_lossy().into_owned()),
            "this device is not the merging device for {}. Choose exactly one device and run \
             `heddly okf merger on` there, or use --dry-run to see what would happen",
            folder.display()
        );
        fs::create_dir_all(&dir)?;
        State::check(&folder, &dir)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("lock"))?;
        if let Err(e) = lock.try_lock() {
            anyhow::bail!("another merge is running for this folder ({e})");
        }
        Ok(Self {
            folder,
            state: Some(State { dir }),
            dry_run,
            known: HashMap::new(),
            _lock: Some(lock),
        })
    }

    /// Remember versions of notes as they arrive. They are later evidence
    /// of which side of a conflict changed a field.
    fn record(&mut self, notes: &[String]) -> usize {
        let Some(state) = &self.state else { return 0 };
        if self.dry_run {
            return 0;
        }
        let mut count = 0;
        for rel in notes {
            let path = self.folder.join(rel);
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let stamp = (meta.len(), meta.modified().ok());
            if self.known.get(rel) == Some(&stamp) {
                continue;
            }
            if let Ok(Some(bytes)) = regular(&path)
                && let Ok(text) = String::from_utf8(bytes)
                && state.record(rel, &text).is_ok()
            {
                count += 1;
                self.known.insert(rel.clone(), stamp);
            }
        }
        count
    }

    pub(super) fn pass(&mut self) -> Result<Value> {
        let found = walk(&self.folder);
        let recorded = self.record(&found.notes);
        let twins: HashMap<String, Vec<String>> = found
            .collisions
            .iter()
            .flat_map(|g| g.iter().map(move |p| (p.clone(), g.clone())))
            .collect();
        let mut results = vec![];
        for (rel, copies) in &found.groups {
            results.push(self.group(rel, copies, &twins));
        }
        Ok(json!({
            "folder": self.folder,
            "dry_run": self.dry_run,
            "results": results,
            "case_collisions": found.collisions,
            "unreadable": found.unreadable,
            "recorded": recorded,
        }))
    }

    fn group(&self, rel: &str, copies: &[String], twins: &HashMap<String, Vec<String>>) -> Value {
        let review = |why: Vec<String>| outcome(rel, "review", &why, copies);
        let path = self.folder.join(rel);
        if let Some(group) = twins.get(rel) {
            return review(vec![format!(
                "name differs only in case: {}",
                group.join(", ")
            )]);
        }
        if !plain_path(&self.folder, rel) {
            return review(vec!["inside a linked folder".into()]);
        }
        let original = match regular(&path) {
            Ok(Some(b)) => b,
            // Deleted on one device, edited on another. Restoring it would
            // undo a delete someone meant; keep the copy for a person.
            Ok(None) => return review(vec!["original missing".into()]),
            Err(e) => return review(vec![format!("original: {e}")]),
        };
        let mut files = vec![(rel.to_owned(), original.clone())];
        for c in copies {
            match regular(&self.folder.join(c)) {
                Ok(Some(b)) => files.push((c.clone(), b)),
                Ok(None) => return outcome(rel, "retry", &["a copy disappeared".into()], copies),
                Err(e) => return review(vec![format!("{c}: {e}")]),
            }
        }
        let sums: Vec<String> = files.iter().map(|(_, b)| digest(b)).collect();
        if self.dry_run {
            return self.plan(rel, &files, &sums, copies);
        }
        let Some(state) = &self.state else {
            return review(vec!["no merge state folder".into()]);
        };
        if let Err(e) = state.backup(&self.folder, rel, &files) {
            return review(vec![format!("backup failed, nothing changed: {e}")]);
        }
        // Copies that add nothing: identical to the original or to an
        // earlier copy. A copy matching an older version is not assumed to
        // be stale; it goes through the merge rules like any other edit.
        let mut kept: Vec<&str> = vec![&sums[0]];
        let mut distinct = vec![];
        let mut removed = vec![];
        for (i, (c, _)) in files.iter().enumerate().skip(1) {
            if kept.contains(&sums[i].as_str()) {
                if unchanged(&self.folder.join(c), &sums[i])
                    && fs::remove_file(self.folder.join(c)).is_ok()
                {
                    removed.push(c.clone());
                }
            } else {
                kept.push(&sums[i]);
                distinct.push(i);
            }
        }
        if distinct.is_empty() {
            return outcome(rel, "removed duplicates", &[], &removed);
        }
        let text = |b: &[u8]| String::from_utf8(b.to_vec()).ok();
        let (Some(orig_text), Some(copy_texts)) = (
            text(&original),
            distinct
                .iter()
                .map(|&i| text(&files[i].1))
                .collect::<Option<Vec<_>>>(),
        ) else {
            return review(vec!["not UTF-8 text".into()]);
        };
        let merged = match combine(rel, &orig_text, &copy_texts, &state.history(rel)) {
            Ok(m) => m,
            Err(why) => return review(why),
        };
        let merged_copies: Vec<String> = distinct.iter().map(|&i| files[i].0.clone()).collect();
        if merged != orig_text {
            stall();
            // Recheck the inputs to this merge; removed duplicates are gone.
            let mut inputs = std::iter::once(0).chain(distinct.iter().copied());
            if inputs.any(|i| !unchanged(&self.folder.join(&files[i].0), &sums[i])) {
                return outcome(rel, "retry", &["changed during merge".into()], copies);
            }
            if let Err(e) = replace(&path, &merged) {
                return review(vec![format!("write failed: {e}")]);
            }
            if fs::read(&path).ok().as_deref() != Some(merged.as_bytes()) {
                return review(vec!["merged note did not read back as written".into()]);
            }
        }
        let _ = state.record(rel, &merged);
        let mut left = vec![];
        for &i in &distinct {
            let c = &files[i].0;
            if unchanged(&self.folder.join(c), &sums[i])
                && fs::remove_file(self.folder.join(c)).is_ok()
            {
                removed.push(c.clone());
            } else {
                left.push(c.clone());
            }
        }
        if !left.is_empty() {
            return outcome(
                rel,
                "retry",
                &[format!("changed during merge: {}", left.join(", "))],
                &merged_copies,
            );
        }
        outcome(rel, "merged", &[], &removed)
    }

    /// What a write pass would do, without writing anything.
    fn plan(
        &self,
        rel: &str,
        files: &[(String, Vec<u8>)],
        sums: &[String],
        copies: &[String],
    ) -> Value {
        let mut kept = vec![sums[0].clone()];
        let mut distinct = vec![];
        let mut duplicates = vec![];
        for (i, (c, _)) in files.iter().enumerate().skip(1) {
            if kept.contains(&sums[i]) {
                duplicates.push(c.clone());
            } else {
                kept.push(sums[i].clone());
                distinct.push(i);
            }
        }
        if distinct.is_empty() {
            return outcome(rel, "would remove duplicates", &[], &duplicates);
        }
        let text = |b: &[u8]| String::from_utf8(b.to_vec()).ok();
        let history = self
            .state
            .as_ref()
            .map(|s| s.history(rel))
            .unwrap_or_default();
        let (Some(o), Some(cs)) = (
            text(&files[0].1),
            distinct
                .iter()
                .map(|&i| text(&files[i].1))
                .collect::<Option<Vec<_>>>(),
        ) else {
            return outcome(rel, "review", &["not UTF-8 text".into()], copies);
        };
        match combine(rel, &o, &cs, &history) {
            Ok(_) => outcome(rel, "would merge", &[], copies),
            Err(why) => outcome(rel, "review", &why, copies),
        }
    }
}

/// Tests only: pause before the final check, so a test can change a file.
fn stall() {
    if let Some(ms) = std::env::var("HEDDLY_OKF_TEST_MERGE_STALL_MS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// Replace a note with new text: a temporary file beside it, flushed, with
/// the same permissions, then renamed over it.
fn replace(path: &Path, text: &str) -> Result<()> {
    let dir = path.parent().context("no parent folder")?;
    let tmp = dir.join(format!(
        ".heddly-merge-{}.tmp",
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    ));
    let result = (|| -> Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        if let Ok(meta) = fs::metadata(path) {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::rename(&tmp, path)?;
        super::sync_dir(dir);
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(original: &str, copy: &str, history: &[&str]) -> Result<String, Vec<String>> {
        let h: Vec<String> = history.iter().map(|s| s.to_string()).collect();
        combine("n.md", original, &[copy.to_owned()], &h)
    }

    #[test]
    fn tags_from_both_sides_are_kept_in_each_layout() {
        let m = merged(
            "---\ntype: Note\ntitle: A\ntags:\n  - a\n  - b\n---\nBody\n",
            "---\ntype: Note\ntitle: A\ntags:\n  - a\n  - c\n---\nBody\n",
            &[],
        )
        .unwrap();
        assert_eq!(
            m,
            "---\ntype: Note\ntitle: A\ntags:\n  - a\n  - b\n  - c\n---\nBody\n"
        );
        // Heddly's own layout: quoted, and a comma inside a tag.
        let m = merged(
            "---\ntype: Note\ntitle: \"A\"\ntags: [\"a, b\", \"x\"]\n---\n",
            "---\ntype: Note\ntitle: \"A\"\ntags: [\"a, b\", \"Y\"]\n---\n",
            &[],
        )
        .unwrap();
        assert_eq!(
            m,
            "---\ntype: Note\ntitle: \"A\"\ntags: [\"a, b\", \"x\", \"Y\"]\n---\n"
        );
        // Same tag in another case is the same tag.
        let m = merged(
            "---\ntype: Note\ntags: [Work]\n---\n",
            "---\ntype: Note\ntags: [work, home]\n---\n",
            &[],
        )
        .unwrap();
        assert_eq!(m, "---\ntype: Note\ntags: [Work, home]\n---\n");
    }

    #[test]
    fn uncertain_cases_go_to_review() {
        let base = "---\ntype: Note\ntitle: A\ntags: [a]\n---\nBody\n";
        let cases = [
            ("---\ntype: Note\ntitle: A\ntags: [a]\n---\nOther\n", "body"),
            ("---\ntype: Note\ntitle: B\ntags: [a]\n---\nBody\n", "title"),
            (
                "---\ntype: Note\ntitle: A\nstatus: draft\ntags: [a]\n---\nOther\n",
                "status-with-other-change",
            ),
            (
                "---\ntype: Note\ntitle: A\nresource: x\ntags: [b]\n---\nBody\n",
                "resource-with-tag-change",
            ),
            (
                "---\ntype: Note\ntitle: A\ntags: a\n---\nBody\n",
                "single value",
            ),
            (
                "---\ntype: Note\ntitle: A\n# note\ntags: [a]\n---\nBody\n",
                "comment",
            ),
            (
                "---\r\ntype: Note\r\ntitle: A\r\ntags: [a]\r\n---\r\nBody\r\n",
                "CR",
            ),
            ("---\ntype: Note\ntitle: A\ntags: ['a']\n---\nBody\n", "tag"),
            (
                "---\ntype: Note\ntitle: A\ntags:\n  - a # c\n---\nBody\n",
                "tag",
            ),
            (
                "---\ntype: Note\ntitle: A\ntags: [a, null]\n---\nBody\n",
                "read differently",
            ),
            (
                "---\ntype: Note\ntitle: A\ntags: [a]\ntitle: B\n---\nBody\n",
                "duplicate",
            ),
            ("---\ntitle: A\ntags: [a]\n---\nBody\n", "not an OKF note"),
        ];
        for (copy, why) in cases {
            let err = merged(base, copy, &[]).expect_err(copy);
            assert!(err.iter().any(|e| e.contains(why)), "{copy:?}: {err:?}");
        }
    }

    #[test]
    fn recorded_versions_decide_which_side_changed_a_field() {
        let t0 = "---\ntype: Note\ntitle: Old\ntags: [a]\n---\n";
        let mac = "---\ntype: Note\ntitle: New\ntags: [a, b]\n---\n";
        let xps = "---\ntype: Note\ntitle: Old\ntags: [a, c]\n---\n";
        // The merger saw t0 and then the Mac's version; never as a base.
        let m = merged(mac, xps, &[t0, mac]).unwrap();
        assert_eq!(m, "---\ntype: Note\ntitle: New\ntags: [a, b, c]\n---\n");
        let m = merged(xps, mac, &[t0, mac]).unwrap();
        assert_eq!(m, "---\ntype: Note\ntitle: New\ntags: [a, c, b]\n---\n");
        // Without history nobody knows which title is new.
        assert!(merged(mac, xps, &[]).is_err());
        // One side changed the title and back again: its copy equals an old
        // version. That must not make the other side's title look old.
        let mid = "---\ntype: Note\ntitle: New\ntags: [a]\n---\n";
        assert!(merged(mac, t0, &[t0, mid, mac]).is_err());
        assert!(merged(t0, mac, &[t0, mid, mac, t0]).is_err());
        // A damaged history entry is ignored, not trusted.
        assert!(merged(mac, xps, &["not a note"]).is_err());
    }

    #[test]
    fn an_added_field_and_an_unknown_field_survive() {
        let t0 = "---\ntype: Note\ntitle: A\n---\n";
        let a = "---\ntype: Note\ntitle: A\nx-custom: {k: 1}\n---\n";
        let b = "---\ntype: Note\ntitle: A\ndescription: |\n  two\n  lines\ntags:\n- t\n---\n";
        let m = merged(a, b, &[t0]).unwrap();
        assert_eq!(
            m,
            "---\ntype: Note\ntitle: A\nx-custom: {k: 1}\ndescription: |\n  two\n  lines\ntags:\n- t\n---\n"
        );
    }
}
