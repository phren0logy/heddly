//! Portable Context Pilot 01: an OKF notes folder in the normal workflow.
//! Every test uses synthetic notes in temporary folders, with Heddly's
//! settings and cache redirected there too.
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use tempfile::TempDir;

struct Env {
    dir: TempDir,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("home")).unwrap();
        Self { dir }
    }
    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }
    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_heddly"));
        let home = self.path("home");
        c.arg("okf")
            .env("HEDDLY_OKF_CONFIG", self.path("home/okf.json"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("HOME", &home)
            .env("LOCALAPPDATA", &home)
            .arg("--syncthing-home")
            .arg(self.path("no-syncthing"));
        c
    }
    fn okf(&self, args: &[&str]) -> Value {
        let out = self.cmd().args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn fails(&self, args: &[&str]) -> String {
        let out = self.cmd().args(args).output().unwrap();
        assert!(!out.status.success(), "{args:?} should fail");
        String::from_utf8_lossy(&out.stderr).into_owned()
    }
    /// Where the okf index cache lives for this platform (see okf::cache_dir).
    fn cache_dir(&self) -> PathBuf {
        self.path(if cfg!(windows) {
            "home/Heddly/cache/okf"
        } else if cfg!(target_os = "macos") {
            "home/Library/Caches/Heddly/okf"
        } else {
            "home/cache/heddly/okf"
        })
    }
    fn caches(&self) -> usize {
        fs::read_dir(self.cache_dir())
            .map(|d| {
                d.filter(|e| {
                    e.as_ref()
                        .unwrap()
                        .path()
                        .extension()
                        .is_some_and(|x| x == "sqlite")
                })
                .count()
            })
            .unwrap_or(0)
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A PortableAI v0.3 persona that is also an OKF concept, with a profile
/// section, an unknown key and a private reminder that must never leave.
const KIT: &str = "---\nstandard: PortableAI\ndocument_type: persona\nspec_version: \"0.3\"\ndocument_name: Kit\ntype: Persona\ntitle: Kit\ntags: [persona]\nx-pilot-id: kit-01\n---\n# Kit\n\n## Preferences\n\nShort answers, metric units.\n\n## Private\n\nReminder: take the umbrella on Thursday.\n";
const ORCHARD: &str = "---\nstandard: PortableAI\ndocument_type: software-project\nspec_version: \"0.3\"\ndocument_name: Orchard\ntype: Project\ntitle: Orchard\ntags: [sync, orchard]\n---\n# Orchard\n\nSync requires explicit Send after reconnect.\n";
/// Words from note bodies. None may appear in anything Heddly prints.
const BODY_WORDS: [&str; 4] = ["umbrella", "metric units", "explicit Send", "was automatic"];

/// The pilot's personal example, synthesized, plus the empty Starter folder.
fn fixture(root: &Path) {
    write(
        &root.join("index.md"),
        "---\nokf_version: \"0.3\"\ntitle: Personal\n---\n# Notes\n",
    );
    write(&root.join("orchard.md"), ORCHARD);
    write(
        &root.join("old.md"),
        "---\ntype: Project\ntitle: Orchard (old)\nstatus: deprecated\nsuperseded_by: orchard.md\ntags: [sync, orchard]\n---\nSync was automatic.\n",
    );
    write(
        &root.join("trial.md"),
        "---\ntype: Note\ntitle: Trial\nstatus: draft\nstale_after: 2026-12-18T00:00:00Z\ntags: [trial]\n---\n",
    );
    write(&root.join("kit.md"), KIT);
}

fn paths(v: &Value) -> Vec<String> {
    v["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["path"].as_str().unwrap().to_owned())
        .collect()
}

fn note<'a>(v: &'a Value, path: &str) -> &'a Value {
    v["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["path"] == path)
        .unwrap_or_else(|| panic!("{path} not in {v}"))
}

fn copy_dir(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir_all(&dest).unwrap();
            copy_dir(&entry.path(), &dest);
        } else {
            fs::create_dir_all(to).unwrap();
            fs::copy(entry.path(), dest).unwrap();
        }
    }
}

#[test]
fn choose_browse_and_review_the_pilot_collection() {
    let env = Env::new();
    let personal = env.path("Personal");
    let starter = env.path("Starter");
    fixture(&personal);
    write(
        &starter.join("index.md"),
        "---\nokf_version: \"0.3\"\n---\n",
    );

    assert!(env.fails(&["find"]).contains("heddly okf use"));
    let chosen = env.okf(&["use", personal.to_str().unwrap()]);
    assert_eq!(
        (chosen["notes"].as_i64(), chosen["okf_version"].as_str()),
        (Some(4), Some("0.3"))
    );
    assert_eq!(env.okf(&["use"])["folder"], personal.to_str().unwrap());

    // Everything, stable first, labelled.
    let all = env.okf(&["find"]);
    assert_eq!(all["state"], "online");
    assert_eq!(paths(&all), ["kit.md", "orchard.md", "trial.md", "old.md"]);
    let trial = note(&all, "trial.md");
    assert_eq!(trial["lifecycle"], "draft");
    assert_eq!(
        trial["labels"],
        serde_json::json!(["pending-review", "overdue"])
    );
    let old = note(&all, "old.md");
    assert_eq!(
        (old["lifecycle"].as_str(), old["replacement"].as_str()),
        (Some("deprecated"), Some("orchard.md"))
    );
    assert_eq!(note(&all, "kit.md")["type"], "Persona");
    assert_eq!(note(&all, "orchard.md")["type"], "Project");
    // OKF 5.4: current is stable plus drafts pending review; only stable is
    // ready. Retired notes are history and lead to their replacement.
    assert_eq!(
        paths(&env.okf(&["find", "--current"])),
        ["kit.md", "orchard.md", "trial.md"]
    );
    assert_eq!(
        paths(&env.okf(&["find", "--stable"])),
        ["kit.md", "orchard.md"]
    );
    assert_eq!(paths(&env.okf(&["find", "SYNC"])), ["orchard.md", "old.md"]);
    let synced = env.okf(&["find", "sync", "--current"]);
    assert_eq!(paths(&synced), ["orchard.md"]);
    assert_eq!(
        note(&synced, "orchard.md")["replaces"],
        serde_json::json!(["old.md"])
    );
    assert!(
        env.fails(&["find", "--current", "--stable"])
            .contains("cannot be used with")
    );

    let review = env.okf(&["review"]);
    assert_eq!(review["overdue"][0]["path"], "trial.md");
    assert_eq!(review["drafts"], serde_json::json!(["trial.md"]));
    assert!(review["replacements"].as_array().unwrap().is_empty());
    assert!(review["conflicts"].as_array().unwrap().is_empty());
    // Note text is never printed: not Kit's private reminder, not any body.
    let outputs = [&all, &review, &env.okf(&["tags"]), &env.okf(&["scan"])];
    for out in outputs {
        for word in BODY_WORDS {
            assert!(!out.to_string().contains(word), "{word} leaked");
        }
    }

    // Switching collections never shows the old folder's notes.
    let empty = env.okf(&["use", starter.to_str().unwrap()]);
    assert_eq!(empty["notes"], 0);
    assert!(paths(&env.okf(&["find"])).is_empty());
    assert!(env.okf(&["tags"])["tags"].as_array().unwrap().is_empty());
    assert!(paths(&env.okf(&["find", "--cached"])).is_empty());
    env.okf(&["use", personal.to_str().unwrap()]);
    assert_eq!(paths(&env.okf(&["find", "--cached"])).len(), 4);
    assert_eq!(env.caches(), 2, "one index per folder");

    // Reading never changed a file: profile sections, unknown keys and all.
    assert_eq!(fs::read_to_string(personal.join("kit.md")).unwrap(), KIT);
    assert_eq!(
        fs::read_to_string(personal.join("orchard.md")).unwrap(),
        ORCHARD
    );
    // A folder that disappears is reported, not chosen.
    assert!(
        env.fails(&["use", env.path("missing").to_str().unwrap()])
            .contains("unavailable")
    );
    env.okf(&["use", "--clear"]);
    assert!(env.okf(&["use"])["folder"].is_null());
}

#[test]
fn two_independent_copies_moves_conflicts_and_rebuilds() {
    let env = Env::new();
    let base = env.path("base");
    fixture(&base);
    let (a, b) = (env.path("Tester A"), env.path("Tester B"));
    copy_dir(&base, &a);
    copy_dir(&base, &b);
    let fa = a.to_str().unwrap();
    let fb = b.to_str().unwrap();
    let before_b = env.okf(&["--folder", fb, "find"]);

    // Tester A moves a note, gets a sync conflict copy and a replacement loop.
    fs::create_dir(a.join("projects")).unwrap();
    fs::rename(a.join("orchard.md"), a.join("projects/orchard.md")).unwrap();
    write(
        &a.join("projects/orchard.sync-conflict-20261219-101010-ABCDEFG.md"),
        "---\ntype: Project\ntitle: Orchard\ntags: [sync]\n---\nSync is automatic.\n",
    );
    write(
        &a.join("x.md"),
        "---\ntype: Note\nstatus: deprecated\nsuperseded_by: y.md\n---\n",
    );
    write(
        &a.join("y.md"),
        "---\ntype: Note\nstatus: deprecated\nsuperseded_by: x.md\n---\n",
    );
    let found = env.okf(&["--folder", fa, "find", "sync"]);
    assert!(
        !paths(&found).contains(&"orchard.md".to_owned()),
        "the old path is gone"
    );
    assert_eq!(
        note(&found, "projects/orchard.md")["labels"],
        serde_json::json!(["has-conflict-copies"])
    );
    assert_eq!(
        note(
            &found,
            "projects/orchard.sync-conflict-20261219-101010-ABCDEFG.md"
        )["labels"],
        serde_json::json!(["conflict-copy"])
    );
    let review = env.okf(&["--folder", fa, "review"]);
    assert_eq!(review["conflicts"][0]["original"], "projects/orchard.md");
    let problems: Vec<(String, String)> = review["replacements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["path"].as_str().unwrap().into(),
                r["problem"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        problems,
        [
            ("old.md".into(), "replacement-missing".into()),
            ("x.md".into(), "replacement-circular".into()),
            ("y.md".into(), "replacement-circular".into())
        ]
    );
    // Review never resolves or retires anything.
    assert!(
        a.join("x.md").exists()
            && a.join("projects/orchard.sync-conflict-20261219-101010-ABCDEFG.md")
                .exists()
    );

    // Tester B's copy and index are untouched by all of that.
    assert_eq!(env.okf(&["--folder", fb, "find"]), before_b);

    // The index rebuilds to the same answer, from a flag or a deleted cache.
    let review_a = env.okf(&["--folder", fa, "review"]);
    env.okf(&["--folder", fa, "scan", "--rebuild"]);
    assert_eq!(env.okf(&["--folder", fa, "review"]), review_a);
    fs::remove_dir_all(env.cache_dir()).unwrap();
    assert_eq!(env.okf(&["--folder", fa, "review"]), review_a);
    assert_eq!(env.okf(&["--folder", fb, "find"]), before_b);
}

#[test]
fn new_notes_are_saved_locally_and_never_overwrite() {
    let env = Env::new();
    let folder = env.path("Personal");
    fixture(&folder);
    env.okf(&["use", folder.to_str().unwrap()]);
    let added = env.okf(&[
        "add",
        "--title",
        "Orchard",
        "--resource",
        "https://example.test/orchard",
        "--tag",
        "orchard",
        "--text",
        "Card.",
    ]);
    assert_eq!(added["saved"], "local");
    let path = added["path"].as_str().unwrap();
    assert!(path.starts_with("orchard-") && path != "orchard.md");
    assert_eq!(
        fs::read_to_string(folder.join("orchard.md")).unwrap(),
        ORCHARD
    );
    assert_eq!(
        fs::read_to_string(folder.join(path)).unwrap(),
        "---\ntype: Note\ntitle: \"Orchard\"\nresource: \"https://example.test/orchard\"\ntags: [\"orchard\"]\n---\n\nCard.\n"
    );
    assert_eq!(paths(&env.okf(&["find", "orchard", "--current"])).len(), 2);
    // Without Syncthing, the folder is plainly local.
    assert_eq!(env.okf(&["status"])["provider"], "local-only");
    let delivery = env.okf(&["delivery", path]);
    assert_eq!(
        (delivery["saved"].as_str(), delivery["delivery"].as_str()),
        (Some("local"), Some("local-only"))
    );

    // A response saved as a proposal is a draft that cites its source with a
    // relative link. It never edits, merges into or replaces the source.
    fs::create_dir(folder.join("Proposals")).unwrap();
    let proposal = env.okf(&[
        "add",
        "--title",
        "Orchard: send reminder",
        "--source",
        "orchard.md",
        "--into",
        "Proposals",
        "--text",
        "Suggest a reminder to press Send after reconnecting.",
    ]);
    assert_eq!(proposal["status"], "draft");
    let ppath = proposal["path"].as_str().unwrap();
    assert!(
        ppath.starts_with("Proposals/orchard-send-reminder-"),
        "{ppath}"
    );
    assert_eq!(
        fs::read_to_string(folder.join(ppath)).unwrap(),
        "---\ntype: Note\ntitle: \"Orchard: send reminder\"\nstatus: draft\nsources:\n  - resource: \"../orchard.md\"\n---\n\nSuggest a reminder to press Send after reconnecting.\n"
    );
    assert_eq!(
        fs::read_to_string(folder.join("orchard.md")).unwrap(),
        ORCHARD
    );
    let all = env.okf(&["find"]);
    assert_eq!(note(&all, ppath)["lifecycle"], "draft");
    assert!(!paths(&env.okf(&["find", "--stable"])).contains(&ppath.to_owned()));
    let current = env.okf(&["find", "--current"]);
    assert!(
        note(&current, ppath)["labels"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("pending-review"))
    );
    assert!(
        env.okf(&["review"])["drafts"]
            .as_array()
            .unwrap()
            .contains(&ppath.into())
    );
    // --draft alone, and a URL source, are kept as written.
    let web = env.okf(&[
        "add",
        "--title",
        "Idea",
        "--draft",
        "--source",
        "https://example.test/a",
    ]);
    let text = fs::read_to_string(folder.join(web["path"].as_str().unwrap())).unwrap();
    assert!(text.contains("status: draft\nsources:\n  - resource: \"https://example.test/a\"\n"));
    // A source outside the folder, or one that does not exist, writes nothing.
    let before = fs::read_dir(&folder).unwrap().count();
    assert!(
        env.fails(&["add", "--title", "X", "--source", "../secret.md"])
            .contains("--source")
    );
    assert!(
        env.fails(&["add", "--title", "X", "--source", "gone.md"])
            .contains("nothing was written")
    );
    assert_eq!(fs::read_dir(&folder).unwrap().count(), before);
}

/// Read JSON lines from `heddly okf watch` without blocking forever.
struct Watch {
    child: Child,
    lines: mpsc::Receiver<Value>,
}

impl Watch {
    fn start(env: &Env) -> Self {
        let mut child = env
            .cmd()
            .args(["watch", "--interval", "1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if tx.send(serde_json::from_str(&line).unwrap()).is_err() {
                    break;
                }
            }
        });
        Self { child, lines }
    }
    /// Events until one matches, failing after 15 s.
    fn until(&self, want: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut seen = vec![];
        loop {
            let v = self
                .lines
                .recv_timeout(Duration::from_secs(15))
                .unwrap_or_else(|_| panic!("timed out; saw {seen:?}"));
            let done = want(&v);
            seen.push(v);
            if done {
                return seen;
            }
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn watch_shows_incoming_changes_and_collection_switches_without_leaks() {
    let env = Env::new();
    let personal = env.path("Personal");
    let starter = env.path("Starter");
    fixture(&personal);
    write(
        &starter.join("index.md"),
        "---\nokf_version: \"0.3\"\n---\n",
    );
    env.okf(&["use", personal.to_str().unwrap()]);
    let w = Watch::start(&env);
    let first = w.until(|v| v["event"] == "added" && v["path"] == "trial.md");
    assert_eq!(first[0]["event"], "collection");
    // Another app or a sync tool writes, edits and removes notes.
    write(
        &personal.join("inbox/new.md"),
        "---\ntype: Note\ntags: [inbox]\n---\n",
    );
    w.until(|v| v["event"] == "added" && v["path"] == "inbox/new.md");
    write(
        &personal.join("inbox/new.md"),
        "---\ntype: Note\ntags: [inbox, done]\nstatus: draft\n---\n",
    );
    let changed = w.until(|v| v["event"] == "changed");
    assert_eq!(changed.last().unwrap()["note"]["lifecycle"], "draft");
    fs::remove_file(personal.join("inbox/new.md")).unwrap();
    w.until(|v| v["event"] == "removed" && v["path"] == "inbox/new.md");
    // A half-written file shows as incomplete, keeping nothing stale.
    write(&personal.join("half.md"), "---\ntype: Note\ntags: [x");
    write(
        &personal.join("trial.md"),
        "---\ntype: Note\nstatus: draft\ntags: [tri",
    );
    let partial = w.until(|v| v["event"] == "changed" && v["path"] == "trial.md");
    assert_eq!(
        partial.last().unwrap()["note"]["labels"],
        serde_json::json!(["pending-review", "overdue", "incomplete"])
    );
    // Switching the chosen folder starts over with only the new folder.
    env.okf(&["use", starter.to_str().unwrap()]);
    let switched = w.until(|v| v["event"] == "collection");
    assert_eq!(
        switched.last().unwrap()["folder"],
        starter.to_str().unwrap()
    );
    let after = w.until(|v| v["event"] == "state");
    assert_eq!(after.last().unwrap()["notes"], 0);
    let leaked: Vec<&Value> = after.iter().filter(|v| v["event"] == "added").collect();
    assert!(leaked.is_empty(), "{leaked:?}");
    write(&starter.join("first.md"), "---\ntype: Note\n---\n");
    w.until(|v| v["event"] == "added" && v["path"] == "first.md");
}

/// Run `add` and return (exit code, JSON).
fn add(env: &Env, stall_ms: Option<u64>, args: &[&str]) -> (i32, Value) {
    let mut cmd = env.cmd();
    cmd.args(["--timeout", "1", "add"]).args(args);
    if let Some(ms) = stall_ms {
        cmd.env("HEDDLY_OKF_TEST_STALL_MS", ms.to_string());
    }
    let out = cmd.output().unwrap();
    let code = out.status.code().unwrap();
    assert!(
        code == 0 || code == 75,
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    (code, serde_json::from_slice(&out.stdout).unwrap())
}

fn notes_titled(folder: &Path, title: &str) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .flatten()
        .filter(|e| {
            fs::read_to_string(e.path()).is_ok_and(|t| t.contains(&format!("title: \"{title}\"")))
        })
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

/// Imitate a slow folder finishing an abandoned write: link the staged copy
/// into place, as the earlier attempt would have.
fn land_late(folder: &Path, capture: &str, path: &str) {
    let staged = fs::read_dir(folder.join(".heddly-staging"))
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with(capture))
        .expect("the abandoned attempt left its staged copy");
    fs::hard_link(staged.path(), folder.join(path)).unwrap();
}

#[test]
fn unconfirmed_adds_are_retried_without_duplicates() {
    let env = Env::new();
    let folder = env.path("Personal");
    fixture(&folder);
    env.okf(&["use", folder.to_str().unwrap()]);
    let args = [
        "--title",
        "Ladder",
        "--tag",
        "garden",
        "--text",
        "Borrowed.",
    ];

    // 1. The folder stalls: the result is unknown, not success or failure.
    let (code, first) = add(&env, Some(4000), &args);
    assert_eq!((code, first["saved"].as_str()), (75, Some("unknown")));
    let (capture, path) = (
        first["capture"].as_str().unwrap().to_owned(),
        first["path"].as_str().unwrap().to_owned(),
    );
    assert!(!folder.join(&path).exists());
    let review = env.okf(&["review"]);
    assert_eq!(review["unconfirmed_adds"][0]["path"], path.as_str());
    // 2. The write lands late. Retrying confirms it rather than copying it.
    land_late(&folder, &capture, &path);
    let (code, retry) = add(&env, None, &args);
    assert_eq!((code, retry["saved"].as_str()), (0, Some("local")));
    assert_eq!(retry["path"], path.as_str());
    assert_eq!(retry["retried"], true);
    assert!(retry["note"].as_str().unwrap().contains("already landed"));
    assert_eq!(notes_titled(&folder, "Ladder"), std::slice::from_ref(&path));
    assert!(
        !folder.join(".heddly-staging").exists(),
        "leftovers cleaned"
    );
    assert!(
        env.okf(&["review"])["unconfirmed_adds"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // 3. A deliberate second identical capture is a separate note.
    let (_, again) = add(&env, None, &args);
    assert_ne!(again["path"], path.as_str());
    assert_eq!(notes_titled(&folder, "Ladder").len(), 2);

    // 4. Stalls twice, then the retry writes it, under the first name.
    let args = ["--title", "Hose", "--text", "Coiled."];
    let (_, first) = add(&env, Some(4000), &args);
    let path = first["path"].as_str().unwrap().to_owned();
    let (code, second) = add(&env, Some(4000), &args);
    assert_eq!(code, 75);
    assert_eq!(
        (second["capture"].clone(), second["path"].as_str()),
        (first["capture"].clone(), Some(path.as_str()))
    );
    // --new is a deliberate copy and leaves the unconfirmed add open.
    let (code, extra) = add(
        &env,
        None,
        &["--title", "Hose", "--text", "Coiled.", "--new"],
    );
    assert_eq!(code, 0);
    assert_ne!(extra["path"], path.as_str());
    let (code, done) = add(&env, None, &args);
    assert_eq!((code, done["path"].as_str()), (0, Some(path.as_str())));
    assert!(done.get("note").is_none(), "written by the retry itself");
    assert_eq!(notes_titled(&folder, "Hose").len(), 2);

    // 5. Something else took the intended name: it is never overwritten.
    let args = ["--title", "Rake", "--text", "Rusty."];
    let (_, first) = add(&env, Some(4000), &args);
    let path = first["path"].as_str().unwrap().to_owned();
    write(&folder.join(&path), "someone else's file\n");
    let (code, retry) = add(&env, None, &args);
    assert_eq!(code, 0);
    assert_ne!(retry["path"], path.as_str());
    assert_eq!(
        fs::read_to_string(folder.join(&path)).unwrap(),
        "someone else's file\n"
    );
    assert_eq!(notes_titled(&folder, "Rake").len(), 1);

    // 6. Another folder never picks up this folder's unconfirmed add.
    let other = env.path("Other");
    fs::create_dir(&other).unwrap();
    let (_, pending) = add(&env, Some(4000), &["--title", "Shears"]);
    let (_, elsewhere) = add(
        &env,
        None,
        &["--folder", other.to_str().unwrap(), "--title", "Shears"],
    );
    assert_eq!(
        notes_titled(&other, "Shears"),
        [elsewhere["path"].as_str().unwrap()]
    );
    assert_ne!(pending["capture"], elsewhere["capture"]);
    // A failed add (missing source) leaves nothing to retry.
    assert!(
        env.fails(&["add", "--title", "X", "--source", "gone.md"])
            .contains("nothing was written")
    );
    assert_eq!(
        env.okf(&["review"])["unconfirmed_adds"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

/// A graphical picker's view of Heddly: one worker, one JSON line per request.
struct Worker {
    child: Child,
    input: std::process::ChildStdin,
    output: BufReader<std::process::ChildStdout>,
}

impl Worker {
    fn start(env: &Env) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_heddly"));
        let home = env.path("home");
        // A fake opener records what would be opened.
        let bin = env.path("bin");
        fs::create_dir_all(&bin).unwrap();
        for name in ["xdg-open", "open"] {
            let opener = bin.join(name);
            fs::write(
                &opener,
                "#!/bin/sh\nprintf '%s\\n' \"$1\" >> \"$HOME/opened\"\n",
            )
            .unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&opener, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
        let mut child = cmd
            .arg("--db")
            .arg(env.path("home/library.db"))
            .arg("overlay")
            .env("HEDDLY_OKF_CONFIG", env.path("home/okf.json"))
            .env("XDG_CACHE_HOME", home.join("cache"))
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("STHOMEDIR", env.path("no-syncthing"))
            .env("PATH", path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            input,
            output,
        }
    }
    fn ask(&mut self, request: Value) -> Value {
        use std::io::Write;
        writeln!(self.input, "{request}").unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|_| panic!("bad reply {line:?}"))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn ids(reply: &Value) -> Vec<String> {
    reply["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("no rows: {reply}"))
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn lifecycle_follows_okf_5_4() {
    let env = Env::new();
    let folder = env.path("Lifecycle");
    write(&folder.join("index.md"), "---\nokf_version: \"0.3\"\n---\n");
    let put = |name: &str, front: &str| {
        write(
            &folder.join(name),
            &format!("---\ntype: Note\ntags: [party]\n{front}---\nText.\n"),
        );
    };
    put("ready.md", "");
    put("plan.md", "status: stable\n");
    put("proposal.md", "status: draft\n");
    put("archived.md", "status: archived\n");
    // Retired; its replacement is a draft awaiting review.
    put(
        "old-time.md",
        "status: deprecated\nsuperseded_by: proposal.md\n",
    );
    // Retired; its replacement is stable and has other tags.
    write(
        &folder.join("new-venue.md"),
        "---\ntype: Note\ntags: [venue]\n---\nText.\n",
    );
    put(
        "old-venue.md",
        "status: deprecated\nsuperseded_by: new-venue.md\n",
    );
    // Retired into an unknown status: still broken.
    put(
        "old-other.md",
        "status: deprecated\nsuperseded_by: archived.md\n",
    );
    let before: Vec<(String, String)> = [
        "ready.md",
        "plan.md",
        "proposal.md",
        "archived.md",
        "old-time.md",
    ]
    .iter()
    .map(|n| (n.to_string(), fs::read_to_string(folder.join(n)).unwrap()))
    .collect();
    env.okf(&["use", folder.to_str().unwrap()]);

    // History: everything, stable first, retired last, unknown status raw.
    let all = env.okf(&["find", "party"]);
    assert_eq!(
        paths(&all),
        [
            "plan.md",
            "ready.md",
            "proposal.md",
            "archived.md",
            "old-other.md",
            "old-time.md",
            "old-venue.md"
        ]
    );
    assert_eq!(note(&all, "ready.md")["lifecycle"], "stable");
    assert_eq!(
        note(&all, "proposal.md")["labels"],
        serde_json::json!(["pending-review"])
    );
    assert_eq!(
        (
            note(&all, "archived.md")["lifecycle"].as_str(),
            note(&all, "archived.md")["labels"].clone()
        ),
        (Some("archived"), serde_json::json!(["unknown-status"]))
    );
    let old_time = note(&all, "old-time.md");
    assert_eq!(
        old_time["labels"],
        serde_json::json!(["replacement-pending-review"])
    );
    assert_eq!(old_time["replacement"], "proposal.md");
    assert_eq!(note(&all, "old-venue.md")["replacement"], "new-venue.md");
    assert_eq!(
        note(&all, "old-other.md")["labels"],
        serde_json::json!(["replacement-not-current"])
    );

    // Current: stable and drafts; retired notes lead to their replacement,
    // even one without the searched tag. Unknown statuses are left out.
    let current = env.okf(&["find", "party", "--current"]);
    assert_eq!(
        paths(&current),
        ["new-venue.md", "plan.md", "ready.md", "proposal.md"]
    );
    assert_eq!(
        note(&current, "new-venue.md")["replaces"],
        serde_json::json!(["old-venue.md"])
    );
    assert_eq!(
        note(&current, "proposal.md")["replaces"],
        serde_json::json!(["old-time.md"])
    );
    assert_eq!(note(&current, "proposal.md")["lifecycle"], "draft");
    // Ready: stable only. A draft replacement isn't offered as ready.
    let ready = env.okf(&["find", "party", "--stable"]);
    assert_eq!(paths(&ready), ["new-venue.md", "plan.md", "ready.md"]);

    // Review: a draft replacement is pending review, not broken.
    let review = env.okf(&["review"]);
    assert_eq!(
        review["pending_replacements"],
        serde_json::json!([{"path": "old-time.md", "replacement": "proposal.md"}])
    );
    let broken: Vec<&str> = review["replacements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["path"].as_str().unwrap())
        .collect();
    assert_eq!(broken, ["old-other.md"]);
    assert_eq!(review["drafts"], serde_json::json!(["proposal.md"]));
    assert_eq!(
        review["other_status"],
        serde_json::json!([{"path": "archived.md", "status": "archived"}])
    );

    // Nothing was approved or edited.
    for (name, text) in before {
        assert_eq!(
            fs::read_to_string(folder.join(&name)).unwrap(),
            text,
            "{name}"
        );
    }
}

#[test]
fn graphical_pickers_get_the_whole_notes_workflow() {
    use serde_json::json;
    let env = Env::new();
    let personal = env.path("Personal");
    let starter = env.path("Starter");
    fixture(&personal);
    write(
        &starter.join("index.md"),
        "---\nokf_version: \"0.3\"\n---\n",
    );
    let mut w = Worker::start(&env);

    // No CLI step first: the picker asks, then chooses the folder itself.
    let empty = w.ask(json!({"op": "notes", "folder": null}));
    assert!(empty["folder"].is_null());
    assert!(
        empty["summary"]
            .as_str()
            .unwrap()
            .contains("Choose a notes folder")
    );
    let list = w.ask(json!({"op": "notes_folder", "path": personal}));
    let folder = list["folder"].as_str().unwrap().to_owned();
    assert_eq!(ids(&list), ["kit.md", "orchard.md", "trial.md", "old.md"]);
    let summary = list["summary"].as_str().unwrap();
    assert!(
        summary.contains("4 of 4 notes") && summary.contains("Syncthing isn't set up here"),
        "{summary}"
    );
    // Status: this device's own reading, then other devices as far as
    // Syncthing can prove. Nothing set up here, so nothing claims delivery.
    let status = &list["status"];
    let lines = |status: &Value| -> Vec<(String, String, String)> {
        status["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                let s = |k: &str| l[k].as_str().unwrap().to_owned();
                (s("kind"), s("level"), s("text"))
            })
            .collect()
    };
    let first = lines(status);
    assert_eq!(first[0].0, "local");
    assert_eq!(first[0].2, "This device: folder read just now");
    assert_eq!(first[1].0, "sync");
    assert_eq!(
        first[1].2,
        "Other devices: none seen, Syncthing isn't set up here"
    );
    assert!(status["checked"].as_i64().is_some());
    assert_eq!(list["counts"], format!("{folder} · 4 of 4 notes"));
    assert_eq!(status["review"], list["review"]);
    let row = |reply: &Value, id: &str| -> Value {
        reply["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(row(&list, "kit.md")["type"], "Persona");
    assert!(
        row(&list, "trial.md")["detail"]
            .as_str()
            .unwrap()
            .contains("draft · pending review · overdue for review")
    );
    assert!(
        row(&list, "old.md")["detail"]
            .as_str()
            .unwrap()
            .contains("replaced by orchard.md")
    );
    assert_eq!(row(&list, "orchard.md")["attention"], false);
    for word in BODY_WORDS {
        assert!(!list.to_string().contains(word), "{word} leaked");
    }
    // Tag filter and text search.
    let synced = w.ask(json!({"op": "notes", "folder": folder, "tags": ["SYNC"]}));
    assert_eq!(ids(&synced), ["orchard.md", "old.md"]);
    let typed = w.ask(json!({"op": "notes", "folder": folder, "text": "KIT"}));
    assert_eq!(ids(&typed), ["kit.md"]);
    assert!(list["tags"].as_array().unwrap().contains(&json!("persona")));

    // Inbound changes appear on the next poll; ids stay put.
    write(
        &personal.join("arrived.md"),
        "---\ntype: Note\ntitle: Arrived\ntags: [sync]\n---\nNew from the phone.\n",
    );
    write(
        &personal.join("orchard.sync-conflict-20261219-101010-ABCDEFG.md"),
        "---\ntype: Project\ntitle: Orchard\ntags: [sync]\n---\nOther text.\n",
    );
    let polled = w.ask(json!({"op": "notes", "folder": folder, "tags": ["sync"]}));
    assert!(ids(&polled).contains(&"arrived.md".to_owned()));
    assert!(
        row(&polled, "orchard.md")["detail"]
            .as_str()
            .unwrap()
            .contains("has conflicting copies")
    );
    assert!(!polled.to_string().contains("New from the phone"));
    // A copy whose original is gone and names differing only in case: the
    // review line counts them and points at Review. Nothing is changed.
    let gone = personal.join("gone.sync-conflict-20261219-101010-ABCDEFG.md");
    write(&gone, "---\ntype: Note\ntitle: Gone\n---\nKept.\n");
    write(
        &personal.join("Clash.md"),
        "---\ntype: Note\ntitle: Clash\n---\nA.\n",
    );
    write(
        &personal.join("clash.md"),
        "---\ntype: Note\ntitle: clash\n---\nB.\n",
    );
    let both = fs::read_dir(&personal)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case("clash.md")
        })
        .count();
    let flagged = w.ask(json!({"op": "notes", "folder": folder}));
    let status = &flagged["status"];
    let last = lines(status).pop().unwrap();
    assert_eq!(
        (last.0.as_str(), last.1.as_str()),
        ("review", "problem"),
        "{last:?}"
    );
    assert!(
        last.2
            .contains("2 conflicting copies (1 with the original missing)")
            && last.2.contains("open Review"),
        "{last:?}"
    );
    assert_eq!(status["missing_originals"], 1);
    if both == 2 {
        assert!(last.2.contains("1 name differing only in case"), "{last:?}");
        assert_eq!(status["case_collisions"], 1);
    }
    assert_eq!(status["level"], "problem");
    assert!(gone.exists() && personal.join("clash.md").exists());
    let reviewed = w.ask(json!({"op": "notes_review", "folder": folder}));
    assert_eq!(reviewed["status"]["missing_originals"], 1);
    for name in [
        "gone.sync-conflict-20261219-101010-ABCDEFG.md",
        "Clash.md",
        "clash.md",
    ] {
        let _ = fs::remove_file(personal.join(name));
    }

    // Review, with rows that open notes.
    let review = w.ask(json!({"op": "notes_review", "folder": folder}));
    let names: Vec<&str> = review["review"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert!(
        names
            .iter()
            .any(|n| n.starts_with("Conflicting copy: orchard.sync-conflict")),
        "{names:?}"
    );
    assert!(
        names.contains(&"Overdue: trial.md") && names.contains(&"Draft: trial.md"),
        "{names:?}"
    );

    // A draft proposal about the selected note, filed under Proposals.
    fs::create_dir(personal.join("Proposals")).unwrap();
    let added = w.ask(
        json!({"op": "notes_add", "folder": folder, "title": "Send reminder",
        "tags": ["sync"], "source": "orchard.md"}),
    );
    let path = added["path"].as_str().unwrap().to_owned();
    assert!(path.starts_with("Proposals/send-reminder-"), "{added}");
    assert_eq!(
        (added["saved"].as_str(), added["status"].as_str()),
        (Some("local"), Some("draft"))
    );
    assert_eq!(added["delivery"], "saved on this device · no sync peers");
    assert!(
        fs::read_to_string(personal.join(&path))
            .unwrap()
            .contains("  - resource: \"../orchard.md\"\n")
    );
    let watched = w.ask(json!({"op": "notes", "folder": folder, "watch": path}));
    assert_eq!(
        watched["delivery"]["text"],
        "saved on this device · no sync peers"
    );
    assert_eq!(
        fs::read_to_string(personal.join("orchard.md")).unwrap(),
        ORCHARD
    );

    // Offline: the last view stays, marked as such. Then it comes back.
    let away = env.path("Personal-away");
    fs::rename(&personal, &away).unwrap();
    let offline = w.ask(json!({"op": "notes", "folder": folder}));
    assert_eq!(offline["state"], "offline");
    let local = &lines(&offline["status"])[0];
    assert!(
        local
            .2
            .starts_with("This device: folder offline, showing the last reading · last read"),
        "{local:?}"
    );
    assert_eq!(local.1, "problem");
    assert!(
        offline["summary"]
            .as_str()
            .unwrap()
            .contains("folder offline")
    );
    assert!(ids(&offline).contains(&"kit.md".to_owned()));
    fs::rename(&away, &personal).unwrap();
    let back = w.ask(json!({"op": "notes", "folder": folder}));
    assert_eq!(back["state"], "online");
    assert_eq!(lines(&back["status"])[0].1, "ok");

    // Switched elsewhere (here, by the CLI): the picker is told, and old ids
    // can't be opened.
    env.okf(&["use", starter.to_str().unwrap()]);
    let switched = w.ask(json!({"op": "notes", "folder": folder, "tags": ["sync"]}));
    assert_eq!(switched["changed"], true);
    assert_ne!(switched["folder"].as_str().unwrap(), folder);
    assert!(ids(&switched).is_empty());
    let stale = w.ask(json!({"op": "notes_open", "folder": folder, "id": "kit.md"}));
    assert!(
        stale["error"].as_str().unwrap().contains("changed"),
        "{stale}"
    );
    assert!(w.ask(json!({"op": "notes_add", "folder": folder, "title": "X"}))["error"].is_string());

    // Opening: only notes in the current folder, by id.
    let list = w.ask(json!({"op": "notes_folder", "path": personal}));
    let folder = list["folder"].as_str().unwrap().to_owned();
    let outside = w.ask(json!({"op": "notes_open", "folder": folder, "id": "../Starter/index.md"}));
    assert!(outside["error"].is_string());
    let opened = w.ask(json!({"op": "notes_open", "folder": folder, "id": "kit.md"}));
    assert_eq!(opened["done"], true, "{opened}");
    assert_eq!(
        fs::read_to_string(env.path("home/opened")).unwrap().trim(),
        personal.join("kit.md").to_str().unwrap()
    );
    assert_eq!(fs::read_to_string(personal.join("kit.md")).unwrap(), KIT);
}
