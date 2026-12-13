use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdout, Command, Stdio},
};
use tempfile::{TempDir, tempdir};

#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
#[cfg(unix)]
const OPENER: &str = if cfg!(target_os = "macos") {
    "open"
} else {
    "xdg-open"
};
const BIN: &str = env!("CARGO_BIN_EXE_heddly");

struct Picker {
    dir: TempDir,
    child: Child,
    replies: BufReader<ChildStdout>,
}

impl Picker {
    fn new() -> Self {
        let dir = tempdir().unwrap();
        let db = dir.path().join("test.db");
        assert!(
            Command::new(BIN)
                .arg("--db")
                .arg(&db)
                .arg("init")
                .status()
                .unwrap()
                .success()
        );
        let mut child = Command::new(BIN)
            .arg("--db")
            .arg(&db)
            .arg("overlay")
            .env("PATH", dir.path())
            .env("HEDDLY_DB", dir.path().join("wrong.db"))
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let replies = BufReader::new(child.stdout.take().unwrap());
        Self {
            dir,
            child,
            replies,
        }
    }
    fn send(&mut self, request: Value) -> Value {
        writeln!(self.child.stdin.as_mut().unwrap(), "{request}").unwrap();
        let mut line = String::new();
        self.replies.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
    fn cli(&self, args: &[&str]) -> String {
        let out = Command::new(BIN)
            .arg("--db")
            .arg(self.dir.path().join("test.db"))
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    }
}
impl Drop for Picker {
    fn drop(&mut self) {
        self.child.stdin.take();
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn refuses_replacement_and_redirected_symlink_before_first_binding() {
    for link in [false, true].into_iter().filter(|link| !link || cfg!(unix)) {
        let mut p = Picker::new();
        let dir = p.dir.path().to_owned();
        let path = dir.join("target");
        let original = dir.join("original");
        fs::write(&original, "one").unwrap();
        if link {
            #[cfg(unix)]
            symlink(&original, &path).unwrap()
        } else {
            fs::write(&path, "one").unwrap()
        }
        let begin = json!({"op":"begin","kind":"file","target":path});
        assert_eq!(p.send(begin.clone())["mode"], "edit");
        assert!(p.send(begin)["error"].is_string());
        fs::rename(&path, dir.join("old")).unwrap();
        if link {
            fs::write(dir.join("different"), "two").unwrap();
            #[cfg(unix)]
            symlink(dir.join("different"), &path).unwrap();
        } else {
            fs::write(&path, "two").unwrap()
        }
        assert!(p.send(json!({"op":"save","tags":["wrong"]}))["error"].is_string());
        assert_eq!(p.cli(&["tags"]), "");
    }
}

#[test]
fn browse_edit_preserves_concurrent_additions_and_retries_invalid_save() {
    let mut p = Picker::new();
    p.cli(&["tag", "url", "https://example.org", "Kitchen", "Work"]);
    let hits = p.send(json!({"op":"search","text":"ktch","tags":[]}));
    assert_eq!(hits["suggestions"], json!(["Kitchen"]));
    assert_eq!(hits["total"], 1);
    assert_eq!(
        p.send(json!({"op":"choose","id":hits["rows"][0]["id"],"edit":true}))["tags"],
        json!(["Kitchen", "Work"])
    );
    p.cli(&["tag", "url", "https://example.org", "external"]);
    assert!(p.send(json!({"op":"save","tags":["bad,tag"]}))["error"].is_string());
    assert_eq!(
        p.send(json!({"op":"save","tags":["Kitchen","new"]}))["back"],
        true
    );
    let found: Value = serde_json::from_str(&p.cli(&["find"])).unwrap();
    assert_eq!(found["tags"], json!(["external", "Kitchen", "new"]));
}

#[test]
#[cfg(unix)]
fn disappearing_fake_draft_cannot_be_saved() {
    let mut p = Picker::new();
    let script = p.dir.path().join("dashtext");
    let id = "b0d083dc-6aaf-4857-8482-9f8210e4ed8c";
    let rows = json!([{"folder":"inbox","id":id,"title":"<b>title</b>","tags":["native"]}]);
    fs::write(&script, format!("#!/bin/sh\necho '{rows}'\n")).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let r = p.send(json!({"op":"begin","kind":"draft","target":format!("default:{id}")}));
    assert_eq!(r["native"], json!(["native"]));
    assert_eq!(r["title"], "<b>title</b>");
    fs::write(script, "#!/bin/sh\necho '[]'\n").unwrap();
    assert!(p.send(json!({"op":"save","tags":["new"]}))["error"].is_string());
    assert_eq!(p.cli(&["tags"]), "");
}

#[test]
fn fuzzy_terms_span_fields_and_keep_exact_filter_semantics() {
    let mut p = Picker::new();
    let cafe = p.dir.path().join("Café receipts.pdf");
    fs::write(&cafe, "").unwrap();
    p.cli(&[
        "tag",
        "file",
        cafe.to_str().unwrap(),
        "home/kitchen",
        "Quotes",
    ]);
    p.cli(&[
        "tag",
        "url",
        "https://example.org/receipts",
        "home/roof",
        "Quotes",
    ]);
    let r = p.send(json!({"op":"search","tags":[],"text":"cafe qts"}));
    assert_eq!(r["total"], 1, "{r}");
    assert_eq!(r["rows"][0]["name"], "Café receipts.pdf");
    let first = r["rows"][0]["id"].clone();
    let q = p.send(json!({"op":"search","tags":["home","Quotes"],"text":"ktch"}));
    assert_eq!(q["total"], 1);
    assert_eq!(q["suggestions"], json!(["home/kitchen"]));
    let r = p.send(json!({"op":"search","tags":["home/roof"],"text":"exmpl"}));
    assert_eq!(r["total"], 1);
    assert!(p.send(json!({"op":"choose","id":first,"edit":true}))["error"].is_string());
    let r = p.send(json!({"op":"search","tags":["home","Quotes"],"text":""}));
    assert_eq!(r["total"], 2);
    assert!(
        p.send(json!({"op":"search","tags":["qts"],"text":""}))["rows"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn result_limit_applies_after_ranking_and_punctuation_is_literal() {
    let mut p = Picker::new();
    let con = rusqlite::Connection::open(p.dir.path().join("test.db")).unwrap();
    con.execute_batch(
        "INSERT INTO labels VALUES('tag','shared','shared',1);
      WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<120)
      INSERT INTO items SELECT printf('%03d',n),'file',1 FROM ids;
      INSERT INTO links SELECT id,id,'tag' FROM items;
      INSERT INTO bindings SELECT id,'file','/sample/item-'||id,'1:1' FROM items;
      UPDATE bindings SET target='/sample/!last$' WHERE item='120';",
    )
    .unwrap();
    let r = p.send(json!({"op":"search","tags":[],"text":""}));
    assert_eq!(r["total"], 120);
    assert_eq!(r["rows"].as_array().unwrap().len(), 50);
    let r = p.send(json!({"op":"search","tags":[],"text":"!lst$"}));
    assert_eq!(r["total"], 1);
    assert_eq!(r["rows"][0]["id"], "120");
    let r = p.send(json!({"op":"search","tags":[],"text":"119"}));
    assert_eq!(r["rows"][0]["id"], "119");
}

#[test]
fn pasted_targets_do_not_bind_until_saved() {
    let mut p = Picker::new();
    let file = p.dir.path().join("pending file");
    let uri = url::Url::from_file_path(&file).unwrap();
    let r = p.send(json!({"op":"target","text":uri.as_str()}));
    assert_eq!(r["deferred"], json!(file));
    assert!(!file.exists());
    assert!(p.send(json!({"op":"target","text":"foo"}))["error"].is_string());
    fs::write(&file, "test").unwrap();
    assert_eq!(
        p.send(json!({"op":"target","text":uri.as_str()}))["title"],
        json!(file)
    );
    p.send(json!({"op":"back"}));
    assert!(p.cli(&["find"]).is_empty());
}

#[test]
#[cfg(unix)]
fn opening_promotes_only_successful_results_on_empty_search() {
    let mut p = Picker::new();
    let opener = p.dir.path().join(OPENER);
    fs::write(&opener, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&opener, fs::Permissions::from_mode(0o700)).unwrap();
    p.cli(&["tag", "url", "https://a.example", "shared", "alpha"]);
    p.cli(&["tag", "url", "https://z.example", "shared"]);
    let search = json!({"op":"search","tags":[],"text":""});
    let r = p.send(search.clone());
    assert_eq!(r["suggestions"], json!(["shared", "alpha"]));
    assert_eq!(r["counts"], json!([2, 1]));
    let id = r["rows"][1]["id"].clone();
    let choose = json!({"op":"choose","id":id,"edit":false});
    assert!(p.send(choose.clone())["error"].is_string());
    let db = rusqlite::Connection::open(p.dir.path().join("test.db")).unwrap();
    assert!(!db.table_exists(None, "recent_opens").unwrap());
    fs::write(&opener, "#!/bin/sh\nexit 0\n").unwrap();
    assert_eq!(p.send(choose)["done"], true);
    assert!(p.child.wait().unwrap().success());
    let mut worker = Command::new(BIN)
        .arg("--db")
        .arg(p.dir.path().join("test.db"))
        .arg("overlay")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    p.replies = BufReader::new(worker.stdout.take().unwrap());
    p.child = worker;
    let r = p.send(search);
    assert_eq!(r["rows"][0]["id"], id);
    assert_eq!(r["rows"][0]["recent"], true);
    let r = p.send(json!({"op":"search","tags":[],"text":"example"}));
    assert_eq!(r["rows"][0]["name"], "https://a.example");
    assert_eq!(r["rows"][1]["recent"], false);
    let r = p.send(json!({"op":"search","tags":["alpha"],"text":""}));
    assert_eq!(r["total"], 1);
    assert_eq!(r["counts"], json!([1]));
}

#[test]
fn highlights_preserve_clusters_and_every_matching_tag_path() {
    let mut p = Picker::new();
    let folder = p.dir.path().join("Invoices");
    fs::create_dir(&folder).unwrap();
    let suffix = if cfg!(windows) {
        " [img].pdf"
    } else {
        " <img>.pdf"
    };
    let path = folder.join(format!("👩‍💻 Cafe\u{301}{}", suffix));
    fs::write(&path, "").unwrap();
    p.cli(&[
        "tag",
        "file",
        path.to_str().unwrap(),
        "a",
        "b",
        "c",
        "home/kitchen/quotes",
        "work/contracts/quotes",
    ]);
    let r = p.send(json!({"op":"search","tags":[],"text":"cafe inv qts"}));
    let row = &r["rows"][0];
    assert_eq!(row["nameRuns"], json!(["👩‍💻 ", "Cafe\u{301}", suffix]));
    // The random temporary directory can also match "qts" before Invoices.
    let detail = row["detailRuns"].as_array().unwrap();
    assert!(detail.iter().skip(1).step_by(2).any(|run| run == "Inv"));
    let tags: Vec<String> = row["matchedTags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|runs| {
            runs.as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap())
                .collect()
        })
        .collect();
    assert_eq!(tags, ["home/kitchen/quotes", "work/contracts/quotes"]);
}

#[test]
fn manager_pages_filters_and_refreshes_after_edits() {
    let mut p = Picker::new();
    let con = rusqlite::Connection::open(p.dir.path().join("test.db")).unwrap();
    con.execute_batch(
        "WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<101)
        INSERT INTO labels SELECT n,printf('category/%03d',n),printf('category/%03d',n),1 FROM ids;
        INSERT INTO links VALUES('token','item','1')",
    )
    .unwrap();
    let mut query = json!({"op":"catalogue","text":"","offset":0,"unused":false});
    let r = p.send(query.clone());
    assert_eq!(r["total"], 101);
    assert_eq!(r["rows"][0]["count"], 1);
    assert_eq!(r["rows"].as_array().unwrap().len(), 50);
    query["offset"] = json!(100);
    assert_eq!(p.send(query.clone())["rows"][0]["name"], "category/101");
    query["unused"] = json!(true);
    let r = p.send(query.clone());
    assert_eq!(r["total"], 100);
    assert_eq!(r["offset"], 50);
    query["text"] = json!("ctg101");
    assert_eq!(p.send(query.clone())["total"], 1);
    con.execute("INSERT INTO links VALUES('second','item','101')", [])
        .unwrap();
    assert_eq!(p.send(query)["total"], 0);
}

#[test]
#[cfg(unix)]
fn async_review_preserves_prefill_and_sends_only_result_fields() {
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};
    let dir = tempdir().unwrap();
    let (bin, shell, script) = if cfg!(target_os = "macos") {
        let bundle = dir.path().join("Contents");
        fs::create_dir_all(bundle.join("Helpers")).unwrap();
        fs::create_dir_all(bundle.join("MacOS")).unwrap();
        let bin = bundle.join("Helpers/heddly");
        fs::copy(BIN, &bin).unwrap();
        (
            bin,
            bundle.join("MacOS/Heddly"),
            "#!/bin/sh\n[ \"$1\" = --summon ] && /bin/cat > ticket\n",
        )
    } else {
        (
            BIN.into(),
            dir.path().join("omarchy-shell"),
            "#!/bin/sh\nprintf '%s' \"$4\" > ticket\necho ok\n",
        )
    };
    let command = || {
        let mut cmd = Command::new(&bin);
        cmd.env("PATH", dir.path())
            .env("XDG_DATA_HOME", dir.path())
            .env("HEDDLY_DB", dir.path().join("library.db"))
            .current_dir(dir.path());
        cmd
    };
    assert!(command().arg("init").status().unwrap().success());
    fs::write(&shell, script).unwrap();
    fs::set_permissions(shell, fs::Permissions::from_mode(0o700)).unwrap();
    let mut launch = command()
        .args(["summon", "app", "demo:review", "--review"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let input = json!({"context":{"text":"private excerpt"},"prefill":["inbox"]});
    writeln!(launch.stdin.take().unwrap(), "{input}").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let payload = loop {
        if let Some(p) = fs::read(dir.path().join("ticket"))
            .ok()
            .and_then(|s| serde_json::from_slice::<Value>(&s).ok())
        {
            break p;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(!payload.to_string().contains("private excerpt"));
    let ticket = payload["ticket"].as_str().unwrap();
    let socket = UnixStream::connect(format!("/tmp/{ticket}/labels")).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut lines = BufReader::new(socket).lines();
    let mut read = || serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(
        read(),
        json!({"names":[],"pending":true,"unavailable":false,"prefill":["inbox"]})
    );
    assert_eq!(read(), json!({"names":[],"unavailable":true}));
    assert!(launch.wait().unwrap().success());
}

#[test]
#[cfg(unix)]
fn preview_only_opens_reviewed_items_and_rechecks_files() {
    let mut p = Picker::new();
    let dir = p.dir.path().to_owned();
    let opener = dir.join(OPENER);
    fs::write(&opener, "#!/bin/sh\nprintf '%s\\n' \"$1\" >> launches\n").unwrap();
    fs::set_permissions(opener, fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.join("quote.txt");
    fs::write(&path, "old").unwrap();
    let file = p
        .cli(&[
            "tag",
            "file",
            path.to_str().unwrap(),
            "kitchen/quote",
            "active",
        ])
        .trim()
        .to_owned();
    let url = p
        .cli(&["tag", "url", "https://example.test/", "kitchen", "active"])
        .trim()
        .to_owned();
    let app = p
        .cli(&["tag", "app", "calendar:1", "kitchen", "active"])
        .trim()
        .to_owned();
    let hidden = p
        .cli(&["tag", "url", "https://example.test/other", "kitchen"])
        .trim()
        .to_owned();
    let search = json!({"op":"search","scope":"preview","tags":["kitchen","active"],"text":""});
    let view = p.send(search.clone());
    assert_eq!(view["total"], 3);
    let rows = view["rows"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|r| r["id"] == file && r["availability"] == "present")
    );
    assert!(
        rows.iter()
            .any(|r| r["id"] == app && r["selectable"] == false)
    );
    for ids in [
        json!([]),
        json!([url, url]),
        json!([url, hidden]),
        json!([app]),
    ] {
        assert!(p.send(json!({"op":"open_project","ids":ids}))["error"].is_string());
    }
    assert!(!dir.join("launches").exists());
    fs::rename(&path, dir.join("old")).unwrap();
    fs::write(&path, "replacement").unwrap();
    let result = p.send(json!({"op":"open_project","ids":[file,url]}));
    assert_eq!(result, json!({"opened":1,"failed":[file]}));
    assert_eq!(
        fs::read_to_string(dir.join("launches")).unwrap(),
        "https://example.test/\n"
    );
    assert!(
        p.send(search.clone())["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["availability"] == "needs-review")
    );
    p.cli(&["rename", "active", "complete"]);
    assert!(p.send(json!({"op":"open_project","ids":[url]}))["error"].is_string());
    assert_eq!(
        fs::read_to_string(dir.join("launches"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[test]
#[cfg(unix)]
fn preview_pages_and_filters_keep_selection_by_item_id() {
    let mut p = Picker::new();
    let opener = p.dir.path().join(OPENER);
    fs::write(&opener, "#!/bin/sh\nprintf '%s\\n' \"$1\" >> launches\n").unwrap();
    fs::set_permissions(opener, fs::Permissions::from_mode(0o700)).unwrap();
    for i in 0..51 {
        p.cli(&[
            "tag",
            "url",
            &format!("https://example.test/{i:02}"),
            "work",
        ]);
    }
    let mut req = json!({"op":"search","scope":"preview","tags":["work"],"text":""});
    let first = p.send(req.clone());
    assert_eq!(first["rows"].as_array().unwrap().len(), 50);
    req["offset"] = json!(50);
    let last = p.send(req.clone());
    assert_eq!(last["rows"].as_array().unwrap().len(), 1);
    req["text"] = json!("37");
    assert_eq!(p.send(req)["offset"], 0);
    let ids = json!([first["rows"][0]["id"], last["rows"][0]["id"]]);
    assert_eq!(p.send(json!({"op":"open_project","ids":ids}))["opened"], 2);
    assert_eq!(
        fs::read_to_string(p.dir.path().join("launches")).unwrap(),
        "https://example.test/00\nhttps://example.test/50\n"
    );
}

#[test]
fn basket_preserves_concurrent_assignments_and_rolls_back_every_item() {
    let mut p = Picker::new();
    let path = p.dir.path().join("sample");
    fs::write(&path, "first").unwrap();
    let url = "https://example.test/one";
    let file = path.to_str().unwrap();
    p.cli(&["tag", "url", url, "earlier"]);
    p.cli(&["tag", "file", file, "earlier"]);
    let search = p.send(json!({"op":"search","tags":["earlier"],"text":""}));
    let mut items = Vec::new();
    for row in search["rows"].as_array().unwrap() {
        items.push(p.send(json!({"op":"collect","id":row["id"]}))["item"].clone());
    }
    assert_eq!(items.len(), 2);
    items.sort_by_key(|item| item["kind"] == "file");
    p.cli(&["tag", "url", url, "concurrent"]);
    let apply = json!({"op":"apply_basket","items":items,"tags":["Straße","STRASSE"]});
    let db = rusqlite::Connection::open(p.dir.path().join("test.db")).unwrap();
    // Fail the second item inside SQLite after the first item's tag was staged.
    db.execute("UPDATE bindings SET identity='stale' WHERE kind='file'", [])
        .unwrap();
    assert!(p.send(apply.clone())["error"].is_string());
    assert!(p.cli(&["find", "strasse"]).is_empty());
    db.execute(
        "UPDATE bindings SET identity=? WHERE kind='file'",
        [items[1]["identity"].as_str().unwrap()],
    )
    .unwrap();
    fs::rename(&path, path.with_extension("old")).unwrap();
    fs::write(&path, "other").unwrap();
    assert!(p.send(apply.clone())["error"].is_string());
    assert!(p.cli(&["find", "strasse"]).is_empty());
    let missing = p.send(json!({"op":"search","tags":[],"scope":"missing","text":""}));
    assert_eq!(missing["total"], 1);
    assert_eq!(missing["rows"][0]["availability"], "needs-review");
    fs::rename(path.with_extension("old"), &path).unwrap();
    assert_eq!(p.send(apply.clone())["applied"], true);
    assert_eq!(p.send(apply)["applied"], true);
    assert_eq!(p.cli(&["find", "strasse"]).lines().count(), 2);
    assert_eq!(
        p.cli(&["find", "concurrent", "earlier", "strasse"])
            .lines()
            .count(),
        1
    );
    let refreshed =
        p.send(json!({"op":"search","tags":[],"scope":"missing","text":"","refresh":true}));
    assert_eq!(refreshed["total"], 0);
}

#[test]
fn untagged_basket_item_waits_for_explicit_commit() {
    let mut p = Picker::new();
    p.send(json!({"op":"begin","kind":"app","target":"demo:one"}));
    let item = p.send(json!({"op":"collect"}))["item"].clone();
    assert_eq!(item["target"], "demo:one");
    p.send(json!({"op":"back"}));
    assert_eq!(
        p.send(json!({"op":"search","tags":[],"text":""}))["total"],
        0
    );
    let mut other = Picker::new();
    assert!(
        other.send(json!({"op":"apply_basket","items":[item],"tags":["shared"]}))["error"]
            .as_str()
            .unwrap()
            .contains("another library")
    );
    let invalid = json!({"library":item["library"],"kind":"draft","target":"default:01234567-89ab-4cde-8fab-0123456789ab","identity":""});
    assert!(
        p.send(json!({"op":"apply_basket","items":[item,invalid],"tags":["shared"]}))["error"]
            .is_string()
    );
    assert!(p.cli(&["find", "shared"]).is_empty());
    assert_eq!(
        p.send(json!({"op":"apply_basket","items":[item],"tags":["shared"]}))["applied"],
        true
    );
    assert!(p.cli(&["find", "shared"]).contains("demo:one"));
}

#[test]
fn repair_ignores_stale_confirmations_and_never_steals_a_target() {
    let mut p = Picker::new();
    let old = p.dir.path().join("original");
    let moved = p.dir.path().join("moved");
    let elsewhere = p.dir.path().join("elsewhere");
    fs::write(&old, "one").unwrap();
    let id = p
        .cli(&["tag", "file", old.to_str().unwrap(), "old"])
        .trim()
        .to_owned();
    fs::rename(&old, &moved).unwrap();
    let search = json!({"op":"search","scope":"missing","tags":[],"text":""});
    let choose = json!({"op":"choose","id":id,"edit":true});
    let locate = json!({"op":"locate","text":moved});
    let confirm = json!({"op":"confirm_repair"});
    assert!(p.send(locate.clone())["error"].is_string());
    p.send(search.clone());
    assert_eq!(p.send(choose.clone())["locate"], json!(old));
    assert_eq!(
        p.send(locate.clone())["repair"]["evidence"],
        "sameFileNumber"
    );
    p.send(search);
    assert!(p.send(confirm.clone())["error"].is_string());
    p.send(choose);
    p.send(locate.clone());
    fs::rename(&moved, &elsewhere).unwrap();
    #[cfg(unix)]
    symlink(&elsewhere, &moved).unwrap();
    assert!(p.send(confirm.clone())["error"].is_string());
    assert!(p.send(locate.clone())["error"].is_string());
    #[cfg(unix)]
    fs::remove_file(&moved).unwrap();
    fs::write(&moved, "second").unwrap();
    assert_eq!(p.send(locate.clone())["repair"]["evidence"], "unverified");
    fs::write(&moved, "edited in place").unwrap();
    assert!(p.send(confirm.clone())["error"].is_string());
    p.send(locate.clone());
    let other = p.cli(&["tag", "file", moved.to_str().unwrap(), "new"]);
    assert!(p.send(confirm.clone())["error"].is_string());
    let conflict = p.send(locate)["repair"]["conflict"].clone();
    assert_eq!(conflict["id"], other.trim());
    assert_eq!(conflict["original_tags"], json!(["old"]));
    assert_eq!(conflict["tags"], json!(["new"]));
    assert!(p.send(confirm)["error"].is_string());
    assert_eq!(
        serde_json::from_str::<Value>(&p.cli(&["find", "old"])).unwrap()["target"],
        json!(old)
    );
}

#[test]
fn direct_editor_repairs_a_replacement_without_opening_or_retagging() {
    let mut p = Picker::new();
    let file = p.dir.path().join("replace me");
    fs::write(&file, "first").unwrap();
    let id = p.cli(&["tag", "file", file.to_str().unwrap(), "home"]);
    fs::rename(&file, file.with_extension("backup")).unwrap();
    fs::write(&file, "new").unwrap();
    let begin = json!({"op":"begin","kind":"file","target":file});
    assert_eq!(p.send(begin.clone())["locate"], json!(file));
    let uri = url::Url::from_file_path(&file).unwrap();
    assert_eq!(
        p.send(json!({"op":"locate","text":uri.as_str()}))["repair"]["old"],
        json!(file)
    );
    assert_eq!(
        p.send(json!({"op":"confirm_repair"}))["repaired"],
        id.trim()
    );
    assert!(p.send(json!({"op":"confirm_repair"}))["error"].is_string());
    assert_eq!(p.send(begin)["tags"], json!(["home"]));
}

#[test]
fn former_names_find_current_tags_in_search_manager_and_completion() {
    let mut p = Picker::new();
    p.cli(&["tag", "app", "example:invoice", "Straße"]);
    p.cli(&["rename", "Straße", "Work/Estimates"]);
    for text in ["STRASSE", "invoice straße", "strß"] {
        let result = p.send(json!({"op":"search","tags":[],"text":text}));
        assert_eq!(result["total"], 1, "{result}");
        assert_eq!(result["rows"][0]["aliases"], json!(["Straße"]));
        assert_eq!(result["rows"][0]["tags"], json!(["Work/Estimates"]));
    }
    let row = p.send(json!({"op":"catalogue","unused":false,"offset":0,"text":"STRASSE"}));
    assert_eq!(row["rows"][0]["name"], "Work/Estimates");
    assert_eq!(row["rows"][0]["aliases"], json!(["Straße"]));
    assert_eq!(
        p.send(json!({"op":"query","text":"STRASSE"}))["rows"],
        json!(["Work/Estimates"])
    );
    let fresh = p.send(json!({"op":"search","text":"","tags":[]}));
    assert_eq!(fresh["rows"][0]["aliases"], json!([]));
}
