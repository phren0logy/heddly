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
use crate::store::{label, lookup};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use yaml_rust2::{Yaml, YamlLoader};

/// The OKF version this view was written against.
pub const OKF_VERSION: &str = "0.3";
/// Front matter larger than this is not read. Notes are small; this bounds
/// the work one odd file can cause.
const HEAD_LIMIT: u64 = 256 * 1024;
const STAGING: &str = ".heddly-staging";

#[derive(clap::Args)]
pub struct Options {
    /// Keep the view here instead of the user's cache directory.
    #[arg(long, global = true)]
    view: Option<PathBuf>,
    /// Seconds to wait for the folder. A network folder can stall; after
    /// this, results come from the view and the folder counts as offline.
    #[arg(long, global = true, default_value_t = 20, value_parser = clap::value_parser!(u64).range(1..=600))]
    timeout: u64,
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
    /// Read the folder and refresh the view. Prints what was found and skipped.
    Scan { folder: PathBuf },
    /// List notes that have all of these tags. Includes sub-tags unless --exact.
    Find {
        folder: PathBuf,
        #[arg(required = true)]
        tags: Vec<String>,
        #[arg(long)]
        exact: bool,
        /// Leave out notes whose status is not stable.
        #[arg(long)]
        current: bool,
        /// Use the view as it is, without reading the folder.
        #[arg(long)]
        cached: bool,
        #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u16).range(1..=500))]
        limit: u16,
    },
    /// List tags and how many notes use each.
    Tags {
        folder: PathBuf,
        #[arg(long)]
        cached: bool,
    },
    /// Create a new note. Never replaces an existing file.
    Add {
        folder: PathBuf,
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
    },
}

impl Options {
    pub fn run(self) -> Result<()> {
        let view = self.view;
        let secs = self.timeout;
        // Refresh the view from the folder, or report why it couldn't be.
        let refresh = |folder: &Path, cached: bool| -> Result<(View, Report)> {
            let local = View::open(folder, view.as_deref())?;
            if cached {
                let mut report = local.stalled(None)?;
                report.state = local.cached()?;
                return Ok((local, report));
            }
            let (folder, path) = (folder.to_owned(), view.clone());
            match bounded(secs, move || View::open(&folder, path.as_deref())?.scan()) {
                Some(report) => Ok((local, report?)),
                None => {
                    let report = local
                        .stalled(Some(format!("the folder did not answer within {secs} s")))?;
                    Ok((local, report))
                }
            }
        };
        let out = match self.action {
            Action::Scan { folder } => serde_json::to_value(refresh(&folder, false)?.1)?,
            Action::Find {
                folder,
                tags,
                exact,
                current,
                cached,
                limit,
            } => {
                let (view, report) = refresh(&folder, cached)?;
                let notes = view.find(&tags, exact, current, limit.into())?;
                json!({"state": report.state, "reason": report.reason, "notes": notes})
            }
            Action::Tags { folder, cached } => {
                let (view, report) = refresh(&folder, cached)?;
                json!({"state": report.state, "reason": report.reason, "tags": view.tags()?})
            }
            Action::Add {
                folder,
                title,
                resource,
                tags,
                text,
                into,
            } => {
                let note = NewNote::new(&title, resource.as_deref(), &tags, text.as_deref())?;
                let (title, tags) = (note.title.clone(), note.tags.clone());
                let folder = std::path::absolute(&folder)?;
                let path = bounded(secs, move || note.publish(&folder, into.as_deref()))
                    .with_context(|| {
                        format!(
                            "the folder did not answer within {secs} s. The note may or may not \
                             have been published; check the folder before trying again"
                        )
                    })??;
                json!({"path": path, "title": title, "tags": tags})
            }
        };
        println!("{}", serde_json::to_string(&out)?);
        Ok(())
    }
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
    pub tags: Vec<String>,
    /// Set when the file currently can't be read and this is its last good view.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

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

/// Split a file into front matter and the rest (OKF 4). `None` means the file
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

fn parse(path: &str, text: &str) -> Parsed {
    let yaml = match front_matter(text) {
        Ok(Some(yaml)) => yaml,
        Ok(None) => return Parsed::Plain,
        Err(e) => return Parsed::Problem(e),
    };
    let docs = match YamlLoader::load_from_str(yaml) {
        Ok(docs) => docs,
        Err(e) => return Parsed::Problem(format!("front matter is not valid YAML: {e}")),
    };
    let map = match docs.into_iter().next() {
        None | Some(Yaml::Null) => return Parsed::Plain,
        Some(Yaml::Hash(map)) => map,
        Some(_) => return Parsed::Problem("front matter is not a mapping".into()),
    };
    let get = |key: &str| map.get(&Yaml::String(key.into())).and_then(scalar);
    let Some(kind) = get("type") else {
        return Parsed::Plain;
    };
    let mut tags = Vec::new();
    let mut seen = HashSet::new();
    let raw = match map.get(&Yaml::String("tags".into())) {
        Some(Yaml::Array(items)) => items.iter().filter_map(scalar).collect(),
        // A scalar is one tag. Never split it at commas (OKF 11.2).
        Some(value) => scalar(value).into_iter().collect(),
        None => vec![],
    };
    for tag in raw {
        if seen.insert(lookup(&tag)) {
            tags.push(tag);
        }
    }
    let stem = path.rsplit('/').next().unwrap_or(path);
    Parsed::Concept(Concept {
        path: path.into(),
        kind,
        title: get("title").unwrap_or_else(|| stem.trim_end_matches(".md").into()),
        description: get("description"),
        resource: get("resource"),
        status: get("status"),
        tags,
        problem: None,
    })
}

/// Does a note tag match a search tag? `work` also finds `work/clients`.
fn matches(tag: &str, query: &str, exact: bool) -> bool {
    tag == query
        || (!exact
            && tag
                .strip_prefix(query)
                .is_some_and(|rest| rest.starts_with('/')))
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
        Ok(Self { root, db })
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

    pub fn find(
        &self,
        tags: &[String],
        exact: bool,
        current: bool,
        limit: usize,
    ) -> Result<Vec<Concept>> {
        let queries: Vec<String> = tags
            .iter()
            .map(|t| label(t).map(|t| lookup(&t)))
            .collect::<Result<_>>()?;
        Ok(self
            .concepts()?
            .into_iter()
            .filter(|c| !current || c.status.as_deref().is_none_or(|s| s == "stable"))
            .filter(|c| {
                let keys: Vec<String> = c.tags.iter().map(|t| lookup(t)).collect();
                queries
                    .iter()
                    .all(|q| keys.iter().any(|k| matches(k, q, exact)))
            })
            .take(limit)
            .collect())
    }

    pub fn tags(&self) -> Result<Vec<serde_json::Value>> {
        let mut counts: BTreeMap<String, (String, usize)> = BTreeMap::new();
        for concept in self.concepts()? {
            for tag in concept.tags {
                counts.entry(lookup(&tag)).or_insert((tag, 0)).1 += 1;
            }
        }
        Ok(counts
            .into_values()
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

/// A new note, ready to write. Only plain OKF keys: type, title, resource, tags.
pub struct NewNote {
    pub title: String,
    pub tags: Vec<String>,
    text: String,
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
            if seen.insert(lookup(&tag)) {
                clean.push(tag);
            }
        }
        let mut text = format!("---\ntype: Note\ntitle: {}\n", quoted(title)?);
        if let Some(resource) = resource.map(str::trim).filter(|r| !r.is_empty()) {
            ensure!(!resource.chars().any(char::is_control), "invalid resource");
            text += &format!("resource: {}\n", quoted(resource)?);
        }
        if !clean.is_empty() {
            let list: Vec<String> = clean.iter().map(|t| quoted(t)).collect::<Result<_>>()?;
            text += &format!("tags: [{}]\n", list.join(", "));
        }
        text += "---\n";
        if let Some(body) = body.filter(|b| !b.trim().is_empty()) {
            text += "\n";
            text += body.trim_end();
            text += "\n";
        }
        // The note must read back as what we meant to write.
        let Parsed::Concept(check) = parse("check.md", &text) else {
            bail!("internal error: the new note does not parse");
        };
        ensure!(
            check.title == title && check.tags == clean,
            "internal error: the new note reads back differently"
        );
        Ok(Self {
            title: title.into(),
            tags: clean,
            text,
        })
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

    /// Write the note into `folder`. Returns its path inside the folder.
    pub fn publish(&self, folder: &Path, into: Option<&str>) -> Result<String> {
        let dir = match into.map(|s| s.trim_matches('/')).filter(|s| !s.is_empty()) {
            None => String::new(),
            Some(sub) => {
                ensure!(
                    sub.split('/')
                        .all(|p| !p.is_empty() && p != ".." && !p.starts_with('.')),
                    "--into must be a plain subfolder"
                );
                sub.to_owned()
            }
        };
        let target_dir = folder.join(&dir);
        ensure!(
            fs::metadata(&target_dir).is_ok_and(|m| m.is_dir()),
            "{} is unavailable; nothing was written",
            target_dir.display()
        );
        for _ in 0..3 {
            let name = self.file_name();
            match publish_new(folder, &target_dir.join(&name), self.text.as_bytes()) {
                Ok(()) => {
                    return Ok(if dir.is_empty() {
                        name
                    } else {
                        format!("{dir}/{name}")
                    });
                }
                Err(e)
                    if e.downcast_ref::<std::io::Error>()
                        .is_some_and(|e| e.kind() == ErrorKind::AlreadyExists) =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        bail!("could not find an unused file name")
    }
}

/// Stage `bytes` under the folder's staging directory, check them, then link
/// the staged file to `dest`. Linking fails if `dest` exists, so an existing
/// file is never replaced. Where links are unsupported, nothing is published.
fn publish_new(folder: &Path, dest: &Path, bytes: &[u8]) -> Result<()> {
    let staging = folder.join(STAGING);
    match fs::create_dir(&staging) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e).context("cannot create the staging folder; nothing was written"),
    }
    let staged = staging.join(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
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
        if let Err(e) = fs::hard_link(&staged, dest) {
            if e.kind() == ErrorKind::AlreadyExists {
                return Err(e.into());
            }
            return Err(anyhow::Error::new(e).context(
                "this folder does not support publishing without overwrite; nothing was published",
            ));
        }
        sync_dir(dest.parent().unwrap_or(folder));
        ensure!(
            fs::read(dest)? == bytes,
            "{} was published but does not read back as written",
            dest.display()
        );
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

    fn paths(notes: &[Concept]) -> Vec<&str> {
        notes.iter().map(|n| n.path.as_str()).collect()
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
        let find = |tags: &[&str], exact, current| {
            let tags: Vec<String> = tags.iter().map(|s| s.to_string()).collect();
            v.find(&tags, exact, current, 50).unwrap()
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
        let one = v.find(&["one".into()], false, false, 50).unwrap();
        assert_eq!(paths(&one), ["a.md"]);
        assert!(one[0].problem.is_some());
        // Once complete, the new version replaces it.
        note(&folder, "a.md", "---\ntype: Note\ntags: [two]\n---\n");
        note(&folder, "new.md", "---\ntype: Note\ntags: [one]\n---\n");
        let report = v.scan().unwrap();
        assert!(report.skipped.is_empty());
        assert_eq!(
            paths(&v.find(&["two".into()], false, false, 50).unwrap()),
            ["a.md"]
        );
        assert_eq!(
            paths(&v.find(&["one".into()], false, false, 50).unwrap()),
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
        assert_eq!(v.find(&["one".into()], false, false, 50).unwrap().len(), 1);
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
            paths(&v.find(&["one".into()], false, false, 50).unwrap()),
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
        assert_eq!(v.find(&["one".into()], false, false, 50).unwrap().len(), 1);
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
        let found = v.find(&["home/küche".into()], false, false, 50).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(
            found[0].resource.as_deref(),
            Some("https://example.test/q?a=1#b")
        );
        assert_eq!(found[0].title, "Quote: Café & budget");
        // Publishing onto an existing name fails and leaves it untouched.
        let existing = folder.join("taken.md");
        fs::write(&existing, "original").unwrap();
        let err = publish_new(&folder, &existing, b"new").unwrap_err();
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
