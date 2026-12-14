//! Optional local or explicitly selected server model. No model access on ordinary searches.
//! The local model runs in Rust through a pinned ONNX Runtime library.
use crate::Library;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
#[cfg(unix)]
use std::{
    io::{Read, Write},
    net::Shutdown,
    os::fd::OwnedFd,
    os::unix::{fs::MetadataExt, net::UnixStream},
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Excerpt {
    #[serde(default)]
    title: String,
    #[serde(default)]
    text: String,
}

impl Excerpt {
    #[cfg(unix)]
    pub fn prepare(&mut self) -> Result<()> {
        self.title = self.title.trim().to_owned();
        self.text = self.text.trim().to_owned();
        let text = self.content();
        ensure!(
            !text.trim().is_empty() && text.trim().len() <= 2048,
            "provide a nonempty excerpt up to 2048 bytes"
        );
        Ok(())
    }

    fn content(&self) -> String {
        format!("{}\n{}", self.title.trim(), self.text.trim())
    }
}

pub fn root() -> Result<PathBuf> {
    Ok(crate::default_path()?.with_file_name("semantic"))
}

pub fn profile(dir: &Path) -> String {
    let selected = fs::read_to_string(dir.join("profile"))
        .unwrap_or_else(|_| "off".into())
        .trim()
        .to_owned();
    // An old 9B selection grants no permission to use a different provider.
    if selected == "large" {
        "off".into()
    } else {
        selected
    }
}

pub fn model(dir: &Path, name: &str) -> Result<Value> {
    let specs: Value = serde_json::from_str(include_str!("../integrations/semantic/models.json"))?;
    let spec = specs.get(name).context("semantic suggestions disabled")?;
    // An install records the source checkpoint and the runtime build together.
    let expected = format!(
        "{}/{}",
        spec["revision"].as_str().unwrap_or_default(),
        spec["build"].as_str().unwrap_or_default()
    );
    let library = crate::embed::runtime(spec)
        .ok()
        .and_then(|r| r["file"].as_str())
        .map(|f| dir.join(name).join(f));
    ensure!(
        library.is_some_and(|l| l.is_file())
            && fs::read_to_string(dir.join(name).join("revision")).ok() == Some(expected),
        "install the selected model with heddly semantic install first"
    );
    Ok(spec.clone())
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Memory {
    OnDemand,
    Balanced { seconds: u32 },
    AlwaysReady,
}

impl Memory {
    fn validate(self) -> Result<Self> {
        if let Self::Balanced { seconds } = self {
            ensure!(
                (1..=3600).contains(&seconds),
                "idle time must be 1–3600 seconds"
            );
        }
        Ok(self)
    }

    #[cfg(unix)]
    fn timeout(self) -> Option<u32> {
        match self {
            Self::OnDemand => None,
            Self::Balanced { seconds } => Some(seconds),
            Self::AlwaysReady => Some(0),
        }
    }
}

pub fn memory(dir: &Path) -> Result<Memory> {
    match fs::read(dir.join("memory.json")) {
        Ok(raw) => serde_json::from_slice::<Memory>(&raw)?.validate(),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(if dir.join("one-shot").exists() {
            Memory::OnDemand
        } else {
            Memory::Balanced { seconds: 60 }
        }),
        Err(e) => Err(e.into()),
    }
}

pub fn set_memory(dir: &Path, next: Memory) -> Result<()> {
    next.validate()?;
    if next == Memory::AlwaysReady && profile(dir) == "lightweight" {
        warmup(dir, next)?;
    }
    crate::settings::write(&dir.join("memory.json"), &serde_json::to_vec(&next)?)?;
    if next != Memory::AlwaysReady {
        stop_warm(dir);
    }
    Ok(())
}

pub fn select(dir: &Path, name: &str) -> Result<()> {
    if name != "off" {
        model(dir, name)?;
    }
    if name == "lightweight" && memory(dir)? == Memory::AlwaysReady {
        warmup(dir, Memory::AlwaysReady)?;
    }
    crate::settings::write(&dir.join("profile"), name.as_bytes())?;
    if name != "lightweight" {
        stop_warm(dir);
    }
    Ok(())
}

#[cfg(unix)]
fn warmup(dir: &Path, policy: Memory) -> Result<()> {
    let seconds = policy
        .timeout()
        .context("on-demand mode does not keep a model in memory")?;
    let path = warm_socket(dir).context("a private XDG_RUNTIME_DIR is required")?;
    model(dir, "lightweight")?;
    let request = json!({"profile":"lightweight","warmup":true,"idle":seconds});
    warm_request(dir, &path, &request)?;
    Ok(())
}

pub fn configure(choice: Option<String>, onnx: Option<PathBuf>) -> Result<()> {
    let dir = root()?;
    match choice.as_deref() {
        Some("install") => return install(&dir, onnx.as_deref()),
        Some("login") => {
            if profile(&dir) == "lightweight" && memory(&dir)? == Memory::AlwaysReady {
                warmup(&dir, Memory::AlwaysReady)?;
            }
            return Ok(());
        }
        Some("warmup") => {
            ensure!(profile(&dir) == "lightweight", "enable lightweight first");
            #[cfg(windows)]
            anyhow::bail!("Windows runs the model on demand. Nothing to warm.");
            #[cfg(unix)]
            {
                warmup(&dir, memory(&dir)?)?;
                println!("ready");
                return Ok(());
            }
        }
        Some(name) => select(&dir, name)?,
        None => (),
    }
    let p = profile(&dir);
    println!("{}", if p.starts_with('{') { "server" } else { &p });
    Ok(())
}

pub fn recommend(
    db: &Library,
    query: Option<String>,
    context: Option<Excerpt>,
    limit: Option<usize>,
) -> Result<Value> {
    let limit = limit.unwrap_or(5);
    ensure!((1..=20).contains(&limit), "limit must be between 1 and 20");
    let (search, text) = match (query, context) {
        (Some(q), None) => (true, q),
        (None, Some(c)) => (false, c.content()),
        _ => anyhow::bail!("provide either query or context"),
    };
    let text = text.trim();
    ensure!(
        !text.is_empty() && text.len() <= if search { 512 } else { 2048 },
        "provide a nonempty query up to 512 bytes or excerpt up to 2048 bytes"
    );
    let result = infer(db, search, text, limit);
    Ok(
        json!({"version":crate::api::VERSION,"ok":true,"available":result.is_ok(),
        "suggestions":result.unwrap_or_default()}),
    )
}

fn infer(db: &Library, search: bool, text: &str, limit: usize) -> Result<Vec<String>> {
    let dir = root()?;
    let name = profile(&dir);
    let server = name.starts_with('{');
    let spec = if server {
        let endpoint: crate::settings::Server = serde_json::from_str(&name)?;
        endpoint.validate()?;
        ensure!(search || endpoint.documents, "document sharing disabled");
        json!(endpoint)
    } else {
        model(&dir, &name)?
    };
    let tags: Vec<_> = db.names()?.into_iter().filter(|t| t.len() <= 512).collect();
    if tags.is_empty() {
        return Ok(vec![]);
    }
    let request = json!({"profile":name,"spec":spec,"library":db.library_id()?,
        "query":search,"text":text,"tags":tags,"limit":limit});
    let indices = encode(&dir, server, &request)?;
    ensure!(indices.len() <= limit, "invalid result length");
    indices
        .into_iter()
        .map(|i| tags.get(i).cloned().context("invalid result"))
        .collect()
}

// The runtime directory is private to this login. Never place an excerpt
// socket alongside a shared library or in a global temporary directory.
#[cfg(unix)]
fn warm_socket(dir: &Path) -> Option<PathBuf> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    // macOS has no XDG_RUNTIME_DIR. Its per-user TMPDIR is private.
    let runtime = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(path) => PathBuf::from(path),
        None if cfg!(target_os = "macos") => PathBuf::from(std::env::var_os("TMPDIR")?),
        None => return None,
    };
    let info = runtime.symlink_metadata().ok()?;
    if !runtime.is_absolute()
        || !info.is_dir()
        || info.mode() & 0o077 != 0
        || info.uid() != rustix::process::geteuid().as_raw()
    {
        return None;
    }
    let mut h = DefaultHasher::new();
    dir.hash(&mut h);
    include_str!("../integrations/semantic/models.json").hash(&mut h);
    // A rebuilt binary never reuses a worker started by the old one.
    if let Ok(exe) = std::env::current_exe()
        && let Ok(info) = fs::metadata(&exe)
    {
        exe.hash(&mut h);
        info.len().hash(&mut h);
        info.modified().ok().hash(&mut h);
    }
    let path = runtime.join(format!("heddly-{:016x}.sock", h.finish()));
    (path.as_os_str().len() < 104).then_some(path)
}

#[cfg(unix)]
pub fn stop_warm(dir: &Path) {
    if let Some(path) = warm_socket(dir)
        && let Ok(mut stream) = UnixStream::connect(path)
    {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = stream.write_all(b"null");
        let _ = stream.shutdown(Shutdown::Write);
        // Wait for the worker to unlink before allowing another warm start.
        let _ = stream.read(&mut [0]);
    }
}

#[cfg(unix)]
fn warm_request(dir: &Path, path: &Path, request: &Value) -> Result<Vec<usize>> {
    // Serialize starts and fail fast when another client is encoding.
    let guard = fs::OpenOptions::new()
        .create(true)
        // Windows can only lock a handle opened for reading or writing.
        .read(true)
        .append(true)
        .open(dir.join("client.lock"))?;
    guard.try_lock()?;
    let mut stream = match UnixStream::connect(path) {
        Ok(s) => s,
        Err(e) if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound) => {
            if e.kind() == ErrorKind::ConnectionRefused {
                use std::os::unix::fs::FileTypeExt;
                ensure!(
                    path.symlink_metadata()?.file_type().is_socket(),
                    "unexpected socket path"
                );
                fs::remove_file(path)?;
            }
            let (local, remote) = UnixStream::pair()?;
            Command::new(std::env::current_exe()?)
                .current_dir(dir)
                .arg("semantic-worker")
                .arg(path)
                .stdin(Stdio::from(OwnedFd::from(remote)))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            local
        }
        Err(e) => return Err(e.into()),
    };
    stream.set_read_timeout(Some(Duration::from_secs(92)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(&serde_json::to_vec(request)?)?;
    stream.shutdown(Shutdown::Write)?;
    Ok(serde_json::from_reader(stream.take(4096))?)
}

pub fn encode(dir: &Path, server: bool, request: &Value) -> Result<Vec<usize>> {
    if server {
        return encode_server(dir, request);
    }
    #[cfg(unix)]
    if request["profile"] == "lightweight"
        && let Some(idle) = memory(dir)?.timeout()
        && let Some(path) = warm_socket(dir)
    {
        let mut request = request.clone();
        request["idle"] = json!(idle);
        return warm_request(dir, &path, &request);
    }
    // On demand: load, answer and release in this process.
    let lock = fs::OpenOptions::new()
        .create(true)
        // Windows can only lock a handle opened for reading or writing.
        .read(true)
        .append(true)
        .open(dir.join("inference.lock"))?;
    lock.try_lock()?;
    let spec = model(dir, "lightweight")?;
    let mut model = crate::embed::Model::open(dir, &spec)?;
    model.rank(&serde_json::from_value(request.clone())?, dir)
}

#[cfg(windows)]
fn encode_server(_: &Path, _: &Value) -> Result<Vec<usize>> {
    anyhow::bail!("Embedding providers unavailable on Windows")
}

#[cfg(unix)]
fn encode_server(dir: &Path, request: &Value) -> Result<Vec<usize>> {
    // One provider request at a time per user, like the local model.
    let lock = fs::OpenOptions::new()
        .create(true)
        // Windows can only lock a handle opened for reading or writing.
        .read(true)
        .append(true)
        .open(dir.join("inference.lock"))?;
    lock.try_lock()?;
    crate::provider::rank(request).context("embedding provider unavailable")
}

#[cfg(windows)]
pub fn stop_warm(_: &Path) {}

// Windows runs the local model on demand in every memory mode for now.
#[cfg(windows)]
fn warmup(_: &Path, _: Memory) -> Result<()> {
    Ok(())
}

/// Hold the local model for later requests on a private socket. The first
/// request arrives on stdin and is the only one that can start the worker.
#[cfg(unix)]
pub fn worker(path: &Path) -> Result<()> {
    use std::os::fd::FromRawFd;
    use std::os::unix::net::UnixListener;
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };
    use std::time::{Instant, SystemTime, UNIX_EPOCH};
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    let dir = std::env::current_dir()?;
    let lock = fs::OpenOptions::new()
        .create(true)
        // Windows can only lock a handle opened for reading or writing.
        .read(true)
        .append(true)
        .open(dir.join("inference.lock"))?;
    lock.try_lock()?;
    // Never exceed 90 seconds on one request, including the first load.
    let deadline = Arc::new(AtomicU64::new(0));
    let now = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    };
    let arm = |seconds: u64| deadline.store(now() + seconds, Ordering::SeqCst);
    {
        let deadline = deadline.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let at = deadline.load(Ordering::SeqCst);
                if at != 0 && now() > at {
                    std::process::exit(1);
                }
            }
        });
    }
    arm(90);
    // SAFETY: the parent passes one end of a socket pair as stdin.
    let mut channel = UnixStream::from(unsafe { OwnedFd::from_raw_fd(0) });
    channel.set_read_timeout(Some(Duration::from_secs(10)))?;
    let request: crate::embed::Request = serde_json::from_reader(&mut channel)?;
    let spec = model(&dir, "lightweight")?;
    let mut model = crate::embed::Model::open(&dir, &spec)?;
    let mut result = model.rank(&request, &dir)?;
    let mut idle = request.idle.unwrap_or(60);
    let listener = UnixListener::bind(path)?;
    let inode = fs::symlink_metadata(path)?.ino();
    struct Unlink<'a>(&'a Path, u64);
    impl Drop for Unlink<'_> {
        fn drop(&mut self) {
            if fs::symlink_metadata(self.0).is_ok_and(|m| m.ino() == self.1) {
                let _ = fs::remove_file(self.0);
            }
        }
    }
    let _unlink = Unlink(path, inode);
    let ready = |timeout: Option<Duration>| -> Result<bool> {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let limit = timeout.map(|t| {
            Timespec::try_from(t).unwrap_or(Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            })
        });
        let mut fds = [PollFd::new(&listener, PollFlags::IN)];
        Ok(poll(&mut fds, limit.as_ref())? > 0)
    };
    loop {
        lock.unlock()?;
        channel.write_all(&serde_json::to_vec(&result)?)?;
        drop(channel);
        deadline.store(0, Ordering::SeqCst);
        let timeout = if idle > 1 {
            // Keep bursts fast. Balanced releases the weights after a quiet
            // second, without extending the user's deadline for full exit.
            let until = Instant::now() + Duration::from_secs(idle.into());
            if !ready(Some(Duration::from_secs(1)))? && model.loaded() {
                model.release();
            }
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            Some(remaining)
        } else {
            (idle > 0).then(|| Duration::from_secs(idle.into()))
        };
        if !ready(timeout)? {
            break;
        }
        let (next, _) = listener.accept()?;
        channel = next;
        arm(90);
        channel.set_read_timeout(Some(Duration::from_secs(2)))?;
        let raw: Value = serde_json::from_reader((&mut channel).take(1 << 22))?;
        if raw.is_null() {
            break;
        }
        // Follow-up requests carry data for rank() only, never a path.
        let request: crate::embed::Request = serde_json::from_value(raw)?;
        lock.try_lock()?;
        result = model.rank(&request, &dir)?;
        idle = request.idle.unwrap_or(idle);
    }
    Ok(())
}

/// Install the pinned model files and ONNX Runtime library. Never opens a tag library.
pub fn install(dir: &Path, onnx: Option<&Path>) -> Result<()> {
    let specs: Value = serde_json::from_str(include_str!("../integrations/semantic/models.json"))?;
    let spec = &specs["lightweight"];
    let folder = dir.join("lightweight");
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&folder)?;
    // Use Windows' own curl and tar. A tar earlier on PATH may not read zip files.
    let tool = |name: &str| -> PathBuf {
        #[cfg(windows)]
        if let Some(root) = std::env::var_os("SystemRoot") {
            return PathBuf::from(root)
                .join("System32")
                .join(format!("{name}.exe"));
        }
        PathBuf::from(name)
    };
    let fetch = |url: &str, dest: &Path| -> Result<()> {
        let ok = std::process::Command::new(tool("curl"))
            .args(["-fsSL", "--retry", "3", "--proto", "=https", "-o"])
            .arg(dest)
            .arg(url)
            .status()?
            .success();
        ensure!(ok, "download failed: {url}");
        Ok(())
    };
    let export: Vec<&str> = spec["export"]
        .as_array()
        .context("invalid spec")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let repo = format!(
        "https://huggingface.co/{}/resolve/{}",
        spec["repo"].as_str().unwrap_or_default(),
        spec["revision"].as_str().unwrap_or_default()
    );
    for (name, expected) in spec["files"].as_object().context("invalid spec")? {
        let dest = folder.join(name);
        if dest.is_file() && crate::embed::digest(&dest)? == expected.as_str().unwrap_or_default() {
            continue;
        }
        let part = folder.join(format!("{name}.part"));
        if export.contains(&name.as_str()) {
            // The ONNX export is not published yet. Copy it from a local folder.
            let source = onnx.with_context(|| {
                format!("missing {name}. Pass --onnx DIR with the verified export")
            })?;
            fs::copy(source.join(name), &part)?;
        } else {
            fetch(&format!("{repo}/{name}"), &part)?;
        }
        if crate::embed::digest(&part)? != expected.as_str().unwrap_or_default() {
            let _ = fs::remove_file(&part);
            anyhow::bail!("checksum mismatch for {name}");
        }
        fs::rename(&part, &dest)?;
    }
    let runtime = crate::embed::runtime(spec)?;
    let (url, expected, member, file) = (
        runtime["url"].as_str().context("invalid spec")?,
        runtime["sha256"].as_str().context("invalid spec")?,
        runtime["member"].as_str().context("invalid spec")?,
        runtime["file"].as_str().context("invalid spec")?,
    );
    let marker = folder.join("runtime.sha256");
    if !folder.join(file).is_file() || fs::read_to_string(&marker).ok().as_deref() != Some(expected)
    {
        let scratch = tempfile::tempdir_in(dir)?;
        let archive = scratch.path().join("runtime.archive");
        fetch(url, &archive)?;
        ensure!(
            crate::embed::digest(&archive)? == expected,
            "checksum mismatch for ONNX Runtime"
        );
        // tar detects gzip or zip by itself.
        let ok = std::process::Command::new(tool("tar"))
            .arg("-xf")
            .arg(&archive)
            .arg("-C")
            .arg(scratch.path())
            .status()?
            .success();
        ensure!(ok, "could not unpack ONNX Runtime");
        let part = folder.join(format!("{file}.part"));
        fs::copy(scratch.path().join(member), &part)?;
        fs::rename(&part, folder.join(file))?;
        fs::write(&marker, expected)?;
    }
    fs::write(
        folder.join("revision"),
        format!(
            "{}/{}",
            spec["revision"].as_str().unwrap_or_default(),
            spec["build"].as_str().unwrap_or_default()
        ),
    )?;
    println!(
        "Verified {} ({}). Enable with heddly semantic lightweight",
        spec["repo"].as_str().unwrap_or_default(),
        spec["build"].as_str().unwrap_or_default()
    );
    Ok(())
}
