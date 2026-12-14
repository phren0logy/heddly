//! User-level picker preferences. No application API can configure a destination.
use crate::semantic::{model, profile, root};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use url::{Host, Url};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    pub(crate) endpoint: String,
    pub(crate) model: String,
    pub documents: bool,
    #[serde(default)]
    pub(crate) roles: bool,
    #[serde(default)]
    pub(crate) keyring: bool,
}

impl Server {
    pub fn validate(&self) -> Result<()> {
        let u = Url::parse(&self.endpoint).context("invalid endpoint")?;
        ensure!(
            u.as_str() == self.endpoint
                && u.has_host()
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
                && u.path().ends_with("/embeddings"),
            "use a canonical embeddings URL without credentials, query or fragment"
        );
        ensure!(
            u.scheme() == "https"
                || (u.scheme() == "http"
                    && matches!(u.host(),Some(Host::Ipv4(ip)) if ip.is_loopback() && ip.octets()==[127,0,0,1]))
                || (u.scheme() == "http"
                    && matches!(u.host(),Some(Host::Ipv6(ip)) if ip.is_loopback())),
            "use HTTPS or HTTP on 127.0.0.1 or [::1]"
        );
        ensure!(
            !self.model.trim().is_empty()
                && self.model.len() <= 256
                && !self.model.chars().any(char::is_control),
            "invalid model"
        );
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    Show,
    Sync {
        enabled: bool,
    },
    Memory {
        memory: crate::semantic::Memory,
    },
    Local {
        profile: String,
    },
    Test {
        server: Server,
    },
    Enable {
        server: Server,
        share_tags_and_queries: bool,
    },
    Keypad {
        enabled: bool,
    },
}

pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("invalid settings path")?;
    fs::create_dir_all(parent)?;
    let mut f = tempfile::NamedTempFile::new_in(parent)?;
    f.write_all(bytes)?;
    f.persist(path)?;
    Ok(())
}

#[cfg(unix)]
fn helper() -> Result<(PathBuf, PathBuf, bool)> {
    let home = PathBuf::from(std::env::var_os("HOME").context("missing home")?);
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    Ok((
        config.join("heddly/review-helper"),
        home.join(".local/bin/omarchy-masterhub-heddly"),
        std::env::var_os("HEDDLY_REVIEW_HELPER").is_none(),
    ))
}

pub fn run(db: &Path) -> Result<()> {
    let dir = root()?;
    #[cfg(unix)]
    let (file, exe, helper_configurable) = helper()?;
    #[cfg(windows)]
    let (file, exe, helper_configurable) = (PathBuf::new(), PathBuf::new(), false);
    let cmd: Change = serde_json::from_reader(io::stdin().take(16385))?;
    match cmd {
        Change::Show => (),
        Change::Sync { enabled } => crate::sync::set_enabled(&std::path::absolute(db)?, enabled)?,
        Change::Memory { memory } => crate::semantic::set_memory(&dir, memory)?,
        Change::Local { profile } => crate::semantic::select(&dir, &profile)?,
        Change::Keypad { enabled } => {
            ensure!(helper_configurable, "helper overridden");
            if enabled {
                ensure!(
                    exe.is_file() && !file.try_exists()?,
                    "helper unavailable or already configured"
                );
                fs::create_dir_all(file.parent().unwrap())?;
                let mut temp = tempfile::NamedTempFile::new_in(file.parent().unwrap())?;
                writeln!(temp, "{}", exe.display())?;
                temp.persist_noclobber(&file)?;
            } else {
                ensure!(
                    fs::read_to_string(&file)?.trim() == exe.to_string_lossy()
                        && !file.is_symlink(),
                    "custom helper"
                );
                fs::remove_file(&file)?;
            }
        }
        Change::Enable {
            share_tags_and_queries: false,
            ..
        } => anyhow::bail!("explicit sharing consent required"),
        Change::Test { ref server } | Change::Enable { ref server, .. } => {
            server.validate()?;
            fs::create_dir_all(&dir)?;
            let request = json!({"spec":server,"text":"synthetic sample","tags":["example"],"query":true,"limit":1});
            crate::semantic::encode(&dir, true, &request)?;
            if matches!(cmd, Change::Enable { .. }) {
                write(&dir.join("profile"), &serde_json::to_vec(server)?)?;
                crate::semantic::stop_warm(&dir);
            }
        }
    }
    let selected = profile(&dir);
    let server = serde_json::from_str::<Server>(&selected).ok();
    let current = if server.is_some() {
        "server"
    } else {
        selected.as_str()
    };
    let keypad =
        cfg!(unix) && fs::read_to_string(&file).is_ok_and(|s| s.trim() == exe.to_string_lossy());
    let status: Value = json!({"sync_enabled":tailnet_sync::Policy::load(&crate::sync::policy_path(db)).map(|p|p.enabled).ok(),"profile":current,"memory":crate::semantic::memory(&dir)?,"server":server,"keypad":keypad,
        "can_toggle":helper_configurable && (keypad || (exe.is_file() && !file.try_exists()?)),
        "lightweight":model(&dir,"lightweight").is_ok()});
    println!("{status}");
    Ok(())
}
