mod api;
mod dashtext;
#[cfg(unix)]
mod integrations;
mod interactive;
mod okf;
mod overlay;
mod picker;
#[cfg(unix)]
mod provider;
#[cfg(unix)]
mod review;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use dunce::canonicalize;
#[cfg(unix)]
use fs::canonicalize;
mod embed;
mod search;
mod semantic;
mod settings;
mod store;
mod sync;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::json;
use std::{fs, path::PathBuf};
use url::Url;
use uuid::Uuid;

use store::Library;

#[derive(Parser)]
#[command(
    version,
    about = "Tag local references and synchronize tags over Tailscale."
)]
struct Cli {
    /// Override the private library path for this process.
    #[arg(long, global = true, env = "HEDDLY_DB")]
    db: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a new library. Never overwrites an existing file.
    Init,
    /// Read one versioned JSON request on stdin and write a JSON response.
    Api,
    /// Read a picker settings request as JSON on stdin.
    Settings,
    /// Manage automatic sync over Tailscale. Defaults to local status.
    Sync(sync::Options),
    /// Experimental: tag search over a plain folder of OKF Markdown notes.
    /// Keeps its own rebuildable view and never edits existing files.
    Okf(okf::Options),
    /// Show or select a local model, warm the enabled 0.6B model, or install it.
    /// Only install downloads.
    Semantic {
        #[arg(value_parser = ["off", "lightweight", "warmup", "login", "install"])]
        profile: Option<String>,
        /// With install: the folder holding the verified ONNX export.
        #[arg(long)]
        onnx: Option<PathBuf>,
    },
    #[cfg(unix)]
    #[command(hide = true)]
    SemanticWorker { socket: PathBuf },
    /// Serve one graphical picker over newline-delimited JSON until stdin closes.
    Overlay,
    #[cfg(unix)]
    #[command(hide = true)]
    ReviewWorker,
    /// Run one Dashtext action step from stdin. Used by integrations/dashtext/heddly-action.
    #[cfg(unix)]
    #[command(hide = true)]
    DashtextAction,
    /// Print Folio details rows for one file. Used by integrations/folio/heddly/details.
    #[cfg(unix)]
    #[command(hide = true)]
    FolioDetails { file: String },
    /// Bridge the picker's review pipes to one local socket client.
    #[cfg(target_os = "linux")]
    #[command(hide = true)]
    ReviewSocket,
    #[cfg(windows)]
    #[command(hide = true)]
    Desktop,
    /// Open the installed graphical picker.
    Summon {
        /// Read an optional excerpt, suggested names or staged tags as JSON on stdin.
        #[arg(long, global = true)]
        review: bool,
        #[command(subcommand)]
        action: overlay::Launch,
    },
    /// Launch the keyboard menu for tagging, retrieving and choosing save locations.
    Menu,
    /// Paste a file path, file URI, draft link or web address explicitly.
    Prompt { target: Option<String> },
    /// Edit the tags on one explicit reference with the keyboard.
    Pick { kind: Kind, target: String },
    /// Choose a saved draft or edit tags for an explicit Dashtext UUID.
    Dashtext { id: Option<Uuid> },
    /// Search by tag, then choose an item to open.
    Browse {
        /// Also show titles from the active Dashtext profile.
        #[arg(long)]
        dashtext: bool,
        /// Edit the selected item's tags instead of opening it.
        #[arg(long)]
        edit: bool,
    },
    /// Assign one or more tags in one transaction. Prints the item ID.
    Tag {
        #[arg(value_enum)]
        kind: Kind,
        /// File path, HTTP(S) URL, Dashtext library-alias:UUID or app namespace:external-id.
        target: String,
        #[arg(required = true)]
        tags: Vec<String>,
    },
    /// Link a remote item to an explicit local target without sharing its location.
    Link {
        item: Uuid,
        kind: Kind,
        target: String,
    },
    /// Review a moved or replaced local file. Type "repair" to confirm.
    Repair { item: Uuid, path: String },
    /// Remove a tag from the item identified by its Heddly ID.
    Untag { item: Uuid, tag: String },
    /// Rename a tag and keep its previous name searchable.
    Rename { old: String, new: String },
    /// Merge two current display names and retain the source as an alias.
    Merge { source: String, destination: String },
    /// Return items matching all tags. Includes sub-tags unless --exact is set.
    Find {
        #[arg(long)]
        exact: bool,
        tags: Vec<String>,
    },
    /// List tag names and item counts.
    Tags,
    /// Regenerate search tables from Automerge, keeping local bindings.
    Reindex,
}

#[derive(Clone, ValueEnum, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    File,
    Url,
    Draft,
    /// An application's stable namespace:external-id reference.
    App,
}

impl Kind {
    fn as_str(&self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Url => "url",
            Self::Draft => "draft",
            Self::App => "app",
        }
    }

    fn binding(self, target: String) -> Result<(&'static str, String, String)> {
        ensure!(
            !target.chars().any(char::is_control),
            "control character in target"
        );
        match self {
            Self::File => {
                let path = canonicalize(&target).context("cannot resolve file")?;
                #[cfg(windows)]
                ensure!(
                    windows::local_drive(&path),
                    "Choose a file on a local drive"
                );
                let meta = path.metadata()?;
                ensure!(meta.is_file(), "expected a regular file");
                let identity = path_identity(&path, &meta)?;
                let path = path
                    .into_os_string()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("expected UTF-8 path"))?;
                Ok((self.as_str(), path, identity))
            }
            Self::Url => {
                let url = Url::parse(&target)?;
                ensure!(
                    matches!(url.scheme(), "http" | "https")
                        && url.has_host()
                        && url.username().is_empty()
                        && url.password().is_none()
                        && !target.contains(char::is_whitespace),
                    "expected an HTTP(S) URL without credentials or whitespace"
                );
                Ok((self.as_str(), target, String::new()))
            }
            Self::App => {
                let (namespace, external) = target
                    .split_once(':')
                    .context("expected namespace:external-id")?;
                ensure!(
                    !namespace.is_empty()
                        && namespace
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                        && !external.trim().is_empty(),
                    "invalid app reference"
                );
                Ok((self.as_str(), target, String::new()))
            }
            Self::Draft => {
                let (library, id) = target
                    .split_once(':')
                    .context("expected library-alias:UUID")?;
                ensure!(
                    !library.trim().is_empty() && library.trim() == library,
                    "invalid library alias"
                );
                Ok((
                    self.as_str(),
                    format!("{library}:{}", Uuid::parse_str(id)?),
                    String::new(),
                ))
            }
        }
    }
}

#[cfg(unix)]
fn unix_identity(meta: &fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    let number = format!("{}:{}", meta.dev(), meta.ino());
    // A deleted file's inode can be reused even at the same path. Birth
    // time survives ordinary in-place edits, unlike ctime and mtime.
    match meta
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
    {
        Some(time) => format!("{number}@{}", time.as_nanos()),
        None => number,
    }
}

#[cfg(test)]
fn file_identity(path: &std::path::Path) -> Result<String> {
    path_identity(path, &path.symlink_metadata()?)
}

fn path_identity(_path: &std::path::Path, _meta: &fs::Metadata) -> Result<String> {
    #[cfg(unix)]
    {
        Ok(unix_identity(_meta))
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let file = fs::File::options().access_mode(0).open(_path)?;
        windows::identity(&file)
    }
}

fn handle_identity(file: &fs::File) -> Result<String> {
    #[cfg(unix)]
    {
        Ok(unix_identity(&file.metadata()?))
    }
    #[cfg(windows)]
    {
        windows::identity(file)
    }
}

// Older pilot bindings contain only device and inode. Never weaken a
// binding that already recorded a birth time if it later becomes unreadable.
fn same_identity(stored: &str, actual: &str) -> bool {
    stored == actual
        || actual
            .split_once('@')
            .is_some_and(|(number, _)| number == stored)
}

fn status(hit: &store::Hit) -> &'static str {
    match (&hit.target, hit.kind.as_str()) {
        (None, _) => "unbound",
        (Some(path), "file") => match fs::metadata(path) {
            Ok(meta)
                if meta.is_file()
                    && !hit.identity.is_empty()
                    && path_identity(path.as_ref(), &meta)
                        .is_ok_and(|id| same_identity(&hit.identity, &id))
                    && canonicalize(path).is_ok_and(|p| p.as_os_str() == path.as_str()) =>
            {
                "present"
            }
            Ok(_) => "needs-review",
            Err(_) => "unavailable",
        },
        _ => "reference",
    }
}

fn flatpak() -> bool {
    cfg!(target_os = "linux")
        && std::env::var("FLATPAK_ID").as_deref() == Ok("io.github.phren0logy.Heddly")
}

fn default_path() -> Result<PathBuf> {
    if let Some(root) = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Ok(root.join("heddly/library.db"));
    }
    #[cfg(windows)]
    let home = std::env::var_os("LOCALAPPDATA");
    #[cfg(unix)]
    let home = std::env::var_os("HOME");
    let home = home
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .context("use --db PATH or set HEDDLY_DB")?;
    #[cfg(target_os = "macos")]
    let folder = "Library/Application Support/Heddly";
    #[cfg(windows)]
    let folder = "Heddly";
    #[cfg(all(unix, not(target_os = "macos")))]
    let folder = ".local/share/heddly";
    Ok(home.join(folder).join("library.db"))
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Command::Semantic { profile, onnx } = cli.command {
        return semantic::configure(profile, onnx);
    }
    if let Command::Okf(options) = cli.command {
        return options.run();
    }
    #[cfg(unix)]
    if let Command::SemanticWorker { socket } = &cli.command {
        return semantic::worker(socket);
    }
    if matches!(cli.command, Command::Settings) {
        return settings::run(&cli.db.map_or_else(default_path, Ok)?);
    }
    #[cfg(target_os = "linux")]
    if matches!(cli.command, Command::ReviewSocket) {
        integrations::review_socket();
    }
    let default = cli.db.is_none();
    #[cfg(unix)]
    if let Command::FolioDetails { file } = cli.command {
        integrations::folio_details(cli.db.map_or_else(default_path, Ok), file);
    }
    #[cfg(unix)]
    if matches!(cli.command, Command::DashtextAction) {
        let path = cli.db.clone().map_or_else(default_path, Ok);
        return integrations::dashtext_action(cli.db.as_deref(), path);
    }
    let path = cli.db.map_or_else(default_path, Ok);
    if matches!(cli.command, Command::Api) {
        return match path
            .and_then(|p| Library::open(&p))
            .and_then(|mut db| api::run(&mut db))
        {
            Ok(response) => {
                println!("{response}");
                Ok(())
            }
            Err(err) => {
                println!(
                    "{}",
                    json!({"version":api::VERSION,"ok":false,"error":format!("{err:#}")})
                );
                std::process::exit(1)
            }
        };
    }
    let path = path?;
    if let Command::Sync(options) = cli.command {
        return options.run(&path, default);
    }
    #[cfg(windows)]
    if matches!(cli.command, Command::Desktop) {
        ensure!(path.is_absolute(), "Use an absolute library path");
        if default && !path.try_exists()? {
            fs::create_dir_all(path.parent().context("invalid library path")?)?;
            Library::create(&path)?;
        }
        return overlay::run(&path);
    }
    if matches!(cli.command, Command::Init) {
        if default {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(path.parent().context("invalid library path")?)?;
        }
        return Library::create(&path);
    }
    if let Command::Summon { action, review } = cli.command {
        return action.run(&path, review);
    }
    #[cfg(unix)]
    if matches!(cli.command, Command::ReviewWorker) {
        return review::worker(&path);
    }
    if matches!(cli.command, Command::Overlay) {
        ensure!(
            !default && path.is_absolute(),
            "picker requires an absolute library path"
        );
        return overlay::run(&path);
    }
    let mut db = Library::open(&path)?;
    match cli.command {
        Command::Semantic { .. }
        | Command::Settings
        | Command::Sync(_)
        | Command::Okf(_)
        | Command::Init
        | Command::Api
        | Command::Overlay
        | Command::Summon { .. } => unreachable!(),
        #[cfg(unix)]
        Command::ReviewWorker | Command::DashtextAction | Command::FolioDetails { .. } => {
            unreachable!()
        }
        #[cfg(target_os = "linux")]
        Command::ReviewSocket => unreachable!(),
        #[cfg(unix)]
        Command::SemanticWorker { .. } => unreachable!(),
        #[cfg(windows)]
        Command::Desktop => unreachable!(),
        Command::Menu => interactive::menu(&mut db, &path)?,
        Command::Prompt { target } => interactive::prompt(&mut db, &path, target)?,
        Command::Pick { kind, target } => interactive::pick(&mut db, &path, kind, target)?,
        Command::Dashtext { id } => interactive::draft(&mut db, &path, id)?,
        Command::Browse { dashtext, edit } => interactive::browse(&mut db, &path, dashtext, edit)?,
        Command::Tag { kind, target, tags } => {
            let (kind, target, identity) = kind.binding(target)?;
            println!("{}", db.tag(kind, &target, &identity, &tags)?);
        }
        Command::Link { item, kind, target } => {
            let (kind, target, identity) = kind.binding(target)?;
            db.bind_local(item, kind, &target, &identity)?;
        }
        Command::Repair { item, path } => interactive::repair(&mut db, &item.to_string(), path)?,
        Command::Untag { item, tag } => db.untag(item, &tag)?,
        Command::Merge {
            source,
            destination,
        } => {
            db.change_tag(&source, &destination, true, Some(db.data_version()?))?;
        }
        Command::Rename { old, new } => db.rename(&old, &new)?,
        Command::Tags => {
            for (name, count) in db.tags()? {
                println!("{}", json!({"tag":name,"items":count}));
            }
        }
        Command::Find { tags, exact } => {
            for hit in db.find(&tags, exact)? {
                let status = status(&hit);
                println!(
                    "{}",
                    json!({"id":hit.id,"kind":hit.kind,"target":hit.target,"hint":hit.hint,"tags":hit.tags,"status":status})
                );
            }
        }
        Command::Reindex => db.reindex()?,
    }
    Ok(())
}
