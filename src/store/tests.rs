use super::*;
use tempfile::tempdir;

fn library(dir: &Path, name: &str) -> Result<Library> {
    let path = dir.join(name);
    Library::create(&path)?;
    Library::open(&path)
}

fn images(lib: &Library) -> Result<Vec<Vec<u8>>> {
    Ok(lib
        .0
        .prepare("SELECT image FROM documents ORDER BY bucket")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

#[test]
fn failure_in_projection_rolls_back_every_document_and_binding() -> Result<()> {
    let dir = tempdir()?;
    let mut a = library(dir.path(), "a")?;
    let initial = images(&a)?;
    a.0.execute_batch(
        "CREATE TEMP TRIGGER fail BEFORE INSERT ON links
        BEGIN SELECT RAISE(ABORT,'forced failure'); END;",
    )?;
    let add = |a: &mut Library| a.tag("url", "https://example.org/", "", &["A".into(), "B".into()]);
    assert!(add(&mut a).is_err());
    drop(a);
    let mut a = Library::open(&dir.path().join("a"))?;
    assert_eq!(initial, images(&a)?);
    assert!(a.tags()?.is_empty());
    assert_eq!(
        a.0.query_one("SELECT count(*) FROM bindings", [], |r| r.get::<_, i64>(0))?,
        0
    );
    let id = add(&mut a)?;
    let after = images(&a)?;
    assert_eq!(
        initial.iter().zip(&after).filter(|(x, y)| x != y).count(),
        2
    );
    assert_eq!(id, add(&mut a)?);
    assert_eq!(after, images(&a)?);
    assert_eq!(a.find(&[], false)?.len(), 1);
    Ok(())
}

// Simulate trusted history exchange only inside tests. Real libraries are private.
// Neither bindings nor the SQLite database itself participate in the exchange.
fn deliver(from: &Library, to: &mut Library) -> Result<()> {
    let tx =
        to.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for n in 0..=BUCKETS {
        let mut local = load(&tx, n)?;
        let mut remote = load(&from.0, n)?;
        let before = local.get_heads();
        local.merge(&mut remote)?;
        if local.get_heads() != before {
            save(&tx, n, &mut local)?;
        }
    }
    tx.commit()?;
    Ok(())
}

#[test]
fn concurrent_renames_and_observed_removes_survive_replay_and_restart() -> Result<()> {
    let dir = tempdir()?;
    let mut a = library(dir.path(), "a")?;
    let mut b = library(dir.path(), "b")?;
    let target = "https://example.org/?private=planted";
    let item = a.tag("url", target, "", &["original".into()])?;
    deliver(&a, &mut b)?;
    assert!(b.find(&[], false)?[0].target.is_none());
    // Give B a different local reference for this same synthetic item.
    b.0.execute(
        "INSERT INTO bindings VALUES(?,'url','https://example.net/','')",
        [item.to_string()],
    )?;
    a.rename("original", "alpha")?;
    b.rename("original", "beta")?;
    a.untag(item, "alpha")?;
    b.untag(item, "beta")?;
    assert_eq!(
        b.tag("url", "https://example.net/", "", &["beta".into()])?,
        item
    );
    deliver(&b, &mut a)?;
    deliver(&a, &mut b)?;
    let merged = images(&a)?;
    deliver(&b, &mut a)?;
    assert_eq!(merged, images(&a)?);
    drop(a);
    let mut a = Library::open(&dir.path().join("a"))?;
    a.reindex()?;
    assert_eq!(a.tags()?, b.tags()?);
    assert_eq!(a.tags()?.len(), 1);
    for name in ["original", "alpha", "beta"] {
        let found = a.find(&[name.into()], true)?;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].target.as_deref(), Some(target));
    }
    let catalogue = load(&a.0, 0)?;
    let tag = resolve(&a.0, "alpha")?.unwrap();
    assert_eq!(catalogue.get_all(ROOT, format!("tag/{tag}"))?.len(), 2);
    a.rename("original", "resolved")?;
    deliver(&a, &mut b)?;
    assert_eq!(b.tags()?, vec![("resolved".into(), 1)]);
    assert_eq!(load(&b.0, 0)?.get_all(ROOT, format!("tag/{tag}"))?.len(), 1);
    b.untag(item, "resolved")?;
    deliver(&b, &mut a)?;
    assert!(a.find(&[], false)?.is_empty());
    Ok(())
}

#[test]
fn colliding_names_search_both_items_but_refuse_ambiguous_writes() -> Result<()> {
    let dir = tempdir()?;
    let mut a = library(dir.path(), "a")?;
    let mut b = library(dir.path(), "b")?;
    a.tag("url", "https://example.com/", "", &["Work".into()])?;
    b.tag("file", "/private/quote.pdf", "", &["work".into()])?;
    deliver(&b, &mut a)?;
    assert_eq!(a.find(&["WORK".into()], true)?.len(), 2);
    assert!(a.rename("work", "tax").is_err());
    assert_eq!(a.tags()?.len(), 2);
    Ok(())
}

#[test]
fn concurrent_local_writers_do_not_replace_each_others_updates() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("a");
    Library::create(&path)?;
    let handles: Vec<_> = (0..6)
        .map(|i| {
            let path = path.clone();
            std::thread::spawn(move || {
                Library::open(&path)?.tag("url", "https://example.org/", "", &[format!("tag/{i}")])
            })
        })
        .collect();
    let mut ids = BTreeSet::new();
    for h in handles {
        ids.insert(h.join().unwrap()?);
    }
    assert_eq!(ids.len(), 1);
    let a = Library::open(&path)?;
    assert_eq!(a.find(&["tag".into()], false)?[0].tags.len(), 6);
    Ok(())
}

// Round-trip the native wire encoding without exposing a transport for private data.
fn exchange(a: &mut Library, b: &mut Library) -> Result<()> {
    use automerge::sync::{Message, State, SyncDoc};
    let ta = a.0.transaction()?;
    let tb = b.0.transaction()?;
    for n in 0..=BUCKETS {
        let mut left = load(&ta, n)?;
        let mut right = load(&tb, n)?;
        let mut x = State::new();
        let mut y = State::new();
        let mut rounds = 0;
        loop {
            rounds += 1;
            ensure!(rounds <= 16, "sync did not settle");
            let mut idle = true;
            if let Some(msg) = left.sync().generate_sync_message(&mut x) {
                right
                    .sync()
                    .receive_sync_message(&mut y, Message::decode(&msg.encode())?)?;
                idle = false;
            }
            if let Some(msg) = right.sync().generate_sync_message(&mut y) {
                left.sync()
                    .receive_sync_message(&mut x, Message::decode(&msg.encode())?)?;
                idle = false;
            }
            if idle {
                break;
            }
        }
        assert_eq!(left.get_heads(), right.get_heads());
        save(&ta, n, &mut left)?;
        save(&tb, n, &mut right)?;
    }
    ta.commit()?;
    tb.commit()?;
    Ok(())
}

#[test]
fn native_sync_reopens_without_transferring_local_references() -> Result<()> {
    let dir = tempdir()?;
    let mut a = library(dir.path(), "a")?;
    let mut b = library(dir.path(), "b")?;
    a.tag(
        "url",
        "https://example.org/?token=private",
        "",
        &["kitchen".into()],
    )?;
    exchange(&mut a, &mut b)?;
    b.rename("kitchen", "remodel")?;
    a.tag("file", "/private/quote.pdf", "", &["kitchen".into()])?;
    b.tag(
        "draft",
        "local:01234567-89ab-4cde-8fab-0123456789ab",
        "",
        &["remodel".into()],
    )?;
    exchange(&mut a, &mut b)?;
    drop((a, b));
    let mut a = Library::open(&dir.path().join("a"))?;
    let mut b = Library::open(&dir.path().join("b"))?;
    exchange(&mut a, &mut b)?;
    for (lib, local) in [(&a, 2), (&b, 1)] {
        let items = lib.find(&["kitchen".into()], true)?;
        assert_eq!(items.len(), 3);
        assert_eq!(items.iter().filter(|i| i.target.is_some()).count(), local);
        assert_eq!(lib.tags()?, vec![("remodel".into(), 3)]);
        for n in 0..=BUCKETS {
            let doc = load(&lib.0, n)?;
            for entry in doc.map_range(ROOT, ..) {
                let value = automerge::Value::from(entry.value);
                assert!(matches!(
                    value.as_str(),
                    Some("url" | "draft" | "file" | "kitchen" | "remodel" | "1")
                ));
                assert!(!entry.key.contains("private"));
            }
        }
    }
    Ok(())
}

#[test]
fn recent_opens_are_bounded_local_and_unique() -> Result<()> {
    let dir = tempdir()?;
    let mut db = library(dir.path(), "history")?;
    let before = images(&db)?;
    assert!(db.recent_opens()?.is_empty());
    assert!(!db.0.table_exists(None, "recent_opens")?);
    for i in 0..25 {
        db.remember_open(&i.to_string())?;
    }
    db.remember_open("6")?;
    let recent = db.recent_opens()?;
    assert_eq!(recent.len(), 20);
    assert_eq!(&recent[..2], ["6", "24"]);
    assert_eq!(recent.last().unwrap(), "5");
    assert_eq!(before, images(&db)?);
    Ok(())
}

#[test]
fn merge_is_atomic_preserves_aliases_and_leaves_children_alone() -> Result<()> {
    let dir = tempdir()?;
    let mut db = library(dir.path(), "merge")?;
    for i in 0..8 {
        let mut tags = vec!["old".into(), "old/child".into()];
        if i % 2 == 0 {
            tags.push("destination".into());
        }
        db.tag("url", &format!("https://example.org/{i}"), "", &tags)?;
    }
    db.rename("old", "source")?;
    let before = images(&db)?;
    let version = db.data_version()?;
    db.0.execute_batch(
        "CREATE TEMP TRIGGER fail BEFORE INSERT ON labels
        BEGIN SELECT RAISE(ABORT,'forced failure'); END;",
    )?;
    assert!(
        db.change_tag("source", "destination", true, Some(version))
            .is_err()
    );
    assert_eq!(before, images(&db)?);
    db.0.execute_batch("DROP TRIGGER fail")?;
    assert!(
        db.change_tag("old", "destination", true, Some(version))
            .is_err()
    );
    assert!(db.change_tag("source", "old", true, Some(version)).is_err());
    db.change_tag("source", "destination", true, Some(version))?;
    db.reindex()?;
    assert_eq!(
        db.tags()?,
        vec![("destination".into(), 8), ("old/child".into(), 8)]
    );
    for alias in ["old", "source", "destination"] {
        let hits = db.find(&[alias.into()], true)?;
        assert_eq!(hits.len(), 8);
        assert!(hits.iter().all(|h| h.tags == ["destination", "old/child"]));
    }
    let other = Library::open(&dir.path().join("merge"))?;
    let version = other.data_version()?;
    db.rename("destination", "changed")?;
    let mut other = other;
    assert!(
        other
            .change_tag("old/child", "changed", true, Some(version))
            .is_err()
    );
    assert_eq!(other.tags()?.len(), 2);
    Ok(())
}

#[test]
fn file_repair_preserves_shared_references_restart_and_concurrent_edits() -> Result<()> {
    use std::fs;
    for timing in ["before", "during", "after"] {
        let dir = tempdir()?;
        let mut db = library(dir.path(), "db")?;
        let old = dir.path().join("original");
        let new = dir.path().join("new");
        fs::write(&old, "first")?;
        let id = db
            .tag(
                "file",
                old.to_str().unwrap(),
                &crate::file_identity(&old)?,
                &["work".into()],
            )?
            .to_string();
        db.bind_sync("net", "group")?;
        if timing == "after" {
            db.snapshot("net", "group")?;
        }
        fs::copy(&old, &new)?;
        fs::rename(&old, dir.path().join("backup"))?;
        let plan = db.review_file(&id, new.to_str().unwrap().into())?;
        if timing == "after" {
            assert_eq!(plan.evidence, "sameBytes");
        }
        if timing == "during" {
            db.snapshot("net", "group")?;
        }
        let stale = db.review_file(&id, new.to_str().unwrap().into())?;
        db.rename("work", "project")?;
        let history = images(&db)?;
        db.repair_file(plan)?;
        assert!(db.repair_file(stale).is_err());
        assert_eq!(history, images(&db)?);
        drop(db);
        let mut db = Library::open(&dir.path().join("db"))?;
        db.snapshot("net", "group")?;
        let hits = db.find(&["project".into()], true)?;
        assert_eq!(hits[0].id, id);
        assert_eq!(hits[0].target.as_deref(), new.to_str());
        let published: String = db.0.query_one(
            "SELECT target FROM shared_targets WHERE item=?",
            [id],
            |r| r.get(0),
        )?;
        assert_eq!(
            published,
            if timing == "before" { new } else { old }.to_str().unwrap()
        );
    }
    Ok(())
}

#[test]
fn file_numbers_can_be_reused_but_old_bindings_remain_readable() -> Result<()> {
    assert!(crate::same_identity("1:13", "1:13@11"));
    assert!(!crate::same_identity("1:13@10", "1:13@11"));
    assert!(!crate::same_identity("1:13@10", "1:13"));
    assert!(!crate::same_identity("1:13", "2:13@11"));
    let temp = tempdir()?;
    let mut db = library(temp.path(), "library")?;
    let path = temp.path().join("legacy");
    std::fs::write(&path, "original")?;
    let identity = crate::file_identity(&path)?;
    let number = identity.split('@').next().unwrap();
    let name = path.to_str().unwrap();
    db.tag("file", name, number, &["legacy".into()])?;
    assert_eq!(db.selected("file", name, &identity)?, ["legacy"]);
    assert!(db.replaced_item(name, &identity)?.is_none());
    assert_eq!(crate::status(&db.find(&[], false)?[0]), "present");
    db.0.execute(
        "UPDATE bindings SET identity=?",
        [format!("{number}@different")],
    )?;
    assert!(db.selected("file", name, &identity).is_err());
    assert_eq!(crate::status(&db.find(&[], false)?[0]), "needs-review");
    let id = db.replaced_item(name, &identity)?.unwrap();
    let plan = db.review_file(&id, name.into())?;
    db.repair_file(plan)?;
    std::fs::write(&path, "normal edit")?;
    assert_eq!(crate::status(&db.find(&[], false)?[0]), "present");
    Ok(())
}

#[test]
fn reviewed_edit_cannot_follow_a_repaired_binding_to_another_item() -> Result<()> {
    let tmp = tempdir()?;
    let mut db = library(tmp.path(), "db")?;
    let old = tmp.path().join("old");
    let new = tmp.path().join("new");
    std::fs::write(&old, "one")?;
    let identity = crate::file_identity(&old)?;
    let path = old.to_str().unwrap();
    let id = db
        .tag("file", path, &identity, &["first".into()])?
        .to_string();
    std::fs::rename(&old, &new)?;
    db.repair_file(db.review_file(&id, new.to_str().unwrap().into())?)?;
    std::fs::hard_link(&new, &old)?;
    let other = db.tag("file", path, &identity, &["second".into()])?;
    assert_ne!(id, other.to_string());
    assert!(
        db.edit_checked(
            ("file", path, &identity),
            Some(&id),
            &[],
            &[],
            &["first".into()]
        )
        .is_err()
    );
    assert_eq!(db.selected("file", path, &identity)?, ["second"]);
    Ok(())
}
