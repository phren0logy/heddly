//! Exchange Automerge histories only. Device identities and usage history never
//! enter the wire format. Take a consistent snapshot, release the read lock,
//! then merge onto the latest committed state after network I/O.
use super::*;
use automerge::{
    ChangeHash,
    sync::{Message, State, SyncDoc},
};
use std::collections::BTreeMap;

const DOCUMENTS: usize = BUCKETS as usize + 1;
const MAX_ROUND: usize = 16 * 1024 * 1024;
pub(crate) const FRAME: usize = 1024 * 1024;

pub(crate) struct Replica {
    docs: Vec<AutoCommit>,
    states: Vec<State>,
    writer: String,
    library: String,
    scope: (String, String),
}

fn bind(db: &Connection, tailnet: &str, group: &str) -> Result<()> {
    references::schema(db)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS sync_scope(singleton INTEGER PRIMARY KEY CHECK(singleton=1),tailnet TEXT NOT NULL,collection TEXT NOT NULL)")?;
    db.execute(
        "INSERT OR IGNORE INTO sync_scope VALUES(1,?,?)",
        params![tailnet, group],
    )?;
    ensure!(
        db.prepare("SELECT 1 FROM sync_scope WHERE singleton=1 AND tailnet=? AND collection=?")?
            .exists(params![tailnet, group])?,
        "library belongs to another sync scope"
    );
    Ok(())
}

impl Library {
    pub(crate) fn bind_sync(&mut self, tailnet: &str, group: &str) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        bind(&tx, tailnet, group)?;
        tx.commit()?;
        Ok(())
    }
    pub(crate) fn snapshot(&mut self, tailnet: &str, group: &str) -> Result<Replica> {
        ensure!(
            self.0
                .prepare(
                    "SELECT 1 FROM sync_scope WHERE singleton=1 AND tailnet=? AND collection=?"
                )?
                .exists(params![tailnet, group])?,
            "library scope changed"
        );
        self.publish_references()?;
        let tx = self.0.transaction()?;
        let (library, writer) = tx.query_one("SELECT id,actor FROM library", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        ensure!(
            tx.prepare(
                "SELECT 1 FROM sync_scope WHERE singleton=1 AND tailnet=? AND collection=?"
            )?
            .exists(params![tailnet, group])?,
            "library scope changed"
        );
        let docs = (0..=BUCKETS).map(|n| load(&tx, n)).collect::<Result<_>>()?;
        tx.commit()?;
        Ok(Replica {
            docs,
            states: (0..DOCUMENTS).map(|_| State::new()).collect(),
            writer,
            library,
            scope: (tailnet.into(), group.into()),
        })
    }

    pub(crate) fn integrate(&mut self, mut replica: Replica) -> Result<usize> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        bind(&tx, &replica.scope.0, &replica.scope.1)?;
        ensure!(
            tx.prepare("SELECT 1 FROM library WHERE id=? AND actor=?")?
                .exists(params![replica.library, replica.writer])?,
            "library replaced"
        );
        let mut count = 0;
        for (n, received) in replica.docs.iter_mut().enumerate() {
            let mut doc = load(&tx, n as u8)?;
            let added = doc.get_changes_added(received);
            if !added.is_empty() {
                count += added.len();
                doc.apply_changes(added)?;
                validate(&doc, n as u8)?;
                save(&tx, n as u8, &mut doc)?;
            }
        }
        ensure!(
            !tx.prepare(
                "SELECT 1 FROM links l WHERE NOT EXISTS(SELECT 1 FROM items i WHERE i.id=l.item)
            OR NOT EXISTS(SELECT 1 FROM labels t WHERE t.tag=l.tag AND t.current=1)"
            )?
            .exists([])?,
            "unresolved item or tag after sync"
        );
        ensure!(!tx.prepare("SELECT 1 FROM bindings b LEFT JOIN items i ON i.id=b.item WHERE i.kind IS NULL OR i.kind<>b.kind")?.exists([])?,"invalid local binding after sync");
        tx.commit()?;
        self.match_files()?;
        Ok(count)
    }
}

fn validate(doc: &AutoCommit, n: u8) -> Result<()> {
    let uuid = |s: &str| -> Result<Uuid> {
        let id = Uuid::parse_str(s)?;
        ensure!(id.to_string() == s, "invalid identifier");
        Ok(id)
    };
    for key in doc.keys(ROOT) {
        let pieces: Vec<_> = key.split('/').collect();
        let values = doc.get_all(ROOT, &key)?;
        let values_len = values.len();
        for (value, _) in values {
            let text = value.as_str().context("unexpected record type")?;
            match pieces.as_slice() {
                ["merge", id] if n == 0 => {
                    uuid(id)?;
                    uuid(text)?;
                }
                ["tag", id] | ["alias", id, _] if n == 0 => {
                    uuid(id)?;
                    if pieces.len() == 3 {
                        uuid(pieces[2])?;
                    }
                    ensure!(label(text)? == text, "noncanonical label");
                }
                ["ref", id] if n > 0 => ensure!(
                    bucket(uuid(id)?) == n && values_len == 1,
                    "invalid reference"
                ),
                ["item", id] if n > 0 => ensure!(
                    bucket(uuid(id)?) == n && matches!(text, "file" | "draft" | "url" | "app"),
                    "invalid item"
                ),
                ["link", id, tag, token] if n > 0 => {
                    ensure!(bucket(uuid(id)?) == n && text == "1", "invalid link");
                    uuid(tag)?;
                    uuid(token)?;
                }
                _ => anyhow::bail!("unknown sync record"),
            }
        }
    }
    Ok(())
}

impl Replica {
    pub(crate) fn writer(&self) -> &str {
        &self.writer
    }
    pub(crate) fn heads(&mut self) -> Result<Vec<u8>> {
        let mut heads = BTreeMap::<usize, Vec<ChangeHash>>::new();
        for (n, doc) in self.docs.iter_mut().enumerate() {
            ensure!(doc.get_missing_deps(&[]).is_empty(), "incomplete history");
            let mut h = doc.get_heads();
            h.sort();
            heads.insert(n, h);
        }
        Ok(serde_json::to_vec(&heads)?)
    }

    // Multiplex the 17 native sync messages in bucket order. Empty round
    // means no document has a message to send. Never hand off a SQLite file.
    pub(crate) fn generate(&mut self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        for (n, (doc, state)) in self.docs.iter_mut().zip(&mut self.states).enumerate() {
            if let Some(message) = doc.sync().generate_sync_message(state) {
                let body = message.encode();
                ensure!(
                    bytes.len() + 5 + body.len() <= MAX_ROUND,
                    "sync round exceeds 16 MiB"
                );
                bytes.push(n as u8);
                bytes.extend((body.len() as u32).to_be_bytes());
                bytes.extend(body);
            }
        }
        Ok(bytes)
    }

    pub(crate) fn apply(&mut self, mut data: &[u8]) -> Result<()> {
        ensure!(data.len() <= MAX_ROUND, "oversized round");
        let mut next = 0;
        while !data.is_empty() {
            ensure!(data.len() >= 5, "incomplete document header");
            let n = data[0] as usize;
            let len = u32::from_be_bytes(data[1..5].try_into()?) as usize;
            ensure!(
                (next..DOCUMENTS).contains(&n) && len <= data.len() - 5,
                "bad document frame"
            );
            let msg = Message::decode(&data[5..5 + len])?;
            self.docs[n]
                .sync()
                .receive_sync_message(&mut self.states[n], msg)?;
            next = n + 1;
            data = &data[5 + len..];
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn exchange(a: &mut Replica, b: &mut Replica) -> Result<()> {
        for _ in 0..16 {
            let x = a.generate()?;
            b.apply(&x)?;
            let y = b.generate()?;
            a.apply(&y)?;
            if x.is_empty() && y.is_empty() {
                assert_eq!(a.heads()?, b.heads()?);
                return Ok(());
            }
        }
        anyhow::bail!("sync did not converge")
    }
    #[test]
    fn offline_and_during_transfer_edits_survive_replay() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let create = |name: &str| -> Result<Library> {
            let path = dir.path().join(name);
            Library::create(&path)?;
            let mut db = Library::open(&path)?;
            db.bind_sync("tail", "group")?;
            Ok(db)
        };
        let mut a = create("a")?;
        let mut b = create("b")?;
        assert!(a.bind_sync("other", "group").is_err());
        assert!(a.bind_sync("tail", "other").is_err());
        a.tag("file", "/private/file", "secret", &["work".into()])?;
        b.tag("url", "https://example.test/private", "", &["other".into()])?;
        for i in 0..3 {
            let mut left = a.snapshot("tail", "group")?;
            let mut right = b.snapshot("tail", "group")?;
            exchange(&mut left, &mut right)?;
            if i == 0 {
                a.rename("work", "projets/café")?;
            }
            a.integrate(left)?;
            let applied = b.integrate(right)?;
            if i == 2 {
                assert_eq!(applied, 0);
            }
        }
        assert_eq!(a.tags()?, b.tags()?);
        assert_eq!(b.find(&["work".into()], true)?[0].target, None);
        assert_eq!(
            a.selected("file", "/private/file", "secret")?,
            ["projets/café"]
        );
        assert_eq!(
            b.selected("url", "https://example.test/private", "")?,
            ["other"]
        );
        let mut snapshot = a.snapshot("tail", "group")?;
        for bytes in [&[0][..], &[17, 0, 0, 0, 1, 0], &[1, 0, 1, 0, 0]] {
            assert!(snapshot.apply(bytes).is_err());
        }
        Ok(())
    }

    #[test]
    fn failed_projection_rolls_back_and_lost_ack_is_retryable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("db");
        Library::create(&path)?;
        let mut db = Library::open(&path)?;
        db.bind_sync("t", "c")?;
        let mut candidate = db.snapshot("t", "c")?;
        let id = Uuid::new_v4();
        let tag = Uuid::new_v4();
        candidate.docs[0].put(ROOT, format!("tag/{tag}"), "synthetic")?;
        candidate.docs[bucket(id) as usize].put(ROOT, format!("item/{id}"), "app")?;
        db.0.execute_batch("CREATE TEMP TRIGGER fail BEFORE INSERT ON items BEGIN SELECT RAISE(ABORT, 'test'); END;")?;
        let mut replay = db.snapshot("t", "c")?;
        exchange(&mut candidate, &mut replay)?;
        assert!(db.integrate(candidate).is_err());
        drop(db);
        let mut db = Library::open(&path)?;
        assert!(db.tags()?.is_empty());
        let mut retry = db.snapshot("t", "c")?;
        exchange(&mut replay, &mut retry)?;
        assert!(db.integrate(retry)? > 0);
        drop(db);
        let mut db = Library::open(&path)?;
        assert_eq!(db.integrate(replay)?, 0);
        assert_eq!(db.tags()?.len(), 1);
        Ok(())
    }

    fn pair(dir: &Path) -> Result<(Library, Library)> {
        let open = |name: &str| -> Result<Library> {
            let path = dir.join(name);
            Library::create(&path)?;
            let mut db = Library::open(&path)?;
            db.bind_sync("test", "collection")?;
            Ok(db)
        };
        Ok((open("a")?, open("b")?))
    }
    fn round(a: &mut Library, b: &mut Library) -> Result<()> {
        let mut x = a.snapshot("test", "collection")?;
        let mut y = b.snapshot("test", "collection")?;
        exchange(&mut x, &mut y)?;
        a.integrate(x)?;
        b.integrate(y)?;
        Ok(())
    }
    #[test]
    fn references_verify_files_and_keep_local_overrides() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut a, mut b) = pair(dir.path())?;
        let file = dir.path().join("file");
        std::fs::write(&file, "original")?;
        let path = file.to_str().unwrap();
        let identity = crate::file_identity(&file)?;
        let id = a.tag("file", path, &identity, &["quote".into()])?;
        let draft = format!("default:{}", Uuid::new_v4());
        for (kind, target) in [
            ("app", "test:first"),
            ("url", "https://example.test/?a=1"),
            ("draft", draft.as_str()),
        ] {
            a.tag(kind, target, "", &[kind.into()])?;
        }
        let mut x = a.snapshot("test", "collection")?;
        let mut y = b.snapshot("test", "collection")?;
        exchange(&mut x, &mut y)?;
        std::fs::write(&file, "different")?;
        b.integrate(y)?;
        let hit = b.find(&["quote".into()], true)?.remove(0);
        assert!(hit.target.is_none());
        assert_eq!(hit.hint.as_deref(), Some(path));
        assert!(b.bind_local(id, "app", "test:second", "").is_err());
        assert_eq!(b.selected("draft", &draft, "")?, ["draft"]);
        assert_eq!(b.selected("url", "https://example.test/?a=1", "")?, ["url"]);
        assert_eq!(b.selected("app", "test:first", "")?, ["app"]);
        std::fs::write(&file, "original")?;
        round(&mut a, &mut b)?;
        assert_eq!(b.selected("file", path, &identity)?, ["quote"]);
        assert!(b.bind_local(id, "file", "/different", "").is_err());
        let missing = a.tag("file", "/missing/original", "x", &["manual".into()])?;
        round(&mut a, &mut b)?;
        assert!(b.bind_local(missing, "file", path, &identity).is_err());
        b.bind_local(missing, "file", "/local/override", "y")?;
        b.reindex()?;
        round(&mut a, &mut b)?;
        assert_eq!(b.selected("file", "/local/override", "y")?, ["manual"]);
        assert_eq!(a.selected("file", "/missing/original", "x")?, ["manual"]);
        Ok(())
    }
    #[test]
    fn duplicate_labels_are_reviewable_and_merge_preserves_offline_additions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut a, mut b) = pair(dir.path())?;
        a.tag("app", "demo:a", "", &["Straße".into()])?;
        b.tag("app", "demo:b", "", &["STRASSE".into()])?;
        round(&mut a, &mut b)?;
        assert_eq!(a.tags()?, b.tags()?);
        let tags = a.names()?;
        assert_eq!(tags.len(), 2);
        assert_eq!(a.suggest("strasse", 1)?.exact, None);
        assert!(a.canonical_label("strasse").is_err());
        for name in &tags {
            assert_eq!(a.find(std::slice::from_ref(name), true)?.len(), 1);
        }
        a.change_tag(&tags[0], &tags[1], true, None)?;
        let added = b.tag("app", "demo:late", "", &tags[..1])?;
        round(&mut a, &mut b)?;
        a.reindex()?;
        assert_eq!(a.tags()?, b.tags()?);
        assert_eq!(a.tags()?.len(), 1);
        assert_eq!(a.find(&["strasse".into()], true)?.len(), 3);
        b.untag(added, "strasse")?;
        round(&mut a, &mut b)?;
        assert_eq!(a.find(&["strasse".into()], true)?.len(), 2);
        Ok(())
    }
    #[test]
    fn opposing_merges_and_chains_converge_after_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut a, mut b) = pair(dir.path())?;
        for name in ["a", "b", "c"] {
            a.tag("app", &format!("demo:{name}"), "", &[name.into()])?;
        }
        round(&mut a, &mut b)?;
        a.change_tag("a", "b", true, None)?;
        b.change_tag("b", "a", true, None)?;
        b.change_tag("c", "a", true, None)?;
        round(&mut a, &mut b)?;
        drop(b);
        let mut b = Library::open(&dir.path().join("b"))?;
        b.reindex()?;
        round(&mut a, &mut b)?;
        assert_eq!(a.tags()?, b.tags()?);
        assert_eq!(a.tags()?.len(), 1);
        for name in ["a", "b", "c"] {
            assert_eq!(a.find(&[name.into()], true)?.len(), 3);
        }
        Ok(())
    }

    #[test]
    fn independent_items_cannot_steal_a_local_binding() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut a, mut b) = pair(dir.path())?;
        let target = "demo:shared";
        let first = a.tag("app", target, "", &["left".into()])?;
        let second = b.tag("app", target, "", &["right".into()])?;
        round(&mut a, &mut b)?;
        round(&mut a, &mut b)?;
        for (db, local, other) in [(&mut a, first, second), (&mut b, second, first)] {
            db.reindex()?;
            let hits = db.find(&[], false)?;
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].id, local.to_string());
            assert_eq!(hits[0].target.as_deref(), Some(target));
            assert_eq!(hits[0].tags, ["left", "right"]);
            assert!(db.bind_local(other, "app", "demo:another", "").is_err());
            assert!(db.review_target(&other.to_string()).is_err());
            assert!(db.untag(other, "left").is_err());
            let filters = ["left".into(), "right".into()];
            assert_eq!(
                db.discover(&filters, true, 1, Some("app"))?[0].id,
                local.to_string()
            );
            assert_eq!(db.find(&filters, true)?.len(), 1);
        }
        Ok(())
    }

    #[test]
    fn three_writers_keep_unseen_additions_after_duplicate_removal() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut a, mut b) = pair(dir.path())?;
        let path = dir.path().join("c");
        Library::create(&path)?;
        let mut c = Library::open(&path)?;
        c.bind_sync("test", "collection")?;
        a.create_tag("pending")?;
        round(&mut a, &mut b)?;
        round(&mut a, &mut c)?;
        let url = "https://example.test/path?case=A#one";
        for (db, name) in [(&mut a, "one"), (&mut b, "two"), (&mut c, "three")] {
            db.tag("url", url, "", &["pending".into(), name.into()])?;
        }
        round(&mut a, &mut b)?;
        assert_eq!(
            a.tags()?
                .iter()
                .find(|(name, _)| name == "pending")
                .unwrap()
                .1,
            1
        );
        let edited = a.edit("url", url, "", &[], &["pending".into(), "two".into()])?;
        assert_eq!(edited.tags, ["one"]);
        round(&mut a, &mut b)?;
        assert_eq!(b.selected("url", url, "")?, ["one"]);
        round(&mut b, &mut c)?;
        drop(c);
        let mut c = Library::open(&path)?;
        round(&mut c, &mut a)?;
        for db in [&a, &b, &c] {
            assert_eq!(db.selected("url", url, "")?, ["one", "pending", "three"]);
            assert_eq!(db.find(&[], false)?.len(), 1);
        }
        a.untag(edited.item.unwrap(), "pending")?;
        round(&mut a, &mut c)?;
        round(&mut b, &mut c)?;
        assert_eq!(b.selected("url", url, "")?, ["one", "three"]);
        Ok(())
    }

    #[test]
    fn only_identical_portable_references_are_grouped() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut a, mut b) = pair(dir.path())?;
        let draft = Uuid::new_v4();
        let target = format!("default:{draft}");
        for (db, name) in [(&mut a, "left"), (&mut b, "right")] {
            db.tag("draft", &target, "", &[name.into()])?;
            db.tag("file", "/same-path", "different-device", &[name.into()])?;
        }
        a.tag("url", "https://example.org/?id=A", "", &["left".into()])?;
        b.tag("url", "https://example.org/?id=a", "", &["right".into()])?;
        b.tag("draft", &format!("other:{draft}"), "", &["right".into()])?;
        round(&mut a, &mut b)?;
        for db in [&a, &b] {
            assert_eq!(db.selected("draft", &target, "")?, ["left", "right"]);
            let hits = db.find(&[], false)?;
            for kind in ["draft", "url", "file"] {
                assert_eq!(hits.iter().filter(|hit| hit.kind == kind).count(), 2);
            }
            assert_eq!(hits.iter().filter(|hit| hit.target.is_none()).count(), 1);
        }
        Ok(())
    }
}
