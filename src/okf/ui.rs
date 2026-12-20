//! The notes folder for Heddly's graphical pickers and terminal menu.
//!
//! Every picker speaks the same line-based protocol to `heddly overlay` or
//! `heddly desktop`, so the rules live here once:
//!
//! - Every reply names the folder it describes. A picker that sees a
//!   different folder than it asked about drops what it showed, so results
//!   from one collection never appear in another.
//! - Rows are identified by path. Pickers keep the selection by id, and
//!   opening names the folder and the id, so a reordered list never opens a
//!   different note, and a switched folder never opens a stale one.
//! - Rows carry titles, paths, types and labels, never note text.
//! - Folder access is bounded, so a slow or stalled folder can't freeze a
//!   window. The last good reading is shown instead, marked as such.
use super::{AddSpec, Entry, State, View, bounded, now, selected, syncthing};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

/// How long a picker waits for the folder before showing the last view.
pub const LIMIT: u64 = 5;
/// How long a Syncthing reading stays fresh.
const SYNC_FRESH: u64 = 15;

/// One line of detail for a note: where it is and what to check before
/// relying on it. Never the note's text.
pub fn detail(e: &Entry) -> String {
    let mut parts = vec![e.concept.path.clone()];
    if let Some(kind) = Some(&e.concept.kind).filter(|k| k.as_str() != "Note") {
        parts.push(kind.clone());
    }
    match e.lifecycle.as_str() {
        "stable" => {}
        "draft" | "deprecated" => parts.push(e.lifecycle.clone()),
        // Unknown statuses are shown as written, never as stable.
        raw => parts.push(format!("status: {raw}")),
    }
    for label in &e.labels {
        parts.push(
            match *label {
                "incomplete" => "incomplete, showing last good version",
                "conflict-copy" => "conflicting copy",
                "has-conflict-copies" => "has conflicting copies",
                "stale-after-malformed" => "unreadable review date",
                "overdue" => "overdue for review",
                "replacement-missing" => "replacement missing",
                "replacement-circular" => "replacements loop",
                "replacement-outside" => "replacement outside folder",
                "replacement-external" => "replacement elsewhere",
                "replacement-not-current" => "replacement not current",
                "pending-review" => "pending review",
                "unknown-status" => "not current",
                "replacement-pending-review" => "replacement is a draft pending review",
                l => l,
            }
            .to_owned(),
        );
    }
    if let Some(r) = &e.replacement {
        parts.push(format!("replaced by {r}"));
    }
    parts.join(" · ")
}

fn attention(e: &Entry) -> bool {
    e.lifecycle != "stable" || !e.labels.is_empty()
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// List notes. `folder` is the folder the picker is showing, if any.
    Notes {
        folder: Option<String>,
        #[serde(default)]
        text: String,
        #[serde(default)]
        tags: Vec<String>,
        /// A note whose delivery to sync peers the picker is following.
        #[serde(default)]
        watch: Option<String>,
    },
    NotesFolder {
        path: String,
    },
    NotesOpen {
        folder: String,
        id: String,
    },
    NotesReview {
        folder: String,
    },
    NotesAdd {
        folder: String,
        title: String,
        #[serde(default)]
        tags: Vec<String>,
        #[serde(default)]
        text: Option<String>,
        /// A note this is a proposal about. Makes it a draft.
        #[serde(default)]
        source: Option<String>,
        #[serde(default)]
        draft: bool,
    },
}

#[derive(Default)]
pub struct Notes {
    /// Syncthing's last reading, per folder.
    sync: Option<(PathBuf, Instant, Line)>,
}

impl Notes {
    pub fn handle(&mut self, request: Request) -> Result<Value> {
        match request {
            Request::Notes {
                folder,
                text,
                tags,
                watch,
            } => self.list(folder.as_deref(), &text, &tags, watch.as_deref()),
            Request::NotesFolder { path } => {
                let folder = crate::interactive::local_path(path)?;
                let check = folder.clone();
                let available = bounded(LIMIT, move || Ok(check.is_dir()))
                    .context("the folder did not answer; it was not chosen")??;
                ensure!(available, "{} is not an available folder", folder.display());
                super::select(Some(&folder))?;
                self.sync = None;
                self.list(None, "", &[], None)
            }
            Request::NotesOpen { folder, id } => {
                let root = current(&folder)?;
                let view = View::open(&root, None)?;
                ensure!(
                    view.entries(now())?.iter().any(|e| e.concept.path == id),
                    "{id} is not a note in this folder any more"
                );
                let path = root.join(&id);
                let check = path.clone();
                let present = bounded(LIMIT, move || Ok(check.is_file()))
                    .context("the folder did not answer")??;
                ensure!(present, "{id} is not available right now");
                crate::interactive::open_path(&path.to_string_lossy())?;
                Ok(json!({"done": true}))
            }
            Request::NotesReview { folder } => {
                let root = current(&folder)?;
                let (view, state) = refresh(&root)?;
                let review = view.review(now())?;
                let status = self.status(&root, state, &view, &review)?;
                Ok(
                    json!({"folder": root, "state": state, "review": rows_for(&review),
                    "status": status}),
                )
            }
            Request::NotesAdd {
                folder,
                title,
                tags,
                text,
                source,
                draft,
            } => {
                let root = current(&folder)?;
                let proposal = draft || source.is_some();
                // Inbox and Proposals are conventions: used when present.
                let conventional = if proposal { "Proposals" } else { "Inbox" };
                let dir = root.join(conventional);
                let into = bounded(LIMIT, move || Ok(dir.is_dir()))
                    .and_then(Result::ok)
                    .unwrap_or(false)
                    .then(|| conventional.to_owned());
                let mut out = super::add(
                    &root,
                    &AddSpec {
                        title,
                        tags,
                        text,
                        into,
                        draft: proposal,
                        sources: source.into_iter().collect(),
                        ..Default::default()
                    },
                    LIMIT,
                )?;
                if out["saved"] == "local" {
                    let path = out["path"].as_str().unwrap_or_default().to_owned();
                    out["delivery"] = json!(delivery(&root, &path));
                }
                out["folder"] = json!(root);
                out["added"] = json!(true);
                Ok(out)
            }
        }
    }

    fn list(
        &mut self,
        asked: Option<&str>,
        text: &str,
        tags: &[String],
        watch: Option<&str>,
    ) -> Result<Value> {
        let Some(root) = selected()? else {
            return Ok(json!({
                "notes": true, "folder": null, "rows": [], "tags": [],
                "summary": "Choose a notes folder: paste or type its path."
            }));
        };
        let changed = asked.is_some_and(|a| Path::new(a) != root);
        // A switched folder starts from no filter at all.
        let (text, tags) = if changed { ("", &[][..]) } else { (text, tags) };
        let (view, state) = refresh(&root)?;
        let entries = view.find(tags, false, super::Only::All, 500, now())?;
        let total = view.entries(now())?.len();
        // Title or path only: typing never matches a tag by accident.
        let index = super::index(entries.iter().map(|e| &e.concept));
        let shown: std::collections::HashSet<&str> = index
            .search_names(text.trim(), &[], false)
            .into_iter()
            .collect();
        let rows: Vec<Value> = entries
            .iter()
            .filter(|e| shown.contains(e.concept.path.as_str()))
            .map(|e| {
                json!({
                    "id": e.concept.path, "name": e.concept.title, "detail": detail(e),
                    "type": e.concept.kind, "lifecycle": e.lifecycle, "labels": e.labels,
                    "attention": attention(e),
                })
            })
            .collect();
        let vocabulary: Vec<Value> = view
            .tags()?
            .into_iter()
            .filter_map(|t| t["tag"].as_str().map(|s| json!(s)))
            .collect();
        let review = view.review(now())?;
        let status = self.status(&root, state, &view, &review)?;
        let counts = format!("{} · {} of {total} notes", root.display(), rows.len());
        // Older pickers show only `summary`: keep every part in it.
        let summary = std::iter::once(counts.clone())
            .chain(
                status["lines"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|l| l["text"].as_str().map(str::to_owned)),
            )
            .collect::<Vec<_>>()
            .join(" · ");
        let mut out = json!({
            "notes": true, "folder": root, "changed": changed, "state": state,
            "rows": rows, "tags": vocabulary, "review": status["review"], "summary": summary,
            "counts": counts, "status": status,
        });
        if let Some(id) = watch.filter(|_| !changed) {
            out["delivery"] = json!({"id": id, "text": delivery(&root, id)});
        }
        Ok(out)
    }

    /// What a picker shows about the folder, in three short lines: this
    /// device's reading, other devices as far as Syncthing can prove, and
    /// what waits for a person. Each line has a level: ok, attention or
    /// problem. Nothing here changes a note.
    fn status(&mut self, root: &Path, state: &str, view: &View, review: &Value) -> Result<Value> {
        let local = local_line(state, view.checked()?, now());
        let sync = self.sync(root);
        let attention = review_line(review);
        let lines: Vec<&Line> = [Some(&local), Some(&sync), attention.as_ref()]
            .into_iter()
            .flatten()
            .collect();
        let level = lines.iter().map(|l| l.level).max().unwrap_or(Level::Ok);
        let count = |key: &str| review[key].as_array().map_or(0, Vec::len);
        let conflicts = review["conflicts"].as_array().cloned().unwrap_or_default();
        Ok(json!({
            "level": level.name(),
            "lines": lines.iter().map(|l| json!({"kind": l.kind, "level": l.level.name(), "text": l.text})).collect::<Vec<_>>(),
            "review": rows_for(review).len(),
            "conflicts": conflicts.iter().map(|c| c["copies"].as_array().map_or(0, Vec::len)).sum::<usize>(),
            "missing_originals": conflicts.iter().filter(|c| c["missing"] == true).count(),
            "case_collisions": count("case_collisions"),
            "checked": view.checked()?,
        }))
    }

    /// Other devices, from Syncthing's own reports. Read at most every few
    /// seconds.
    fn sync(&mut self, root: &Path) -> Line {
        if let Some((folder, at, line)) = &self.sync
            && folder == root
            && at.elapsed().as_secs() < SYNC_FRESH
        {
            return line.clone();
        }
        let folder = root.to_owned();
        let line = match bounded(3, move || Ok(syncthing::status(&folder, None))) {
            Some(Ok(s)) => sync_line(&s),
            _ => Line::new(
                "sync",
                Level::Attention,
                "Other devices: unknown, Syncthing did not answer",
            ),
        };
        self.sync = Some((root.to_owned(), Instant::now(), line.clone()));
        line
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Level {
    Ok,
    Attention,
    Problem,
}

impl Level {
    fn name(self) -> &'static str {
        match self {
            Level::Ok => "ok",
            Level::Attention => "attention",
            Level::Problem => "problem",
        }
    }
}

#[derive(Clone, Debug)]
struct Line {
    kind: &'static str,
    level: Level,
    text: String,
}

impl Line {
    fn new(kind: &'static str, level: Level, text: impl Into<String>) -> Self {
        Line {
            kind,
            level,
            text: text.into(),
        }
    }
}

fn ago(seconds: i64) -> String {
    match seconds.max(0) {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 2 * 86400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86400),
    }
}

/// This device's own reading of the folder.
fn local_line(state: &str, checked: Option<i64>, now: i64) -> Line {
    let when = checked.map_or("never read in full".to_owned(), |t| {
        format!("last read {}", ago(now - t))
    });
    match state {
        "online" => Line::new(
            "local",
            Level::Ok,
            format!(
                "This device: folder read {}",
                ago(now - checked.unwrap_or(now))
            ),
        ),
        "partial" => Line::new(
            "local",
            Level::Attention,
            format!("This device: some subfolders unreadable · {when}"),
        ),
        "stalled" => Line::new(
            "local",
            Level::Problem,
            format!("This device: folder not answering, showing the last reading · {when}"),
        ),
        _ => Line::new(
            "local",
            Level::Problem,
            format!("This device: folder offline, showing the last reading · {when}"),
        ),
    }
}

/// Other devices. Only a connected device that reports having everything
/// counts as up to date; anything else is unknown or still arriving, never
/// delivered.
fn sync_line(s: &Value) -> Line {
    match (s["provider"].as_str(), s["syncthing"].as_str()) {
        (Some("syncthing"), _) => {}
        (Some("local-only"), Some("running")) => {
            return Line::new(
                "sync",
                Level::Ok,
                "Other devices: none, Syncthing doesn't share this folder",
            );
        }
        (Some("local-only"), _) => {
            return Line::new(
                "sync",
                Level::Ok,
                "Other devices: none seen, Syncthing isn't set up here",
            );
        }
        _ => {
            return Line::new(
                "sync",
                Level::Attention,
                "Other devices: unknown, Heddly can't read Syncthing here",
            );
        }
    }
    if s["paused"] == true {
        return Line::new(
            "sync",
            Level::Problem,
            "Other devices: Syncthing has this folder paused, nothing is sent",
        );
    }
    let devices = s["devices"].as_array().cloned().unwrap_or_default();
    if devices.is_empty() {
        return Line::new(
            "sync",
            Level::Ok,
            "Other devices: none share this folder yet",
        );
    }
    let mut parts = vec![];
    let current = devices
        .iter()
        .filter(|d| {
            d["connected"] == true
                && d["remote_state"] == "valid"
                && d["completion"].as_f64() == Some(100.0)
        })
        .count();
    let catching = devices.iter().filter(|d| d["connected"] == true).count() - current;
    let away = devices.len() - current - catching;
    if current > 0 {
        parts.push(format!("{current} confirmed up to date"));
    }
    if catching > 0 {
        parts.push(format!("{catching} still receiving"));
    }
    if away > 0 {
        parts.push(format!("{away} not connected, unknown"));
    }
    let mut text = format!("Other devices: {}", parts.join(", "));
    let errors = s["errors"].as_i64().unwrap_or(0);
    if errors > 0 {
        text += &format!(" · Syncthing reports {errors} errors");
    }
    if s["watcher"] == false {
        text += " · watching for changes is off";
    }
    let level = if errors > 0 {
        Level::Problem
    } else if current == 0 || s["watcher"] == false {
        Level::Attention
    } else {
        Level::Ok
    };
    Line::new("sync", level, text)
}

/// What waits for a person, or nothing.
fn review_line(review: &Value) -> Option<Line> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let conflicts = list(&review["conflicts"]);
    let copies: usize = conflicts
        .iter()
        .map(|c| c["copies"].as_array().map_or(0, Vec::len))
        .sum();
    let missing = conflicts.iter().filter(|c| c["missing"] == true).count();
    let clashes = list(&review["case_collisions"]).len();
    let total = rows_for(review).len();
    if total == 0 {
        return None;
    }
    let mut parts = vec![];
    if copies > 0 {
        let mut p = format!(
            "{copies} conflicting {}",
            if copies == 1 { "copy" } else { "copies" }
        );
        if missing > 0 {
            p += &format!(" ({missing} with the original missing)");
        }
        parts.push(p);
    }
    if clashes > 0 {
        parts.push(format!(
            "{clashes} {} differing only in case",
            if clashes == 1 { "name" } else { "names" }
        ));
    }
    let rest = total
        - conflicts
            .iter()
            .map(|c| c["copies"].as_array().map_or(0, Vec::len) + usize::from(c["missing"] != true))
            .sum::<usize>()
        - clashes;
    if rest > 0 {
        parts.push(format!("{rest} other"));
    }
    let level = if copies > 0 || clashes > 0 {
        Level::Problem
    } else {
        Level::Attention
    };
    Some(Line::new(
        "review",
        level,
        format!("To review: {} · open Review to decide", parts.join(", ")),
    ))
}

/// The chosen folder, if it is the one the picker is showing.
fn current(folder: &str) -> Result<PathBuf> {
    let root = selected()?.context("choose a notes folder first")?;
    ensure!(
        Path::new(folder) == root,
        "The notes folder changed to {}. Showing it now.",
        root.display()
    );
    Ok(root)
}

/// Reread the folder, waiting at most [`LIMIT`] seconds.
fn refresh(root: &Path) -> Result<(View, &'static str)> {
    let view = View::open(root, None)?;
    let folder = root.to_owned();
    let state = match bounded(LIMIT, move || View::open(&folder, None)?.scan()) {
        Some(r) => match r?.state {
            State::Online => "online",
            State::Partial => "partial",
            State::Offline => "offline",
        },
        None => {
            view.stalled(Some(format!("the folder did not answer within {LIMIT} s")))?;
            "stalled"
        }
    };
    Ok((view, state))
}

/// Saved here; delivered to sync peers?
fn delivery(root: &Path, path: &str) -> String {
    let (folder, path) = (root.to_owned(), path.to_owned());
    match bounded(3, move || Ok(syncthing::delivery(&folder, &path, None))) {
        Some(Ok(d)) => match d["delivery"].as_str() {
            Some("local-only") => "saved on this device · no sync peers".into(),
            Some("unknown") => {
                "saved on this device · delivery unknown, Syncthing can't be read".into()
            }
            Some("delivered") => "saved on this device · delivered to every peer".into(),
            Some("partial") => "saved on this device · delivered to some peers".into(),
            _ if d["saved"] == "missing" => "not found on this device".into(),
            _ => "saved on this device · waiting for peers".into(),
        },
        _ => "saved on this device · delivery unknown".into(),
    }
}

/// What needs a person's attention, one row per item. Rows with an id open
/// that note.
fn rows_for(r: &Value) -> Vec<Value> {
    let mut rows = vec![];
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    for c in list(&r["conflicts"]) {
        let original = c["original"].as_str().unwrap_or_default();
        for copy in list(&c["copies"]) {
            let copy = copy.as_str().unwrap_or_default();
            rows.push(json!({"id": copy, "name": format!("Conflicting copy: {copy}"),
                "detail": if c["missing"] == true { format!("original {original} is missing · both kept") }
                          else { format!("of {original} · both kept, choose by hand") }}));
        }
        if c["missing"] != true {
            rows.push(
                json!({"id": original, "name": format!("Has conflicting copies: {original}"),
                "detail": "compare with the copies above"}),
            );
        }
    }
    for p in list(&r["replacements"]) {
        let path = p["path"].as_str().unwrap_or_default();
        let problem = p["problem"].as_str().unwrap_or_default();
        rows.push(
            json!({"id": path, "name": format!("Broken replacement: {path}"),
            "detail": format!("{} · superseded_by: {}", problem.replace('-', " "),
                p["superseded_by"].as_str().unwrap_or("?"))}),
        );
    }
    for o in list(&r["overdue"]) {
        let path = o["path"].as_str().unwrap_or_default();
        rows.push(json!({"id": path, "name": format!("Overdue: {path}"),
            "detail": if o["malformed"] == true { "review date can't be read".to_owned() }
                      else { format!("stale after {}", o["stale_after"].as_str().unwrap_or("?")) }}));
    }
    for d in list(&r["drafts"]) {
        let path = d.as_str().unwrap_or_default();
        rows.push(json!({"id": path, "name": format!("Draft: {path}"), "detail": "pending review · not ready for use until a person approves it"}));
    }
    for p in list(&r["pending_replacements"]) {
        let path = p["path"].as_str().unwrap_or_default();
        rows.push(json!({"id": path, "name": format!("Replacement pending review: {path}"),
            "detail": format!("replaced by the draft {} · review the draft; nothing is approved automatically",
                p["replacement"].as_str().unwrap_or("?"))}));
    }
    for d in list(&r["other_status"]) {
        let path = d["path"].as_str().unwrap_or_default();
        rows.push(
            json!({"id": path, "name": format!("Unknown status: {path}"),
            "detail": format!("status: {} · not current", d["status"].as_str().unwrap_or("?"))}),
        );
    }
    for group in list(&r["case_collisions"]) {
        let names: Vec<&str> = group
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if let Some(first) = names.first() {
            rows.push(json!({"id": first, "name": format!("Names differ only in case: {}", names.join(", ")),
                "detail": "a Mac keeps only one; rename or remove one"}));
        }
    }
    for i in list(&r["incomplete"]) {
        let path = i["path"].as_str().unwrap_or_default();
        rows.push(json!({"id": path, "name": format!("Incomplete: {path}"),
            "detail": i["problem"].as_str().unwrap_or("could not be read fully")}));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_device_says_how_fresh_its_reading_is() {
        assert_eq!(
            local_line("online", Some(100), 130).text,
            "This device: folder read just now"
        );
        assert_eq!(local_line("online", Some(100), 130).level, Level::Ok);
        let off = local_line("offline", Some(0), 7200);
        assert_eq!(off.level, Level::Problem);
        assert!(
            off.text.contains("offline") && off.text.contains("last read 2 h ago"),
            "{}",
            off.text
        );
        assert!(
            local_line("stalled", None, 5)
                .text
                .contains("never read in full")
        );
        assert_eq!(local_line("partial", Some(0), 300).level, Level::Attention);
    }

    #[test]
    fn other_devices_are_confirmed_only_by_their_own_reports() {
        let peer = |connected: bool, completion: f64, state: &str| json!({"connected": connected, "completion": completion, "remote_state": state});
        let st = |devices: Vec<Value>| {
            json!({"provider": "syncthing", "syncthing": "running", "paused": false, "watcher": true,
                   "errors": 0, "devices": devices})
        };
        let line = sync_line(&st(vec![
            peer(true, 100.0, "valid"),
            peer(false, 100.0, "valid"),
            peer(true, 40.0, "valid"),
        ]));
        assert_eq!(
            line.text,
            "Other devices: 1 confirmed up to date, 1 still receiving, 1 not connected, unknown"
        );
        assert_eq!(line.level, Level::Ok);
        // An old 100% from a device that isn't connected proves nothing.
        let line = sync_line(&st(vec![peer(false, 100.0, "valid")]));
        assert_eq!(line.text, "Other devices: 1 not connected, unknown");
        assert_eq!(line.level, Level::Attention);
        // Connected, but its index isn't known yet.
        assert!(
            sync_line(&st(vec![peer(true, 100.0, "unknown")]))
                .text
                .contains("still receiving")
        );
        let unknown = sync_line(&json!({"provider": "unknown", "syncthing": "unavailable"}));
        assert!(
            unknown.text.contains("unknown") && unknown.level == Level::Attention,
            "{}",
            unknown.text
        );
        let none = sync_line(&json!({"provider": "local-only", "syncthing": "not-configured"}));
        assert!(none.text.contains("isn't set up"), "{}", none.text);
        let mut paused = st(vec![peer(true, 100.0, "valid")]);
        paused["paused"] = json!(true);
        assert_eq!(sync_line(&paused).level, Level::Problem);
    }

    #[test]
    fn review_rows_tell_a_draft_replacement_from_a_broken_one() {
        let rows = rows_for(&json!({
            "replacements": [{"path": "gone.md", "superseded_by": "missing.md", "problem": "replacement-missing"}],
            "pending_replacements": [{"path": "old-time.md", "replacement": "proposal.md"}],
            "drafts": ["proposal.md"],
            "other_status": [{"path": "archived.md", "status": "archived"}],
        }));
        let row = |name: &str| {
            rows.iter()
                .find(|r| r["name"] == name)
                .unwrap_or_else(|| panic!("{name}: {rows:?}"))
        };
        assert_eq!(
            row("Broken replacement: gone.md")["detail"],
            "replacement missing · superseded_by: missing.md"
        );
        assert_eq!(
            row("Replacement pending review: old-time.md")["detail"],
            "replaced by the draft proposal.md · review the draft; nothing is approved automatically"
        );
        assert!(
            row("Draft: proposal.md")["detail"]
                .as_str()
                .unwrap()
                .starts_with("pending review")
        );
        assert_eq!(
            row("Unknown status: archived.md")["detail"],
            "status: archived · not current"
        );
    }

    #[test]
    fn the_review_line_counts_conflicts_missing_originals_and_case_clashes() {
        assert!(review_line(&json!({})).is_none());
        let review = json!({
            "conflicts": [
                {"original": "a.md", "copies": ["a.sync-conflict-1.md", "a.sync-conflict-2.md"]},
                {"original": "gone.md", "missing": true, "copies": ["gone.sync-conflict-1.md"]},
            ],
            "case_collisions": [["Card.md", "card.md"]],
            "drafts": ["d.md"],
        });
        let line = review_line(&review).unwrap();
        assert_eq!(
            line.text,
            "To review: 3 conflicting copies (1 with the original missing), 1 name differing only in case, 1 other · open Review to decide"
        );
        assert_eq!(line.level, Level::Problem);
        let line = review_line(&json!({"drafts": ["d.md"]})).unwrap();
        assert_eq!(line.text, "To review: 1 other · open Review to decide");
        assert_eq!(line.level, Level::Attention);
    }
}
