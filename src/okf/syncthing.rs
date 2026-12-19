//! Read-only Syncthing status for a notes folder. Syncthing does the syncing:
//! its folder watcher sends local saves and writes incoming changes. Heddly
//! only asks the local daemon whether the folder is shared, who is connected
//! and whether a file has reached each device. It never changes Syncthing's
//! configuration, triggers rescans or touches its database.
//!
//! Syncthing is optional. Without it, or when its daemon is not running, the
//! folder works as an ordinary local folder.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_secs(3);

/// Where Syncthing keeps `config.xml`, in the order Syncthing itself uses.
fn config_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    if let Some(home) = home {
        return vec![home.to_owned()];
    }
    let env = |k: &str| {
        std::env::var_os(k)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let mut dirs: Vec<PathBuf> = ["STCONFDIR", "STHOMEDIR"]
        .iter()
        .filter_map(|k| env(k))
        .collect();
    #[cfg(windows)]
    dirs.extend(env("LOCALAPPDATA").map(|p| p.join("Syncthing")));
    #[cfg(target_os = "macos")]
    dirs.extend(env("HOME").map(|p| p.join("Library/Application Support/Syncthing")));
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let state = env("XDG_STATE_HOME").or_else(|| env("HOME").map(|h| h.join(".local/state")));
        let config = env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")));
        dirs.extend(state.map(|p| p.join("syncthing")));
        dirs.extend(config.map(|p| p.join("syncthing")));
    }
    dirs
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = text.find(open)? + open.len();
    let end = text[start..].find(close)? + start;
    Some(&text[start..end])
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The local Syncthing daemon's REST API.
pub struct Daemon {
    addr: SocketAddr,
    key: String,
}

impl Daemon {
    /// Find the daemon from its `config.xml`. Overrides: `STGUIADDRESS` and
    /// `STGUIAPIKEY`, the same variables Syncthing reads.
    pub fn locate(home: Option<&Path>) -> Result<Self> {
        let dir = config_dirs(home)
            .into_iter()
            .find(|d| d.join("config.xml").is_file())
            .context("no Syncthing configuration found")?;
        let xml = std::fs::read_to_string(dir.join("config.xml"))?;
        let gui =
            between(&xml, "<gui", "</gui>").context("no GUI section in Syncthing's config")?;
        let head = &gui[..gui.find('>').unwrap_or(0)];
        let tls = between(head, "tls=\"", "\"") == Some("true");
        let address = std::env::var("STGUIADDRESS")
            .ok()
            .or_else(|| between(gui, "<address>", "</address>").map(unescape))
            .context("no GUI address")?;
        let key = std::env::var("STGUIAPIKEY")
            .ok()
            .or_else(|| between(gui, "<apikey>", "</apikey>").map(unescape))
            .filter(|k| !k.is_empty())
            .context("no API key in Syncthing's config")?;
        let address = address.trim();
        ensure!(
            !tls && !address.starts_with("https://"),
            "Syncthing's GUI uses HTTPS, which Heddly does not read yet"
        );
        ensure!(
            !address.starts_with("unix"),
            "Syncthing's GUI listens on a Unix socket, which Heddly does not read yet"
        );
        let address = address.trim_start_matches("http://");
        // A wildcard listen address is reached through loopback.
        let address = address
            .replace("0.0.0.0:", "127.0.0.1:")
            .replace("[::]:", "[::1]:");
        let addr = address
            .to_socket_addrs()?
            .next()
            .context("cannot resolve Syncthing's GUI address")?;
        ensure!(
            addr.ip().is_loopback(),
            "Syncthing's GUI is not on this machine's loopback address"
        );
        Ok(Self { addr, key })
    }

    /// GET a REST path and parse JSON. Plain HTTP/1.1 over loopback.
    pub fn get(&self, path: &str) -> Result<Value> {
        let mut stream = TcpStream::connect_timeout(&self.addr, TIMEOUT)?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: {}\r\nX-API-Key: {}\r\nAccept: application/json\r\nConnection: close\r\n\r\n",
            self.addr, self.key
        )?;
        let mut reader = BufReader::new(stream);
        let mut status = String::new();
        reader.read_line(&mut status)?;
        let code: u16 = status
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse().ok())
            .context("not an HTTP reply")?;
        let mut length = None;
        let mut chunked = false;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line)?;
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                match k.trim().to_ascii_lowercase().as_str() {
                    "content-length" => length = v.trim().parse::<usize>().ok(),
                    "transfer-encoding" => chunked = v.to_ascii_lowercase().contains("chunked"),
                    _ => {}
                }
            }
        }
        let mut body = vec![];
        if chunked {
            loop {
                let mut size = String::new();
                reader.read_line(&mut size)?;
                let n = usize::from_str_radix(size.trim().split(';').next().unwrap_or(""), 16)?;
                if n == 0 {
                    break;
                }
                ensure!(body.len() + n <= 64 << 20, "reply too large");
                let start = body.len();
                body.resize(start + n, 0);
                reader.read_exact(&mut body[start..])?;
                let mut crlf = [0; 2];
                reader.read_exact(&mut crlf)?;
            }
        } else if let Some(n) = length {
            ensure!(n <= 64 << 20, "reply too large");
            body.resize(n, 0);
            reader.read_exact(&mut body)?;
        } else {
            reader.take(64 << 20).read_to_end(&mut body)?;
        }
        match code {
            200 => Ok(serde_json::from_slice(&body)?),
            403 => bail!("Syncthing refused the API key"),
            404 => bail!("not found"),
            _ => bail!("Syncthing answered HTTP {code}"),
        }
    }
}

fn query(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

fn same_folder(configured: &str, root: &Path) -> bool {
    let configured = match configured.strip_prefix("~") {
        Some(rest) => std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(rest.trim_start_matches(['/', '\\'])))
            .unwrap_or_else(|| PathBuf::from(configured)),
        None => PathBuf::from(configured),
    };
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
    canon(&configured) == canon(root)
}

/// The Syncthing folder that shares `root`, with the daemon and our device ID.
struct Shared {
    daemon: Daemon,
    me: String,
    folder: Value,
}

fn shared(root: &Path, home: Option<&Path>) -> Result<Option<Shared>> {
    let daemon = Daemon::locate(home)?;
    let me = daemon.get("/rest/system/status")?["myID"]
        .as_str()
        .context("no device ID")?
        .to_owned();
    let folders = daemon.get("/rest/config/folders")?;
    let folder = folders
        .as_array()
        .context("unexpected folder list")?
        .iter()
        .find(|f| f["path"].as_str().is_some_and(|p| same_folder(p, root)))
        .cloned();
    Ok(folder.map(|folder| Shared { daemon, me, folder }))
}

fn peers(s: &Shared) -> Vec<String> {
    s.folder["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| d["deviceID"].as_str())
        .filter(|id| *id != s.me)
        .map(str::to_owned)
        .collect()
}

/// How the folder is synced right now. Never fails: problems are reported.
pub fn status(root: &Path, home: Option<&Path>) -> Value {
    let s = match shared(root, home) {
        Err(e) => {
            return json!({"provider": "local-only", "syncthing": "unavailable", "reason": e.to_string(),
                "note": "Saves stay on this device. If you use Syncthing, start it; Heddly keeps working meanwhile."});
        }
        Ok(None) => {
            return json!({"provider": "local-only", "syncthing": "running",
                "note": "Syncthing is running but does not share this folder."});
        }
        Ok(Some(s)) => s,
    };
    let id = s.folder["id"].as_str().unwrap_or_default().to_owned();
    let watcher = s.folder["fsWatcherEnabled"].as_bool().unwrap_or(false);
    let paused = s.folder["paused"].as_bool().unwrap_or(false);
    let rescan = s.folder["rescanIntervalS"].as_i64().unwrap_or(0);
    let names = s.daemon.get("/rest/config/devices").unwrap_or(Value::Null);
    let connections = s
        .daemon
        .get("/rest/system/connections")
        .unwrap_or(Value::Null);
    let db = s
        .daemon
        .get(&format!("/rest/db/status?{}", query(&[("folder", &id)])))
        .unwrap_or(Value::Null);
    let mut notes = vec![];
    if paused {
        notes.push("The folder is paused in Syncthing. Nothing is sent or received.".to_owned());
    }
    if !watcher {
        notes.push(format!(
            "Syncthing's folder watcher is off, so saves are sent at the next full rescan (every {rescan} s). Turn on \"Watch for Changes\" in Syncthing for automatic sending."
        ));
    }
    let devices: Vec<Value> = peers(&s)
        .into_iter()
        .map(|dev| {
            let name = names
                .as_array()
                .into_iter()
                .flatten()
                .find(|d| d["deviceID"] == dev.as_str())
                .and_then(|d| d["name"].as_str())
                .unwrap_or("")
                .to_owned();
            let connected = connections["connections"][&dev]["connected"]
                .as_bool()
                .unwrap_or(false);
            let completion = s
                .daemon
                .get(&format!(
                    "/rest/db/completion?{}",
                    query(&[("folder", &id), ("device", &dev)])
                ))
                .unwrap_or(Value::Null);
            json!({"id": dev, "name": name, "connected": connected,
                   "completion": completion["completion"], "need_items": completion["needItems"],
                   "remote_state": completion["remoteState"]})
        })
        .collect();
    if devices.is_empty() {
        notes.push("No other device shares this folder yet.".into());
    } else if !devices.iter().any(|d| d["connected"] == true) {
        notes.push(
            "No sharing device is connected. Saves wait on this device until one connects.".into(),
        );
    }
    json!({"provider": "syncthing", "syncthing": "running", "folder": id,
           "label": s.folder["label"], "paused": paused, "watcher": watcher,
           "state": db["state"], "errors": db["errors"], "devices": devices, "notes": notes})
}

/// Has the file at `rel` (a path inside the folder) reached each device?
/// `saved` means it is on this disk; `delivered` needs the other device to
/// report it has nothing left to fetch for it.
pub fn delivery(root: &Path, rel: &str, home: Option<&Path>) -> Value {
    let on_disk = root.join(rel).is_file();
    let base = json!({"path": rel, "saved": if on_disk { "local" } else { "missing" }});
    let s = match shared(root, home) {
        Err(e) => {
            return merge(
                base,
                json!({"delivery": "local-only", "reason": e.to_string()}),
            );
        }
        Ok(None) => return merge(base, json!({"delivery": "local-only"})),
        Ok(Some(s)) => s,
    };
    let id = s.folder["id"].as_str().unwrap_or_default().to_owned();
    if s.daemon
        .get(&format!(
            "/rest/db/file?{}",
            query(&[("folder", &id), ("file", rel)])
        ))
        .is_err()
    {
        return merge(
            base,
            json!({"delivery": "pending",
            "reason": "Syncthing has not picked up this file yet"}),
        );
    }
    let connections = s
        .daemon
        .get("/rest/system/connections")
        .unwrap_or(Value::Null);
    let mut all = true;
    let mut any = false;
    let devices: Vec<Value> = peers(&s)
        .into_iter()
        .map(|dev| {
            let connected = connections["connections"][&dev]["connected"]
                .as_bool()
                .unwrap_or(false);
            let state = if !connected {
                "waiting: device offline"
            } else {
                let need = s.daemon.get(&format!(
                    "/rest/db/remoteneed?{}",
                    query(&[("folder", &id), ("device", &dev), ("perpage", "100000")])
                ));
                let completion = s.daemon.get(&format!(
                    "/rest/db/completion?{}",
                    query(&[("folder", &id), ("device", &dev)])
                ));
                match (need, completion) {
                    (Ok(need), Ok(c)) if c["remoteState"] == "valid" => {
                        let listed = need["files"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .any(|f| f["name"] == rel);
                        if listed { "pending" } else { "delivered" }
                    }
                    _ => "unknown",
                }
            };
            all &= state == "delivered";
            any |= state == "delivered";
            json!({"id": dev, "state": state})
        })
        .collect();
    let overall = match (devices.is_empty(), all, any) {
        (true, _, _) => "local-only",
        (_, true, _) => "delivered",
        (_, false, true) => "partial",
        _ => "pending",
    };
    merge(
        base,
        json!({"delivery": overall, "folder": id, "devices": devices}),
    )
}

pub(super) fn merge(mut a: Value, b: Value) -> Value {
    if let (Some(a), Value::Object(b)) = (a.as_object_mut(), b) {
        a.extend(b);
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_gui_address_and_key_without_changing_anything() {
        let dir = tempfile::tempdir().unwrap();
        let xml = r#"<configuration version="51">
  <folder id="notes" path="~/Notes" fsWatcherEnabled="true"></folder>
  <gui enabled="true" tls="false">
    <address>0.0.0.0:28384</address>
    <apikey>k&amp;ey</apikey>
  </gui>
</configuration>"#;
        std::fs::write(dir.path().join("config.xml"), xml).unwrap();
        let d = Daemon::locate(Some(dir.path())).unwrap();
        assert_eq!(d.addr.to_string(), "127.0.0.1:28384");
        assert_eq!(d.key, "k&ey");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("config.xml")).unwrap(),
            xml
        );
        std::fs::write(
            dir.path().join("config.xml"),
            xml.replace("tls=\"false\"", "tls=\"true\""),
        )
        .unwrap();
        assert!(Daemon::locate(Some(dir.path())).is_err());
        // Nothing listening: status degrades to local-only instead of failing.
        std::fs::write(
            dir.path().join("config.xml"),
            xml.replace("0.0.0.0:28384", "127.0.0.1:9"),
        )
        .unwrap();
        let s = status(dir.path(), Some(dir.path()));
        assert_eq!(s["provider"], "local-only");
        assert_eq!(s["syncthing"], "unavailable");
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(
            status(empty.path(), Some(empty.path()))["syncthing"],
            "unavailable"
        );
    }
}
