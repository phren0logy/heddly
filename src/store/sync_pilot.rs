//! Trusted synthetic peers only. No listener, live enrollment or import surface.
//! Receipt is durable before projection, including across a restart.
use super::*;
use automerge::{Change, ChangeHash};
use tempfile::tempdir;

#[derive(Clone)]
struct Packet {
    app: &'static str,
    collection: String,
    document: u8,
    hash: ChangeHash,
    bytes: Vec<u8>,
}

fn changes(db: &Library, document: u8, heads: &[ChangeHash]) -> Result<Vec<Packet>> {
    let collection = db.library_id()?;
    Ok(load(&db.0, document)?
        .get_changes(heads)
        .into_iter()
        .map(|c| Packet {
            app: "heddly/1",
            collection: collection.clone(),
            document,
            hash: c.hash(),
            bytes: c.raw_bytes().to_vec(),
        })
        .collect())
}

fn receive(db: &mut Library, batch: &[Packet]) -> Result<()> {
    ensure!(
        batch.len() <= 128 && batch.iter().map(|p| p.bytes.len()).sum::<usize>() <= 1024 * 1024,
        "oversized batch"
    );
    let id = db.library_id()?;
    let tx =
        db.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for packet in batch {
        ensure!(
            packet.app == "heddly/1" && packet.collection == id && packet.document <= BUCKETS,
            "wrong scope"
        );
        let change = Change::from_bytes(packet.bytes.clone())?;
        ensure!(change.hash() == packet.hash, "wrong change");
        tx.execute(
            "INSERT OR IGNORE INTO inbox(document,hash,bytes) VALUES(?,?,?)",
            params![packet.document, packet.hash.to_string(), packet.bytes],
        )?;
    }
    tx.commit()?;
    Ok(())
}

// Never project a partial document. Peers can retry by hash independently
// of whether the sender saw our last acknowledgment.
fn integrate(db: &mut Library) -> Result<BTreeSet<ChangeHash>> {
    let tx =
        db.0.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut missing = BTreeSet::new();
    for n in 0..=BUCKETS {
        let bytes = tx
            .prepare("SELECT bytes FROM inbox WHERE document=? AND applied=0")?
            .query_map([n], |r| r.get::<_, Vec<u8>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if bytes.is_empty() {
            continue;
        }
        let mut doc = load(&tx, n)?;
        doc.apply_changes(
            bytes
                .into_iter()
                .map(Change::from_bytes)
                .collect::<Result<Vec<_>, _>>()?,
        )?;
        let gaps = doc.get_missing_deps(&[]);
        if !gaps.is_empty() {
            missing.extend(gaps);
            continue;
        }
        save(&tx, n, &mut doc)?;
        tx.execute("UPDATE inbox SET applied=1 WHERE document=?", [n])?;
    }
    // Item documents may arrive before their catalogue. Keep the receipt
    // but leave every view untouched until references resolve.
    ensure!(!tx.prepare("SELECT 1 FROM links l WHERE NOT EXISTS(SELECT 1 FROM labels t WHERE t.tag=l.tag AND t.current=1)")?.exists([])?,"missing catalogue");
    tx.commit()?;
    Ok(missing)
}

fn peers(path: &Path) -> Result<(Library, Library)> {
    let create = |name: &str| -> Result<Library> {
        let file = path.join(name);
        Library::create(&file)?;
        Library::open(&file)
    };
    let a = create("a")?;
    let b = create("b")?;
    b.0.execute_batch("CREATE TABLE inbox(document INTEGER,hash TEXT,bytes BLOB,applied INTEGER DEFAULT 0,PRIMARY KEY(document,hash))")?;
    b.0.execute("UPDATE library SET id=?", [a.library_id()?])?;
    Ok((a, b))
}

#[test]
fn delayed_catalogue_after_offline_edit_and_restart() -> Result<()> {
    let dir = tempdir()?;
    let (mut a, mut b) = peers(dir.path())?;
    let draft = "default:0190aaf1-12ab-7abc-8abc-123456789abc";
    let id = a.tag("draft", draft, "", &["café".into()])?;
    a.rename("café", "visits/café")?;
    let catalogue = changes(&a, 0, &[])?;
    let items = changes(&a, bucket(id), &[])?;
    assert!(
        items
            .iter()
            .all(|p| !p.bytes.windows(8).any(|s| s == b"default:"))
    );
    receive(&mut b, &catalogue[1..])?;
    assert!(integrate(&mut b)?.contains(&catalogue[0].hash));
    receive(&mut b, &items)?;
    assert!(integrate(&mut b).is_err());
    drop(b);
    let mut b = Library::open(&dir.path().join("b"))?;
    b.tag("app", "test:local", "", &["offline".into()])?;
    receive(&mut b, &catalogue)?;
    assert!(integrate(&mut b)?.is_empty());
    receive(&mut b, &items)?;
    integrate(&mut b)?;
    let hits = b.find(&["café".into()], true)?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].target, None);
    assert_eq!(hits[0].tags, ["visits/café"]);
    assert_eq!(b.selected("app", "test:local", "")?, ["offline"]);
    assert!(changes(&a, 0, &load(&a.0, 0)?.get_heads())?.is_empty());
    Ok(())
}

#[test]
fn reject_wrong_scope_and_retry_durable_receipt_after_projection_failure() -> Result<()> {
    let dir = tempdir()?;
    let (mut a, mut b) = peers(dir.path())?;
    a.tag("file", "/private/local", "", &["finance".into()])?;
    let batch = changes(&a, 0, &[])?;
    for kind in 0..5 {
        let mut bad = batch[0].clone();
        match kind {
            0 => bad.app = "dashtext/1",
            1 => bad.collection = Uuid::new_v4().to_string(),
            2 => bad.document = 17,
            3 => bad.bytes.clear(),
            _ => bad.bytes.resize(1048577, 0),
        }
        assert!(receive(&mut b, &[batch[0].clone(), bad]).is_err());
        assert!(!b.0.prepare("SELECT 1 FROM inbox")?.exists([])?);
    }
    receive(&mut b, &batch)?;
    b.0.execute_batch("CREATE TEMP TRIGGER fail BEFORE INSERT ON labels BEGIN SELECT RAISE(ABORT,'disk failure'); END;")?;
    assert!(integrate(&mut b).is_err());
    assert!(b.names()?.is_empty());
    assert!(
        b.0.prepare("SELECT 1 FROM inbox WHERE applied=0")?
            .exists([])?
    );
    drop(b);
    let mut b = Library::open(&dir.path().join("b"))?;
    integrate(&mut b)?;
    assert_eq!(b.names()?, ["finance"]);
    assert!(
        !b.0.prepare("SELECT 1 FROM inbox WHERE applied=0")?
            .exists([])?
    );
    Ok(())
}
