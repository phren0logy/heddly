//! Single-use local handoff. Only an opaque ticket crosses the shell command line.
//! The launcher consumes the excerpt. The picker receives just labels and status.
use crate::{
    Library, semantic,
    store::{label, lookup},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::Permissions,
    io::{self, BufRead, BufReader, Read, Write},
    os::fd::OwnedFd,
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    context: Option<semantic::Excerpt>,
    suggestions: Option<Vec<String>>,
    #[serde(default)]
    prefill: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Review {
    pub names: Vec<String>,
    #[serde(default)]
    pub prefill: Vec<String>,
    pub unavailable: bool,
    #[serde(default)]
    pub pending: bool,
    #[serde(skip)]
    context: Option<semantic::Excerpt>,
}

impl Review {
    pub fn read(db: &Library, item: bool) -> Result<Self> {
        let mut bytes = Vec::new();
        io::stdin().take(65537).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 65536, "review exceeds 64 KiB");
        let mut input: Input = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("invalid review request"))?;
        if item {
            ensure!(
                input.context.is_none()
                    && input.prefill.is_empty()
                    && input.suggestions.as_ref().is_some_and(|v| !v.is_empty()),
                "item review requires suggestions only"
            );
        }
        ensure!(input.prefill.len() <= 64, "too many prefilled tags");
        ensure!(
            input.context.is_none() || input.suggestions.is_none(),
            "choose context or suggestions"
        );
        if let Some(c) = &mut input.context {
            c.prepare()?;
        }
        let names = input.suggestions.unwrap_or_default();
        ensure!(names.len() <= 5, "at most five suggestions");
        let mut seen = HashSet::new();
        let mut current = vec![];
        for name in names {
            if seen.insert(lookup(&label(&name)?)) {
                let value = db
                    .canonical_label(&name)?
                    .context("suggestion no longer exists")?;
                ensure!(
                    lookup(&value) == lookup(&label(&name)?),
                    "suggestion changed"
                );
                current.push(value);
            }
        }
        let mut prefill = vec![];
        seen.clear();
        for name in input.prefill {
            let value = db.canonical_label(&name)?.unwrap_or(label(&name)?);
            if seen.insert(lookup(&value)) {
                prefill.push(value);
            }
        }
        Ok(Self {
            names: current,
            prefill,
            unavailable: false,
            pending: input.context.is_some(),
            context: input.context,
        })
    }

    pub fn dispatch(&self, db: &Path, summon: impl FnOnce(&str) -> Result<()>) -> Result<()> {
        let dir = tempfile::Builder::new()
            .prefix("heddly-review-")
            .rand_bytes(24)
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in("/tmp")?;
        let listener = UnixListener::bind(dir.path().join("labels"))?;
        let ticket = dir.path().file_name().unwrap().to_str().unwrap();
        summon(ticket)?;
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let _ = tx.send(listener.accept());
        });
        let (pipe, _) = rx
            .recv_timeout(Duration::from_secs(5))
            .context("Picker busy or incompatible")??;
        pipe.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut pipe = pipe;
        serde_json::to_writer(&pipe, self)?;
        pipe.write_all(b"\n")?;
        if let Some(context) = &self.context {
            // The child owns the socket. Keep private input off the shell, argv
            // and the recording client's socket, even when it disconnects.
            let mut child = Command::new(std::env::current_exe()?)
                .arg("--db")
                .arg(db)
                .arg("review-worker")
                .stdin(Stdio::piped())
                .stdout(Stdio::from(OwnedFd::from(pipe)))
                .stderr(Stdio::null())
                .spawn()?;
            if serde_json::to_writer(child.stdin.take().unwrap(), context).is_err() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        Ok(())
    }

    pub fn receive(ticket: &str) -> Result<(Self, BufReader<UnixStream>)> {
        let suffix = ticket
            .strip_prefix("heddly-review-")
            .context("invalid ticket")?;
        ensure!(
            suffix.len() == 24 && suffix.bytes().all(|b| b.is_ascii_alphanumeric()),
            "invalid ticket"
        );
        let pipe = UnixStream::connect(format!("/tmp/{ticket}/labels"))
            .context("connect to review launcher")?;
        pipe.set_read_timeout(Some(Duration::from_secs(2)))
            .context("set initial review timeout")?;
        let mut reader = BufReader::new(pipe);
        let review = read_line(&mut reader).context("read initial review")?;
        // A one-shot launcher can already have closed its end. Darwin may
        // reject socket options on a disconnected stream.
        if review.pending {
            reader
                .get_ref()
                .set_read_timeout(Some(Duration::from_secs(100)))
                .context("set suggestion timeout")?;
        }
        Ok((review, reader))
    }
}

pub fn read_line(reader: &mut BufReader<UnixStream>) -> Result<Review> {
    let mut line = String::new();
    reader.take(131073).read_line(&mut line)?;
    ensure!(
        line.len() <= 131072 && line.ends_with('\n'),
        "incomplete review"
    );
    Ok(serde_json::from_str(&line)?)
}

pub fn worker(path: &Path) -> Result<()> {
    use std::os::fd::AsFd;
    let mut peer = UnixStream::from(io::stdout().as_fd().try_clone_to_owned()?);
    peer.peer_addr()?;
    std::thread::spawn(move || {
        // Closing the picker closes the only reader. Exiting also stops
        // the encoder via its parent-death signal.
        let _ = peer.read(&mut [0]);
        std::process::exit(0);
    });
    let context = serde_json::from_reader(io::stdin().take(65537))?;
    let result = semantic::recommend(&Library::open(path)?, None, Some(context), Some(5))?;
    println!(
        "{}",
        serde_json::json!({"names":result["suggestions"],"unavailable":result["available"]!=true})
    );
    Ok(())
}

#[test]
fn immediate_review_survives_launcher_exit() -> Result<()> {
    let review = Review {
        names: vec!["first".into(), "second".into()],
        prefill: vec!["inbox".into()],
        unavailable: false,
        pending: false,
        context: None,
    };
    let mut panel = None;
    review.dispatch(Path::new("unused"), |ticket| {
        let ticket = ticket.to_owned();
        panel = Some(std::thread::spawn(move || Review::receive(&ticket)));
        Ok(())
    })?;
    let (received, _) = panel.unwrap().join().unwrap()?;
    assert_eq!(received.names, review.names);
    assert_eq!(received.prefill, review.prefill);
    assert!(!received.pending);
    Ok(())
}
