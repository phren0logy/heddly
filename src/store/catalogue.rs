//! Rebuild the visible catalogue from stable identities. Merge decisions are
//! replicated. Derived names and redirects live only in the SQLite index.
use super::*;
use std::collections::BTreeMap;

pub(super) fn merge_tags(tx: &rusqlite::Transaction<'_>, source: &str, target: &str) -> Result<()> {
    let mut doc = load(tx, 0)?;
    doc.put(ROOT, format!("merge/{source}"), target)?;
    save(tx, 0, &mut doc)
}

// Automerge picks a consistent winner for competing writes to the same
// source. Collapse chains. Opposite merges keep the smallest ID in the cycle.
fn flatten(mut edges: BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut done = BTreeMap::new();
    while let Some((start, _)) = edges.first_key_value() {
        let mut node = start.clone();
        let mut path: Vec<String> = vec![];
        while let Some(next) = edges.remove(&node) {
            path.push(node);
            node = next;
        }
        let root = if let Some(i) = path.iter().position(|id| id == &node) {
            path[i..].iter().min().unwrap().clone()
        } else {
            done.get(&node).cloned().unwrap_or(node)
        };
        for id in path {
            done.insert(id, root.clone());
        }
    }
    done.retain(|a, b| a != b);
    done
}

pub(super) fn project_catalogue(db: &rusqlite::Transaction<'_>, doc: &AutoCommit) -> Result<()> {
    let mut edges = BTreeMap::new();
    for key in doc.keys(ROOT).filter(|k| k.starts_with("merge/")) {
        let source = &key["merge/".len()..];
        let target = doc.get(ROOT, &key)?.context("missing destination")?.0;
        let destination = target.as_str().context("invalid destination")?;
        ensure!(
            source != destination
                && doc.get(ROOT, format!("tag/{source}"))?.is_some()
                && doc.get(ROOT, format!("tag/{destination}"))?.is_some(),
            "missing merge endpoint"
        );
        edges.insert(source.to_owned(), destination.to_owned());
    }
    let redirects = flatten(edges);
    db.execute_batch(
        "DELETE FROM labels;
        CREATE TABLE IF NOT EXISTS redirects(source TEXT PRIMARY KEY, destination TEXT NOT NULL);",
    )?;
    let old = db
        .prepare("SELECT source,destination FROM redirects")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<BTreeMap<String, String>>>()?;
    if old != redirects {
        db.execute_batch("DELETE FROM redirects; PRAGMA user_version=2;")?;
        let mut insert = db.prepare("INSERT INTO redirects VALUES(?,?)")?;
        for (source, dest) in &redirects {
            insert.execute([source, dest])?;
        }
        // Tokens retain the original tag even after a prior redirect.
        let mut read = db.prepare("SELECT token,tag FROM links")?;
        let mut updates = vec![];
        for row in read.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (token, current) = row?;
            let raw = token.split('/').nth(2).context("invalid link")?;
            let dest = redirects.get(raw).map(String::as_str).unwrap_or(raw);
            if dest != current {
                updates.push((dest.to_owned(), token));
            }
        }
        let mut update = db.prepare("UPDATE links SET tag=? WHERE token=?")?;
        for (dest, token) in updates {
            update.execute([dest, token])?;
        }
    }
    let mut insert = db.prepare(
        "INSERT INTO labels VALUES(?,?,?,?)
        ON CONFLICT(tag,label) DO UPDATE SET current=max(current,excluded.current)",
    )?;
    for key in doc.keys(ROOT).filter(|k| !k.starts_with("merge/")) {
        let mut parts = key.split('/');
        let main = parts.next() == Some("tag");
        let id = parts.next().context("invalid catalogue key")?;
        let dest = redirects.get(id).map(String::as_str).unwrap_or(id);
        let winner = doc.get(ROOT, &key)?.context("missing label")?.1;
        for (value, op) in doc.get_all(ROOT, &key)? {
            let name = value.as_str().context("invalid label")?;
            insert.execute(params![
                dest,
                name,
                lookup(name),
                main && id == dest && op == winner
            ])?;
        }
    }
    // Keep the unsuffixed spelling as a searchable alias for every identity.
    // Both rows can now be selected independently for rename or explicit merge.
    let collisions = db
        .prepare(
            "SELECT tag,label FROM labels WHERE current=1 AND lookup IN
        (SELECT lookup FROM labels WHERE current=1 GROUP BY lookup HAVING count(*)>1) ORDER BY tag",
        )?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !collisions.is_empty() {
        db.execute_batch("PRAGMA user_version=2;")?;
    }
    let mut taken = db.prepare("SELECT 1 FROM labels WHERE lookup=?")?;
    for (id, name) in collisions {
        db.execute("UPDATE labels SET current=0 WHERE tag=?", [&id])?;
        let mut display = format!("{name} ⟦{}⟧", &id[..8]);
        while taken.exists([lookup(&display)])? {
            display.push('·');
        }
        insert.execute(params![id, display, lookup(&display), true])?;
    }
    Ok(())
}
