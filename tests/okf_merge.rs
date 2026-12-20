//! `heddly okf merge` on throwaway folders. Nothing here touches real
//! notes, settings or sync: every run gets its own settings file, folder and
//! merge state in a temporary directory.
//!
//! External synthetic fixtures: set HEDDLY_MERGE_FIXTURES to a folder with
//! one subfolder per case:
//!
//!   CASE/steps/01/, CASE/steps/02/, ...  files written into the notes
//!       folder at each step, in name order, as a sync tool would deliver
//!       them. One merge pass runs after each step.
//!   CASE/steps/02.delete  optional: paths (one per line) removed before
//!       step 02's files are written.
//!   CASE/expected/        optional: the whole folder afterwards, byte for byte
//!       (the test folder's own index.md is ignored unless listed here).
//!   CASE/expected.json    optional: {"PATH": "ACTION", ...} for the last
//!       pass, such as {"card.md": "merged", "other.md": "review"}.
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

struct Env {
    _tmp: TempDir,
    root: PathBuf,
    notes: PathBuf,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let notes = root.join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("index.md"), "---\nokf_version: \"0.3\"\n---\n").unwrap();
        Env {
            _tmp: tmp,
            root,
            notes,
        }
    }
    fn cmd(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_heddly"));
        cmd.args(["okf", "--folder"])
            .arg(&self.notes)
            .args(args)
            .env("HEDDLY_OKF_CONFIG", self.root.join("config/okf.json"))
            .env("HOME", self.root.join("home"))
            .env("XDG_CACHE_HOME", self.root.join("cache"))
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("LOCALAPPDATA", self.root.join("local"))
            .env_remove("HEDDLY_OKF_TEST_MERGE_STALL_MS");
        cmd
    }
    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }
    fn ok(&self, args: &[&str]) -> Value {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn on(&self) {
        assert_eq!(self.ok(&["merger", "on"])["merging_device"], true);
    }
    fn pass(&self) -> Value {
        self.ok(&["merge"])
    }
    fn write(&self, rel: &str, text: &str) {
        let path = self.notes.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.notes.join(rel)).unwrap()
    }
    fn exists(&self, rel: &str) -> bool {
        fs::symlink_metadata(self.notes.join(rel)).is_ok()
    }
    fn state(&self) -> PathBuf {
        let base = self.root.join("config/okf-merge");
        fs::read_dir(&base).unwrap().next().unwrap().unwrap().path()
    }
    fn backups(&self) -> usize {
        fs::read_dir(self.state().join("backups"))
            .map(|d| {
                d.flatten()
                    .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                    .count()
            })
            .unwrap_or(0)
    }
}

const COPY: &str = ".sync-conflict-20261219-101010-ABCDEFG.md";
const COPY2: &str = ".sync-conflict-20261219-111111-HIJKLMN.md";

fn copy(rel: &str) -> String {
    rel.replace(".md", COPY)
}

fn action(out: &Value, rel: &str) -> String {
    out["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["path"] == rel)
        .map(|r| r["action"].as_str().unwrap().to_owned())
        .unwrap_or_else(|| "none".into())
}

fn reasons(out: &Value, rel: &str) -> String {
    out["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["path"] == rel)
        .map(|r| r["reasons"].to_string())
        .unwrap_or_default()
}

/// Every file under `dir`, with its bytes.
fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![];
    let mut stack = vec![dir.to_owned()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                stack.push(p);
            } else {
                let rel = p
                    .strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, fs::read(&p).unwrap_or_default()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn only_the_merging_device_writes_and_a_dry_run_writes_nothing() {
    let env = Env::new();
    env.write("card.md", "---\ntype: Note\ntags: [a]\n---\n");
    env.write(&copy("card.md"), "---\ntype: Note\ntags: [a, b]\n---\n");
    let before = tree(&env.notes);
    let out = env.run(&["merge"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not the merging device"));
    let dry = env.ok(&["merge", "--dry-run"]);
    assert_eq!(action(&dry, "card.md"), "would merge");
    assert_eq!(tree(&env.notes), before);
    assert!(
        !env.root.join("config/okf-merge").exists(),
        "a dry run wrote state"
    );
    // The setting is per folder and per device, and can be turned off.
    env.on();
    assert_eq!(env.ok(&["merger"])["merging_device"], true);
    assert_eq!(env.ok(&["merger", "off"])["merging_device"], false);
    assert!(!env.run(&["merge"]).status.success());
}

#[test]
fn tags_from_both_sides_merge_once_with_a_backup() {
    let env = Env::new();
    env.on();
    env.write(
        "card.md",
        "---\ntype: Note\ntitle: \"Card\"\ntags: [\"a, b\", \"x\"]\n---\nBody\n",
    );
    env.write(
        &copy("card.md"),
        "---\ntype: Note\ntitle: \"Card\"\ntags: [\"a, b\", \"y\"]\n---\nBody\n",
    );
    let out = env.pass();
    assert_eq!(action(&out, "card.md"), "merged");
    assert_eq!(
        env.read("card.md"),
        "---\ntype: Note\ntitle: \"Card\"\ntags: [\"a, b\", \"x\", \"y\"]\n---\nBody\n"
    );
    assert!(!env.exists(&copy("card.md")));
    assert_eq!(env.backups(), 1);
    // Nothing left to do: no writes, no new backups.
    let merged = fs::metadata(env.notes.join("card.md"))
        .unwrap()
        .modified()
        .unwrap();
    let again = env.pass();
    assert_eq!(again["results"], serde_json::json!([]));
    assert_eq!(
        fs::metadata(env.notes.join("card.md"))
            .unwrap()
            .modified()
            .unwrap(),
        merged
    );
    assert_eq!(env.backups(), 1);
    // Search sees the merged tags.
    let found = env.ok(&["find", "y"]);
    assert_eq!(found["notes"][0]["path"], "card.md", "{found}");
}

#[test]
fn a_misleading_recorded_version_never_drops_a_tag() {
    // The merger saw [a], then the Mac's change, before the XPS's offline
    // change arrived. Using the last recorded version as a base would make
    // the XPS look like it removed b.
    let env = Env::new();
    env.on();
    env.write(
        "card.md",
        "---\ntype: Note\ntitle: Old\ntags:\n  - a\n---\n",
    );
    env.pass();
    env.write(
        "card.md",
        "---\ntype: Note\ntitle: New\ntags:\n  - a\n  - b\n---\n",
    );
    env.pass();
    env.write(
        &copy("card.md"),
        "---\ntype: Note\ntitle: Old\ntags:\n  - a\n  - c\n---\n",
    );
    let out = env.pass();
    assert_eq!(action(&out, "card.md"), "merged", "{out}");
    assert_eq!(
        env.read("card.md"),
        "---\ntype: Note\ntitle: New\ntags:\n  - a\n  - b\n  - c\n---\n"
    );
    // Without recorded versions nobody knows which title is new.
    let env = Env::new();
    env.on();
    env.write(
        "card.md",
        "---\ntype: Note\ntitle: New\ntags: [a, b]\n---\n",
    );
    env.write(
        &copy("card.md"),
        "---\ntype: Note\ntitle: Old\ntags: [a, c]\n---\n",
    );
    let out = env.pass();
    assert_eq!(action(&out, "card.md"), "review");
    assert!(
        reasons(&out, "card.md").contains("no earlier version"),
        "{out}"
    );
}

#[test]
fn uncertain_conflicts_keep_every_version() {
    let env = Env::new();
    env.on();
    let base = "---\ntype: Note\ntitle: A\ntags: [a]\n---\nBody\n";
    let cases = [
        (
            "bodies.md",
            "---\ntype: Note\ntitle: A\ntags: [a]\n---\nOther\n",
            "body",
        ),
        (
            "approval.md",
            "---\ntype: Note\ntitle: A\nstatus: draft\ntags: [a]\n---\nEdited\n",
            "status-with-other-change",
        ),
        (
            "resource.md",
            "---\ntype: Note\ntitle: A\nresource: https://example.org/\ntags: [b]\n---\nBody\n",
            "resource-with-tag-change",
        ),
        (
            "scalar.md",
            "---\ntype: Note\ntitle: A\ntags: a\n---\nBody\n",
            "single value",
        ),
        (
            "quotes.md",
            "---\ntype: Note\ntitle: A\ntags: ['a', 'b']\n---\nBody\n",
            "tag",
        ),
        (
            "comment.md",
            "---\ntype: Note\ntitle: A\n# kept by hand\ntags: [a, b]\n---\nBody\n",
            "comment",
        ),
        (
            "crlf.md",
            "---\r\ntype: Note\r\ntitle: A\r\ntags: [a, b]\r\n---\r\nBody\r\n",
            "CR",
        ),
    ];
    for (rel, other, _) in cases {
        env.write(rel, base);
        env.pass();
        env.write(&copy(rel), other);
    }
    let before = tree(&env.notes);
    let out = env.pass();
    for (rel, _, why) in cases {
        assert_eq!(action(&out, rel), "review", "{rel}: {out}");
        assert!(reasons(&out, rel).contains(why), "{rel}: {out}");
    }
    assert_eq!(tree(&env.notes), before, "a review case changed files");
    let backups = env.backups();
    env.pass();
    env.pass();
    assert_eq!(env.backups(), backups, "backups grow on every pass");
    // Deleted on one device, edited on another: the copy stays for a person.
    env.write(&copy("gone.md"), base);
    let out = env.pass();
    assert_eq!(action(&out, "gone.md"), "review");
    assert!(reasons(&out, "gone.md").contains("original missing"));
    assert!(env.exists(&copy("gone.md")) && !env.exists("gone.md"));
    // Review lists the copies too.
    let review = env.ok(&["review"]);
    assert!(
        review["conflicts"]
            .to_string()
            .contains("gone.sync-conflict"),
        "{review}"
    );
}

#[test]
fn duplicate_copies_are_removed_after_a_backup() {
    let env = Env::new();
    env.on();
    let text = "---\ntype: Note\ntags: [a]\n---\n";
    env.write("card.md", text);
    env.write(&copy("card.md"), text);
    env.write("other.md", "---\ntype: Note\ntags: [a]\n---\n");
    env.write(&copy("other.md"), "---\ntype: Note\ntags: [a, b]\n---\n");
    env.write(
        &"other.md".replace(".md", COPY2),
        "---\ntype: Note\ntags: [a, b]\n---\n",
    );
    let out = env.pass();
    assert_eq!(action(&out, "card.md"), "removed duplicates");
    assert!(!env.exists(&copy("card.md")));
    assert_eq!(action(&out, "other.md"), "merged", "{out}");
    assert_eq!(env.read("other.md"), "---\ntype: Note\ntags: [a, b]\n---\n");
    assert!(!env.exists(&copy("other.md")) && !env.exists(&"other.md".replace(".md", COPY2)));
    assert_eq!(env.backups(), 2);
    // The same conflict copy arriving late matches the merged note.
    env.write(&copy("other.md"), "---\ntype: Note\ntags: [a, b]\n---\n");
    let out = env.pass();
    assert_eq!(action(&out, "other.md"), "removed duplicates");
}

#[test]
fn a_late_copy_matching_an_old_conflict_never_undoes_a_later_edit() {
    let env = Env::new();
    env.on();
    let old = "---\ntype: Note\ntags: [a, b]\n---\nfirst\n";
    env.write("card.md", "---\ntype: Note\ntags: [a]\n---\nfirst\n");
    env.pass();
    env.write(&copy("card.md"), old);
    assert_eq!(action(&env.pass(), "card.md"), "merged");
    assert_eq!(env.read("card.md"), old);
    // Edited after the merge, then the old copy's bytes arrive again.
    let later = "---\ntype: Note\ntags: [a, b]\n---\nsecond\n";
    env.write("card.md", later);
    env.pass();
    env.write(&copy("card.md"), old);
    let out = env.pass();
    assert_ne!(action(&out, "card.md"), "removed duplicates", "{out}");
    assert_eq!(env.read("card.md"), later, "{out}");
    // With no record of the edit, the two bodies go to a person.
    let env = Env::new();
    env.on();
    env.write("card.md", later);
    env.write(&copy("card.md"), old);
    assert_eq!(action(&env.pass(), "card.md"), "review");
    assert!(env.exists(&copy("card.md")));
}

#[test]
fn a_file_that_changes_during_a_merge_is_left_for_the_next_pass() {
    let env = Env::new();
    env.on();
    env.write("card.md", "---\ntype: Note\ntags: [a]\n---\n");
    env.write(&copy("card.md"), "---\ntype: Note\ntags: [a, b]\n---\n");
    let child = env
        .cmd(&["merge"])
        .env("HEDDLY_OKF_TEST_MERGE_STALL_MS", "1500")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    // A second local run waits for nobody: it refuses.
    let second = env.run(&["merge"]);
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("another merge is running"));
    env.write(&copy("card.md"), "---\ntype: Note\ntags: [a, c]\n---\n");
    let out = child.wait_with_output().unwrap();
    let out: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(action(&out, "card.md"), "retry", "{out}");
    assert_eq!(env.read("card.md"), "---\ntype: Note\ntags: [a]\n---\n");
    let out = env.pass();
    assert_eq!(action(&out, "card.md"), "merged");
    assert_eq!(env.read("card.md"), "---\ntype: Note\ntags: [a, c]\n---\n");
}

#[cfg(unix)]
#[test]
fn links_and_names_differing_only_in_case_are_never_merged() {
    let env = Env::new();
    env.on();
    let outside = env.root.join("outside.md");
    fs::write(&outside, "---\ntype: Note\ntags: [secret]\n---\n").unwrap();
    env.write("card.md", "---\ntype: Note\ntags: [a]\n---\n");
    std::os::unix::fs::symlink(&outside, env.notes.join(copy("card.md"))).unwrap();
    fs::create_dir(env.root.join("elsewhere")).unwrap();
    fs::write(
        env.root.join("elsewhere/linked.md"),
        "---\ntype: Note\ntags: [a]\n---\n",
    )
    .unwrap();
    fs::write(
        env.root.join("elsewhere").join(copy("linked.md")),
        "---\ntype: Note\ntags: [b]\n---\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(env.root.join("elsewhere"), env.notes.join("sub")).unwrap();
    env.write("Case.md", "---\ntype: Note\ntags: [a]\n---\n");
    env.write("case.md", "---\ntype: Note\ntags: [a]\n---\n");
    env.write(&copy("case.md"), "---\ntype: Note\ntags: [b]\n---\n");
    let out = env.pass();
    // A linked copy is not a regular file in the folder: never read or removed.
    assert_ne!(action(&out, "card.md"), "merged", "{out}");
    assert!(env.exists(&copy("card.md")));
    assert_eq!(
        fs::read_to_string(&outside).unwrap(),
        "---\ntype: Note\ntags: [secret]\n---\n"
    );
    // A linked folder is never walked.
    assert_eq!(action(&out, "sub/linked.md"), "none");
    assert!(env.root.join("elsewhere").join(copy("linked.md")).exists());
    // Names that differ only in case are reported and left alone.
    assert_eq!(action(&out, "case.md"), "review");
    assert!(reasons(&out, "case.md").contains("only in case"));
    assert!(out["case_collisions"].to_string().contains("Case.md"));
    assert_eq!(env.read("case.md"), "---\ntype: Note\ntags: [a]\n---\n");
    let review = env.ok(&["review"]);
    assert!(
        review["case_collisions"].to_string().contains("Case.md"),
        "{review}"
    );
}

#[test]
fn the_merge_state_must_be_outside_the_folder() {
    let env = Env::new();
    env.on();
    let inside = env.notes.join("state");
    let out = env.run(&["merge", "--state", inside.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("outside the notes folder"));
    assert!(!inside.exists());
}

/// Make `dest` hold exactly what `src` holds, as a sync tool would.
/// Applies one fixture step: its files are written over the folder, and
/// paths listed in a sibling `NN.delete` file are removed.
fn overlay(step: &Path, dest: &Path) {
    if let Ok(list) = fs::read_to_string(step.with_extension("delete")) {
        for rel in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let _ = fs::remove_file(dest.join(rel));
        }
    }
    for (rel, bytes) in tree(step) {
        let path = dest.join(&rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

#[test]
fn external_fixtures() {
    let Some(dir) = std::env::var_os("HEDDLY_MERGE_FIXTURES") else {
        return;
    };
    let mut cases: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("steps").is_dir())
        .collect();
    cases.sort();
    assert!(
        !cases.is_empty(),
        "no CASE/steps folders in {}",
        Path::new(&dir).display()
    );
    for case in cases {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        let env = Env::new();
        env.on();
        let mut steps: Vec<PathBuf> = fs::read_dir(case.join("steps"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        steps.sort();
        let mut last = Value::Null;
        for step in &steps {
            overlay(step, &env.notes);
            last = env.pass();
        }
        if let Ok(bytes) = fs::read(case.join("expected.json")) {
            let want: serde_json::Map<String, Value> = serde_json::from_slice(&bytes).unwrap();
            for (rel, act) in want {
                assert_eq!(
                    action(&last, &rel),
                    act.as_str().unwrap(),
                    "{name}: {rel}: {last}"
                );
            }
        }
        if case.join("expected").is_dir() {
            let text = |t: Vec<(String, Vec<u8>)>, keep_index: bool| -> Vec<(String, String)> {
                t.into_iter()
                    .filter(|(rel, _)| keep_index || rel != "index.md")
                    .map(|(rel, b)| (rel, String::from_utf8_lossy(&b).into_owned()))
                    .collect()
            };
            let want = tree(&case.join("expected"));
            let keep_index = want.iter().any(|(rel, _)| rel == "index.md");
            assert_eq!(
                text(tree(&env.notes), keep_index),
                text(want, true),
                "{name}: final folder"
            );
        }
        eprintln!("fixture {name}: ok");
    }
}
