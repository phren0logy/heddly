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
    if e.lifecycle != "stable" {
        parts.push(e.lifecycle.clone());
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
    sync: Option<(PathBuf, Instant, String)>,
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
                Ok(json!({"folder": root, "state": state, "review": review_rows(&view)?}))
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
        let entries = view.find(tags, false, false, 500, now())?;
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
        let review = review_rows(&view)?.len();
        let mut summary = format!("{} · {} of {total} notes", root.display(), rows.len());
        match state {
            "online" => {}
            "partial" => summary += " · some subfolders unreadable",
            "stalled" => summary += " · folder not answering, showing last view",
            _ => summary += " · folder offline, showing last view",
        }
        if review > 0 {
            summary += &format!(" · {review} to review");
        }
        summary += &format!(" · {}", self.sync_line(&root));
        let mut out = json!({
            "notes": true, "folder": root, "changed": changed, "state": state,
            "rows": rows, "tags": vocabulary, "review": review, "summary": summary,
        });
        if let Some(id) = watch.filter(|_| !changed) {
            out["delivery"] = json!({"id": id, "text": delivery(&root, id)});
        }
        Ok(out)
    }

    /// One short line: local only, or Syncthing and how many peers are
    /// connected. Read at most every few seconds.
    fn sync_line(&mut self, root: &Path) -> String {
        if let Some((folder, at, line)) = &self.sync
            && folder == root
            && at.elapsed().as_secs() < SYNC_FRESH
        {
            return line.clone();
        }
        let folder = root.to_owned();
        let line = match bounded(3, move || Ok(syncthing::status(&folder, None))) {
            Some(Ok(s)) if s["provider"] == "syncthing" => {
                let devices = s["devices"].as_array().cloned().unwrap_or_default();
                let up = devices.iter().filter(|d| d["connected"] == true).count();
                let mut line = format!("Syncthing: {up} of {} devices connected", devices.len());
                if s["watcher"] == false {
                    line += ", watching for changes is off";
                }
                if s["paused"] == true {
                    line += ", paused";
                }
                line
            }
            Some(Ok(_)) => "local only".into(),
            _ => "sync status unknown".into(),
        };
        self.sync = Some((root.to_owned(), Instant::now(), line.clone()));
        line
    }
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
pub fn review_rows(view: &View) -> Result<Vec<Value>> {
    let r = view.review(now())?;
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
        rows.push(json!({"id": path, "name": format!("Draft: {path}"), "detail": "a proposal, not current"}));
    }
    for d in list(&r["other_status"]) {
        let path = d.as_str().unwrap_or_default();
        rows.push(json!({"id": path, "name": format!("Unknown status: {path}"), "detail": "treated as not current"}));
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
    Ok(rows)
}
