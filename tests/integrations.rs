//! The Dashtext, Folio and review-socket shims, run as installed: through `sh` and PATH.
#![cfg(unix)]
use serde_json::{Value, json};
use std::{
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

fn repo(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// A private folder whose PATH (root/bin) puts the test build's `heddly` first.
struct Home {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: PathBuf,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        // Keep PATH entries out of the runtime folder: the review socket owns root/heddly.
        let bin = root.join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_heddly"), bin.join("heddly")).unwrap();
        let db = root.join("demo library.db");
        let home = Self {
            _dir: dir,
            root,
            db,
        };
        assert!(
            home.command("heddly")
                .arg("init")
                .status()
                .unwrap()
                .success()
        );
        home
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut cmd = Command::new(program);
        cmd.env("HOME", &self.root).env("HEDDLY_DB", &self.db).env(
            "PATH",
            std::env::join_paths(
                [self.root.join("bin")]
                    .into_iter()
                    .chain(std::env::split_paths(&path)),
            )
            .unwrap(),
        );
        cmd
    }

    fn script(&self, name: &str, body: &str) {
        let path = self.root.join("bin").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn api(&self, request: Value) -> Value {
        let out = self.run(
            self.command("heddly").arg("api"),
            &request.to_string(),
            Stdio::piped(),
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn run(&self, cmd: &mut Command, input: &str, stdout: Stdio) -> Output {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(stdout)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }
}

#[test]
fn dashtext_action_bridge() {
    let home = Home::new();
    let id = "0123ABCD-89AB-4CDE-8FAB-0123456789AB";
    let lower = id.to_lowercase();
    let tag = r#"shelf/"brass" \ lamp [[draft]]"#;
    let target = format!("default:{lower}");
    let rendered = |action: &str| -> String {
        let file = repo(&format!(
            "integrations/dashtext/heddly-{action}.action.json"
        ));
        let definition: Value =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let steps = definition["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0]["type"], "script");
        assert_eq!(steps[0]["script"], "heddly-action");
        let escaped = serde_json::to_string(tag).unwrap();
        steps[0]["text"]
            .as_str()
            .unwrap()
            .replace("[[uuid]]", id)
            .replace("[[prompt:tag|json_escape]]", &escaped[1..escaped.len() - 1])
    };
    let tags =
        || home.api(json!({"version":2,"op":"get","kind":"draft","target":target}))["tags"].clone();
    let helper = repo("integrations/dashtext/heddly-action");
    // Standalone invocation passes draft text and discards stdout. Even a draft
    // containing the exact JSON of a real action must have no effect.
    let out = home.run(&mut home.command(&helper), &rendered("add"), Stdio::null());
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Choose a Heddly action from the group.")
    );
    assert_eq!(tags(), json!([]));
    for op in ["add", "add", "remove"] {
        let out = home.run(&mut home.command(&helper), &rendered(op), Stdio::piped());
        assert!(
            out.status.success(),
            "{op}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stdout.is_empty());
        assert_eq!(
            tags(),
            if op == "remove" {
                json!([])
            } else {
                json!([tag])
            }
        );
    }
    for bad in [
        json!({"id":id,"op":"rename","tag":"x"}),
        json!({"id":id,"op":"add","tag":["x"]}),
        json!({"id":"not-a-uuid","op":"add","tag":"x"}),
    ] {
        let out = home.run(&mut home.command(&helper), &bad.to_string(), Stdio::piped());
        assert!(!out.status.success(), "{bad}");
    }
    assert_eq!(tags(), json!([]));

    // An overlay that accepts the draft handles the pick itself.
    home.script(
        "heddly-overlay",
        r#"printf "%s\n" "$@" > "$HOME/overlay"; exit 0"#,
    );
    home.script("omarchy", "exit 9");
    let out = home.run(
        &mut home.command(&helper),
        &rendered("pick"),
        Stdio::piped(),
    );
    assert!(out.status.success());
    assert_eq!(
        std::fs::read_to_string(home.root.join("overlay")).unwrap(),
        format!("draft\n{lower}\n")
    );
    // Otherwise the terminal picker opens through Omarchy's launcher.
    home.script("heddly-overlay", "exit 1");
    home.script("omarchy", r#"printf "%s\n" "$@""#);
    let out = home.run(
        &mut home.command(&helper),
        &rendered("pick"),
        Stdio::piped(),
    );
    assert!(out.status.success());
    let db = home.db.to_string_lossy();
    assert_eq!(
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        [
            "launch",
            "tui",
            "--app-id=TUI.float",
            "--title=Heddly",
            "heddly",
            "--db",
            &db,
            "dashtext",
            &lower
        ]
    );
}

#[test]
fn folio_details_provider() {
    let home = Home::new();
    let file = home.root.join("-quote with spaces.txt");
    std::fs::write(&file, "unchanged").unwrap();
    let details = repo("integrations/folio/heddly/details");
    let rows = |cmd: &mut Command| -> Value {
        let out = cmd.arg(&file).output().unwrap();
        assert!(out.status.success());
        serde_json::from_slice(&out.stdout).unwrap()
    };
    assert_eq!(rows(&mut home.command(&details)), json!([]));
    let path = file.to_string_lossy();
    home.api(json!({"version":2,"op":"edit","kind":"file","target":path,"add":["new","external"]}));
    assert_eq!(
        rows(&mut home.command(&details)),
        json!([["Heddly", "external, new"]])
    );
    // A missing library or a missing CLI shows nothing rather than failing.
    assert_eq!(
        rows(
            home.command(&details)
                .env("HEDDLY_DB", home.root.join("missing.db"))
        ),
        json!([])
    );
    assert_eq!(
        rows(Command::new(&details).env("PATH", "/nonexistent")),
        json!([])
    );
}

#[cfg(target_os = "linux")]
mod review_socket {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        os::unix::net::UnixStream,
        process::{Child, ChildStdin},
        sync::mpsc,
        time::Duration,
    };

    struct Adapter {
        home: Home,
        child: Child,
        stdin: Option<ChildStdin>,
        toggles: mpsc::Receiver<Value>,
    }

    impl Adapter {
        fn start(home: Home) -> Self {
            let mut child = home
                .command(repo("integrations/omarchy/heddly-review-socket"))
                .env("XDG_RUNTIME_DIR", &home.root)
                .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let stdin = child.stdin.take();
            let stdout = BufReader::new(child.stdout.take().unwrap());
            let (tx, toggles) = mpsc::channel();
            std::thread::spawn(move || {
                for line in stdout.lines() {
                    let _ = tx.send(serde_json::from_str(&line.unwrap()).unwrap());
                }
            });
            Self {
                home,
                child,
                stdin,
                toggles,
            }
        }

        fn path(&self) -> PathBuf {
            self.home.root.join("heddly/review.sock")
        }

        fn picker(&mut self, state: Value) {
            let stdin = self.stdin.as_mut().unwrap();
            writeln!(stdin, "{state}").unwrap();
            stdin.flush().unwrap();
        }

        fn connect(&self) -> (UnixStream, BufReader<UnixStream>) {
            for _ in 0..150 {
                if let Ok(client) = UnixStream::connect(self.path()) {
                    let mode = std::fs::metadata(self.path()).unwrap().permissions().mode();
                    assert_eq!(mode & 0o777, 0o600);
                    client
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let reader = BufReader::new(client.try_clone().unwrap());
                    return (client, reader);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("no review socket");
        }

        fn exit_code(mut self) -> Option<i32> {
            let status = self.child.wait().unwrap();
            for _ in 0..100 {
                if !self.path().exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(!self.path().exists(), "socket left behind");
            status.code()
        }
    }

    fn read(reader: &mut BufReader<UnixStream>) -> Value {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn state(revision: i64, checked: [bool; 3]) -> Value {
        let slot = |label: &str, checked: bool, locked: bool| json!({"label":label,"checked":checked,"locked":locked});
        json!({"version":1,"revision":revision,"slots":[
            slot("Finance", checked[0], false), slot("travel", checked[1], false), slot("draft", checked[2], true)]})
    }

    fn send(client: &mut UnixStream, messages: &[Value]) {
        for m in messages {
            writeln!(client, "{m}").unwrap();
        }
    }

    #[test]
    fn stages_one_toggle_per_revision() {
        let mut adapter = Adapter::start(Home::new());
        adapter.picker(state(5, [false, false, true]));
        let (mut client, mut reader) = adapter.connect();
        let msg = read(&mut reader);
        let keys: Vec<_> = msg.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys.len(), 4);
        for key in ["version", "revision", "session", "slots"] {
            assert!(msg.get(key).is_some());
        }
        let session = msg["session"].as_str().unwrap().to_owned();
        assert_eq!(session.len(), 32);
        let cmd = json!({"version":1,"revision":5,"session":session,"toggle":2});
        let with = |key: &str, value: Value| {
            let mut c = cmd.clone();
            c[key] = value;
            c
        };
        send(
            &mut client,
            &[
                with("toggle", json!(3)),
                with("save", json!(true)),
                with("toggle", json!(true)),
                with("revision", json!(0)),
                with("session", json!("old")),
                with("version", json!(2)),
                cmd.clone(),
                cmd.clone(),
            ],
        );
        let toggle = adapter
            .toggles
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        assert_eq!(toggle, json!({"version":1,"revision":5,"toggle":2}));
        // Stale picker states are skipped. The client sees only the newest.
        adapter.picker(state(4, [true, true, true]));
        adapter.picker(state(6, [false, true, true]));
        let updated = read(&mut reader);
        assert_eq!(updated["revision"], 6);
        assert_eq!(updated["session"], session.as_str());
        send(
            &mut client,
            &[json!({"version":1,"revision":6,"session":session,"toggle":1})],
        );
        let toggle = adapter
            .toggles
            .recv_timeout(Duration::from_secs(3))
            .unwrap();
        assert_eq!(toggle, json!({"version":1,"revision":6,"toggle":1}));
        assert!(
            adapter.toggles.try_recv().is_err(),
            "duplicate toggle staged"
        );
        // The adapter exits when the device disconnects.
        drop((client, reader));
        assert_eq!(adapter.exit_code(), Some(0));
    }

    #[test]
    fn exits_cleanly_and_refuses_shared_folders() {
        // Closing the picker pipe ends the session.
        let mut adapter = Adapter::start(Home::new());
        adapter.picker(state(1, [false; 3]));
        let (_client, mut reader) = adapter.connect();
        read(&mut reader);
        adapter.stdin = None;
        assert_eq!(adapter.exit_code(), Some(0));

        // SIGTERM removes the socket and exits 0. A second copy cannot take the lock.
        let adapter = Adapter::start(Home::new());
        for _ in 0..150 {
            if adapter.path().exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(adapter.path().exists());
        let second = adapter
            .home
            .command(repo("integrations/omarchy/heddly-review-socket"))
            .env("XDG_RUNTIME_DIR", &adapter.home.root)
            .stdin(Stdio::piped())
            .output()
            .unwrap();
        assert_eq!(second.status.code(), Some(1));
        assert!(
            Command::new("kill")
                .arg(adapter.child.id().to_string())
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(adapter.exit_code(), Some(0));

        // A runtime folder others can read is refused before any socket exists.
        let home = Home::new();
        std::fs::set_permissions(&home.root, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut adapter = Adapter::start(home);
        adapter.stdin = None;
        assert_eq!(adapter.exit_code(), Some(1));
    }
}
