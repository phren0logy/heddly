//! Choosing and browsing a notes folder from Heddly's keyboard menu.
use super::{Entry, View, select, selected};
use crate::picker;
use anyhow::{Context, Result, ensure};
use std::path::PathBuf;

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

/// Pick tags, then a note, and open it with the desktop's default app.
pub fn browse() -> Result<()> {
    let folder = match selected()? {
        Some(f) => f,
        None => choose_folder()?.context("no notes folder chosen")?,
    };
    let view = View::open(&folder, None)?;
    let report = match super::bounded(20, {
        let folder = folder.clone();
        move || View::open(&folder, None)?.scan()
    }) {
        Some(r) => r?,
        None => view.stalled(Some("the folder did not answer within 20 s".into()))?,
    };
    let vocabulary: Vec<String> = view
        .tags()?
        .into_iter()
        .filter_map(|t| t["tag"].as_str().map(str::to_owned))
        .collect();
    let Some(tags) = picker::filter(&vocabulary)? else {
        return Ok(());
    };
    let hits = view.find(&tags, false, false, 500, super::now())?;
    ensure!(
        !hits.is_empty(),
        "no matching notes in {}",
        folder.display()
    );
    let rows: Vec<String> = hits.iter().map(describe).collect();
    let state = match report.state {
        super::State::Online => String::new(),
        super::State::Partial => " · some subfolders unreadable".into(),
        super::State::Offline => " · folder offline, showing last view".into(),
    };
    let Some(i) = picker::choose(&format!("Notes · {}{state}", folder.display()), &rows)? else {
        return Ok(());
    };
    let path = folder.join(&hits[i].concept.path);
    ensure!(
        path.is_file(),
        "{} is not available right now",
        path.display()
    );
    crate::interactive::open_path(&path.to_string_lossy())
}
