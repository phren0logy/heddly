//! Bridges for Dashtext actions, Folio details and the optional Linux review socket.
//! Each keeps its file-based entry point as a POSIX shell shim that runs these commands.
use crate::{api, store::Library};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    io::Read,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

fn request(path: &Path, request: &Value) -> Result<Value> {
    api::handle(&mut Library::open(path)?, request.to_string().as_bytes())
}

/// Wait for a child process, killing it when `limit` passes.
pub fn wait_timeout(child: &mut Child, limit: Duration) -> Result<ExitStatus> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if start.elapsed() >= limit {
            let _ = child.kill();
            let _ = child.wait();
            bail!("helper timed out");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// Run one structured Dashtext action step read from stdin.
pub fn dashtext_action(db: Option<&Path>, path: Result<PathBuf>) -> Result<()> {
    // Dashtext also lists executable files as standalone actions. Those receive the
    // entire draft and have stdout sent to /dev/null. Refuse before reading stdin.
    let stdout = rustix::fs::fstat(std::io::stdout())?;
    if rustix::fs::FileType::from_raw_mode(stdout.st_mode) != rustix::fs::FileType::Fifo {
        eprintln!("Choose a Heddly action from the group.");
        std::process::exit(1);
    }
    let mut bytes = Vec::new();
    std::io::stdin().take(65536).read_to_end(&mut bytes)?;
    let action: Value = serde_json::from_slice(&bytes)?;
    let draft =
        uuid::Uuid::parse_str(action["id"].as_str().context("Invalid action")?)?.to_string();
    let op = action["op"].as_str().context("Invalid action")?;
    if op == "pick" {
        if let Some(overlay) = which("heddly-overlay")
            && Command::new(overlay)
                .args(["draft", &draft])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .status()?
                .success()
        {
            return Ok(());
        }
        let mut launch = Command::new("omarchy");
        launch
            .args(["launch", "tui", "--app-id=TUI.float", "--title=Heddly"])
            .arg("heddly");
        if let Some(db) = db {
            launch.arg("--db").arg(db);
        }
        return Err(launch.args(["dashtext", &draft]).exec().into());
    }
    let (Some(tag), "add" | "remove") = (action["tag"].as_str(), op) else {
        bail!("Invalid action");
    };
    request(
        &path?,
        &json!({"version":2,"op":"edit","kind":"draft","target":format!("default:{draft}"),op:[tag]}),
    )?;
    Ok(())
}

/// Print Folio's details rows for one explicitly selected local file. Never fails.
pub fn folio_details(path: Result<PathBuf>, file: String) -> ! {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let tags = path.and_then(|p| {
            let reply = request(
                &p,
                &json!({"version":2,"op":"get","kind":"file","target":file}),
            )?;
            reply["tags"]
                .as_array()
                .context("missing tags")?
                .iter()
                .map(|t| t.as_str().map(str::to_owned).context("invalid tag"))
                .collect::<Result<Vec<_>>>()
        });
        let _ = tx.send(tags);
    });
    let rows = match rx.recv_timeout(Duration::from_millis(1500)) {
        Ok(Ok(tags)) if !tags.is_empty() => json!([["Heddly", tags.join(", ")]]),
        _ => json!([]),
    };
    println!("{rows}");
    // Leave a stalled lookup behind rather than delay the file browser.
    std::process::exit(0)
}

#[cfg(target_os = "linux")]
pub use review_socket::run as review_socket;

/// Optional Linux adapter from the picker's private pipes to one local client.
#[cfg(target_os = "linux")]
mod review_socket {
    use anyhow::{Context, Result};
    use rustix::{
        event::{PollFd, PollFlags, poll},
        fs::{FlockOperation, Mode, OFlags},
        io::Errno,
    };
    use serde_json::{Map, Value};
    use std::{
        fs,
        io::{ErrorKind, Read, Write},
        os::{
            fd::AsFd,
            unix::{
                fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt},
                net::{UnixListener, UnixStream},
            },
        },
        path::{Path, PathBuf},
        process::{Command, Stdio},
        sync::atomic::{AtomicBool, Ordering},
        time::Duration,
    };

    static TERM: AtomicBool = AtomicBool::new(false);

    extern "C" fn on_term(_: libc::c_int) {
        TERM.store(true, Ordering::SeqCst);
    }

    /// Exit 0 when the picker or client goes away, 1 on any error. Never log a review.
    pub fn run() -> ! {
        // SAFETY: the handler only stores to an atomic. No SA_RESTART, so poll wakes.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_term as *const () as libc::sighandler_t;
            libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut());
        }
        std::process::exit(main().unwrap_or(1))
    }

    fn private(path: &Path) -> Result<bool> {
        let info = fs::symlink_metadata(path)?;
        Ok(info.is_dir()
            && info.uid() == rustix::process::getuid().as_raw()
            && info.mode() & 0o077 == 0)
    }

    fn main() -> Result<i32> {
        rustix::process::umask(Mode::from_raw_mode(0o077));
        let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").context("no runtime")?);
        if !runtime.is_absolute() || !private(&runtime)? {
            return Ok(1);
        }
        let directory = runtime.join("heddly");
        match fs::DirBuilder::new().mode(0o700).create(&directory) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
            _ => (),
        }
        if !private(&directory)? {
            return Ok(1);
        }
        let guard = rustix::fs::open(
            &directory,
            OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::RDONLY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        rustix::fs::flock(&guard, FlockOperation::NonBlockingLockExclusive)?;
        let path = directory.join("review.sock");
        if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_socket()) {
            fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(&path)?;
        let result = fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .map_err(Into::into)
            .and_then(|()| serve(&listener));
        let _ = fs::remove_file(&path);
        result.map(|()| 0)
    }

    fn unlocked() -> Result<bool> {
        // The picker also revokes the pipe on Wayland focus loss. Omarchy's
        // compositor check returns 1 for unlocked, 0 for locked, 2 for unknown.
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none_or(|v| v.is_empty()) {
            return Ok(true);
        }
        let mut child = Command::new("/usr/share/omarchy/bin/omarchy-hyprland-session-locked")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(super::wait_timeout(&mut child, Duration::from_secs(1))?.code() == Some(1))
    }

    fn token() -> Result<String> {
        let mut bytes = [0u8; 16];
        fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
    }

    fn integer(v: &Value) -> bool {
        v.is_i64() || v.is_u64()
    }

    fn truthy(v: &Value) -> bool {
        match v {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64() != Some(0.0),
            Value::String(s) => !s.is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Object(o) => !o.is_empty(),
        }
    }

    struct Review {
        session: String,
        state: Option<Map<String, Value>>,
        snapshot: Vec<u8>,
        consumed: bool,
        client: Option<UnixStream>,
    }

    enum Flow {
        Continue,
        Stop,
    }

    fn serve(listener: &UnixListener) -> Result<()> {
        let mut review = Review {
            session: token()?,
            state: None,
            snapshot: Vec::new(),
            consumed: false,
            client: None,
        };
        let (mut picker_buf, mut client_buf) = (Vec::new(), Vec::new());
        let stdin = std::io::stdin();
        let mut chunk = vec![0u8; 65536];
        let ready = PollFlags::IN | PollFlags::HUP | PollFlags::ERR;
        loop {
            if TERM.load(Ordering::SeqCst) {
                return Ok(());
            }
            let (picker_ready, other_ready) = {
                let other = match &review.client {
                    Some(c) => c.as_fd(),
                    None => listener.as_fd(),
                };
                let mut fds = [
                    PollFd::new(&stdin, PollFlags::IN),
                    PollFd::new(&other, PollFlags::IN),
                ];
                match poll(&mut fds, None) {
                    Err(Errno::INTR) => continue,
                    r => r?,
                };
                (
                    fds[0].revents().intersects(ready),
                    fds[1].revents().intersects(ready),
                )
            };
            // Process picker updates (especially EOF) before any device event.
            if picker_ready {
                let n = rustix::io::read(&stdin, &mut chunk[..])?;
                if n == 0 {
                    return Ok(());
                }
                picker_buf.extend_from_slice(&chunk[..n]);
                if let Flow::Stop = lines(&mut picker_buf, 262144, |m| review.picker(m))? {
                    return Ok(());
                }
            }
            if !other_ready {
                continue;
            }
            if review.client.is_none() {
                let (peer, _) = listener.accept()?;
                if rustix::net::sockopt::socket_peercred(&peer)?.uid != rustix::process::getuid() {
                    continue;
                }
                peer.set_write_timeout(Some(Duration::from_millis(250)))?;
                client_buf.clear();
                review.client = Some(peer);
                if review.state.is_some() {
                    if !unlocked()? {
                        return Ok(());
                    }
                    review.send()?;
                }
                continue;
            }
            let n = review.client.as_mut().unwrap().read(&mut chunk[..1024])?;
            if n == 0 {
                return Ok(());
            }
            client_buf.extend_from_slice(&chunk[..n]);
            if let Flow::Stop = lines(&mut client_buf, 256, |m| review.device(m))? {
                return Ok(());
            }
        }
    }

    /// Handle each complete line. Stop on an overlong line or buffer.
    fn lines(
        buf: &mut Vec<u8>,
        limit: usize,
        mut handle: impl FnMut(Value) -> Result<Flow>,
    ) -> Result<Flow> {
        while let Some(end) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=end).take(end).collect();
            if line.len() > limit {
                return Ok(Flow::Stop);
            }
            if let Flow::Stop = handle(serde_json::from_slice(&line)?)? {
                return Ok(Flow::Stop);
            }
        }
        Ok(if buf.len() > limit {
            Flow::Stop
        } else {
            Flow::Continue
        })
    }

    impl Review {
        fn send(&mut self) -> Result<()> {
            let client = self.client.as_mut().context("no client")?;
            client.write_all(&self.snapshot)?;
            Ok(())
        }

        fn picker(&mut self, msg: Value) -> Result<Flow> {
            if let Some(state) = &self.state {
                let next = msg["revision"].as_i64().context("invalid revision")?;
                let last = state
                    .get("revision")
                    .and_then(Value::as_i64)
                    .context("invalid revision")?;
                if next <= last {
                    return Ok(Flow::Continue);
                }
            }
            let Value::Object(state) = msg else {
                anyhow::bail!("invalid state");
            };
            let mut shown = state.clone();
            shown.insert("session".into(), Value::String(self.session.clone()));
            self.snapshot = serde_json::to_vec(&shown)?;
            self.snapshot.push(b'\n');
            self.state = Some(state);
            self.consumed = false;
            if self.client.is_some() {
                if !unlocked()? {
                    return Ok(Flow::Stop);
                }
                self.send()?;
            }
            Ok(Flow::Continue)
        }

        fn device(&mut self, msg: Value) -> Result<Flow> {
            let (Some(state), false, Value::Object(mut msg)) = (&self.state, self.consumed, msg)
            else {
                return Ok(Flow::Continue);
            };
            let keys = ["revision", "session", "toggle", "version"];
            if msg.len() != keys.len() || !keys.iter().all(|k| msg.contains_key(*k)) {
                return Ok(Flow::Continue);
            }
            if msg["session"] != Value::String(self.session.clone())
                || !["version", "revision", "toggle"]
                    .iter()
                    .all(|k| integer(&msg[*k]))
            {
                return Ok(Flow::Continue);
            }
            let revision = state.get("revision").context("invalid state")?;
            if msg["version"] != 1 || msg["revision"] != *revision {
                return Ok(Flow::Continue);
            }
            let slots = state
                .get("slots")
                .and_then(Value::as_array)
                .context("invalid state")?;
            let slot = msg["toggle"].as_i64().unwrap_or(0);
            if slot < 1 || slot as usize > slots.len() {
                return Ok(Flow::Continue);
            }
            if truthy(
                slots[slot as usize - 1]
                    .get("locked")
                    .context("invalid slot")?,
            ) {
                return Ok(Flow::Continue);
            }
            if !unlocked()? {
                return Ok(Flow::Stop);
            }
            self.consumed = true;
            msg.remove("session");
            let mut out = std::io::stdout().lock();
            writeln!(out, "{}", Value::Object(msg))?;
            out.flush()?;
            Ok(Flow::Continue)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn lines_split_and_limit() {
            let mut buf = b"{\"a\":1}\n{\"b\":2}\npartial".to_vec();
            let mut seen = vec![];
            assert!(matches!(
                lines(&mut buf, 256, |v| {
                    seen.push(v);
                    Ok(Flow::Continue)
                })
                .unwrap(),
                Flow::Continue
            ));
            assert_eq!(
                seen,
                [serde_json::json!({"a":1}), serde_json::json!({"b":2})]
            );
            assert_eq!(buf, b"partial");
            let mut long = vec![b' '; 300];
            long.push(b'\n');
            assert!(matches!(
                lines(&mut long, 256, |_| Ok(Flow::Continue)).unwrap(),
                Flow::Stop
            ));
            assert!(lines(&mut b"nope\n".to_vec(), 256, |_| Ok(Flow::Continue)).is_err());
        }
    }
}
