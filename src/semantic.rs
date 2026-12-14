//! Optional local or explicitly selected server model. No Python imports or model access on ordinary searches.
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
    ensure!(
        dir.join("venv/bin/python").is_file()
            && fs::read_to_string(dir.join(name).join("revision")).ok() == Some(expected),
        "install the selected model with integrations/semantic/install.py first"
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
    #[cfg(windows)]
    ensure!(name == "off", "Local models unavailable on Windows");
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
    let request = json!({"profile":"lightweight","spec":model(dir,"lightweight")?,"warmup":true,"idle":seconds});
    warm_request(
        dir,
        &path,
        &request,
        &dir.join("venv/bin/python"),
        include_str!("../integrations/semantic/encode.py"),
    )?;
    Ok(())
}

pub fn configure(choice: Option<String>) -> Result<()> {
    let dir = root()?;
    match choice.as_deref() {
        Some("login") => {
            if profile(&dir) == "lightweight" && memory(&dir)? == Memory::AlwaysReady {
                warmup(&dir, Memory::AlwaysReady)?;
            }
            return Ok(());
        }
        Some("warmup") => {
            ensure!(profile(&dir) == "lightweight", "enable lightweight first");
            warmup(&dir, memory(&dir)?)?;
            println!("ready");
            return Ok(());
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
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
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
    include_str!("../integrations/semantic/encode.py").hash(&mut h);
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
fn warm_request(
    dir: &Path,
    path: &Path,
    request: &Value,
    python: &Path,
    code: &str,
) -> Result<Vec<usize>> {
    // Serialize starts and fail fast when another client is encoding.
    let guard = fs::OpenOptions::new()
        .create(true)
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
            Command::new(python)
                .current_dir(dir)
                .args(["-I", "-c", code])
                .arg(std::process::id().to_string())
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

#[cfg(windows)]
pub fn encode(_: &Path, _: bool, _: &Value) -> Result<Vec<usize>> {
    anyhow::bail!("Embedding providers unavailable on Windows")
}

#[cfg(unix)]
pub fn encode(dir: &Path, server: bool, request: &Value) -> Result<Vec<usize>> {
    let (python, code) = if server {
        (
            PathBuf::from("/usr/bin/python3"),
            include_str!("../integrations/semantic/server.py"),
        )
    } else {
        (
            dir.join("venv/bin/python"),
            include_str!("../integrations/semantic/encode.py"),
        )
    };
    if !server
        && request["profile"] == "lightweight"
        && let Some(idle) = memory(dir)?.timeout()
        && let Some(path) = warm_socket(dir)
    {
        let mut request = request.clone();
        request["idle"] = json!(idle);
        return warm_request(dir, &path, &request, &python, code);
    }
    let mut child = Command::new(python)
        .current_dir(dir)
        .args(["-I", "-c", code])
        .arg(std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let sent = serde_json::to_writer(child.stdin.take().context("missing pipe")?, request);
    let out = child.wait_with_output()?;
    sent?;
    ensure!(out.status.success(), "embedding provider unavailable");
    Ok(serde_json::from_slice(&out.stdout)?)
}

#[cfg(windows)]
pub fn stop_warm(_: &Path) {}

#[cfg(windows)]
fn warmup(_: &Path, _: Memory) -> Result<()> {
    anyhow::bail!("Background embeddings unavailable on Windows")
}
