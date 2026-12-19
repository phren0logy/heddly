//! Making `heddly okf add` safe to retry.
//!
//! A slow or stalled folder can leave an add unconfirmed: the note may land
//! later, or never. Before writing, Heddly records the attempt in its own
//! data folder: the folder, the note's intended path and a hash of its bytes.
//! The note's text is never stored there. The record is removed once the
//! note is confirmed or known not to have been written.
//!
//! Running the same add again while a record is open retries that attempt:
//! it reuses the intended path. Publishing never replaces a file, so the late
//! copy and the retry can't both land. If the path already holds these exact
//! bytes, the note is confirmed. If it holds something else, that file is
//! left alone and the note goes to a new name.
//!
//! Adds that succeed leave no record, so separate identical captures stay
//! separate. `--new` skips the check for a deliberate second copy, and
//! records older than [`MATCH_FOR`] are no longer matched.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, io::ErrorKind, path::PathBuf};

/// How long an unconfirmed add can be retried.
pub const MATCH_FOR: i64 = 24 * 60 * 60;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Capture {
    pub id: String,
    pub folder: String,
    /// The intended path, from the folder root.
    pub path: String,
    pub sha256: String,
    pub started: i64,
}

fn file() -> Result<PathBuf> {
    Ok(super::selection_file()?.with_file_name("okf-captures.json"))
}

/// Run `work` on the record list while holding a lock, so two adds at once
/// don't lose each other's records.
fn locked<T>(work: impl FnOnce(&mut Vec<Capture>) -> T) -> Result<T> {
    let path = file()?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))
        .context("cannot lock Heddly's record of unconfirmed notes")?;
    lock.lock()?;
    let mut list: Vec<Capture> = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).context("unreadable okf-captures.json")?,
        Err(e) if e.kind() == ErrorKind::NotFound => vec![],
        Err(e) => return Err(e.into()),
    };
    let before = list.clone();
    let now = super::now();
    list.retain(|c| now - c.started < MATCH_FOR);
    let out = work(&mut list);
    if list != before {
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        fs::write(&tmp, serde_json::to_vec_pretty(&list)?)?;
        fs::rename(&tmp, &path)?;
    }
    Ok(out)
}

/// Start an add, or pick up an unconfirmed one with the same bytes in the
/// same folder. Returns the record and whether it is a retry.
pub fn begin(
    folder: &str,
    sha256: &str,
    fresh: bool,
    path: impl FnOnce() -> String,
) -> Result<(Capture, bool)> {
    locked(|list| {
        if !fresh
            && let Some(c) = list
                .iter()
                .find(|c| c.folder == folder && c.sha256 == sha256)
        {
            return (c.clone(), true);
        }
        let c = Capture {
            id: uuid::Uuid::new_v4().simple().to_string(),
            folder: folder.to_owned(),
            path: path(),
            sha256: sha256.to_owned(),
            started: super::now(),
        };
        list.push(c.clone());
        (c, false)
    })
    .context("cannot record the new note before writing it; nothing was written")
}

/// The note has to go to another path.
pub fn moved(id: &str, path: &str) -> Result<()> {
    locked(|list| {
        if let Some(c) = list.iter_mut().find(|c| c.id == id) {
            c.path = path.to_owned();
        }
    })
}

/// The add is settled: confirmed, or known not to have been written.
pub fn finish(id: &str) -> Result<()> {
    locked(|list| list.retain(|c| c.id != id))
}

pub fn get(id: &str) -> Result<Option<Capture>> {
    locked(|list| list.iter().find(|c| c.id == id).cloned())
}

/// Unconfirmed adds for one folder.
pub fn open(folder: &str) -> Result<Vec<Capture>> {
    locked(|list| {
        list.iter()
            .filter(|c| c.folder == folder)
            .cloned()
            .collect()
    })
}
