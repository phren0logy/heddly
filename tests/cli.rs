use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(path: &Path, args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_heddly"))
        .arg("--db")
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[test]
fn cross_app_recall_and_aliases() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("local.db");
    let cmd = |args: &[&str]| run(&path, args, true);
    cmd(&["init"]);
    run(&path, &["init"], false);
    let file = dir.path().join("quote");
    fs::write(&file, "document").unwrap();
    let id = cmd(&[
        "tag",
        "file",
        file.to_str().unwrap(),
        "Home / Küche",
        "Straße",
        "STRASSE",
    ]);
    let url = "https://example.org/?q=abc#here";
    cmd(&["tag", "url", url, "home/küche"]);
    cmd(&[
        "tag",
        "draft",
        "work:01234567-89ab-4cde-8fab-0123456789ab",
        "homework",
    ]);
    assert_eq!(cmd(&["find", "HOME"]).lines().count(), 2);
    assert!(cmd(&["find", "home", "--exact"]).is_empty());
    let selected = cmd(&["find", "home/ku\u{308}che", "strasse"]);
    assert_eq!(selected.lines().count(), 1);
    assert!(selected.contains(&id));
    assert!(cmd(&["find"]).contains(url));
    cmd(&["rename", "strasse", "Supplier"]);
    cmd(&["reindex"]);
    assert_eq!(cmd(&["find", "strasse"]), cmd(&["find", "supplier"]));
    fs::rename(&file, dir.path().join("moved")).unwrap();
    assert!(cmd(&["find", "Supplier"]).contains("unavailable"));
    {
        fs::write(&file, "replacement").unwrap();
        assert!(cmd(&["find", "Supplier"]).contains("needs-review"));
        run(
            &path,
            &["tag", "file", file.to_str().unwrap(), "secret"],
            false,
        );
    }
    cmd(&["untag", &id, "supplier"]);
    assert!(cmd(&["find", "supplier"]).is_empty());
    assert_eq!(cmd(&["find", "home"]).lines().count(), 2);
}

#[test]
fn refuses_invalid_inputs_and_unrelated_databases() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("demo");
    run(&path, &["find"], false);
    assert!(!path.exists());
    fs::write(&path, "unrelated contents").unwrap();
    run(&path, &["init"], false);
    run(&path, &["reindex"], false);
    assert_eq!(fs::read_to_string(&path).unwrap(), "unrelated contents");
    let db = dir.path().join("local.db");
    run(&db, &["init"], true);
    for bad in [
        "file:///etc/passwd",
        "https://me:secret@example.org/",
        "javascript:alert(1)",
    ] {
        run(&db, &["tag", "url", bad, "ok"], false);
    }
    run(&db, &["tag", "draft", "no-library", "ok"], false);
    for bad in ["", "a//b", "a,b", "a/ ", "bad\nname"] {
        run(
            &db,
            &["tag", "url", "https://example.org/", "first", bad],
            false,
        );
    }
    assert!(run(&db, &["tags"], true).is_empty());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(db).unwrap().permissions().mode() & 0o077, 0);
    }
}

#[test]
fn okf_folder_view_end_to_end() {
    let dir = tempdir().unwrap();
    let folder = dir.path().join("Knowledge");
    fs::create_dir(&folder).unwrap();
    let view = dir.path().join("view.sqlite");
    let okf = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_heddly"))
            .arg("okf")
            .arg("--view")
            .arg(&view)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let f = folder.to_str().unwrap();
    let existing = "---\ntype: Note\ntags: [Work]\nx-dashtext-id: keep-me\n---\nPlain text.\n";
    fs::write(folder.join("existing.md"), existing).unwrap();
    let added = okf(&[
        "add",
        f,
        "--title",
        "Quote",
        "--resource",
        "https://example.test/q",
        "--tag",
        "work/clients",
        "--text",
        "Card.",
    ]);
    let path = added["path"].as_str().unwrap();
    let found = okf(&["find", f, "WORK"]);
    assert_eq!(found["state"], "online");
    let titles: Vec<&str> = found["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles.len(), 2, "{found}");
    assert_eq!(
        okf(&["find", f, "work", "--exact"])["notes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(okf(&["tags", f])["tags"].as_array().unwrap().len(), 2);
    // Reading never changes a file; unknown keys stay in it.
    assert_eq!(
        fs::read_to_string(folder.join("existing.md")).unwrap(),
        existing
    );
    assert!(
        fs::read_to_string(folder.join(path))
            .unwrap()
            .starts_with("---\ntype: Note\n")
    );
    // Offline: the cached view still answers.
    fs::rename(&folder, dir.path().join("gone")).unwrap();
    let offline = okf(&["find", f, "work"]);
    assert_eq!(offline["state"], "offline");
    assert_eq!(offline["notes"].as_array().unwrap().len(), 2);
}
