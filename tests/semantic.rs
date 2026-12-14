//! Semantic suggestion checks with disposable libraries, settings and runtime folders.
//!
//! The embedding-server test always runs against a loopback fixture. The local model
//! tests are ignored by default because they need the installed 0.6B model:
//!
//! ```sh
//! cargo test --release --test semantic -- --ignored --nocapture --test-threads 1
//! ```
//!
//! They read the model from `HEDDLY_SEMANTIC_SOURCE`, else the folder `heddly semantic
//! install` uses. Set `HEDDLY_SEMANTIC_IDLE=1` to include the 60-second idle checks, and
//! on Linux `HEDDLY_SEMANTIC_LOAD=1` to measure picker searches during the first cold load.
#![cfg(unix)]
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::unix::fs::{FileTypeExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle, sleep},
    time::{Duration, Instant},
};
use tempfile::TempDir;

/// The model tests compete for memory and CPU. Run them one at a time.
static MODEL: Mutex<()> = Mutex::new(());

struct Profile {
    _dir: TempDir,
    home: PathBuf,
    model: bool,
}

impl Profile {
    /// A private home. With `model`, link the installed local model into it.
    fn new(model: bool) -> Self {
        // The worker socket needs a private (0700) runtime folder, like mkdtemp gives.
        let dir = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        // SQLite refuses symlinked paths such as /var/folders on macOS.
        let home = dir.path().canonicalize().unwrap();
        let root = home.join("heddly/semantic");
        std::fs::create_dir_all(&root).unwrap();
        if model {
            let source = installed().join("lightweight");
            assert!(
                source.is_dir(),
                "no installed model at {}",
                source.display()
            );
            symlink(source, root.join("lightweight")).unwrap();
        }
        Self {
            _dir: dir,
            home,
            model,
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_heddly"));
        cmd.args(args)
            .env("HOME", &self.home)
            .env("XDG_DATA_HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.home)
            .env("XDG_RUNTIME_DIR", &self.home)
            .env("HEDDLY_DB", self.home.join("heddly/library.db"))
            .env_remove("HEDDLY_REVIEW_HELPER");
        cmd
    }

    fn run_with(&self, args: &[&str], input: Option<&Value>, ok: bool) -> String {
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        if let Some(input) = input {
            stdin.write_all(input.to_string().as_bytes()).unwrap();
        }
        drop(stdin);
        let out = child.wait_with_output().unwrap();
        assert_eq!(
            out.status.success(),
            ok,
            "{args:?} {input:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn run(&self, args: &[&str]) -> String {
        self.run_with(args, None, true)
    }

    fn api(&self, request: Value) -> Value {
        let mut request = request;
        request["version"] = json!(2);
        serde_json::from_str(&self.run_with(&["api"], Some(&request), true)).unwrap()
    }

    fn settings(&self, request: Value, ok: bool) -> Value {
        let out = self.run_with(&["settings"], Some(&request), ok);
        if ok {
            serde_json::from_str(&out).unwrap()
        } else {
            Value::Null
        }
    }

    fn sockets(&self) -> Vec<PathBuf> {
        std::fs::read_dir(&self.home)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                let name = p.file_name().unwrap().to_string_lossy();
                name.starts_with("heddly-") && name.ends_with(".sock")
            })
            .collect()
    }

    fn loaded(&self) -> bool {
        !self.sockets().is_empty()
    }

    /// The model worker whose socket lives in this private profile.
    fn worker(&self) -> u32 {
        let ps = Command::new("ps")
            .args(["-axo", "pid=,args="])
            .output()
            .unwrap();
        let home = self.home.to_string_lossy();
        String::from_utf8_lossy(&ps.stdout)
            .lines()
            .find(|row| row.contains("semantic-worker") && row.contains(home.as_ref()))
            .and_then(|row| row.split_whitespace().next()?.parse().ok())
            .expect("no encoder in the private profile")
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        // Stop any worker before the folder disappears.
        if self.model {
            let _ = self.command(&["semantic", "off"]).output();
        }
    }
}

/// The user's installed model folder, as `heddly semantic install` chooses it.
fn installed() -> PathBuf {
    if let Some(path) = std::env::var_os("HEDDLY_SEMANTIC_SOURCE") {
        return PathBuf::from(path);
    }
    if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(path).join("heddly/semantic");
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Heddly/semantic")
    } else {
        home.join(".local/share/heddly/semantic")
    }
}

fn idle_checks() -> bool {
    std::env::var_os("HEDDLY_SEMANTIC_IDLE").is_some_and(|v| v == "1")
}

#[cfg(target_os = "linux")]
fn load_check() -> bool {
    std::env::var_os("HEDDLY_SEMANTIC_LOAD").is_some_and(|v| v == "1")
}

/// Run one recommendation while a separate picker process on the same library answers
/// fuzzy searches. Reports the picker's latency and peak memory during the cold load.
#[cfg(target_os = "linux")]
fn cold_query(p: &Profile, request: Value) -> Value {
    let db = p.home.join("heddly/library.db");
    let mut picker = p
        .command(&["--db", db.to_str().unwrap(), "overlay"])
        .env("PATH", "/nonexistent")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = picker.stdin.take().unwrap();
    let mut stdout = BufReader::new(picker.stdout.take().unwrap());
    let response = thread::scope(|s| {
        let job = s.spawn(|| p.api(request));
        let mut samples = Vec::new();
        while samples.is_empty() || !job.is_finished() {
            let start = Instant::now();
            let text = &"inbox"[..samples.len() % 6];
            writeln!(stdin, "{}", json!({"op":"search","text":text,"tags":[]})).unwrap();
            loop {
                let mut line = String::new();
                stdout.read_line(&mut line).unwrap();
                let reply: Value = serde_json::from_str(&line).unwrap();
                if reply.get("event").is_none() {
                    assert!(reply.get("rows").is_some(), "{reply}");
                    break;
                }
            }
            samples.push(start.elapsed().as_secs_f64() * 1000.0);
            sleep(Duration::from_millis(25));
        }
        let status = std::fs::read_to_string(format!("/proc/{}/status", picker.id())).unwrap();
        let peak = status
            .split("VmHWM:")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned();
        let mut sorted = samples.clone();
        sorted.sort_by(f64::total_cmp);
        println!(
            "{} searches during cold inference, p95 {:.2} ms, max {:.2} ms, peak picker {peak} KiB",
            samples.len(),
            sorted[(0.95 * sorted.len() as f64) as usize],
            sorted[sorted.len() - 1],
        );
        job.join().unwrap()
    });
    drop(stdin);
    picker.wait().unwrap();
    response
}

/// Resident MiB of `pid`, after checking whether the weights are mapped.
fn memory(pid: u32, mapped: bool) -> u64 {
    let maps = if cfg!(target_os = "linux") {
        std::fs::read_to_string(format!("/proc/{pid}/maps")).unwrap()
    } else {
        let out = Command::new("lsof")
            .args(["-p", &pid.to_string(), "-Fn"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert_eq!(
        maps.contains("text_model.onnx.data"),
        mapped,
        "weights mapped"
    );
    let out = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<u64>()
        .unwrap()
        / 1024
}

/// Disposable OpenAI-shaped endpoint. No live settings, drafts or external network.
struct Fixture {
    endpoint: String,
    calls: Arc<Mutex<Vec<Value>>>,
    stop: Arc<AtomicBool>,
    addr: SocketAddr,
    thread: Option<JoinHandle<()>>,
}

impl Fixture {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (calls, stop) = (calls.clone(), stop.clone());
            thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Ok(stream) = stream {
                        let calls = calls.clone();
                        thread::spawn(move || Self::serve(stream, &calls));
                    }
                }
            })
        };
        Self {
            endpoint: format!("http://127.0.0.1:{}/v1/embeddings", addr.port()),
            calls,
            stop,
            addr,
            thread: Some(thread),
        }
    }

    fn calls(&self) -> Vec<Value> {
        self.calls.lock().unwrap().clone()
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
    }

    fn serve(mut stream: TcpStream, calls: &Mutex<Vec<Value>>) {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut length = 0;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        calls.lock().unwrap().push(body.clone());
        let model = body["model"].as_str().unwrap_or_default();
        let (status, payload) = match model {
            "redirect" => ("302 Found\r\nLocation: /embeddings", String::new()),
            "denied" => ("401 Unauthorized", String::new()),
            _ => {
                let mut rows: Vec<Value> = body["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .enumerate()
                    .map(|(i, text)| {
                        let text = text.as_str().unwrap();
                        let mut v = if ["Finance", "invoice"].contains(&text) {
                            json!([3, 0])
                        } else {
                            json!([0, 2])
                        };
                        match model {
                            "zero" => v = json!([0, 0]),
                            "invalid" => v = json!([1, "NaN"]),
                            "wrong-width" if text == "example" => v = json!([1]),
                            _ => (),
                        }
                        json!({"index": i, "embedding": v})
                    })
                    .collect();
                rows.reverse();
                let reply = json!({"model": model, "data": rows}).to_string();
                ("200 OK", reply.replace("\"NaN\"", "NaN"))
            }
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[test]
fn server_consent_validation_ranking_and_fallback() {
    let mut server = Fixture::start();
    let p = Profile::new(false);
    p.run(&["init"]);
    for name in ["Finance", "travel"] {
        p.api(json!({"op":"create","name":name}));
    }
    let config =
        json!({"endpoint":server.endpoint,"model":"fixture","documents":false,"roles":true});
    let with = |key: &str, value: Value| {
        let mut c = config.clone();
        c[key] = value;
        c
    };
    for bad in [
        "http://192.168.0.1/v1/embeddings".to_owned(),
        format!("{}?token=x", server.endpoint),
        server.endpoint.replace("127.", "a:b@127."),
    ] {
        p.settings(
            json!({"op":"test","server":with("endpoint", json!(bad))}),
            false,
        );
    }
    p.settings(
        json!({"op":"enable","server":config,"share_tags_and_queries":false}),
        false,
    );
    assert!(server.calls().is_empty());
    for model in ["invalid", "zero", "wrong-width", "redirect", "denied"] {
        p.settings(
            json!({"op":"test","server":with("model", json!(model))}),
            false,
        );
    }
    p.settings(json!({"op":"test","server":config}), true);
    assert_eq!(p.run(&["semantic"]), "off");
    for call in server.calls() {
        for input in call["input"].as_array().unwrap() {
            assert!(["example", "synthetic sample"].contains(&input.as_str().unwrap()));
        }
    }
    p.settings(
        json!({"op":"enable","server":config,"share_tags_and_queries":true}),
        true,
    );
    let roles = |calls: Vec<Value>| -> Vec<Value> {
        calls[calls.len() - 2..]
            .iter()
            .map(|c| c["input_type"].clone())
            .collect()
    };
    let invoice = json!({"op":"recommend","query":"invoice"});
    assert_eq!(p.api(invoice.clone())["suggestions"], json!(["Finance"]));
    assert_eq!(roles(server.calls()), [json!("query"), json!("document")]);
    let before = server.calls().len();
    assert_eq!(
        p.api(json!({"op":"recommend","context":{"text":"private"}}))["available"],
        false
    );
    assert_eq!(server.calls().len(), before);
    p.settings(json!({"op":"enable","server":with("documents", json!(true)),"share_tags_and_queries":true}), true);
    let excerpt = json!({"op":"recommend","context":{"text":"invoice"}});
    assert_eq!(p.api(excerpt)["suggestions"], json!(["Finance"]));
    assert_eq!(roles(server.calls()), [json!("document"), json!("query")]);
    server.shutdown();
    assert_eq!(p.api(invoice)["available"], false);
    assert_eq!(
        p.api(json!({"op":"suggest","query":"Fin"}))["suggestions"],
        json!(["Finance"])
    );
    p.run(&["semantic", "off"]);
    let helper = p.home.join(".local/bin/omarchy-masterhub-heddly");
    std::fs::create_dir_all(helper.parent().unwrap()).unwrap();
    std::fs::write(&helper, "").unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
    p.settings(json!({"op":"keypad","enabled":true}), true);
    p.settings(json!({"op":"keypad","enabled":false}), true);
    let file = p.home.join("heddly/review-helper");
    std::fs::write(&file, "/custom/helper").unwrap();
    for enabled in [true, false] {
        p.settings(json!({"op":"keypad","enabled":enabled}), false);
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "/custom/helper");
}

/// Synthetic top hits and false positives on the development prompts.
#[test]
#[ignore = "needs the installed 0.6B model"]
fn model_development_set() {
    let _serial = MODEL.lock().unwrap_or_else(|e| e.into_inner());
    let cases = [
        (
            "Replacement cabinets and countertops",
            Some("home/kitchen/renovation"),
        ),
        (
            "The tomato seedlings need compost and regular watering.",
            Some("home/garden"),
        ),
        (
            "Collect W-2 forms and deductible receipts for the IRS.",
            Some("finance/taxes"),
        ),
        (
            "Schedule an oil change and replace the worn brake pads.",
            Some("personal/vehicle/maintenance"),
        ),
        (
            "Book a return flight and a hotel near the station.",
            Some("travel"),
        ),
        ("Practice Bach cello suites before the recital.", None),
        ("The telescope revealed a distant galaxy.", None),
        ("Remember to call Sam tomorrow.", None),
    ];
    let p = Profile::new(true);
    p.run(&["init"]);
    p.run(&["semantic", "lightweight"]);
    let extra = ["home/kitchen/recipes", "finance/budget", "inbox"];
    for name in cases.iter().filter_map(|c| c.1).chain(extra) {
        p.api(json!({"op":"create","name":name}));
    }
    let (mut hits, mut false_positives, mut extras) = (0, 0, 0);
    for (text, expected) in cases {
        let r = p.api(json!({"op":"recommend","context":{"text":text}}));
        assert_eq!(r["available"], true);
        let names: Vec<&str> = r["suggestions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        println!("{expected:?} {names:?}");
        hits += usize::from(expected.is_some() && names.first().copied() == expected);
        false_positives += usize::from(expected.is_none() && !names.is_empty());
        extras += names.iter().filter(|n| Some(**n) != expected).count();
    }
    let count = cases.iter().filter(|c| c.1.is_some()).count();
    println!(
        "Top hits {hits}/{count}, unrelated prompts with matches {false_positives}/{}, extra labels {extras}",
        cases.len() - count
    );
    assert!(
        hits >= 4 && false_positives == 0,
        "development set regressed"
    );
}

/// The local model on a synthetic Dashtext-style library: results, cache, reuse and cleanup.
#[test]
#[ignore = "needs the installed 0.6B model"]
fn model_pilot() {
    let _serial = MODEL.lock().unwrap_or_else(|e| e.into_inner());
    let p = Profile::new(true);
    p.run(&["init"]);
    let draft = json!({"kind":"draft","target":"default:01234567-89ab-4cde-8fab-0123456789ab"});
    let with = |op: &str, extra: Value| {
        let mut r = draft.clone();
        r["op"] = json!(op);
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        r
    };
    p.api(with("edit", json!({"add":["inbox"]})));
    for name in [
        "home/kitchen/renovation",
        "home/garden",
        "finance/taxes",
        "personal/vehicle/maintenance",
    ] {
        p.api(json!({"op":"create","name":name}));
    }
    let before = p.api(with("get", json!({})));
    assert_eq!(before["tags"], json!(["inbox"]));
    assert_eq!(
        p.api(json!({"op":"recommend","query":"car repair"}))["available"],
        false
    );
    p.run(&["semantic", "lightweight"]);
    for (index, (request, expected)) in [
        (
            json!({"context":{"title":"Estimate","text":"Replacement cabinets and countertops"}}),
            json!(["home/kitchen/renovation"]),
        ),
        (
            json!({"context":{"text":"Practice Bach cello suites before the recital"}}),
            json!([]),
        ),
        (
            json!({"query":"car repair"}),
            json!(["personal/vehicle/maintenance"]),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut request = request;
        request["op"] = json!("recommend");
        request["limit"] = json!(5);
        let start = Instant::now();
        #[cfg(target_os = "linux")]
        let response = if index == 0 && load_check() {
            cold_query(&p, request)
        } else {
            p.api(request)
        };
        #[cfg(not(target_os = "linux"))]
        let response = (index, p.api(request)).1;
        println!("{:.2} {response}", start.elapsed().as_secs_f64());
        assert_eq!(response["available"], true);
        assert_eq!(response["suggestions"], expected);
        assert_eq!(p.api(with("get", json!({}))), before);
    }
    let root = p.home.join("heddly/semantic");
    let caches: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "sqlite"))
        .collect();
    assert_eq!(caches.len(), 1);
    let cache = rusqlite::Connection::open(&caches[0]).unwrap();
    let row: (i64, i64, i64) = cache
        .query_row(
            "SELECT count(*),min(length(vector)),max(length(vector)) FROM vectors",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(row, (10, 4096, 4096));
    drop(cache);
    let sockets = p.sockets();
    assert_eq!(sockets.len(), 1);
    let socket = &sockets[0];
    assert_eq!(
        std::fs::metadata(socket).unwrap().permissions().mode() & 0o077,
        0
    );
    let mut samples = Vec::new();
    for _ in 0..10 {
        let start = Instant::now();
        let r = p.api(
            json!({"op":"recommend","context":{"text":"Replacement cabinets and countertops"}}),
        );
        samples.push(start.elapsed().as_millis());
        assert_eq!(r["suggestions"], json!(["home/kitchen/renovation"]));
    }
    let mut sorted = samples.clone();
    sorted.sort();
    println!("Warm ms {samples:?} median {}", (sorted[4] + sorted[5]) / 2);
    if idle_checks() {
        sleep(Duration::from_secs(62));
        assert!(!socket.exists());
        assert_eq!(p.run(&["semantic", "warmup"]), "ready");
        assert!(std::fs::metadata(socket).unwrap().file_type().is_socket());
    }
    p.run(&["semantic", "off"]);
    for _ in 0..100 {
        if !socket.exists() {
            break;
        }
        sleep(Duration::from_millis(20));
    }
    assert!(!socket.exists());
    assert_eq!(
        p.api(json!({"op":"recommend","query":"car repair"}))["available"],
        false
    );
    for file in [&caches[0], &p.home.join("heddly/library.db")] {
        let bytes = std::fs::read(file).unwrap();
        assert!(!bytes.windows(20).any(|w| w == b"Replacement cabinets"));
    }
    println!("Semantic pilot passed with unchanged draft tags");
}

/// Memory modes: on demand, Balanced release and reload, Always ready, and a provider switch.
#[test]
#[ignore = "needs the installed 0.6B model"]
fn model_memory_modes() {
    let _serial = MODEL.lock().unwrap_or_else(|e| e.into_inner());
    let p = Profile::new(true);
    let memory_settings = |request: Value, ok: bool| p.settings(request, ok).get("memory").cloned();
    let choose = |memory: Value| {
        assert_eq!(
            memory_settings(json!({"op":"memory","memory":memory}), true),
            Some(memory)
        );
    };
    let query = || {
        let r = p.api(json!({"op":"recommend","query":"car repair"}));
        assert_eq!(r["available"], true);
        assert_eq!(r["suggestions"], json!(["personal/vehicle/maintenance"]));
    };
    let default = json!({"mode":"balanced","seconds":60});
    assert_eq!(
        memory_settings(json!({"op":"show"}), true),
        Some(default.clone())
    );
    for n in [json!(0), json!(3601), json!(-1), json!(3.5)] {
        p.settings(
            json!({"op":"memory","memory":{"mode":"balanced","seconds":n}}),
            false,
        );
    }
    assert_eq!(memory_settings(json!({"op":"show"}), true), Some(default));
    p.run(&["semantic", "lightweight"]);
    p.run(&["semantic", "login"]);
    assert!(!p.loaded());
    choose(json!({"mode":"on_demand"}));
    p.run(&["semantic", "login"]);
    p.run_with(&["semantic", "warmup"], None, false);
    assert!(!p.loaded());
    p.run(&["init"]);
    p.api(json!({"op":"create","name":"personal/vehicle/maintenance"}));
    query();
    assert!(!p.loaded());
    println!("On demand released after inference");
    choose(json!({"mode":"balanced","seconds":4}));
    query();
    let pid = p.worker();
    let full = memory(pid, true);
    for _ in 0..3 {
        sleep(Duration::from_secs(2));
        let idle = memory(pid, false);
        let start = Instant::now();
        query();
        let elapsed = start.elapsed().as_millis();
        memory(pid, true);
        println!("Balanced {full} MiB active, {idle} MiB idle, {elapsed} ms reload + query");
    }
    sleep(Duration::from_secs(5));
    assert!(!p.loaded());
    println!("Balanced timer reset and idle shutdown passed");
    choose(json!({"mode":"always_ready"}));
    assert!(p.loaded());
    p.run(&["semantic", "off"]);
    assert!(!p.loaded());
    p.run(&["semantic", "login"]);
    assert!(!p.loaded());
    // Simulate the next login with lightweight still selected.
    std::fs::write(p.home.join("heddly/semantic/profile"), "lightweight").unwrap();
    p.run(&["semantic", "login"]);
    assert!(p.loaded());
    let inode =
        |path: &Path| std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(path).unwrap());
    let first = inode(&p.sockets()[0]);
    p.run(&["semantic", "login"]);
    if idle_checks() {
        sleep(Duration::from_secs(62));
    }
    assert_eq!(inode(&p.sockets()[0]), first);
    query();
    sleep(Duration::from_secs(2));
    memory(p.worker(), true);
    println!("Always ready preload and reuse passed");

    // Test a real provider switch while the local model is resident.
    let mut server = Fixture::start();
    let config =
        json!({"endpoint":server.endpoint,"model":"fixture","roles":true,"documents":false});
    p.settings(json!({"op":"test","server":config}), true);
    assert!(p.loaded());
    assert_eq!(
        memory_settings(
            json!({"op":"enable","server":config,"share_tags_and_queries":true}),
            true
        ),
        Some(json!({"mode":"always_ready"}))
    );
    assert!(!p.loaded());
    p.run(&["semantic", "login"]);
    p.run_with(&["semantic", "warmup"], None, false);
    assert!(!p.loaded());
    let request = json!({"op":"recommend","query":"car repair"});
    assert_eq!(p.api(request.clone())["available"], true);
    server.shutdown();
    assert_eq!(p.api(request)["available"], false);
    assert!(!p.loaded());
    p.run(&["semantic", "lightweight"]);
    assert!(p.loaded());
    choose(json!({"mode":"on_demand"}));
    assert!(!p.loaded());
    println!("Server released the local model, skipped fallback and preserved local settings");
}
