//! A tag view over an ordinary folder of Open Knowledge Format (OKF) v0.3
//! notes. The folder is the source of truth. The view is a cache in the user's
//! cache directory: delete it and the next scan rebuilds it.
//!
//! Safety rules:
//! - Reading never changes the folder.
//! - Writing only creates new files. It stages a copy under a dot folder,
//!   checks it, and publishes it with a hard link, which fails instead of
//!   replacing an existing file. Existing notes are never rewritten.
//! - Tags, front matter and note text grant nothing. They are only shown.
//! - A missing or unreachable folder is offline. The view keeps its last
//!   contents and never forgets notes it could not see.
use crate::store::label;
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use yaml_rust2::{Yaml, YamlLoader};

pub mod browse;
mod capture;
mod merge;
mod review;
pub mod syncthing;
pub mod ui;
pub use review::Entry;
use syncthing::merge;

/// The OKF version this view was written against.
pub const OKF_VERSION: &str = "0.3";
/// Front matter larger than this is not read. Notes are small; this bounds
/// the work one odd file can cause.
const HEAD_LIMIT: u64 = 256 * 1024;
const STAGING: &str = ".heddly-staging";
/// Bump when the cached fields change; an older view is rebuilt.
const VIEW_SCHEMA: &str = "2";

#[derive(clap::Args)]
pub struct Options {
    /// The notes folder. Defaults to the one chosen with `heddly okf use`.
    #[arg(long, short = 'f', global = true)]
    folder: Option<PathBuf>,
    /// Keep the view here instead of the user's cache directory.
    #[arg(long, global = true)]
    view: Option<PathBuf>,
    /// Seconds to wait for the folder. A network folder can stall; after
    /// this, results come from the view and the folder counts as offline.
    #[arg(long, global = true, default_value_t = 20, value_parser = clap::value_parser!(u64).range(1..=600))]
    timeout: u64,
    /// Syncthing's configuration folder, when it is not in the usual place.
    #[arg(long, global = true)]
    syncthing_home: Option<PathBuf>,
    #[command(subcommand)]
    action: Action,
}

/// Run folder work on its own thread, and give up waiting after `secs`.
/// `None` means the folder didn't answer in time. The work may still finish
/// or stay stuck; nothing here depends on it.
fn bounded<T: Send + 'static>(
    secs: u64,
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Option<Result<T>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx.recv_timeout(std::time::Duration::from_secs(secs)).ok()
}

#[derive(clap::Subcommand)]
enum Action {
    /// Choose the notes folder the other commands use. Without FOLDER, show
    /// the current choice.
    Use {
        folder: Option<PathBuf>,
        /// Forget the current choice.
        #[arg(long, conflicts_with = "folder")]
        clear: bool,
    },
    /// Read the folder and refresh the view. Prints what was found and skipped.
    Scan {
        /// Throw the view away and build it again from the files.
        #[arg(long)]
        rebuild: bool,
    },
    /// List notes with all of these tags (all notes without tags). Includes
    /// sub-tags unless --exact.
    Find {
        tags: Vec<String>,
        #[arg(long)]
        exact: bool,
        /// Only current notes (OKF 5.4): stable, and drafts labelled
        /// pending-review. Retired notes lead to their replacement.
        #[arg(long, conflicts_with = "stable")]
        current: bool,
        /// Only notes ready for use: stable, or with no status.
        #[arg(long)]
        stable: bool,
        /// Use the view as it is, without reading the folder.
        #[arg(long)]
        cached: bool,
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u16).range(1..=500))]
        limit: u16,
    },
    /// List tags and how many notes use each.
    Tags {
        #[arg(long)]
        cached: bool,
    },
    /// List what needs a person's judgment: conflicting copies, broken or
    /// circular replacements, overdue reviews, drafts and unreadable files.
    /// Never changes anything.
    Review {
        #[arg(long)]
        cached: bool,
    },
    /// Keep the view current and print one JSON line per change, until stopped.
    Watch {
        /// Seconds between checks of the folder.
        #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u64).range(1..=3600))]
        interval: u64,
    },
    /// How the folder is synced: local only, or Syncthing and its devices.
    Status,
    /// Whether a saved note has reached the other Syncthing devices.
    Delivery { path: String },
    /// Merge sync conflict copies where that is clearly safe, and list the
    /// rest for a person. Writes only on the folder's merging device (see
    /// `merger`); anywhere else, use --dry-run to see what would happen.
    Merge {
        /// Report what would happen. Writes nothing, not even history.
        #[arg(long)]
        dry_run: bool,
        /// Keep merging until stopped, one JSON line per pass that did something.
        #[arg(long, conflicts_with = "dry_run")]
        watch: bool,
        /// Seconds between passes with --watch.
        #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u64).range(1..=3600))]
        interval: u64,
        /// Keep history, backups and the lock here. Must be outside the folder.
        #[arg(long)]
        state: Option<PathBuf>,
    },
    /// Make this device the one that merges conflict copies for the folder
    /// (on), stop (off), or show the setting. Stored on this device only.
    Merger {
        #[arg(value_parser = ["on", "off"])]
        set: Option<String>,
    },
    /// Create a new note. Never replaces an existing file.
    Add {
        #[arg(long)]
        title: String,
        /// The URL or in-folder path this note is a card for.
        #[arg(long)]
        resource: Option<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        /// Note text. Without it the note has front matter only.
        #[arg(long)]
        text: Option<String>,
        /// A subfolder of the folder to create the note in.
        #[arg(long)]
        into: Option<String>,
        /// Save as a proposal: `status: draft`, for a person to review.
        #[arg(long)]
        draft: bool,
        /// A note (path from the folder root) or URL the proposal came from.
        /// Repeatable; implies --draft.
        #[arg(long = "source")]
        sources: Vec<String>,
        /// Make a separate note even if the same add is still unconfirmed.
        /// Without it, repeating an unconfirmed add retries it.
        #[arg(long)]
        new: bool,
    },
}

/// Where the chosen notes folder is remembered.
fn selection_file() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("HEDDLY_OKF_CONFIG").map(PathBuf::from) {
        ensure!(
            path.is_absolute(),
            "HEDDLY_OKF_CONFIG must be an absolute path"
        );
        return Ok(path);
    }
    let env = |k: &str| {
        std::env::var_os(k)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    #[cfg(windows)]
    let dir = env("LOCALAPPDATA").map(|p| p.join("Heddly"));
    #[cfg(target_os = "macos")]
    let dir = env("HOME").map(|p| p.join("Library/Application Support/Heddly"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let dir = env("XDG_DATA_HOME")
        .or_else(|| env("HOME").map(|h| h.join(".local/share")))
        .map(|p| p.join("heddly"));
    Ok(dir
        .context("no data folder; set HEDDLY_OKF_CONFIG")?
        .join("okf.json"))
}

/// The chosen notes folder, if any.
pub fn selected() -> Result<Option<PathBuf>> {
    match fs::read(selection_file()?) {
        Ok(bytes) => {
            let v: serde_json::Value =
                serde_json::from_slice(&bytes).context("unreadable okf.json")?;
            Ok(v["folder"].as_str().map(PathBuf::from))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Remember `folder` as the notes folder, or forget the choice.
pub fn select(folder: Option<&Path>) -> Result<()> {
    let file = selection_file()?;
    let Some(folder) = folder else {
        return match fs::remove_file(&file) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    };
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    // Heddly's own settings file: write a temporary copy, then rename.
    let tmp = file.with_extension(format!("json.{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_vec(&json!({"folder": folder}))?)?;
    fs::rename(&tmp, &file)?;
    Ok(())
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl Options {
    fn folder(&self) -> Result<PathBuf> {
        let folder = match &self.folder {
            Some(folder) => folder.clone(),
            None => selected()?.context("choose a notes folder first: heddly okf use FOLDER")?,
        };
        Ok(std::path::absolute(folder)?)
    }

    /// Refresh the view from the folder, or say why it couldn't be.
    fn refresh(&self, folder: &Path, cached: bool) -> Result<(View, Report)> {
        let local = View::open(folder, self.view.as_deref())?;
        if cached {
            let mut report = local.stalled(None)?;
            report.state = local.cached()?;
            return Ok((local, report));
        }
        let (dir, path, secs) = (folder.to_owned(), self.view.clone(), self.timeout);
        match bounded(secs, move || View::open(&dir, path.as_deref())?.scan()) {
            Some(report) => Ok((local, report?)),
            None => {
                let report =
                    local.stalled(Some(format!("the folder did not answer within {secs} s")))?;
                Ok((local, report))
            }
        }
    }

    pub fn run(self) -> Result<()> {
        let secs = self.timeout;
        let home = self.syncthing_home.clone();
        let out = match &self.action {
            Action::Use {
                folder: None,
                clear: true,
            } => {
                select(None)?;
                json!({"folder": null})
            }
            Action::Use {
                folder: None,
                clear: false,
            } => json!({"folder": selected()?}),
            Action::Use {
                folder: Some(folder),
                ..
            } => {
                let folder = std::path::absolute(folder)?;
                let (_, report) = Options {
                    folder: Some(folder.clone()),
                    ..self.clone_args()
                }
                .refresh(&folder, false)?;
                ensure!(
                    report.state != State::Offline,
                    "{} is unavailable: {}",
                    folder.display(),
                    report.reason.unwrap_or_default()
                );
                select(Some(&folder))?;
                let mut out = json!({"folder": folder, "notes": report.notes, "okf_version": report.okf_version});
                if report.okf_version.is_none() {
                    out["note"] = "No index.md with okf_version. That's fine; add one to mark this folder as an OKF collection.".into();
                }
                out
            }
            Action::Scan { rebuild } => {
                let folder = self.folder()?;
                if *rebuild {
                    View::open(&folder, self.view.as_deref())?.clear()?;
                }
                serde_json::to_value(self.refresh(&folder, false)?.1)?
            }
            Action::Find {
                tags,
                exact,
                current,
                stable,
                cached,
                limit,
            } => {
                let folder = self.folder()?;
                let (view, report) = self.refresh(&folder, *cached)?;
                let only = if *stable {
                    Only::Ready
                } else if *current {
                    Only::Current
                } else {
                    Only::All
                };
                let notes = view.find(tags, *exact, only, (*limit).into(), now())?;
                json!({"folder": folder, "state": report.state, "reason": report.reason, "notes": notes})
            }
            Action::Tags { cached } => {
                let folder = self.folder()?;
                let (view, report) = self.refresh(&folder, *cached)?;
                json!({"folder": folder, "state": report.state, "reason": report.reason, "tags": view.tags()?})
            }
            Action::Review { cached } => {
                let folder = self.folder()?;
                let (view, report) = self.refresh(&folder, *cached)?;
                let mut out = view.review(now())?;
                out["folder"] = json!(folder);
                out["state"] = json!(report.state);
                out["reason"] = json!(report.reason);
                out["skipped"] = json!(report.skipped);
                let key = std::path::absolute(&folder)?.to_string_lossy().into_owned();
                out["unconfirmed_adds"] = capture::open(&key)?
                    .into_iter()
                    .map(|c| json!({"capture": c.id, "path": c.path, "started": c.started}))
                    .collect();
                out
            }
            Action::Watch { interval } => return self.watch(*interval),
            Action::Merger { set } => merge::merger(&self.folder()?, set.as_deref())?,
            Action::Merge {
                dry_run,
                watch,
                interval,
                state,
            } => {
                let mut merger = merge::Merger::new(&self.folder()?, state.as_deref(), *dry_run)?;
                if !*watch {
                    merger.pass()?
                } else {
                    let mut last = String::new();
                    loop {
                        let mut out = merger.pass()?;
                        // Print when something happened or the pending list changed.
                        let busy = out["results"].as_array().is_some_and(|r| !r.is_empty())
                            || out["recorded"].as_u64().is_some_and(|n| n > 0);
                        out["at"] = json!(now());
                        let key =
                            serde_json::to_string(&(&out["results"], &out["case_collisions"]))?;
                        if busy && key != last || last.is_empty() {
                            println!("{out}");
                            std::io::stdout().flush()?;
                        }
                        last = key;
                        std::thread::sleep(std::time::Duration::from_secs(*interval));
                    }
                }
            }
            Action::Status => {
                let folder = self.folder()?;
                bounded(secs, move || {
                    Ok(syncthing::status(&folder, home.as_deref()))
                })
                .context("Syncthing did not answer in time")??
            }
            Action::Delivery { path } => {
                let folder = self.folder()?;
                let path = path.clone();
                bounded(secs, move || {
                    Ok(syncthing::delivery(&folder, &path, home.as_deref()))
                })
                .context("Syncthing did not answer in time")??
            }
            Action::Add {
                title,
                resource,
                tags,
                text,
                into,
                draft,
                sources,
                new,
            } => {
                let out = add(
                    &self.folder()?,
                    &AddSpec {
                        title: title.clone(),
                        resource: resource.clone(),
                        tags: tags.clone(),
                        text: text.clone(),
                        into: into.clone(),
                        draft: *draft,
                        sources: sources.clone(),
                        new: *new,
                    },
                    secs,
                )?;
                println!("{}", serde_json::to_string(&out)?);
                if out["saved"] == "unknown" {
                    // EX_TEMPFAIL: not an error, not a success either.
                    std::process::exit(75);
                }
                return Ok(());
            }
        };
        println!("{}", serde_json::to_string(&out)?);
        Ok(())
    }

    fn clone_args(&self) -> Options {
        Options {
            folder: self.folder.clone(),
            view: self.view.clone(),
            timeout: self.timeout,
            syncthing_home: self.syncthing_home.clone(),
            action: Action::Status,
        }
    }

    /// Print one JSON line per change until stopped. Rereads the chosen
    /// folder each round, so switching collections starts a fresh view and
    /// never mixes in the old folder's notes.
    fn watch(&self, interval: u64) -> Result<()> {
        let mut current: Option<PathBuf> = None;
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        let mut state: Option<String> = None;
        let emit = |v: serde_json::Value| println!("{v}");
        loop {
            let folder = self.folder();
            match folder {
                Err(e) => emit(json!({"event": "error", "reason": e.to_string()})),
                Ok(folder) => {
                    if current.as_ref() != Some(&folder) {
                        current = Some(folder.clone());
                        seen.clear();
                        state = None;
                        emit(json!({"event": "collection", "folder": folder}));
                    }
                    match self.refresh(&folder, false) {
                        Err(e) => emit(json!({"event": "error", "reason": e.to_string()})),
                        Ok((view, report)) => {
                            let now_state = serde_json::to_value(&report.state)?
                                .as_str()
                                .unwrap_or("")
                                .to_owned();
                            if state.as_deref() != Some(&now_state) {
                                emit(
                                    json!({"event": "state", "state": now_state, "reason": report.reason, "notes": report.notes}),
                                );
                                state = Some(now_state);
                            }
                            let next: BTreeMap<String, String> = view
                                .entries(now())?
                                .into_iter()
                                .map(|e| Ok((e.concept.path.clone(), serde_json::to_string(&e)?)))
                                .collect::<Result<_>>()?;
                            for event in diff(&seen, &next) {
                                emit(event);
                            }
                            seen = next;
                        }
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(interval));
        }
    }
}

/// Changes between two views of the same folder, as JSON events.
fn diff(old: &BTreeMap<String, String>, new: &BTreeMap<String, String>) -> Vec<serde_json::Value> {
    let mut out = vec![];
    for (path, entry) in new {
        let kind = match old.get(path) {
            None => "added",
            Some(prev) if prev != entry => "changed",
            Some(_) => continue,
        };
        let note: serde_json::Value = serde_json::from_str(entry).unwrap_or_default();
        out.push(json!({"event": kind, "path": path, "note": note}));
    }
    for path in old.keys().filter(|p| !new.contains_key(*p)) {
        out.push(json!({"event": "removed", "path": path}));
    }
    out
}

/// What one note's front matter says, as far as the view needs it. Every
/// other key stays in the file untouched.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Concept {
    pub path: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// Raw value. Absent means stable (OKF 5.4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Raw value, as written (OKF 5.5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale_after: Option<String>,
    /// Raw value, as written (OKF 5.4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    pub tags: Vec<String>,
    /// Set when the file currently can't be read and this is its last good view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

// Short-lived and matched at once; boxing would only add noise.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, PartialEq)]
enum Parsed {
    Concept(Concept),
    /// A Markdown file that is not an OKF concept (OKF 3.2). Still a useful
    /// file; the tag view just has nothing to say about it.
    Plain,
    /// Unreadable right now: half uploaded, invalid YAML and so on.
    Problem(String),
}

fn scalar(value: &Yaml) -> Option<String> {
    let text = match value {
        Yaml::String(s) | Yaml::Real(s) => s.clone(),
        Yaml::Integer(i) => i.to_string(),
        Yaml::Boolean(b) => b.to_string(),
        _ => return None,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Split a file into front matter and the rest (OKF 4). Used only for the
/// folder's index.md, which the shared reader leaves to the host. `None` means the file
/// has no front matter. An opening line without a closing one is an error.
fn front_matter(text: &str) -> Result<Option<&str>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split_inclusive('\n');
    match lines.next() {
        Some(first) if first.trim_end_matches(['\r', '\n']) == "---" => {}
        _ => return Ok(None),
    }
    let start = text.find('\n').map_or(text.len(), |i| i + 1);
    let mut end = start;
    for line in lines {
        if line.trim_end_matches(['\r', '\n']) == "---" {
            return Ok(Some(&text[start..end]));
        }
        end += line.len();
    }
    Err("front matter has no closing line (still uploading?)".into())
}

/// Read one note's front matter with the shared OKF reader. Review facts
/// (overdue, replacements, conflicts) are worked out later, when the view is
/// read, so nothing time-dependent is cached.
fn parse(path: &str, text: &str) -> Parsed {
    let meta = match okf_index::parse(path, text.as_bytes(), 0) {
        Ok(Some(meta)) => meta,
        Ok(None) => return Parsed::Plain,
        Err(e) => return Parsed::Problem(e.to_string()),
    };
    let stem = path.rsplit('/').next().unwrap_or(path);
    Parsed::Concept(Concept {
        path: path.into(),
        kind: meta.kind,
        title: meta
            .title
            .unwrap_or_else(|| stem.trim_end_matches(".md").into()),
        description: meta.description,
        resource: meta.resource,
        status: meta.explicit_status.then_some(meta.status),
        stale_after: meta.stale_after,
        superseded_by: meta.superseded_by,
        tags: meta.tags,
        problem: None,
    })
}

/// The shared tag index over these notes, keyed by path.
fn index<'a>(entries: impl IntoIterator<Item = &'a Concept>) -> okf_index::Index {
    let mut index = okf_index::Index::default();
    for c in entries {
        index.insert(&c.path, &c.title, &c.tags);
    }
    index
}

fn stamp(meta: &fs::Metadata) -> (i64, i64) {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as i64);
    (meta.len() as i64, mtime)
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// The whole folder was read.
    Online,
    /// Some subfolders couldn't be read. Their notes keep their last view.
    Partial,
    /// The folder couldn't be read. Everything is the last view.
    Offline,
}

#[derive(Debug, Serialize)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub notes: i64,
    pub plain: i64,
    /// The folder's declared OKF version, if any (OKF 8.1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub okf_version: Option<String>,
    /// The OKF version this reader follows. Other versions are read best-effort (OKF 12).
    pub reader: &'static str,
    pub skipped: Vec<Skipped>,
}

/// Which notes a search keeps (OKF 5.4).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Only {
    /// Every note, retired ones included: the change history.
    All,
    /// Stable notes and drafts (labelled pending-review).
    Current,
    /// Stable notes only: ready for use.
    Ready,
}

pub struct View {
    root: PathBuf,
    db: Connection,
}

fn cache_dir() -> Result<PathBuf> {
    #[cfg(windows)]
    let base =
        std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Heddly").join("cache"));
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|p| PathBuf::from(p).join("Library/Caches/Heddly"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".cache")))
        .map(|p| p.join("heddly"));
    base.filter(|p| p.is_absolute())
        .map(|p| p.join("okf"))
        .context("no cache directory; use --view PATH")
}

impl View {
    /// Open the view for a folder. This never touches the folder itself, so it
    /// works while the folder is offline.
    pub fn open(folder: &Path, view: Option<&Path>) -> Result<Self> {
        let root = std::path::absolute(folder)?;
        let path = match view {
            Some(path) => path.to_owned(),
            None => {
                let dir = cache_dir()?;
                fs::create_dir_all(&dir)?;
                let id = hex(&Sha256::digest(root.to_string_lossy().as_bytes()));
                dir.join(format!("{id}.sqlite"))
            }
        };
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(2))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS files(
                path TEXT PRIMARY KEY, size INTEGER NOT NULL, mtime INTEGER NOT NULL,
                concept TEXT, problem TEXT);",
        )?;
        let owner: Option<String> = db
            .query_row("SELECT value FROM meta WHERE key='root'", [], |r| r.get(0))
            .optional()?;
        let root_text = root.to_string_lossy().into_owned();
        match owner {
            None => {
                db.execute("INSERT INTO meta VALUES('root', ?1)", [&root_text])?;
            }
            Some(owner) => ensure!(owner == root_text, "this view belongs to {owner}"),
        }
        let view = Self { root, db };
        let schema: Option<String> = view
            .db
            .query_row("SELECT value FROM meta WHERE key='schema'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if schema.as_deref() != Some(VIEW_SCHEMA) {
            view.clear()?;
        }
        Ok(view)
    }

    /// Forget every cached file. The next scan reads them all again.
    pub fn clear(&self) -> Result<()> {
        self.db.execute_batch(
            "BEGIN; DELETE FROM files; DELETE FROM meta WHERE key IN ('state','okf_version','checked');",
        )?;
        self.db.execute(
            "INSERT OR REPLACE INTO meta VALUES('schema', ?1)",
            [VIEW_SCHEMA],
        )?;
        self.db.execute_batch("COMMIT;")?;
        Ok(())
    }

    fn okf_version(&self) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM meta WHERE key='okf_version'", [], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// When this device last read the whole folder (Unix seconds), if ever.
    pub fn checked(&self) -> Result<Option<i64>> {
        let value: Option<String> = self
            .db
            .query_row("SELECT value FROM meta WHERE key='checked'", [], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(value.and_then(|v| v.parse().ok()))
    }

    /// Every note, labelled for review. `now` is Unix seconds.
    pub fn entries(&self, now: i64) -> Result<Vec<Entry>> {
        Ok(review::annotate(
            self.concepts()?,
            now,
            self.okf_version()?.as_deref(),
        ))
    }

    fn cached(&self) -> Result<State> {
        Ok(
            match self
                .db
                .query_row("SELECT value FROM meta WHERE key='state'", [], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?
                .as_deref()
            {
                Some("online") => State::Online,
                Some("partial") => State::Partial,
                _ => State::Offline,
            },
        )
    }

    /// Read the folder and bring the view up to date.
    pub fn scan(&self) -> Result<Report> {
        let mut report = Report {
            state: State::Online,
            reason: None,
            notes: 0,
            plain: 0,
            okf_version: None,
            reader: OKF_VERSION,
            skipped: vec![],
        };
        match fs::metadata(&self.root) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => bail!("{} is not a folder", self.root.display()),
            Err(e) => {
                report.state = State::Offline;
                report.reason = Some(e.to_string());
                self.db
                    .execute("INSERT OR REPLACE INTO meta VALUES('state','offline')", [])?;
                self.count(&mut report)?;
                return Ok(report);
            }
        }
        let tx = self.db.unchecked_transaction()?;
        let mut seen = HashSet::new();
        let mut failed: Vec<String> = vec![];
        let mut stack = vec![String::new()];
        while let Some(dir) = stack.pop() {
            let entries = match fs::read_dir(self.root.join(&dir)) {
                Ok(entries) => entries,
                Err(e) => {
                    report.skipped.push(Skipped {
                        path: format!("{dir}/"),
                        reason: e.to_string(),
                    });
                    failed.push(dir);
                    continue;
                }
            };
            for entry in entries {
                let Ok(entry) = entry else {
                    failed.push(dir.clone());
                    continue;
                };
                let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                // Dot files are outside the bundle (OKF 3.2), and so are
                // symbolic links: the view never leaves the folder.
                if name.starts_with('.') {
                    continue;
                }
                let rel = if dir.is_empty() {
                    name.clone()
                } else {
                    format!("{dir}/{name}")
                };
                let Ok(kind) = entry.file_type() else {
                    failed.push(rel);
                    continue;
                };
                if kind.is_dir() {
                    stack.push(rel);
                    continue;
                }
                if !kind.is_file() || !name.ends_with(".md") {
                    continue;
                }
                if name == "index.md" || name == "log.md" {
                    if rel == "index.md" {
                        report.okf_version = self.version(&entry.path());
                    }
                    continue;
                }
                seen.insert(rel.clone());
                if let Some(skip) = self.refresh(&tx, &rel, &entry.path())? {
                    report.skipped.push(Skipped {
                        path: rel,
                        reason: skip,
                    });
                }
            }
        }
        // Forget only files that a complete read of their folder no longer
        // shows. A folder that failed to read keeps everything under it.
        let known: Vec<String> = tx
            .prepare("SELECT path FROM files")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for path in known {
            let hidden = failed
                .iter()
                .any(|dir| dir.is_empty() || path == *dir || path.starts_with(&format!("{dir}/")));
            if !seen.contains(&path) && !hidden {
                tx.execute("DELETE FROM files WHERE path=?1", [&path])?;
            }
        }
        if !failed.is_empty() {
            report.state = State::Partial;
        }
        let state = if failed.is_empty() {
            "online"
        } else {
            "partial"
        };
        tx.execute("INSERT OR REPLACE INTO meta VALUES('state', ?1)", [state])?;
        tx.execute(
            "INSERT OR REPLACE INTO meta VALUES('checked', ?1)",
            [now().to_string()],
        )?;
        match &report.okf_version {
            Some(v) => tx.execute("INSERT OR REPLACE INTO meta VALUES('okf_version', ?1)", [v])?,
            None => tx.execute("DELETE FROM meta WHERE key='okf_version'", [])?,
        };
        tx.commit()?;
        report.skipped.sort_by(|a, b| a.path.cmp(&b.path));
        self.count(&mut report)?;
        Ok(report)
    }

    /// A report from the view alone, for a folder that can't be read now.
    fn stalled(&self, reason: Option<String>) -> Result<Report> {
        let mut report = Report {
            state: State::Offline,
            reason,
            notes: 0,
            plain: 0,
            okf_version: None,
            reader: OKF_VERSION,
            skipped: vec![],
        };
        self.count(&mut report)?;
        Ok(report)
    }

    fn count(&self, report: &mut Report) -> Result<()> {
        report.notes = self.db.query_row(
            "SELECT count(*) FROM files WHERE concept IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        report.plain = self.db.query_row(
            "SELECT count(*) FROM files WHERE concept IS NULL AND problem IS NULL",
            [],
            |r| r.get(0),
        )?;
        Ok(())
    }

    fn version(&self, path: &Path) -> Option<String> {
        let text = read_head(path).ok()?.0;
        let yaml = front_matter(&text).ok()??;
        let doc = YamlLoader::load_from_str(yaml).ok()?.into_iter().next()?;
        scalar(&doc["okf_version"])
    }

    /// Bring one file's row up to date. Returns why it was skipped, if it was.
    fn refresh(&self, tx: &Connection, rel: &str, path: &Path) -> Result<Option<String>> {
        let Ok(before) = fs::metadata(path) else {
            return Ok(Some("disappeared while reading".into()));
        };
        let (size, mtime) = stamp(&before);
        let old: Option<(i64, i64, Option<String>)> = tx
            .query_row(
                "SELECT size, mtime, problem FROM files WHERE path=?1",
                [rel],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((s, m, None)) = &old
            && (*s, *m) == (size, mtime)
        {
            return Ok(None);
        }
        let parsed = match read_head(path) {
            Ok((text, _)) => {
                // A file that changes while it's read is still being written.
                match fs::metadata(path) {
                    Ok(after) if stamp(&after) == (size, mtime) => parse(rel, &text),
                    _ => Parsed::Problem("changed while reading (still uploading?)".into()),
                }
            }
            Err(e) => Parsed::Problem(e.to_string()),
        };
        match parsed {
            Parsed::Concept(concept) => {
                tx.execute(
                    "INSERT OR REPLACE INTO files VALUES(?1, ?2, ?3, ?4, NULL)",
                    params![rel, size, mtime, serde_json::to_string(&concept)?],
                )?;
                Ok(None)
            }
            Parsed::Plain => {
                tx.execute(
                    "INSERT OR REPLACE INTO files VALUES(?1, ?2, ?3, NULL, NULL)",
                    params![rel, size, mtime],
                )?;
                Ok(None)
            }
            Parsed::Problem(reason) => {
                // Keep the last good version, marked, and read it again next time.
                if old.is_some() {
                    tx.execute(
                        "UPDATE files SET problem=?2 WHERE path=?1",
                        params![rel, reason],
                    )?;
                } else {
                    tx.execute(
                        "INSERT INTO files VALUES(?1, -1, -1, NULL, ?2)",
                        params![rel, reason],
                    )?;
                }
                Ok(Some(reason))
            }
        }
    }

    fn concepts(&self) -> Result<Vec<Concept>> {
        let mut stmt = self.db.prepare(
            "SELECT concept, problem FROM files WHERE concept IS NOT NULL ORDER BY path",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?;
        let mut out = vec![];
        for row in rows {
            let (text, problem): (String, Option<String>) = row?;
            let mut concept: Concept = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| from_value(&v))
                .context("damaged view; delete it to rebuild")?;
            concept.problem = problem;
            out.push(concept);
        }
        Ok(out)
    }

    /// Notes with all of `tags` (all notes when empty). Stable notes come
    /// first, then drafts, other statuses and deprecated notes. Labels say
    /// what to check before relying on a note. When filtering to current or
    /// ready notes, a matching retired note is replaced by the note its
    /// `superseded_by` chain leads to, if that passes the filter (OKF 5.4).
    pub fn find(
        &self,
        tags: &[String],
        exact: bool,
        only: Only,
        limit: usize,
        now: i64,
    ) -> Result<Vec<Entry>> {
        let queries: Vec<String> = tags.iter().map(|t| label(t)).collect::<Result<_>>()?;
        let rank = |e: &Entry| match e.lifecycle.as_str() {
            "stable" => 0,
            "draft" => 1,
            "deprecated" => 3,
            _ => 2,
        };
        let entries = self.entries(now)?;
        let found: HashSet<String> = index(entries.iter().map(|e| &e.concept))
            .search_names("", &queries, exact)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let keep = |e: &Entry| match only {
            Only::All => true,
            Only::Current => e.current(),
            Only::Ready => e.ready(),
        };
        // Retired matches lead to their replacement: replacement -> retired.
        let mut via: HashMap<String, Vec<String>> = HashMap::new();
        if only != Only::All {
            for e in entries.iter().filter(|e| found.contains(&e.concept.path)) {
                if let Some(r) = e
                    .replacement
                    .as_ref()
                    .filter(|_| e.lifecycle == "deprecated")
                {
                    via.entry(r.clone())
                        .or_default()
                        .push(e.concept.path.clone());
                }
            }
        }
        let mut hits: Vec<Entry> = entries
            .into_iter()
            .filter(|e| {
                (found.contains(&e.concept.path) || via.contains_key(&e.concept.path)) && keep(e)
            })
            .collect();
        for e in &mut hits {
            e.replaces = via.remove(&e.concept.path).unwrap_or_default();
            e.replaces.sort();
        }
        hits.sort_by(|a, b| {
            rank(a)
                .cmp(&rank(b))
                .then_with(|| a.concept.path.cmp(&b.concept.path))
        });
        hits.truncate(limit);
        Ok(hits)
    }

    /// What needs a person's judgment. Reports only; changes nothing.
    pub fn review(&self, now: i64) -> Result<serde_json::Value> {
        let entries = self.entries(now)?;
        let has = |e: &Entry, l: &str| e.labels.contains(&l);
        let paths = |f: &dyn Fn(&Entry) -> bool| -> Vec<&str> {
            entries
                .iter()
                .filter(|e| f(e))
                .map(|e| e.concept.path.as_str())
                .collect()
        };
        let conflicts: Vec<serde_json::Value> = entries
            .iter()
            .filter(|e| has(e, "has-conflict-copies"))
            .map(|e| json!({"original": e.concept.path, "copies": e.conflicts}))
            .chain(
                // Copies whose original is gone still need review.
                entries
                    .iter()
                    .filter(|e| has(e, "conflict-copy") && !entries.iter().any(|o| o.concept.path == e.conflicts[0]))
                    .map(|e| json!({"original": e.conflicts[0], "missing": true, "copies": [e.concept.path]})),
            )
            .collect();
        let replacements: Vec<serde_json::Value> = entries
            .iter()
            .filter_map(|e| {
                let problem = e
                    .labels
                    .iter()
                    .find(|l| l.starts_with("replacement-") && **l != "replacement-pending-review")?;
                Some(json!({"path": e.concept.path, "superseded_by": e.concept.superseded_by, "problem": problem}))
            })
            .collect();
        // Retired notes whose replacement is a draft: waiting for a person
        // to review the draft. Not broken, and never approved here.
        let pending: Vec<serde_json::Value> = entries
            .iter()
            .filter(|e| has(e, "replacement-pending-review"))
            .map(|e| json!({"path": e.concept.path, "replacement": e.replacement}))
            .collect();
        let overdue: Vec<serde_json::Value> = entries
            .iter()
            .filter(|e| has(e, "overdue"))
            .map(|e| json!({"path": e.concept.path, "lifecycle": e.lifecycle, "stale_after": e.concept.stale_after,
                             "malformed": has(e, "stale-after-malformed")}))
            .collect();
        let incomplete: Vec<serde_json::Value> = entries
            .iter()
            .filter(|e| e.concept.problem.is_some())
            .map(|e| json!({"path": e.concept.path, "problem": e.concept.problem}))
            .collect();
        // Names that differ only in case: a Mac keeps one and sync stops.
        let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let every: Vec<String> = self
            .db
            .prepare("SELECT path FROM files ORDER BY path")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for p in every {
            names.entry(okf_index::fold(&p)).or_default().push(p);
        }
        let collisions: Vec<Vec<String>> = names.into_values().filter(|v| v.len() > 1).collect();
        Ok(json!({
            "notes": entries.len(),
            "case_collisions": collisions,
            "conflicts": conflicts,
            "replacements": replacements,
            "pending_replacements": pending,
            "overdue": overdue,
            "drafts": paths(&|e| e.lifecycle == "draft"),
            // Shown with their raw value (OKF 5.4); never treated as current.
            "other_status": entries
                .iter()
                .filter(|e| has(e, "unknown-status"))
                .map(|e| json!({"path": e.concept.path, "status": e.lifecycle}))
                .collect::<Vec<_>>(),
            "incomplete": incomplete,
        }))
    }

    pub fn tags(&self) -> Result<Vec<serde_json::Value>> {
        let concepts = self.concepts()?;
        Ok(index(&concepts)
            .tags()
            .into_iter()
            .map(|(tag, count)| json!({"tag": tag, "count": count}))
            .collect())
    }
}

fn from_value(v: &serde_json::Value) -> Option<Concept> {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    Some(Concept {
        path: s("path")?,
        kind: s("type")?,
        title: s("title")?,
        description: s("description"),
        resource: s("resource"),
        status: s("status"),
        stale_after: s("stale_after"),
        superseded_by: s("superseded_by"),
        tags: v
            .get("tags")?
            .as_array()?
            .iter()
            .filter_map(|t| t.as_str().map(str::to_owned))
            .collect(),
        problem: None,
    })
}

/// Read a file's text, at most `HEAD_LIMIT` bytes. Front matter longer than
/// that shows up as unclosed.
fn read_head(path: &Path) -> Result<(String, u64)> {
    let mut bytes = vec![];
    let file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    file.take(HEAD_LIMIT).read_to_end(&mut bytes)?;
    // A cut can land inside a character. Drop the partial tail.
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) if size > HEAD_LIMIT && e.utf8_error().error_len().is_none() => {
            let valid = e.utf8_error().valid_up_to();
            let mut bytes = e.into_bytes();
            bytes.truncate(valid);
            String::from_utf8(bytes)?
        }
        Err(_) => bail!("not UTF-8 text"),
    };
    Ok((text, size))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What to put in a new note. Shared by the CLI, the terminal menu and the
/// graphical pickers.
#[derive(Default, Clone)]
pub struct AddSpec {
    pub title: String,
    pub resource: Option<String>,
    pub tags: Vec<String>,
    pub text: Option<String>,
    pub into: Option<String>,
    pub draft: bool,
    pub sources: Vec<String>,
    pub new: bool,
}

/// Create a note safely: never overwriting, and safe to repeat after an
/// unconfirmed attempt (see `capture`). Returns `"saved": "local"`, or
/// `"saved": "unknown"` with a capture id when the folder didn't answer.
pub fn add(folder: &Path, spec: &AddSpec, secs: u64) -> Result<serde_json::Value> {
    let folder = folder.to_owned();
    let AddSpec {
        title,
        resource,
        tags,
        text,
        into,
        draft,
        sources,
        new,
    } = spec;
    let mut note = NewNote::new(title, resource.as_deref(), tags, text.as_deref())?;
    if *draft || !sources.is_empty() {
        note = note.proposal(sources)?;
    }
    let status = if note.draft { "draft" } else { "stable" };
    let (title, tags) = (note.title.clone(), note.tags.clone());
    let dir = subfolder(into.as_deref())?;
    let text = note.render(&dir)?;
    let key = std::path::absolute(&folder)?.to_string_lossy().into_owned();
    let hash = hex(&Sha256::digest(text.as_bytes()));
    let (capture, retry) = capture::begin(&key, &hash, *new, || join(&dir, &note.file_name()))?;
    let id = capture.id.clone();
    let base = json!({"title": title, "tags": tags, "status": status});
    let result = bounded(secs, move || {
        note.publish_at(&folder, &dir, &capture.path, &text, &capture.id)
    });
    let unconfirmed = |reason: String| -> Result<serde_json::Value> {
        let path = capture::get(&id)?.map(|c| c.path);
        Ok(merge(
            base.clone(),
            json!({
                "path": path, "saved": "unknown", "capture": id, "reason": reason,
                "next": "Check later, or run the same add again: Heddly finishes or \
                         confirms this note instead of making a copy. Add --new for a \
                         deliberate second copy."
            }),
        ))
    };
    let out = match result {
        None => unconfirmed(format!("the folder did not answer within {secs} s"))?,
        Some(Err(e)) if e.downcast_ref::<Unconfirmed>().is_some() => unconfirmed(format!("{e:#}"))?,
        Some(Err(e)) => {
            // Nothing was written, so there is nothing to retry.
            capture::finish(&id)?;
            return Err(e);
        }
        Some(Ok((path, already))) => {
            capture::finish(&id)?;
            // Saved on this disk. Whether a sync tool has delivered
            // it elsewhere is a separate question: see `delivery`.
            let mut out = merge(base, json!({"path": path, "saved": "local"}));
            if retry {
                out["retried"] = json!(true);
            }
            if already {
                out["note"] = json!("an earlier, unconfirmed add of this note had already landed");
            }
            out
        }
    };
    Ok(out)
}

/// A new note, ready to write. Only plain OKF keys: type, title, resource,
/// tags and, for a proposal, `status: draft` with `sources[].resource`.
pub struct NewNote {
    pub title: String,
    pub tags: Vec<String>,
    /// Front matter lines after `---`, before any proposal keys.
    head: String,
    body: String,
    draft: bool,
    /// Sources, as paths from the folder root or as URLs.
    pub sources: Vec<String>,
}

/// True for a URL or other scheme reference, such as `https:` or `mailto:`.
fn has_scheme(s: &str) -> bool {
    s.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    })
}

fn quoted(s: &str) -> Result<String> {
    // A JSON string is a valid YAML 1.2 double-quoted scalar.
    Ok(serde_json::to_string(s)?)
}

impl NewNote {
    pub fn new(
        title: &str,
        resource: Option<&str>,
        tags: &[String],
        body: Option<&str>,
    ) -> Result<Self> {
        let title = title.trim();
        ensure!(!title.is_empty(), "the note needs a title");
        ensure!(
            !title.chars().any(char::is_control) && title.chars().count() <= 200,
            "titles are one line of at most 200 characters"
        );
        let mut clean = vec![];
        let mut seen = HashSet::new();
        for tag in tags {
            let tag = label(tag)?;
            if seen.insert(okf_index::fold(&tag)) {
                clean.push(tag);
            }
        }
        let mut head = format!("type: Note\ntitle: {}\n", quoted(title)?);
        if let Some(resource) = resource.map(str::trim).filter(|r| !r.is_empty()) {
            ensure!(!resource.chars().any(char::is_control), "invalid resource");
            head += &format!("resource: {}\n", quoted(resource)?);
        }
        if !clean.is_empty() {
            let list: Vec<String> = clean.iter().map(|t| quoted(t)).collect::<Result<_>>()?;
            head += &format!("tags: [{}]\n", list.join(", "));
        }
        let body = match body.filter(|b| !b.trim().is_empty()) {
            Some(body) => format!("\n{}\n", body.trim_end()),
            None => String::new(),
        };
        let note = Self {
            title: title.into(),
            tags: clean,
            head,
            body,
            draft: false,
            sources: vec![],
        };
        note.render("")?;
        Ok(note)
    }

    /// Make this a proposal: `status: draft`, citing each source. A source
    /// is a URL or a path from the folder root; paths are written relative
    /// to the new note, as OKF path fields are.
    pub fn proposal(mut self, sources: &[String]) -> Result<Self> {
        self.draft = true;
        for source in sources {
            let source = source.trim();
            ensure!(
                !source.is_empty() && !source.chars().any(char::is_control),
                "invalid source"
            );
            if has_scheme(source) {
                self.sources.push(source.to_owned());
                continue;
            }
            let rel = source.trim_start_matches('/');
            ensure!(
                !rel.contains('\\')
                    && rel
                        .split('/')
                        .all(|p| !p.is_empty() && p != ".." && p != "." && !p.starts_with('.')),
                "--source must be a URL or a path inside the folder, like projects/orchard.md"
            );
            self.sources.push(rel.to_owned());
        }
        self.render("")?;
        Ok(self)
    }

    /// The note's bytes when written into subfolder `dir` ("" for the root).
    fn render(&self, dir: &str) -> Result<String> {
        let mut text = format!("---\n{}", self.head);
        if self.draft {
            text += "status: draft\n";
        }
        if !self.sources.is_empty() {
            let up = "../".repeat(dir.split('/').filter(|p| !p.is_empty()).count());
            text += "sources:\n";
            for source in &self.sources {
                let reference = if has_scheme(source) {
                    source.clone()
                } else {
                    // Percent-encode only what would change the path's meaning.
                    let path = source.replace('%', "%25").replace('#', "%23");
                    // A first segment with a colon would read as a scheme.
                    if up.is_empty() && has_scheme(&path) {
                        format!("./{path}")
                    } else {
                        format!("{up}{path}")
                    }
                };
                text += &format!("  - resource: {}\n", quoted(&reference)?);
            }
        }
        text += "---\n";
        text += &self.body;
        // The note must read back as what we meant to write.
        let Parsed::Concept(check) = parse("check.md", &text) else {
            bail!("internal error: the new note does not parse");
        };
        ensure!(
            check.title == self.title
                && check.tags == self.tags
                && (check.status.as_deref() == Some("draft")) == self.draft,
            "internal error: the new note reads back differently"
        );
        Ok(text)
    }

    fn file_name(&self) -> String {
        let mut slug = String::new();
        for c in self.title.chars() {
            if c.is_ascii_alphanumeric() {
                slug.push(c.to_ascii_lowercase());
            } else if !slug.ends_with('-') && !slug.is_empty() {
                slug.push('-');
            }
            if slug.len() >= 60 {
                break;
            }
        }
        let slug = slug.trim_end_matches('-');
        let slug = if slug.is_empty() { "note" } else { slug };
        let id = uuid::Uuid::new_v4().simple().to_string();
        format!("{slug}-{}.md", &id[..8])
    }

    /// Write the note into `folder` under a new name. Returns its path
    /// inside the folder.
    #[cfg(test)]
    pub fn publish(&self, folder: &Path, into: Option<&str>) -> Result<String> {
        let dir = subfolder(into)?;
        let text = self.render(&dir)?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let first = join(&dir, &self.file_name());
        Ok(self.publish_at(folder, &dir, &first, &text, &id)?.0)
    }

    /// Write the note's `text` to `rel`, or confirm that an earlier attempt
    /// already did. If `rel` holds anything else, that file is left alone
    /// and the note goes to a new name. Returns the path and whether the
    /// note was already there.
    fn publish_at(
        &self,
        folder: &Path,
        dir: &str,
        rel: &str,
        text: &str,
        capture: &str,
    ) -> Result<(String, bool)> {
        let target_dir = folder.join(dir);
        ensure!(
            fs::metadata(&target_dir).is_ok_and(|m| m.is_dir()),
            "{} is unavailable; nothing was written",
            target_dir.display()
        );
        for source in self.sources.iter().filter(|s| !has_scheme(s)) {
            ensure!(
                fs::symlink_metadata(folder.join(source)).is_ok_and(|m| m.is_file()),
                "source {source} is not a file in the folder; nothing was written"
            );
        }
        clean_staging(folder, capture);
        let mut rel = rel.to_owned();
        for _ in 0..4 {
            let dest = folder.join(&rel);
            match fs::read(&dest) {
                Ok(bytes) if bytes == text.as_bytes() => return Ok((rel, true)),
                Ok(_) => {
                    // Someone else's file. Never touch it; pick a new name.
                    rel = join(dir, &self.file_name());
                    capture::moved(capture, &rel)?;
                    continue;
                }
                // A name that differs from another only in case breaks sync
                // on a Mac: Syncthing keeps one and stops on the other.
                Err(e) if e.kind() == ErrorKind::NotFound && case_twin(&dest).is_some() => {
                    rel = join(dir, &self.file_name());
                    capture::moved(capture, &rel)?;
                    continue;
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(e)
                        .with_context(|| format!("cannot check {}; nothing was written", rel));
                }
            }
            match publish_new(folder, &dest, text.as_bytes(), capture) {
                Ok(()) => return Ok((rel, false)),
                // Something landed there meanwhile: look again.
                Err(e)
                    if e.downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == ErrorKind::AlreadyExists) => {}
                Err(e) => return Err(e),
            }
        }
        bail!("could not find an unused file name; nothing was written")
    }
}

/// Another entry beside `path` whose name differs from it only in case.
fn case_twin(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let key = okf_index::fold(name);
    fs::read_dir(path.parent()?)
        .ok()?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .find(|n| n != name && okf_index::fold(n) == key)
}

/// The subfolder given with `--into`, checked. "" for the folder root.
fn subfolder(into: Option<&str>) -> Result<String> {
    match into.map(|s| s.trim_matches('/')).filter(|s| !s.is_empty()) {
        None => Ok(String::new()),
        Some(sub) => {
            ensure!(
                sub.split('/')
                    .all(|p| !p.is_empty() && p != ".." && !p.starts_with('.')),
                "--into must be a plain subfolder"
            );
            Ok(sub.to_owned())
        }
    }
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

/// A note was linked into place but couldn't be confirmed.
#[derive(Debug)]
struct Unconfirmed(String);
impl std::fmt::Display for Unconfirmed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Unconfirmed {}

/// Remove staged copies an earlier, abandoned attempt of this add left.
fn clean_staging(folder: &Path, capture: &str) {
    let staging = folder.join(STAGING);
    let Ok(entries) = fs::read_dir(&staging) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(&format!("{capture}-")))
        {
            let _ = fs::remove_file(entry.path());
        }
    }
    // Only succeeds once empty, so other attempts' copies are untouched.
    let _ = fs::remove_dir(&staging);
}

/// Stage `bytes` under the folder's staging directory, check them, then link
/// the staged file to `dest`. Linking fails if `dest` exists, so an existing
/// file is never replaced. Where links are unsupported, nothing is published.
fn publish_new(folder: &Path, dest: &Path, bytes: &[u8], capture: &str) -> Result<()> {
    let staging = folder.join(STAGING);
    match fs::create_dir(&staging) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e).context("cannot create the staging folder; nothing was written"),
    }
    let staged = staging.join(format!(
        "{capture}-{}.tmp",
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    ));
    let result = (|| -> Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        ensure!(
            fs::read(&staged)? == bytes,
            "the staged copy did not verify; nothing was published"
        );
        // Tests only: imitate a folder that stops answering mid-write.
        if let Some(ms) = std::env::var("HEDDLY_OKF_TEST_STALL_MS")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        if let Err(e) = fs::hard_link(&staged, dest) {
            if e.kind() == ErrorKind::AlreadyExists {
                return Err(e.into());
            }
            return Err(anyhow::Error::new(e).context(
                "this folder does not support publishing without overwrite; nothing was published",
            ));
        }
        sync_dir(dest.parent().unwrap_or(folder));
        if fs::read(dest).ok().as_deref() != Some(bytes) {
            return Err(Unconfirmed(format!(
                "{} was linked into place but does not read back as written",
                dest.display()
            ))
            .into());
        }
        Ok(())
    })();
    let _ = fs::remove_file(&staged);
    let _ = fs::remove_dir(&staging);
    result
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(dir) {
        let _ = dir.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(dir: &Path, rel: &str, text: &str) {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn paths(notes: &[Entry]) -> Vec<&str> {
        notes.iter().map(|n| n.concept.path.as_str()).collect()
    }

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Knowledge");
        fs::create_dir(&folder).unwrap();
        let view = dir.path().join("view.sqlite");
        (dir, folder, view)
    }

    #[test]
    fn parses_okf_front_matter_by_the_spec() {
        let c = |text: &str| match parse("a/b.md", text) {
            Parsed::Concept(c) => c,
            other => panic!("{other:?}"),
        };
        let note = c(
            "---\ntype: Note\ntags: [Work, work, Home/Küche]\nx-acme-owner: z\nstatus: draft\n---\nbody",
        );
        assert_eq!(note.kind, "Note");
        assert_eq!(note.title, "b", "title falls back to the file name");
        assert_eq!(note.tags, ["Work", "Home/Küche"]);
        assert_eq!(note.status.as_deref(), Some("draft"));
        // A scalar is one tag; commas don't split it.
        assert_eq!(c("---\ntype: Note\ntags: a, b\n---\n").tags, ["a, b"]);
        // YAML 1.2: yes is a string, quoted numbers stay strings.
        assert_eq!(
            c("---\ntype: Note\ntags: [yes, \"0.3\", 7]\n---\n").tags,
            ["yes", "0.3", "7"]
        );
        assert_eq!(c("\u{feff}---\r\ntype: Note\r\n---\r\n").kind, "Note");
        // Empty values mean absent.
        let empty = c("---\ntype: Card\ntitle: ''\ndescription:\ntags: []\n---\n");
        assert_eq!(
            (empty.title.as_str(), empty.description, empty.tags.len()),
            ("b", None, 0)
        );
        for plain in [
            "# Just text\n",
            "---\ntitle: no type\n---\n",
            "---\ntype: ''\n---\n",
            "---\n---\n",
        ] {
            assert_eq!(parse("p.md", plain), Parsed::Plain, "{plain:?}");
        }
        for bad in [
            "---\ntype: Note\n",
            "---\ntype: Note\ntype: Card\n---\n",
            "---\n- a\n---\n",
            "---\ntype: [\n---\n",
        ] {
            assert!(matches!(parse("x.md", bad), Parsed::Problem(_)), "{bad:?}");
        }
    }

    #[test]
    fn finds_by_tag_with_sub_tags_and_case_folding() {
        let (_dir, folder, view) = setup();
        note(
            &folder,
            "index.md",
            "---\nokf_version: \"0.3\"\ntype: Note\ntags: [work]\n---\n",
        );
        note(&folder, "log.md", "---\ntype: Note\ntags: [work]\n---\n");
        note(&folder, "README.md", "# Plain files stay plain\n");
        note(
            &folder,
            "a.md",
            "---\ntype: Note\ntitle: Alpha\ntags: [Work/Clients, STRASSE]\n---\n",
        );
        note(
            &folder,
            "deep/b.md",
            "---\ntype: Reference\ntags: [work]\nstatus: deprecated\n---\n",
        );
        note(
            &folder,
            ".hidden/c.md",
            "---\ntype: Note\ntags: [work]\n---\n",
        );
        note(&folder, ".d.md", "---\ntype: Note\ntags: [work]\n---\n");
        note(&folder, "notes.txt", "---\ntype: Note\ntags: [work]\n---\n");
        let v = View::open(&folder, Some(&view)).unwrap();
        let report = v.scan().unwrap();
        assert_eq!(
            (report.state, report.notes, report.plain),
            (State::Online, 2, 1)
        );
        assert_eq!(report.okf_version.as_deref(), Some("0.3"));
        let find = |tags: &[&str], exact, current: bool| {
            let tags: Vec<String> = tags.iter().map(|s| s.to_string()).collect();
            let only = if current { Only::Current } else { Only::All };
            v.find(&tags, exact, only, 50, 0).unwrap()
        };
        assert_eq!(paths(&find(&["work"], false, false)), ["a.md", "deep/b.md"]);
        assert_eq!(paths(&find(&["WORK"], true, false)), ["deep/b.md"]);
        assert_eq!(paths(&find(&["work"], false, true)), ["a.md"]);
        assert_eq!(
            paths(&find(&["work/clients", "straße"], false, false)),
            ["a.md"]
        );
        assert!(find(&["wor"], false, false).is_empty());
        assert_eq!(v.tags().unwrap().len(), 3);
    }

    #[test]
    fn rescans_changes_and_keeps_the_last_good_version_of_a_partial_file() {
        let (_dir, folder, view) = setup();
        note(&folder, "a.md", "---\ntype: Note\ntags: [one]\n---\n");
        note(&folder, "b.md", "---\ntype: Note\ntags: [one]\n---\n");
        let v = View::open(&folder, Some(&view)).unwrap();
        v.scan().unwrap();
        // A half-uploaded replacement keeps the old view of a.md.
        note(&folder, "a.md", "---\ntype: Note\ntags: [two");
        fs::remove_file(folder.join("b.md")).unwrap();
        note(&folder, "new.md", "---\ntype: Note\ntags: [one]\n");
        let report = v.scan().unwrap();
        let skipped: Vec<&str> = report.skipped.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(skipped, ["a.md", "new.md"]);
        let one = v.find(&["one".into()], false, Only::All, 50, 0).unwrap();
        assert_eq!(paths(&one), ["a.md"]);
        assert!(one[0].concept.problem.is_some());
        // Once complete, the new version replaces it.
        note(&folder, "a.md", "---\ntype: Note\ntags: [two]\n---\n");
        note(&folder, "new.md", "---\ntype: Note\ntags: [one]\n---\n");
        let report = v.scan().unwrap();
        assert!(report.skipped.is_empty());
        assert_eq!(
            paths(&v.find(&["two".into()], false, Only::All, 50, 0).unwrap()),
            ["a.md"]
        );
        assert_eq!(
            paths(&v.find(&["one".into()], false, Only::All, 50, 0).unwrap()),
            ["new.md"]
        );
    }

    #[test]
    fn a_missing_folder_is_offline_and_keeps_the_view() {
        let (dir, folder, view) = setup();
        note(&folder, "a.md", "---\ntype: Note\ntags: [one]\n---\n");
        View::open(&folder, Some(&view)).unwrap().scan().unwrap();
        let moved = dir.path().join("away");
        fs::rename(&folder, &moved).unwrap();
        let v = View::open(&folder, Some(&view)).unwrap();
        let report = v.scan().unwrap();
        assert_eq!((report.state, report.notes), (State::Offline, 1));
        assert_eq!(v.cached().unwrap(), State::Offline);
        assert_eq!(
            v.find(&["one".into()], false, Only::All, 50, 0)
                .unwrap()
                .len(),
            1
        );
        fs::rename(&moved, &folder).unwrap();
        assert_eq!(v.scan().unwrap().state, State::Online);
        // A view belongs to one folder.
        assert!(View::open(&moved, Some(&view)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_subfolders_keep_their_notes_and_links_are_not_followed() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let (dir, folder, view) = setup();
        note(
            &folder,
            "locked/a.md",
            "---\ntype: Note\ntags: [one]\n---\n",
        );
        note(
            &dir.path().join("outside"),
            "x.md",
            "---\ntype: Note\ntags: [one]\n---\n",
        );
        symlink(dir.path().join("outside"), folder.join("link")).unwrap();
        symlink(dir.path().join("outside/x.md"), folder.join("x.md")).unwrap();
        let v = View::open(&folder, Some(&view)).unwrap();
        v.scan().unwrap();
        assert_eq!(
            paths(&v.find(&["one".into()], false, Only::All, 50, 0).unwrap()),
            ["locked/a.md"]
        );
        let locked = folder.join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read_dir(&locked).is_ok(); // true when running as root
        let report = v.scan().unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if !readable {
            assert_eq!(report.state, State::Partial);
            assert_eq!(report.notes, 1, "notes in an unreadable folder are kept");
        }
    }

    #[test]
    fn stalled_folder_work_is_abandoned_and_the_view_still_answers() {
        let (_dir, folder, view) = setup();
        note(&folder, "a.md", "---\ntype: Note\ntags: [one]\n---\n");
        View::open(&folder, Some(&view)).unwrap().scan().unwrap();
        let start = std::time::Instant::now();
        let stuck = bounded(1, || {
            std::thread::sleep(std::time::Duration::from_secs(30));
            Ok(())
        });
        assert!(stuck.is_none() && start.elapsed().as_secs() < 5);
        assert_eq!(bounded(5, || Ok(7)).unwrap().unwrap(), 7);
        let v = View::open(&folder, Some(&view)).unwrap();
        let report = v.stalled(Some("slow".into())).unwrap();
        assert_eq!((report.state, report.notes), (State::Offline, 1));
        assert_eq!(
            v.find(&["one".into()], false, Only::All, 50, 0)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn new_notes_never_replace_existing_files() {
        let (_dir, folder, view) = setup();
        let n = NewNote::new(
            "Quote: Café & budget",
            Some("https://example.test/q?a=1#b"),
            &["Work".into(), "work".into(), "Home / Küche".into()],
            Some("A card.\n"),
        )
        .unwrap();
        assert_eq!(n.tags, ["Work", "Home/Küche"]);
        let rel = n.publish(&folder, Some("inbox/")).unwrap_err();
        assert!(rel.to_string().contains("unavailable"), "{rel}");
        fs::create_dir(folder.join("inbox")).unwrap();
        let rel = n.publish(&folder, Some("inbox")).unwrap();
        assert!(rel.starts_with("inbox/quote-caf-budget-"), "{rel}");
        assert!(!folder.join(STAGING).exists(), "staging is cleaned up");
        let v = View::open(&folder, Some(&view)).unwrap();
        v.scan().unwrap();
        let found = v
            .find(&["home/küche".into()], false, Only::All, 50, 0)
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].concept.resource.as_deref(),
            Some("https://example.test/q?a=1#b")
        );
        assert_eq!(found[0].concept.title, "Quote: Café & budget");
        // Publishing onto an existing name fails and leaves it untouched.
        let existing = folder.join("taken.md");
        fs::write(&existing, "original").unwrap();
        let err = publish_new(&folder, &existing, b"new", "t").unwrap_err();
        assert!(
            err.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == ErrorKind::AlreadyExists)
        );
        assert_eq!(fs::read_to_string(&existing).unwrap(), "original");
        assert!(!folder.join(STAGING).exists());
        for bad in ["../x", ".hidden", "a/../b"] {
            assert!(n.publish(&folder, Some(bad)).is_err(), "{bad}");
        }
        assert!(NewNote::new(" ", None, &[], None).is_err());
        assert!(NewNote::new("two\nlines", None, &[], None).is_err());
        assert!(NewNote::new("ok", None, &["a,b".into()], None).is_err());
    }
}
