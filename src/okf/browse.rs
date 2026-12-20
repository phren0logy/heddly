//! Choosing and browsing a notes folder from Heddly's keyboard menu.
use super::{Entry, View, select, selected};
use crate::picker::{self, Live, Picked};
use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// How often an open list rereads the folder. A scan rereads only files
/// whose size or modification time changed, so this is cheap.
const FOLLOW_EVERY: Duration = Duration::from_secs(2);
const SCAN_LIMIT: u64 = 20;

/// Ask for a notes folder and remember it. Returns the folder.
pub fn choose_folder() -> Result<Option<PathBuf>> {
    let current = selected()?;
    let title = match &current {
        Some(f) => format!(
            "Notes folder · now {} · paste a new absolute path",
            f.display()
        ),
        None => "Notes folder · paste the absolute path of your notes folder".into(),
    };
    let Some(input) = picker::text(&title)? else {
        return Ok(None);
    };
    let input = input.trim();
    if input.is_empty() {
        return Ok(None);
    }
    let folder = crate::interactive::local_path(input.to_owned())?;
    ensure!(
        folder.is_dir(),
        "{} is not an available folder",
        folder.display()
    );
    select(Some(&folder))?;
    Ok(Some(folder))
}

/// One line per note: title, then what to check before relying on it.
pub fn describe(e: &Entry) -> String {
    let mut line = format!("{} · {}", e.concept.title, e.concept.path);
    if e.lifecycle != "stable" {
        line += &format!(" · {}", e.lifecycle);
    }
    for label in &e.labels {
        line += &match *label {
            "incomplete" => " · incomplete, showing last good version".to_owned(),
            "conflict-copy" => " · conflicting copy".to_owned(),
            "has-conflict-copies" => " · has conflicting copies".to_owned(),
            "stale-after-malformed" => " · unreadable review date".to_owned(),
            l => format!(" · {}", l.replace('-', " ")),
        };
    }
    if let Some(r) = &e.replacement {
        line += &format!(" · replaced by {r}");
    }
    line
}

/// Keeps a browse list current: rereads the folder and says what to show.
pub(crate) struct Follow {
    folder: PathBuf,
    tags: Vec<String>,
    view: Option<PathBuf>,
    chosen: Box<dyn Fn() -> Result<Option<PathBuf>> + Send>,
    last: Option<(String, Vec<(String, String)>)>,
}

impl Follow {
    pub(crate) fn new(
        folder: &Path,
        tags: Vec<String>,
        view: Option<&Path>,
        chosen: Box<dyn Fn() -> Result<Option<PathBuf>> + Send>,
    ) -> Self {
        Self {
            folder: folder.to_owned(),
            tags,
            view: view.map(Path::to_owned),
            chosen,
            last: None,
        }
    }

    /// What changed since the last call: new rows, the end of the list
    /// because another folder was chosen, or nothing.
    pub(crate) fn next(&mut self) -> Result<Option<Live>> {
        match (self.chosen)() {
            Ok(Some(f)) if f == self.folder => {}
            Ok(Some(f)) => {
                return Ok(Some(Live::End(format!(
                    "The notes folder is now {}. Open Browse notes folder again.",
                    f.display()
                ))));
            }
            Ok(None) => {
                return Ok(Some(Live::End(
                    "No notes folder is chosen any more.".into(),
                )));
            }
            Err(e) => return Ok(Some(Live::End(format!("Notes folder unknown: {e}")))),
        }
        let (folder, view) = (self.folder.clone(), self.view.clone());
        let report = match super::bounded(SCAN_LIMIT, move || {
            View::open(&folder, view.as_deref())?.scan()
        }) {
            Some(r) => Some(r?),
            None => None,
        };
        let index = View::open(&self.folder, self.view.as_deref())?;
        let state = match report.map(|r| r.state) {
            Some(super::State::Online) => "",
            Some(super::State::Partial) => " · some subfolders unreadable",
            Some(super::State::Offline) => " · folder offline, showing last view",
            None => {
                index.stalled(Some(format!(
                    "the folder did not answer within {SCAN_LIMIT} s"
                )))?;
                " · folder not answering, showing last view"
            }
        };
        let hits = index.find(&self.tags, false, super::Only::All, 500, super::now())?;
        let title = format!(
            "Notes · {}{state}{}",
            self.folder.display(),
            if hits.is_empty() {
                " · no matching notes yet"
            } else {
                ""
            }
        );
        let rows: Vec<(String, String)> = hits
            .iter()
            .map(|e| (e.concept.path.clone(), describe(e)))
            .collect();
        let now = (title, rows);
        if self.last.as_ref() == Some(&now) {
            return Ok(None);
        }
        self.last = Some(now.clone());
        Ok(Some(Live::Rows {
            title: now.0,
            rows: now.1,
        }))
    }
}

/// Pick tags, then a note, and open it with the desktop's default app. The
/// list of notes stays current while it is open.
pub fn browse() -> Result<()> {
    let folder = match selected()? {
        Some(f) => f,
        None => choose_folder()?.context("no notes folder chosen")?,
    };
    let view = View::open(&folder, None)?;
    if super::bounded(SCAN_LIMIT, {
        let folder = folder.clone();
        move || View::open(&folder, None)?.scan()
    })
    .is_none()
    {
        view.stalled(Some(format!(
            "the folder did not answer within {SCAN_LIMIT} s"
        )))?;
    }
    let vocabulary: Vec<String> = view
        .tags()?
        .into_iter()
        .filter_map(|t| t["tag"].as_str().map(str::to_owned))
        .collect();
    let Some(tags) = picker::filter(&vocabulary)? else {
        return Ok(());
    };
    let mut follow = Follow::new(&folder, tags, None, Box::new(selected));
    let (title, rows) = match follow.next()? {
        Some(Live::Rows { title, rows }) => (title, rows),
        Some(Live::End(message)) => anyhow::bail!(message),
        None => unreachable!("the first reading always has rows"),
    };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(FOLLOW_EVERY);
            let update = match follow.next() {
                Ok(Some(u)) => u,
                // A failed reread keeps the last list; the next one may work.
                Ok(None) | Err(_) => continue,
            };
            let end = matches!(update, Live::End(_));
            if tx.send(update).is_err() || end {
                break;
            }
        }
    });
    let path = match picker::choose_live(&title, rows, rx)? {
        Picked::Id(rel) => folder.join(rel),
        Picked::Cancelled => return Ok(()),
        Picked::Ended(message) => {
            eprintln!("{message}");
            return Ok(());
        }
    };
    ensure!(
        path.is_file(),
        "{} is not available right now",
        path.display()
    );
    crate::interactive::open_path(&path.to_string_lossy())
}

/// List what needs attention; open the chosen note.
pub fn review() -> Result<()> {
    let folder = selected()?.context("choose a notes folder first")?;
    let mut notes = super::ui::Notes::default();
    let reply = notes.handle(super::ui::Request::NotesReview {
        folder: folder.to_string_lossy().into_owned(),
    })?;
    let rows: Vec<serde_json::Value> = reply["review"].as_array().cloned().unwrap_or_default();
    ensure!(
        !rows.is_empty(),
        "nothing to review in {}",
        folder.display()
    );
    let lines: Vec<String> = rows
        .iter()
        .map(|r| {
            format!(
                "{} · {}",
                r["name"].as_str().unwrap_or(""),
                r["detail"].as_str().unwrap_or("")
            )
        })
        .collect();
    let Some(i) = picker::choose(&format!("Review · {}", folder.display()), &lines)? else {
        return Ok(());
    };
    let id = rows[i]["id"]
        .as_str()
        .context("nothing to open")?
        .to_owned();
    notes.handle(super::ui::Request::NotesOpen {
        folder: folder.to_string_lossy().into_owned(),
        id,
    })?;
    Ok(())
}

/// Save a new note, or a draft proposal about an existing note.
pub fn new_note() -> Result<()> {
    let folder = selected()?.context("choose a notes folder first")?;
    let Some(title) = picker::text("New note · title")? else {
        return Ok(());
    };
    let view = View::open(&folder, None)?;
    let vocabulary: Vec<String> = view
        .tags()?
        .into_iter()
        .filter_map(|t| t["tag"].as_str().map(str::to_owned))
        .collect();
    let Some(tags) = picker::filter(&vocabulary)? else {
        return Ok(());
    };
    let kinds = [
        "Save as a note".to_owned(),
        "Save as a draft proposal about another note".to_owned(),
    ];
    let Some(kind) = picker::choose("New note · how to save it", &kinds)? else {
        return Ok(());
    };
    let mut source = None;
    if kind == 1 {
        let hits = view.find(&[], false, super::Only::All, 500, super::now())?;
        let rows: Vec<String> = hits.iter().map(describe).collect();
        let Some(i) = picker::choose("Proposal about which note?", &rows)? else {
            return Ok(());
        };
        source = Some(hits[i].concept.path.clone());
    }
    let reply = super::ui::Notes::default().handle(super::ui::Request::NotesAdd {
        folder: folder.to_string_lossy().into_owned(),
        title,
        tags,
        text: None,
        source,
        draft: kind == 1,
    })?;
    let message = match reply["saved"].as_str() {
        Some("local") => format!(
            "Saved {} · {}",
            reply["path"].as_str().unwrap_or(""),
            reply["delivery"].as_str().unwrap_or("")
        ),
        _ => format!(
            "Not confirmed: {} · save the same note again to finish it without a copy",
            reply["reason"]
                .as_str()
                .unwrap_or("the folder did not answer")
        ),
    };
    picker::choose(&message, &["Done".into()])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::{Arc, Mutex},
    };

    fn rows(update: Option<Live>) -> Vec<String> {
        match update {
            Some(Live::Rows { rows, .. }) => rows.into_iter().map(|(id, _)| id).collect(),
            Some(Live::End(m)) => panic!("ended: {m}"),
            None => panic!("no update"),
        }
    }

    #[test]
    fn an_open_list_follows_the_folder_and_ends_on_a_switch() {
        let tmp = tempfile::tempdir().unwrap();
        let (folder, other) = (tmp.path().join("Notes"), tmp.path().join("Other"));
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&other).unwrap();
        let note = |name: &str, tags: &str, status: &str| {
            fs::write(
                folder.join(name),
                format!("---\ntype: Note\ntitle: {name}\ntags: [{tags}]\n{status}---\n"),
            )
            .unwrap()
        };
        note("a.md", "sync", "");
        note("b.md", "home", "");
        let chosen = Arc::new(Mutex::new(Some(folder.clone())));
        let shared = chosen.clone();
        let mut follow = Follow::new(
            &folder,
            vec!["sync".into()],
            Some(&tmp.path().join("view.sqlite")),
            Box::new(move || Ok(shared.lock().unwrap().clone())),
        );
        assert_eq!(rows(follow.next().unwrap()), ["a.md"]);
        assert!(follow.next().unwrap().is_none(), "nothing changed");
        // An inbound note, as a sync tool would write it.
        note("c.md", "sync", "");
        assert_eq!(rows(follow.next().unwrap()), ["a.md", "c.md"]);
        // An inbound edit that changes a label, and a removal.
        note("c.md", "sync", "status: draft\n");
        fs::remove_file(folder.join("a.md")).unwrap();
        match follow.next().unwrap() {
            Some(Live::Rows { rows, .. }) => {
                assert_eq!(rows.len(), 1);
                assert!(rows[0].1.contains("draft"), "{}", rows[0].1);
            }
            _ => panic!("expected rows"),
        }
        // Another folder chosen elsewhere: the list closes, never mixing.
        *chosen.lock().unwrap() = Some(other.clone());
        match follow.next().unwrap() {
            Some(Live::End(m)) => assert!(m.contains("Other"), "{m}"),
            _ => panic!("expected the list to end"),
        }
        *chosen.lock().unwrap() = None;
        assert!(matches!(follow.next().unwrap(), Some(Live::End(_))));
    }
}
