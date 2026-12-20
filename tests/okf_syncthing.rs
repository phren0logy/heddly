//! Opt-in: two real, throwaway Syncthing devices on loopback share a notes
//! folder, and Heddly sees both directions without any forced rescan.
//!
//! Run with HEDDLY_SYNCTHING_BIN=/path/to/syncthing cargo test --test okf_syncthing -- --ignored
//! Each device gets its own temporary home, loopback-only ports, and no
//! discovery, relays, NAT, upgrades or usage reporting. Nothing outside the
//! temporary folder is touched.
#![cfg(unix)]
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn wait<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(250));
    }
}

struct Device {
    home: PathBuf,
    gui: u16,
    listen: u16,
    key: String,
    id: String,
    child: Option<Child>,
}

impl Device {
    fn new(bin: &Path, root: &Path, name: &str) -> Self {
        let home = root.join(name);
        let out = Command::new(bin)
            // Keep the default listen address even if port 22000 is taken
            // on this machine; the test configures its own ports.
            .args(["generate", "--no-port-probing", "--home"])
            .arg(&home)
            .env("HOME", root)
            .env("STNODEFAULTFOLDER", "1")
            .env("STNOPORTPROBING", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let (gui, listen) = (free_port(), free_port());
        let path = home.join("config.xml");
        let mut xml = fs::read_to_string(&path).unwrap();
        for (from, to) in [
            (
                "<address>127.0.0.1:8384</address>".to_owned(),
                format!("<address>127.0.0.1:{gui}</address>"),
            ),
            (
                "<listenAddress>default</listenAddress>".into(),
                format!("<listenAddress>tcp://127.0.0.1:{listen}</listenAddress>"),
            ),
            (
                "<globalAnnounceEnabled>true".into(),
                "<globalAnnounceEnabled>false".into(),
            ),
            (
                "<localAnnounceEnabled>true".into(),
                "<localAnnounceEnabled>false".into(),
            ),
            ("<relaysEnabled>true".into(), "<relaysEnabled>false".into()),
            ("<natEnabled>true".into(), "<natEnabled>false".into()),
            ("<startBrowser>true".into(), "<startBrowser>false".into()),
            (
                "<urAccepted>0</urAccepted>".into(),
                "<urAccepted>-1</urAccepted>".into(),
            ),
            (
                "<crashReportingEnabled>true".into(),
                "<crashReportingEnabled>false".into(),
            ),
            (
                "<autoUpgradeIntervalH>12".into(),
                "<autoUpgradeIntervalH>0".into(),
            ),
        ] {
            assert!(xml.contains(&from), "{from}");
            xml = xml.replace(&from, &to);
        }
        fs::write(&path, &xml).unwrap();
        let key = xml
            .split("<apikey>")
            .nth(1)
            .unwrap()
            .split("</apikey>")
            .next()
            .unwrap()
            .to_owned();
        let mut d = Self {
            home,
            gui,
            listen,
            key,
            id: String::new(),
            child: None,
        };
        d.start(bin, root);
        d.id = d.get("/rest/system/status")["myID"]
            .as_str()
            .unwrap()
            .to_owned();
        d
    }

    fn start(&mut self, bin: &Path, root: &Path) {
        let child = Command::new(bin)
            .args(["serve", "--no-browser", "--no-restart", "--home"])
            .arg(&self.home)
            .env("HOME", root)
            .env("STNOUPGRADE", "1")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        self.child = Some(child);
        wait("Syncthing to start", 60, || {
            self.try_request("GET", "/rest/system/ping", None).ok()
        });
    }

    fn stop(&mut self) {
        if self.child.is_none() {
            return;
        }
        // Shut down the way a user would, then make sure every Syncthing
        // process for this device is gone and its GUI port is closed.
        let _ = self.try_request("POST", "/rest/system/shutdown", None);
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.try_request("GET", "/rest/system/ping", None).is_ok()
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(200));
        }
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn try_request(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let mut s = TcpStream::connect(("127.0.0.1", self.gui)).map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let body = body.map(|b| b.to_string()).unwrap_or_default();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nX-API-Key: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            self.key,
            body.len()
        )
        .map_err(|e| e.to_string())?;
        let mut raw = vec![];
        s.read_to_end(&mut raw).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&raw);
        let (head, mut rest) = text.split_once("\r\n\r\n").ok_or("bad reply")?;
        let code = head.split_whitespace().nth(1).unwrap_or("");
        let owned;
        if head
            .to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
        {
            let mut out = String::new();
            loop {
                let (size, tail) = rest.split_once("\r\n").ok_or("bad chunk")?;
                let n = usize::from_str_radix(size.trim(), 16).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                out.push_str(&tail[..n]);
                rest = &tail[n + 2..];
            }
            owned = out;
            rest = &owned;
        }
        if !code.starts_with('2') {
            return Err(format!("HTTP {code}: {rest}"));
        }
        Ok(serde_json::from_str(rest).unwrap_or(Value::Null))
    }

    fn get(&self, path: &str) -> Value {
        self.try_request("GET", path, None).unwrap()
    }
    fn send(&self, method: &str, path: &str, body: Value) {
        self.try_request(method, path, Some(&body)).unwrap();
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.stop();
    }
}

fn heddly(folder: &Path, device: &Device, root: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_heddly"))
        .arg("okf")
        .arg("--folder")
        .arg(folder)
        .arg("--syncthing-home")
        .arg(&device.home)
        .args(args)
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("HEDDLY_OKF_CONFIG", root.join("okf.json"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn paths(v: &Value) -> Vec<String> {
    v["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["path"].as_str().unwrap().to_owned())
        .collect()
}

/// Save the way editors do: write a temporary file, then rename over.
fn save(path: &Path, text: &str) {
    let tmp = path.with_extension("tmp-save");
    fs::write(&tmp, text).unwrap();
    fs::rename(tmp, path).unwrap();
}

#[test]
#[ignore = "needs HEDDLY_SYNCTHING_BIN"]
fn two_syncthing_devices_sync_automatically_both_ways() {
    let bin =
        PathBuf::from(std::env::var("HEDDLY_SYNCTHING_BIN").expect("set HEDDLY_SYNCTHING_BIN"));
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (fa, fb) = (root.join("A notes"), root.join("B notes"));
    fs::create_dir_all(&fa).unwrap();
    fs::create_dir_all(&fb).unwrap();
    fs::write(fa.join("index.md"), "---\nokf_version: \"0.3\"\n---\n").unwrap();
    fs::write(
        fa.join("orchard.md"),
        "---\ntype: Project\ntitle: Orchard\ntags: [sync]\n---\nv1\n",
    )
    .unwrap();
    let a = Device::new(&bin, root, "a");
    let mut b = Device::new(&bin, root, "b");
    for (me, other) in [(&a, &b), (&b, &a)] {
        me.send(
            "POST",
            "/rest/config/devices",
            json!({
            "deviceID": other.id, "name": if other.home.ends_with("a") {"a"} else {"b"},
            "addresses": [format!("tcp://127.0.0.1:{}", other.listen)]}),
        );
    }
    // A normal Syncthing folder: watcher on, long full-rescan interval, so
    // anything that arrives quickly came through the watcher.
    for (dev, path) in [(&a, &fa), (&b, &fb)] {
        dev.send(
            "POST",
            "/rest/config/folders",
            json!({
            "id": "notes", "label": "Notes", "path": path, "type": "sendreceive",
            "fsWatcherEnabled": true, "fsWatcherDelayS": 1, "rescanIntervalS": 3600,
            "devices": [{"deviceID": a.id}, {"deviceID": b.id}]}),
        );
    }
    let started = Instant::now();

    // Inbound: B's Heddly sees A's notes without anything being pressed.
    wait("initial sync to B", 90, || {
        (paths(&heddly(&fb, &b, root, &["find"])) == ["orchard.md"]).then_some(())
    });
    let status = heddly(&fa, &a, root, &["status"]);
    assert_eq!(
        (status["provider"].as_str(), status["watcher"].as_bool()),
        (Some("syncthing"), Some(true))
    );
    assert_eq!(status["devices"][0]["connected"], true);

    // Outbound: a note added in Heddly on A is saved locally at once, then
    // confirmed as delivered once B has it.
    let added = heddly(
        &fa,
        &a,
        root,
        &[
            "add",
            "--title",
            "Ladder",
            "--tag",
            "sync",
            "--text",
            "Borrowed.",
        ],
    );
    let path = added["path"].as_str().unwrap().to_owned();
    assert_eq!(added["saved"], "local");
    wait("delivery confirmation", 90, || {
        (heddly(&fa, &a, root, &["delivery", &path])["delivery"] == "delivered").then_some(())
    });
    assert_eq!(
        fs::read(fa.join(&path)).unwrap(),
        fs::read(fb.join(&path)).unwrap()
    );

    // An ordinary save on B shows up in A's Heddly.
    save(
        &fb.join("orchard.md"),
        "---\ntype: Project\ntitle: Orchard\ntags: [sync, edited-on-b]\n---\nv2\n",
    );
    wait("B's edit on A", 90, || {
        (heddly(&fa, &a, root, &["find", "edited-on-b"])["notes"]
            .as_array()
            .unwrap()
            .len()
            == 1)
            .then_some(())
    });

    // Offline edits: B's daemon stops. Heddly on B still works locally and
    // says Syncthing is unavailable, so other devices are unknown (not
    // "local only"); A says delivery is waiting.
    b.stop();
    let down = heddly(&fb, &b, root, &["status"]);
    assert_eq!(
        (down["provider"].as_str(), down["syncthing"].as_str()),
        (Some("unknown"), Some("unavailable"))
    );
    let queued = heddly(
        &fa,
        &a,
        root,
        &["add", "--title", "While B was away", "--tag", "offline"],
    );
    let queued = queued["path"].as_str().unwrap().to_owned();
    wait("A to see B offline", 60, || {
        let d = heddly(&fa, &a, root, &["delivery", &queued]);
        (d["devices"][0]["state"] == "waiting: device offline").then_some(())
    });
    save(
        &fb.join("b-offline.md"),
        "---\ntype: Note\ntags: [offline]\n---\n",
    );
    // Conflict: both sides edit the same note while apart.
    save(
        &fa.join("orchard.md"),
        "---\ntype: Project\ntitle: Orchard\ntags: [sync]\n---\nA says left gate.\n",
    );
    std::thread::sleep(Duration::from_millis(1100));
    save(
        &fb.join("orchard.md"),
        "---\ntype: Project\ntitle: Orchard\ntags: [sync]\n---\nB says right gate.\n",
    );
    assert_eq!(
        heddly(&fb, &b, root, &["find", "offline"])["notes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Reconnect: both offline notes arrive on both sides, delivery is
    // confirmed, and the conflict is kept as a copy for review.
    b.start(&bin, root);
    wait("A's offline note on B", 120, || {
        (heddly(&fb, &b, root, &["delivery", &queued])["saved"] == "local").then_some(())
    });
    wait("delivery after reconnect", 120, || {
        (heddly(&fa, &a, root, &["delivery", &queued])["delivery"] == "delivered").then_some(())
    });
    wait("B's offline note on A", 120, || {
        (heddly(&fa, &a, root, &["find", "offline"])["notes"]
            .as_array()
            .unwrap()
            .len()
            == 2)
            .then_some(())
    });
    let conflict = wait("conflict copy on both sides", 120, || {
        let ra = heddly(&fa, &a, root, &["review"]);
        let rb = heddly(&fb, &b, root, &["review"]);
        (ra["conflicts"].as_array().unwrap().len() == 1 && ra["conflicts"] == rb["conflicts"])
            .then_some(ra)
    });
    let copy = conflict["conflicts"][0]["copies"][0]
        .as_str()
        .unwrap()
        .to_owned();
    let texts = [
        fs::read_to_string(fa.join("orchard.md")).unwrap(),
        fs::read_to_string(fa.join(&copy)).unwrap(),
    ];
    assert!(
        texts.iter().any(|t| t.contains("left gate"))
            && texts.iter().any(|t| t.contains("right gate")),
        "neither edit was silently lost: {texts:?}"
    );
    // Nothing duplicated: each note exists once per side.
    let count = |f: &Path| {
        heddly(f, &a, root, &["find"])["notes"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(count(&fa), count(&fb));
    assert_eq!(
        count(&fa),
        5,
        "orchard, its conflict copy, two offline notes and Ladder"
    );
    eprintln!(
        "two-way Syncthing pilot passed in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    drop(a);
}
