//! One private pipe per window. The client never supplies an identity on save.
#[cfg(unix)]
use crate::review::Review;
use crate::{
    Kind, Library, dashtext, interactive,
    search::{Catalogue, Index, Scope, Scorer},
    store::{label, lookup},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(clap::Subcommand)]
pub enum Launch {
    Browse,
    /// The notes folder: browse, review and add notes.
    Notes,
    /// Review existing tag suggestions for a local item by ID. Requires --review.
    Item {
        id: uuid::Uuid,
    },
    App {
        target: String,
    },
    Url {
        target: String,
    },
    File {
        #[arg(allow_hyphen_values = true)]
        path: std::path::PathBuf,
    },
    Draft {
        id: uuid::Uuid,
    },
}

impl Launch {
    // The shell may have a different working directory and HEDDLY_DB.
    pub fn run(self, db: &Path, review: bool) -> Result<()> {
        ensure!(!db.as_os_str().is_empty(), "Missing library path");
        ensure!(
            !review || !matches!(self, Self::Browse | Self::Notes),
            "review requires a target"
        );
        let item = matches!(self, Self::Item { .. });
        ensure!(!item || review, "item requires --review");
        let mut payload = match self {
            Self::Item { id } => {
                Library::open(db)?.review_target(&id.to_string())?;
                json!({"kind":"item","target":id.to_string()})
            }
            Self::App { target } => json!({"kind":"app","target":target}),
            Self::Url { target } => json!({"kind":"url","target":target}),
            Self::Browse => json!({"kind":"browse"}),
            Self::Notes => json!({"kind":"notes"}),
            Self::File { path } => {
                json!({"kind":"file","target":std::path::absolute(path)?.to_str().context("Expected UTF-8 path")?})
            }
            Self::Draft { id } => json!({"kind":"draft","target":format!("default:{id}")}),
        };
        payload["db"] = json!(
            std::path::absolute(db)?
                .to_str()
                .context("Expected UTF-8 database path")?
        );
        #[cfg(windows)]
        ensure!(!review, "Suggestion review is unavailable on Windows");
        #[cfg(unix)]
        if review {
            let input = Review::read(&Library::open(db)?, item)?;
            return input.dispatch(db, |ticket| {
                payload["ticket"] = json!(ticket);
                payload["reviewKind"] = payload["kind"].take();
                payload["kind"] = json!("review");
                Self::summon(payload)
            });
        }
        Self::summon(payload)
    }

    #[cfg(target_os = "macos")]
    fn summon(payload: Value) -> Result<()> {
        use std::process::{Command, Stdio};
        let exe = std::env::current_exe()?;
        let helpers = exe.parent().context("Missing helper directory")?;
        ensure!(
            helpers.ends_with("Contents/Helpers"),
            "Run summon with the helper inside Heddly.app"
        );
        let panel = helpers.parent().unwrap().join("MacOS/Heddly");
        // A dedicated panel inherits only this library. Keep references off argv
        // and don't let a detached window hold the calling app's pipes open.
        let mut child = Command::new(panel)
            .arg("--summon")
            .env(
                "HEDDLY_DB",
                payload["db"].as_str().context("Missing library")?,
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Cannot launch Heddly.app")?;
        serde_json::to_writer(child.stdin.take().unwrap(), &payload)?;
        Ok(())
    }

    #[cfg(windows)]
    fn summon(payload: Value) -> Result<()> {
        use std::process::{Command, Stdio};
        let picker = std::env::current_exe()?.with_file_name("HeddlyPicker.exe");
        let mut child = Command::new(picker)
            .arg("--summon")
            .env(
                "HEDDLY_DB",
                payload["db"].as_str().context("Missing library")?,
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Install HeddlyPicker.exe beside heddly.exe")?;
        serde_json::to_writer(child.stdin.take().unwrap(), &payload)?;
        Ok(())
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    fn summon(payload: Value) -> Result<()> {
        let result = std::process::Command::new("omarchy-shell")
            .args(["shell", "summon", "local.heddly"])
            .arg(payload.to_string())
            .output()?;
        ensure!(
            result.status.success() && result.stdout.trim_ascii() == b"ok",
            "Overlay unavailable"
        );
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    #[cfg(unix)]
    BeginItem {
        id: String,
        ticket: String,
    },
    Begin {
        ticket: Option<String>,
        kind: Kind,
        target: String,
    },
    Search {
        text: String,
        tags: Vec<String>,
        #[serde(default)]
        scope: Scope,
        #[serde(default)]
        offset: usize,
        #[serde(default)]
        refresh: bool,
    },
    Collect {
        id: Option<String>,
    },
    ApplyBasket {
        items: Vec<Collected>,
        tags: Vec<String>,
    },
    OpenProject {
        ids: Vec<String>,
    },
    Catalogue {
        text: String,
        unused: bool,
        offset: usize,
        exclude: Option<String>,
    },
    ChangeTag {
        old: String,
        new: String,
        merge: bool,
        version: i64,
    },
    Locate {
        text: String,
    },
    ConfirmRepair,
    Link {
        id: String,
        text: String,
    },
    Target {
        text: String,
    },
    Back,
    Query {
        text: String,
    },
    Choose {
        id: String,
        edit: bool,
    },
    Save {
        tags: Vec<String>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Collected {
    library: String,
    kind: Kind,
    target: String,
    identity: String,
}

struct Edit {
    expected_item: Option<String>,
    original: String,
    kind: Kind,
    reference: String,
    identity: String,
    initial: Vec<String>,
    offered: Arc<Mutex<Vec<String>>>,
}

fn draft(target: &str) -> Result<dashtext::Draft> {
    let id = target
        .strip_prefix("default:")
        .context("Only default drafts are supported")?
        .parse::<uuid::Uuid>()?;
    dashtext::list()?
        .into_iter()
        .find(|d| d.id == id)
        .context("Draft unavailable in active profile")
}

impl Edit {
    fn save(&self, db: &mut Library, tags: Vec<String>) -> Result<()> {
        let (source, path, identity) = self.kind.clone().binding(self.original.clone())?;
        ensure!(
            path == self.reference && identity == self.identity,
            "File changed. Reopen the editor."
        );
        if source == "draft" {
            draft(&path)?;
        }
        let tags = tags.iter().map(|s| label(s)).collect::<Result<Vec<_>>>()?;
        let difference = |a: &[String], b: &[String]| {
            let keys: std::collections::HashSet<_> = b.iter().map(|s| lookup(s)).collect();
            a.iter()
                .filter(|s| !keys.contains(&lookup(s)))
                .cloned()
                .collect::<Vec<_>>()
        };
        let add = difference(&tags, &self.initial);
        let remove = difference(&self.initial, &tags);
        if !add.is_empty() || !remove.is_empty() {
            let (checked, typed): (Vec<_>, Vec<_>) = add
                .into_iter()
                .partition(|name| self.offered.lock().unwrap().contains(name));
            db.edit_checked(
                (source, &path, &identity),
                self.expected_item.as_deref(),
                &typed,
                &remove,
                &checked,
            )?;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Session {
    locating: Option<(String, String)>,
    repair: Option<crate::store::Repair>,
    edit: Option<Edit>,
    #[cfg(unix)]
    waiting: Option<io::BufReader<std::os::unix::net::UnixStream>>,
    index: Option<Index>,
    catalogue: Catalogue,
    scorer: Option<Scorer>,
}

impl Session {
    fn begin(&mut self, db: &Library, kind: Kind, original: String) -> Result<Value> {
        ensure!(self.edit.is_none(), "Editor already open");
        if matches!(kind, Kind::File) {
            ensure!(Path::new(&original).is_absolute(), "Expected absolute path");
        }
        let (source, reference, identity) = kind.clone().binding(original.clone())?;
        if source == "file"
            && let Some(id) = db.replaced_item(&reference, &identity)?
        {
            self.locating = Some((id, reference.clone()));
            return Ok(json!({"locate":reference,"changed":true}));
        }
        let initial = db.selected(source, &reference, &identity)?;
        let mut title = reference.clone();
        let mut native = vec![];
        if source == "draft" {
            let d = draft(&reference)?;
            title = d.title;
            native = d.tags;
        }
        let view = json!({"mode":"edit","title":title,"tags":initial,"native":native});
        ensure!(
            view.to_string().len() < 48000,
            "Selection too large. Use the terminal picker."
        );
        self.edit = Some(Edit {
            expected_item: None,
            original,
            kind,
            reference,
            identity,
            initial,
            offered: Default::default(),
        });
        Ok(view)
    }

    fn handle(&mut self, db: &mut Library, request: Request) -> Result<Value> {
        // A confirmation only applies to the immediately preceding review.
        let pending = self.repair.take();
        if !matches!(request, Request::Locate { .. } | Request::ConfirmRepair) {
            self.locating = None;
        }
        match request {
            #[cfg(unix)]
            Request::BeginItem { id, ticket } => {
                let (review, _) = Review::receive(&ticket)?;
                let hit = db.review_target(&id)?;
                let kind = serde_json::from_value(json!(hit.kind))?;
                let target = hit.target.context("No local binding")?;
                let mut view = self.begin(db, kind, target.clone())?;
                let edit = self.edit.as_mut().context("Item changed. Review again.")?;
                if edit.reference != target || !crate::same_identity(&hit.identity, &edit.identity)
                {
                    self.edit = None;
                    bail!("Item changed. Review again.");
                }
                edit.expected_item = Some(hit.id);
                *edit.offered.lock().unwrap() = review.names.clone();
                view["review"] = json!(review);
                Ok(view)
            }
            Request::Begin {
                kind,
                target,
                ticket,
            } => {
                #[cfg(windows)]
                ensure!(ticket.is_none(), "Review unavailable on Windows");
                #[cfg(unix)]
                let review = ticket.as_deref().map(Review::receive).transpose()?;
                #[cfg(windows)]
                return self.begin(db, kind, target);
                #[cfg(unix)]
                {
                    let mut view = self.begin(db, kind, target)?;
                    if self.locating.is_some() {
                        return Ok(view);
                    }
                    if let Some((mut review, reader)) = review {
                        let edit = self.edit.as_mut().unwrap();
                        review
                            .prefill
                            .retain(|t| !edit.initial.iter().any(|v| lookup(t) == lookup(v)));
                        *edit.offered.lock().unwrap() = review.names.clone();
                        if review.pending {
                            self.waiting = Some(reader);
                        }
                        view["review"] = json!(review);
                    }
                    Ok(view)
                }
            }
            Request::Back => {
                self.edit = None;
                Ok(json!({"back":true}))
            }
            Request::Catalogue {
                text,
                unused,
                offset,
                exclude,
            } => self.catalogue.page(
                db,
                self.scorer.get_or_insert_with(Scorer::default),
                &text,
                unused,
                offset,
                exclude.as_deref(),
            ),
            Request::ChangeTag {
                old,
                new,
                merge,
                version,
            } => {
                ensure!(self.edit.is_none(), "Editor already open");
                let changed = db.change_tag(&old, &new, merge, Some(version))?;
                self.catalogue = Catalogue::default();
                self.index = None;
                Ok(json!({"changed":changed}))
            }
            Request::Locate { text } => {
                let (id, old) = self
                    .locating
                    .as_ref()
                    .context("Select a file to repair first")?;
                let path = interactive::local_path(text)?
                    .into_os_string()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("Expected UTF-8 path"))?;
                let repair = db.review_file(id, path)?;
                ensure!(old == &repair.old, "Binding changed. Search again.");
                let result = json!({"repair":repair});
                if repair.conflict.is_none() {
                    self.repair = Some(repair);
                }
                Ok(result)
            }
            Request::ConfirmRepair => {
                let repair = pending.context("Review the selected file first")?;
                let id = repair.id.clone();
                db.repair_file(repair)?;
                self.locating = None;
                self.index = None;
                Ok(json!({"repaired":id}))
            }
            Request::Link { id, text } => {
                ensure!(self.edit.is_none(), "Editor already open");
                let hit = self
                    .index
                    .as_ref()
                    .context("Search first")?
                    .selection(&id)?;
                ensure!(hit.target.is_none(), "Already linked");
                let kind: Kind = serde_json::from_value(json!(hit.kind))?;
                let target = match kind {
                    Kind::File => interactive::local_path(text)?
                        .to_str()
                        .context("Expected UTF-8 path")?
                        .to_owned(),
                    Kind::Draft => format!(
                        "default:{}",
                        text.strip_prefix("dashtext://open/").unwrap_or(&text)
                    ),
                    _ => text,
                };
                let (source, target, identity) = kind.binding(target)?;
                if source == "draft" {
                    draft(&target)?;
                }
                db.bind_local(id.parse()?, source, &target, &identity)?;
                self.index = None;
                Ok(json!({"linked":id}))
            }
            Request::Target { text } => {
                if let Some(id) = text.strip_prefix("dashtext://open/") {
                    return self.begin(db, Kind::Draft, format!("default:{id}"));
                }
                if text.to_ascii_lowercase().starts_with("http://")
                    || text.to_ascii_lowercase().starts_with("https://")
                {
                    return self.begin(db, Kind::Url, text);
                }
                let file = interactive::local_path(text)?;
                if !file.try_exists()? {
                    ensure!(
                        file.parent().is_some_and(|p| p.is_dir()),
                        "Missing destination directory"
                    );
                    // A modal overlay can't hold the keyboard while a user saves
                    // in another app. Hand this flow to the existing terminal UI.
                    return Ok(json!({"deferred":file}));
                }
                self.begin(
                    db,
                    Kind::File,
                    file.to_str().context("Expected UTF-8 path")?.into(),
                )
            }
            Request::Collect { id } => {
                if let Some(id) = id {
                    ensure!(self.edit.is_none(), "Editor already open");
                    let hit = self
                        .index
                        .as_ref()
                        .context("Search first")?
                        .selection(&id)?;
                    let target = hit.target.as_ref().context("Link this item first")?;
                    ensure!(
                        hit.kind != "file" || crate::status(hit) == "present",
                        "File unavailable or changed"
                    );
                    return Ok(
                        json!({"item":{"library":db.library_id()?,"kind":hit.kind,"target":target,"identity":hit.identity}}),
                    );
                }
                let edit = self.edit.as_ref().context("No item selected")?;
                Ok(
                    json!({"item":{"library":db.library_id()?,"kind":edit.kind,"target":edit.reference,"identity":edit.identity}}),
                )
            }
            Request::ApplyBasket { items, tags } => {
                ensure!(self.edit.is_none() && items.len() <= 32, "Invalid basket");
                let library = db.library_id()?;
                ensure!(
                    items.iter().all(|item| item.library == library),
                    "Basket belongs to another library"
                );
                let drafts = items
                    .iter()
                    .any(|i| matches!(i.kind, Kind::Draft))
                    .then(dashtext::list)
                    .transpose()?;
                let mut targets = Vec::new();
                for item in items {
                    let binding = item.kind.binding(item.target.clone())?;
                    ensure!(
                        binding.1 == item.target
                            && crate::same_identity(&item.identity, &binding.2),
                        "Item changed. Remove it and collect it again."
                    );
                    if binding.0 == "draft" {
                        ensure!(
                            drafts
                                .iter()
                                .flatten()
                                .any(|d| format!("default:{}", d.id) == item.target),
                            "Draft unavailable in active profile"
                        );
                    }
                    targets.push(binding);
                }
                db.add_many(&targets, &tags)?;
                self.index = None;
                self.catalogue = Catalogue::default();
                Ok(json!({"applied":true}))
            }
            Request::OpenProject { ids } => {
                ensure!(self.edit.is_none(), "Editor already open");
                self.index
                    .as_mut()
                    .context("Preview a project first")?
                    .open_project(db, ids)
            }
            Request::Search {
                text,
                tags,
                scope,
                offset,
                refresh,
            } => {
                if refresh {
                    self.index = None;
                }
                ensure!(self.edit.is_none(), "Editor already open");
                let index = self.index.get_or_insert_with(Index::default);
                index.load(db, tags, scope)?;
                index.query(
                    &text,
                    self.scorer.get_or_insert_with(Scorer::default),
                    offset,
                )
            }
            Request::Query { text } => {
                // Tag completion is shared by single-item and basket editing.
                let matches = db.suggest(&text, 30)?;
                let create = if matches.exact.is_none() {
                    label(&text).ok()
                } else {
                    None
                };
                Ok(json!({"rows":matches.suggestions,"create":create}))
            }
            Request::Choose { id, edit } => {
                ensure!(self.edit.is_none(), "Editor already open");
                let results = self.index.as_ref().context("Search first")?;
                let hit = results.selection(&id)?;
                if hit.target.is_none() {
                    return Ok(json!({"link":id,"kind":hit.kind}));
                }
                if hit.kind == "file" && crate::status(hit) != "present" {
                    let old = hit.target.as_ref().unwrap();
                    self.locating = Some((id, old.clone()));
                    return Ok(json!({"locate":old,"changed":crate::status(hit)=="needs-review"}));
                }
                ensure!(
                    results.scope != Scope::Missing,
                    "File available again. Refresh results."
                );
                if matches!(results.scope, Scope::Files | Scope::Folders) {
                    crate::search::copy(hit, results.scope)?;
                    return Ok(json!({"done":true}));
                }
                if !edit {
                    interactive::open_hit(db, hit)?;
                    return Ok(json!({"done":true}));
                }
                if hit.kind == "file" {
                    ensure!(
                        crate::status(hit) == "present",
                        "File unavailable or changed"
                    );
                }
                let kind = serde_json::from_value(json!(hit.kind))?;
                self.begin(db, kind, hit.target.clone().context("No local binding")?)
            }
            Request::Save { tags } => {
                self.edit
                    .as_ref()
                    .context("No editor open")?
                    .save(db, tags)?;
                if self.index.take().is_some() {
                    self.edit = None;
                    return Ok(json!({"back":true}));
                }
                Ok(json!({"done":true}))
            }
        }
    }
}

pub fn run(path: &Path) -> Result<()> {
    let mut input = io::stdin().lock();
    let mut session = Session::default();
    let mut notes = crate::okf::ui::Notes::default();
    let mut db = Library::open(path);
    loop {
        let mut line = String::new();
        if input.by_ref().take(65537).read_line(&mut line)? == 0 {
            return Ok(());
        }
        let result = (|| -> Result<Value> {
            ensure!(
                line.len() <= 65536 && line.ends_with('\n'),
                "Incomplete or oversized picker request"
            );
            // The notes folder needs no library, so it works before setup.
            let value: Value = serde_json::from_str(&line)?;
            if value["op"]
                .as_str()
                .is_some_and(|op| op.starts_with("notes"))
            {
                return notes.handle(serde_json::from_value(value)?);
            }
            let db = db
                .as_mut()
                .map_err(|_| anyhow::anyhow!("Cannot open the selected library"))?;
            let data = session.handle(db, serde_json::from_str(&line)?)?;
            if data.to_string().len() > 262144 {
                bail!("Response too large. Use the terminal picker.");
            }
            Ok(data)
        })();
        let reply = result.unwrap_or_else(|e| json!({"error":format!("{e:#}")}));
        // Serialize each whole line with background events. Never hold the
        // output lock while waiting for another request.
        let mut output = io::stdout().lock();
        writeln!(output, "{reply}")?;
        output.flush()?;
        drop(output);
        #[cfg(unix)]
        if let Some(mut reader) = session.waiting.take() {
            let offered = Arc::clone(&session.edit.as_ref().unwrap().offered);
            std::thread::spawn(move || {
                let (names, unavailable) = match crate::review::read_line(&mut reader) {
                    Ok(r) if r.names.len() <= 5 => (r.names, r.unavailable),
                    _ => (vec![], true),
                };
                *offered.lock().unwrap() = names.clone();
                let event = json!({"event":"suggestions","names":names,"unavailable":unavailable});
                let _ = writeln!(io::stdout().lock(), "{event}");
            });
        }
        if reply["done"] == true || !line.ends_with('\n') {
            return Ok(());
        }
    }
}
