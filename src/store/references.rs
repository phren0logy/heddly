//! Portable references are recorded once, when a library starts exchanging
//! history. Device/inode identities and local overrides never travel.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs::File, io::Read};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    kind: String,
    target: String,
    digest: Option<String>,
}

// A Windows drive is encoded like the path component of a file URL.
// Older Unix replicas already accept slash-rooted hints. Never probe a
// foreign path, UNC server or device namespace while matching a replica.
fn drive_hint(path: &str) -> bool {
    matches!(
        path.as_bytes(),
        [b'/', b'a'..=b'z' | b'A'..=b'Z', b':', b'/', ..]
    )
}

#[cfg(windows)]
fn portable(path: String) -> String {
    if Path::new(&path).is_absolute() {
        format!("/{}", path.replace('\\', "/"))
    } else {
        path
    }
}

pub(super) fn fingerprint(path: &str) -> Option<(String, String)> {
    // Limit automatic verification work. Larger or inaccessible files can
    // still be linked explicitly. Do not follow a substituted symlink.
    const MAX: u64 = 64 * 1024 * 1024;
    let path = Path::new(path);
    #[cfg(windows)]
    if !crate::windows::local_drive(path) {
        return None;
    }
    if crate::canonicalize(path).ok()? != path {
        return None;
    }
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX {
        return None;
    }
    let file = File::open(path).ok()?;
    let before = file.metadata().ok()?;
    if !before.is_file()
        || crate::handle_identity(&file).ok()? != crate::path_identity(path, &meta).ok()?
    {
        return None;
    }
    let mut hash = Sha256::new();
    let mut reader = (&file).take(MAX + 1);
    let mut bytes = [0; 32768];
    loop {
        let n = reader.read(&mut bytes).ok()?;
        if n == 0 {
            break;
        }
        hash.update(&bytes[..n]);
    }
    let after = file.metadata().ok()?;
    if before.len() != after.len()
        || after.len() > MAX
        || before.modified().ok()? != after.modified().ok()?
    {
        return None;
    }
    Some((
        crate::handle_identity(&file).ok()?,
        hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
    ))
}

pub(super) fn schema(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS shared_targets(
        item TEXT PRIMARY KEY, kind TEXT NOT NULL,target TEXT NOT NULL,digest TEXT);
        CREATE INDEX IF NOT EXISTS by_reference ON shared_targets(kind,target);",
    )?;
    Ok(())
}

impl Library {
    pub(super) fn publish_references(&mut self) -> Result<()> {
        let rows = self
            .0
            .prepare(
                "SELECT item,kind,target,identity FROM bindings WHERE NOT EXISTS
            (SELECT 1 FROM shared_targets WHERE shared_targets.item=bindings.item)",
            )?
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.is_empty() {
            return Ok(());
        }
        let mut refs = BTreeMap::<u8, Vec<_>>::new();
        for (id, kind, target, identity) in rows {
            let digest = if kind == "file" {
                fingerprint(&target)
                    .filter(|(actual, _)| crate::same_identity(&identity, actual))
                    .map(|(_, hash)| hash)
            } else {
                None
            };
            #[cfg(windows)]
            let target = if kind == "file" {
                portable(target)
            } else {
                target
            };
            refs.entry(bucket(id.parse()?)).or_default().push((
                id,
                Reference {
                    kind,
                    target,
                    digest,
                },
            ));
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (n, rows) in refs {
            let mut doc = load(&tx, n)?;
            let mut changed = false;
            for (id, reference) in rows {
                let key = format!("ref/{id}");
                if doc.get(ROOT, &key)?.is_none() {
                    doc.put(ROOT, key, serde_json::to_string(&reference)?)?;
                    changed = true;
                }
            }
            if changed {
                save(&tx, n, &mut doc)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub(super) fn match_files(&mut self) -> Result<()> {
        let files = self
            .0
            .prepare(
                "SELECT item,target,digest FROM shared_targets s WHERE kind='file'
            AND digest IS NOT NULL AND NOT EXISTS(SELECT 1 FROM bindings b WHERE b.item=s.item)",
            )?
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (item, path, digest) in files {
            #[cfg(unix)]
            if drive_hint(&path) {
                continue;
            }
            if let Some((identity, actual)) = fingerprint(&path)
                && digest == actual
            {
                self.0.execute(
                    "INSERT OR IGNORE INTO bindings SELECT item,kind,target,? FROM shared_targets
                    WHERE item=? AND target=? AND digest=? AND kind='file'",
                    params![identity, item, path, digest],
                )?;
            }
        }
        Ok(())
    }
}

pub(super) fn project_reference(
    db: &Connection,
    doc: &AutoCommit,
    id: &str,
    text: &str,
) -> Result<()> {
    let r: Reference = serde_json::from_str(text)?;
    ensure!(
        doc.get(ROOT, format!("item/{id}"))?
            .is_some_and(|(v, _)| v.as_str() == Some(&r.kind)),
        "reference kind mismatch"
    );
    let kind: crate::Kind = serde_json::from_value(serde_json::json!(r.kind))?;
    if r.kind == "file" {
        ensure!(
            r.target.starts_with('/')
                && !r.target.chars().any(char::is_control)
                && r.digest
                    .as_ref()
                    .is_none_or(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())),
            "invalid file reference"
        );
    } else {
        ensure!(
            r.digest.is_none() && kind.binding(r.target.clone())?.1 == r.target,
            "invalid reference"
        );
    }
    #[cfg(windows)]
    let r = if r.kind == "file" && drive_hint(&r.target) {
        Reference {
            target: r.target[1..].replace('/', "\\"),
            ..r
        }
    } else {
        r
    };
    if !db.table_exists(None, "shared_targets")? {
        schema(db)?;
    }
    if db.query_one("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 1 {
        db.execute_batch("PRAGMA user_version=2;")?;
    }
    db.execute(
        "INSERT OR IGNORE INTO shared_targets VALUES(?,?,?,?)",
        params![id, r.kind, r.target, r.digest],
    )?;
    ensure!(
        db.prepare(
            "SELECT 1 FROM shared_targets WHERE item=? AND kind=? AND target=? AND digest IS ?"
        )?
        .exists(params![id, r.kind, r.target, r.digest])?,
        "conflicting reference"
    );
    if r.kind != "file" {
        db.execute(
            "INSERT OR IGNORE INTO bindings VALUES(?,?,?,'')",
            params![id, r.kind, r.target],
        )?;
    }
    Ok(())
}

#[test]
fn windows_hints_keep_the_drive_and_unicode_filename() {
    let hint = "/D:/Project files/报价.txt";
    assert!(drive_hint(hint));
    assert!(!drive_hint("/Users/example/报价.txt"));
    assert!(!drive_hint("/D:relative"));
    #[cfg(windows)]
    assert_eq!(portable(r"D:\Project files\报价.txt".into()), hint);
}
