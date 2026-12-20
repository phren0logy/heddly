use crate::{
    Kind, dashtext, picker,
    store::{Hit, Library, lookup},
};
use anyhow::{Context, Result, bail, ensure};
#[cfg(unix)]
use std::process::Command;
use std::{collections::HashMap, path::Path};
use uuid::Uuid;

fn vocabulary(db: &Library) -> Result<Vec<String>> {
    Ok(db.tags()?.into_iter().map(|(name, _)| name).collect())
}

pub fn pick(db: &mut Library, path: &Path, kind: Kind, target: String) -> Result<()> {
    edit(db, path, kind, target, None)
}

pub fn draft(db: &mut Library, path: &Path, id: Option<Uuid>) -> Result<()> {
    let drafts = dashtext::list()?;
    ensure!(!drafts.is_empty(), "no available Dashtext drafts");
    let draft = if let Some(id) = id {
        drafts
            .iter()
            .find(|d| d.id == id)
            .context("draft unavailable in active profile")?
    } else {
        let rows = drafts
            .iter()
            .map(|d| format!("{} · {} · {}", d.title, d.id, d.tags.join(", ")))
            .collect::<Vec<_>>();
        let Some(idx) = picker::choose("Dashtext · choose a draft", &rows)? else {
            return Ok(());
        };
        &drafts[idx]
    };
    edit(
        db,
        path,
        Kind::Draft,
        format!("default:{}", draft.id),
        Some(draft),
    )
}

fn edit(
    db: &mut Library,
    path: &Path,
    kind: Kind,
    target: String,
    draft: Option<&dashtext::Draft>,
) -> Result<()> {
    let (source, reference, identity) = kind.clone().binding(target)?;
    if source == "file"
        && let Some(id) = db.replaced_item(&reference, &identity)?
    {
        return repair(db, &id, reference);
    }
    let selected = db.selected(source, &reference, &identity)?;
    let suggestions = vocabulary(db)?;
    let display = draft
        .map(|d| format!("{} · {}", d.title, d.id))
        .unwrap_or_else(|| reference.clone());
    let title = format!("{source} · {display} · {}", path.display());
    let native = draft.map(|d| d.tags.as_slice()).unwrap_or_default();
    let saved = picker::edit(&title, &selected, &suggestions, native, |desired| {
        if let Some(d) = draft {
            ensure!(
                dashtext::list()?.iter().any(|row| row.id == d.id),
                "draft unavailable"
            );
        }
        if matches!(kind, Kind::File) {
            let (_, path, now) = Kind::File.binding(reference.clone())?;
            ensure!(
                path == reference && now == identity,
                "file changed while editing"
            );
        }
        let difference = |a: &[String], b: &[String]| {
            a.iter()
                .filter(|t| !b.iter().any(|x| lookup(x) == lookup(t)))
                .cloned()
                .collect::<Vec<_>>()
        };
        let add = difference(desired, &selected);
        let remove = difference(&selected, desired);
        if !add.is_empty() || !remove.is_empty() {
            db.edit(source, &reference, &identity, &add, &remove)?;
        }
        Ok(())
    })?;
    if saved {
        println!("Saved here");
    }
    Ok(())
}

pub(crate) fn draft_id(hit: &Hit) -> Option<Uuid> {
    if hit.kind != "draft" {
        return None;
    }
    Uuid::parse_str(hit.target.as_ref()?.strip_prefix("default:")?).ok()
}

fn describe(hit: &Hit, titles: &HashMap<Uuid, String>) -> String {
    let label = match draft_id(hit).and_then(|id| titles.get(&id)) {
        Some(title) => format!("{title} · {}", hit.target.as_deref().unwrap_or_default()),
        None => hit
            .target
            .clone()
            .unwrap_or_else(|| format!("unbound · {}", hit.id)),
    };
    let status = crate::status(hit);
    format!(
        "{} · {status} · {label} · {}",
        hit.kind,
        hit.tags.join(", ")
    )
}

pub fn browse(db: &mut Library, path: &Path, use_dashtext: bool, edit_tags: bool) -> Result<()> {
    let Some(tags) = picker::filter(&vocabulary(db)?)? else {
        return Ok(());
    };
    let hits = db.find(&tags, false)?;
    ensure!(!hits.is_empty(), "no matching items");
    let mut titles = HashMap::new();
    if use_dashtext && hits.iter().any(|h| draft_id(h).is_some()) {
        match dashtext::list() {
            Ok(rows) => titles.extend(rows.into_iter().map(|d| (d.id, d.title))),
            Err(err) => eprintln!("Dashtext metadata unavailable: {err}"),
        }
    }
    let rows = hits
        .iter()
        .map(|h| describe(h, &titles))
        .collect::<Vec<_>>();
    let prompt = if edit_tags {
        "Heddly · edit tags on an item"
    } else {
        "Heddly · choose an item to open"
    };
    let Some(idx) = picker::choose(prompt, &rows)? else {
        return Ok(());
    };
    let hit = &hits[idx];
    let target = hit.target.as_ref().context("no local binding")?;
    if hit.kind == "file" && crate::status(hit) != "present" {
        eprintln!(
            "Locate file for {target:?}. Paste an absolute path or file URI, or leave blank to cancel."
        );
        let mut value = String::new();
        std::io::stdin().read_line(&mut value)?;
        if value.trim().is_empty() {
            return Ok(());
        }
        return repair(db, &hit.id, value.trim_end_matches(['\r', '\n']).into());
    }
    if edit_tags {
        if use_dashtext && let Some(id) = draft_id(hit) {
            return draft(db, path, Some(id));
        }
        let kind = match hit.kind.as_str() {
            "file" => Kind::File,
            "app" => Kind::App,
            "draft" => Kind::Draft,
            "url" => Kind::Url,
            _ => bail!("unknown item type"),
        };
        if matches!(kind, Kind::File) {
            ensure!(
                crate::status(hit) == "present",
                "file unavailable or changed"
            );
        }
        return pick(db, path, kind, target.clone());
    }
    open_hit(db, hit)
}

pub(crate) fn open_hit(db: &mut Library, hit: &Hit) -> Result<()> {
    launch(hit)?;
    remember(db, hit);
    Ok(())
}

fn remember(db: &mut Library, hit: &Hit) {
    // The opener already succeeded. Never invite a duplicate launch on a history error.
    if let Err(err) = db.remember_open(&hit.id) {
        eprintln!("Could not update recent items: {err}");
    }
}

// Re-read the active draft list once for the batch. A disappeared draft or
// replaced file must never prevent opening the remaining valid selections.
pub(crate) fn open_many(db: &mut Library, hits: &[&Hit]) -> Vec<String> {
    let drafts = hits
        .iter()
        .any(|h| h.kind == "draft")
        .then(dashtext::list)
        .and_then(Result::ok)
        .unwrap_or_default();
    let mut failed = Vec::new();
    for hit in hits {
        let result = if hit.kind == "draft" {
            draft_id(hit)
                .filter(|id| drafts.iter().any(|d| d.id == *id))
                .context("Draft unavailable")
                .and_then(dashtext::open_verified)
        } else {
            launch(hit)
        };
        if result.is_ok() {
            remember(db, hit);
        } else {
            failed.push(hit.id.clone());
        }
    }
    failed
}

fn launch(hit: &Hit) -> Result<()> {
    let target = hit.target.as_ref().context("no local binding")?;
    match hit.kind.as_str() {
        "draft" => {
            return dashtext::open(
                draft_id(hit).context("only default: drafts are mapped to Dashtext")?,
            );
        }
        "file" => ensure!(
            crate::status(hit) == "present",
            "file unavailable or changed"
        ),
        "url" => {
            Kind::Url.binding(target.clone())?;
        }
        _ => bail!("no opener for this app reference"),
    }
    #[cfg(windows)]
    {
        crate::windows::open(target)
    }
    #[cfg(unix)]
    {
        open_desktop(target)
    }
}

/// Open a local file or web address with the desktop's default app.
pub(crate) fn open_path(target: &str) -> Result<()> {
    #[cfg(windows)]
    {
        crate::windows::open(target)
    }
    #[cfg(unix)]
    {
        open_desktop(target)
    }
}

#[cfg(unix)]
fn open_desktop(target: &str) -> Result<()> {
    let result = Command::new(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    })
    .arg(target)
    .stdout(std::process::Stdio::null())
    .stdin(std::process::Stdio::null())
    .status()
    .context("cannot start the desktop opener")?;
    ensure!(result.success(), "could not open selected item");
    Ok(())
}

pub fn prompt(db: &mut Library, path: &Path, input: Option<String>) -> Result<()> {
    let input = match input {
        Some(s) => s,
        None => {
            let Some(s) = picker::target()? else {
                return Ok(());
            };
            s
        }
    };
    if let Some(id) = input.strip_prefix("dashtext://open/") {
        return draft(db, path, Some(Uuid::parse_str(id)?));
    }
    if input.to_ascii_lowercase().starts_with("https://")
        || input.to_ascii_lowercase().starts_with("http://")
    {
        return pick(db, path, Kind::Url, input);
    }
    let file = local_path(input)?;
    if file.try_exists()? {
        return pick(
            db,
            path,
            Kind::File,
            file.to_str().context("expected UTF-8 path")?.into(),
        );
    }
    // Defer the binding until the user has saved the file and confirms the edit.
    // Resolve the parent now so a later change to a symlink cannot redirect it.
    let parent = crate::canonicalize(file.parent().context("missing directory")?)?;
    ensure!(parent.is_dir(), "invalid destination directory");
    let target = parent.join(file.file_name().context("missing file name")?);
    let value = target.to_str().context("expected UTF-8 path")?;
    let title = format!("New file · {value} · confirm after saving");
    picker::edit(&title, &[], &vocabulary(db)?, &[], |names| {
        if names.is_empty() {
            return Ok(());
        }
        let (_, reference, identity) = Kind::File
            .binding(value.into())
            .context("Save the file first")?;
        ensure!(reference == value, "destination changed");
        db.tag("file", &reference, &identity, names)?;
        Ok(())
    })?;
    Ok(())
}

fn copy_location(db: &Library, folder: bool) -> Result<()> {
    let Some(tags) = picker::filter(&vocabulary(db)?)? else {
        return Ok(());
    };
    let mut paths = std::collections::BTreeSet::new();
    for hit in db.find(&tags, false)? {
        if hit.kind != "file" || crate::status(&hit) != "present" {
            continue;
        }
        let Some(file) = hit.target else { continue };
        if folder {
            let dir = Path::new(&file).parent().context("missing parent")?;
            paths.insert(dir.join("").display().to_string());
        } else {
            paths.insert(file);
        }
    }
    ensure!(!paths.is_empty(), "no matching local files");
    let paths = paths.into_iter().collect::<Vec<_>>();
    let title = if folder {
        "Copy folder path for Save As"
    } else {
        "Copy file path for Open"
    };
    if let Some(idx) = picker::choose(title, &paths)? {
        copy_path(&paths[idx])?;
    }
    Ok(())
}

pub fn menu(db: &mut Library, path: &Path) -> Result<()> {
    let options = [
        "Tag a file or link",
        "Find and open",
        "Edit existing tags",
        "Tag a Dashtext draft",
        "Copy file path for Open",
        "Copy folder path for Save As",
        "Browse notes folder",
        "Choose notes folder",
        "Review notes folder",
        "New note in notes folder",
    ]
    .map(str::to_owned);
    // Host-only Draft and clipboard helpers are unavailable in the sandbox.
    let available: Vec<String> = if crate::flatpak() {
        options[..3].iter().chain(&options[6..]).cloned().collect()
    } else {
        options.to_vec()
    };
    loop {
        let choice = picker::choose("Heddly · Only here", &available)?
            .and_then(|i| options.iter().position(|o| *o == available[i]));
        let result = match choice {
            Some(0) => prompt(db, path, None),
            Some(1) => browse(db, path, false, false),
            Some(2) => browse(db, path, false, true),
            Some(3) => draft(db, path, None),
            Some(4) => copy_location(db, false),
            Some(5) => copy_location(db, true),
            Some(6) => crate::okf::browse::browse(),
            Some(7) => crate::okf::browse::choose_folder().map(|_| ()),
            Some(8) => crate::okf::browse::review(),
            Some(9) => crate::okf::browse::new_note(),
            _ => return Ok(()),
        };
        match result {
            Ok(()) => return Ok(()),
            Err(err) => {
                picker::choose(&format!("Heddly · {err}"), &["Return to menu".into()])?;
            }
        }
    }
}

#[cfg(windows)]
pub(crate) fn copy_path(value: &str) -> Result<()> {
    clipboard_win::set_clipboard_string(value)
        .map_err(|e| anyhow::anyhow!("clipboard copy failed: {e}"))
}

#[cfg(unix)]
pub(crate) fn copy_path(value: &str) -> Result<()> {
    use std::{io::Write, process::Stdio};
    let mut clip = Command::new(if cfg!(target_os = "macos") {
        "pbcopy"
    } else {
        "wl-copy"
    })
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .spawn()
    .context("cannot start the clipboard helper")?;
    clip.stdin
        .take()
        .context("cannot send path")?
        .write_all(value.as_bytes())?;
    ensure!(clip.wait()?.success(), "clipboard copy failed");
    Ok(())
}

pub(crate) fn local_path(input: String) -> Result<std::path::PathBuf> {
    let file = if input.starts_with("file:") {
        let uri = url::Url::parse(&input)?;
        ensure!(
            uri.fragment().is_none() && uri.query().is_none(),
            "ambiguous file URI"
        );
        uri.to_file_path()
            .map_err(|_| anyhow::anyhow!("expected a local file URI"))?
    } else {
        std::path::PathBuf::from(input)
    };
    ensure!(file.is_absolute(), "use an absolute path or a web address");
    Ok(file)
}

pub fn repair(db: &mut Library, id: &str, path: String) -> Result<()> {
    let path = local_path(path)?
        .into_os_string()
        .into_string()
        .map_err(|_| anyhow::anyhow!("Expected UTF-8 path"))?;
    let plan = db.review_file(id, path)?;
    if let Some(c) = &plan.conflict {
        bail!(
            "File belongs to {} {:?}. Original item {} {:?}. Neither changed.",
            c.id,
            c.tags,
            id,
            c.original_tags
        );
    }
    eprintln!("Previous  {:?}\nSelected  {:?}", plan.old, plan.path);
    eprintln!(
        "{}",
        match plan.evidence {
            "sameFileNumber" => "Same device and file number. Numbers can be reused.",
            "sameBytes" => "Bytes match the first synced copy.",
            _ => "No verified match. Check the selected file.",
        }
    );
    eprintln!(
        "If this item has never synced, the selected path may be shared on first sync.\nType repair to confirm or press Enter to cancel."
    );
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if answer.trim() == "repair" {
        db.repair_file(plan)?;
        println!("Repaired {id}");
    }
    Ok(())
}
