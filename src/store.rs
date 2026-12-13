use anyhow::{Context, Result, ensure};
use automerge::{ActorId, AutoCommit, ROOT, ReadDoc, transaction::Transactable};
use caseless::Caseless;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, TransactionBehavior, params, params_from_iter,
};
use std::{collections::BTreeSet, fs::OpenOptions, path::Path, time::Duration};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

// Document zero is the catalogue. UUIDs select one of sixteen item documents.
const BUCKETS: u8 = 16;

fn bucket(id: Uuid) -> u8 {
    1 + id.as_bytes()[0] % BUCKETS
}

pub(crate) fn label(input: &str) -> Result<String> {
    ensure!(
        !input.chars().any(|c| c.is_control() || c == ','),
        "invalid tag character"
    );
    let parts: Vec<_> = input.split('/').map(str::trim).collect();
    ensure!(parts.iter().all(|p| !p.is_empty()), "empty tag segment");
    Ok(parts.join("/").nfc().collect())
}

pub(crate) fn lookup(name: &str) -> String {
    name.nfd().default_case_fold().nfc().collect()
}

pub struct Library(Connection);

pub struct EditResult {
    pub item: Option<Uuid>,
    pub tags: Vec<String>,
}

pub type Aliases = std::collections::HashMap<String, Vec<(String, String)>>;

pub struct Suggestions {
    pub suggestions: Vec<String>,
    pub exact: Option<String>,
}

pub struct Hit {
    pub id: String,
    pub kind: String,
    pub target: Option<String>,
    pub hint: Option<String>,
    pub identity: String,
    pub tags: Vec<String>,
}

fn connect(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")?;
    Ok(db)
}

impl Library {
    pub fn create(path: &Path) -> Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path).context("cannot create new library")?;
        let mut db = connect(path)?;
        db.execute_batch("PRAGMA journal_mode=WAL;")?;
        let tx = db.transaction()?;
        tx.execute_batch(include_str!("schema.sql"))?;
        tx.execute(
            "INSERT INTO library VALUES(?,?)",
            params![Uuid::new_v4().to_string(), Uuid::new_v4().to_string()],
        )?;
        let empty = AutoCommit::new().save();
        for n in 0..=BUCKETS {
            tx.execute("INSERT INTO documents VALUES(?,?)", params![n, empty])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn open(path: &Path) -> Result<Self> {
        let db = connect(path).context("cannot open library, use init for a new database")?;
        ensure!(
            db.query_one("PRAGMA application_id", [], |r| r.get::<_, u32>(0))? == 0x4f544147
                && matches!(
                    db.query_one("PRAGMA user_version", [], |r| r.get::<_, u32>(0))?,
                    1 | 2
                ),
            "not an Heddly pilot library or unsupported schema version"
        );
        ensure!(
            db.query_one("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))? == "wal",
            "expected WAL mode"
        );
        references::schema(&db)?;
        db.execute_batch(include_str!("store/assignments.sql"))?;
        Ok(Self(db))
    }

    pub fn tag(
        &mut self,
        kind: &str,
        target: &str,
        identity: &str,
        names: &[String],
    ) -> Result<Uuid> {
        self.edit(kind, target, identity, names, &[])?
            .item
            .context("missing item")
    }

    pub fn bind_local(&mut self, id: Uuid, kind: &str, target: &str, identity: &str) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = id.to_string();
        ensure!(
            tx.prepare("SELECT 1 FROM items WHERE id=? AND kind=?")?
                .exists([item.as_str(), kind])?,
            "Unknown item or wrong kind"
        );
        ensure!(
            !tx.prepare(
                "SELECT 1 FROM bindings WHERE item=?1 OR (kind=?2 AND target=?3)
                 UNION ALL SELECT 1 FROM item_aliases WHERE source=?1"
            )?
            .exists([item.as_str(), kind, target])?,
            "Item or target already linked"
        );
        tx.execute(
            "INSERT INTO bindings VALUES(?,?,?,?)",
            params![item, kind, target, identity],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn selected(&self, kind: &str, target: &str, identity: &str) -> Result<Vec<String>> {
        Self::read_selection(&self.0, kind, target, identity)
    }

    fn read_selection(
        db: &Connection,
        kind: &str,
        target: &str,
        identity: &str,
    ) -> Result<Vec<String>> {
        let mut stmt = db.prepare(
            "SELECT DISTINCT b.identity,l.label FROM bindings b
            LEFT JOIN links x ON x.item IN (
                SELECT b.item UNION ALL SELECT source FROM item_aliases WHERE destination=b.item
            )
            LEFT JOIN labels l ON x.tag=l.tag AND l.current=1
            WHERE b.kind=? AND b.target=? ORDER BY l.lookup,l.label",
        )?;
        let mut rows = stmt.query([kind, target])?;
        let mut tags = Vec::new();
        while let Some(row) = rows.next()? {
            ensure!(
                crate::same_identity(&row.get::<_, String>(0)?, identity),
                "file identity changed, review this binding before tagging"
            );
            if let Some(name) = row.get::<_, Option<String>>(1)? {
                tags.push(name);
            }
        }
        Ok(tags)
    }

    pub fn create_tag(&mut self, input: &str) -> Result<()> {
        let name = label(input)?;
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if resolve(&tx, &lookup(&name))?.is_none() {
            let mut doc = load(&tx, 0)?;
            doc.put(ROOT, format!("tag/{}", Uuid::new_v4()), name)?;
            save(&tx, 0, &mut doc)?;
        }
        tx.commit()?;
        Ok(())
    }

    // Patch only the caller's changes. Other apps may add tags while a picker is open.
    pub fn edit(
        &mut self,
        kind: &str,
        target: &str,
        identity: &str,
        names: &[String],
        remove: &[String],
    ) -> Result<EditResult> {
        self.edit_checked((kind, target, identity), None, names, remove, &[])
    }

    // Resolve reviewed names under the same write lock as the assignment.
    // Ordinary additions may create labels. Reviewed additions never do.
    pub fn edit_checked(
        &mut self,
        (kind, target, identity): (&str, &str, &str),
        expected_item: Option<&str>,
        names: &[String],
        remove: &[String],
        add_existing: &[String],
    ) -> Result<EditResult> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(id) = expected_item {
            ensure!(
                tx.prepare("SELECT 1 FROM bindings WHERE item=? AND kind=? AND target=?")?
                    .exists([id, kind, target])?,
                "Item changed. Reopen the editor."
            );
        }
        let result = Self::edit_tx(&tx, kind, target, identity, names, remove, add_existing)?;
        tx.commit()?;
        Ok(result)
    }

    pub fn add_many(&mut self, targets: &[(&str, String, String)], names: &[String]) -> Result<()> {
        ensure!(
            !targets.is_empty() && !names.is_empty(),
            "Choose items and tags first"
        );
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (kind, target, identity) in targets {
            Self::edit_tx(&tx, kind, target, identity, names, &[], &[])?;
        }
        tx.commit()?;
        Ok(())
    }

    fn edit_tx(
        tx: &rusqlite::Transaction<'_>,
        kind: &str,
        target: &str,
        identity: &str,
        names: &[String],
        remove: &[String],
        add_existing: &[String],
    ) -> Result<EditResult> {
        let removed = remove
            .iter()
            .map(|v| label(v).map(|n| lookup(&n)))
            .collect::<Result<BTreeSet<_>>>()?;
        for name in names.iter().chain(add_existing) {
            ensure!(
                !removed.contains(&lookup(&label(name)?)),
                "same tag added and removed"
            );
        }
        for name in add_existing {
            let id = resolve(tx, &lookup(name))?.context("Review changed tag suggestions")?;
            ensure!(
                current_name(tx, &id)? == *name,
                "Review changed tag suggestions"
            );
        }
        let existing = tx
            .query_row(
                "SELECT item,identity FROM bindings WHERE kind=? AND target=?",
                [kind, target],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        let id = match existing {
            Some((id, prior)) => {
                ensure!(
                    crate::same_identity(&prior, identity),
                    "file identity changed, review this binding before tagging"
                );
                Uuid::parse_str(&id)?
            }
            None if names.is_empty() && add_existing.is_empty() => {
                return Ok(EditResult {
                    item: None,
                    tags: vec![],
                });
            }
            None => {
                let id = Uuid::new_v4();
                tx.execute(
                    "INSERT INTO bindings VALUES(?,?,?,?)",
                    params![id.to_string(), kind, target, identity],
                )?;
                id
            }
        };
        let n = bucket(id);
        let mut items = load(tx, n)?;
        let item_key = format!("item/{id}");
        if items.get(ROOT, &item_key)?.is_none() {
            items.put(ROOT, item_key, kind)?;
        }
        let mut catalogue = load(tx, 0)?;
        let mut added = std::collections::HashMap::new();
        let mut changed = false;
        let mut seen = BTreeSet::new();
        for input in names.iter().chain(add_existing) {
            let name = label(input)?;
            let key = lookup(&name);
            let tag = if let Some(tag) = resolve(tx, &key)? {
                tag
            } else {
                added
                    .entry(key)
                    .or_insert_with(|| (Uuid::new_v4().to_string(), name))
                    .0
                    .clone()
            };
            if !seen.insert(tag.clone()) {
                continue;
            }
            let active: bool = tx.query_one(
                "SELECT EXISTS(SELECT 1 FROM assignments WHERE item=? AND tag=?)",
                params![id.to_string(), tag],
                |r| r.get(0),
            )?;
            if !active {
                items.put(ROOT, format!("link/{id}/{tag}/{}", Uuid::new_v4()), "1")?;
                changed = true;
            }
        }
        for key in removed {
            if let Some(tag) = resolve(tx, &key)? {
                ensure!(
                    !seen.contains(&tag),
                    "same tag added and removed through an alias"
                );
                changed |= remove_tokens(tx, &mut items, id, &tag)?;
            }
        }
        if !added.is_empty() {
            for (tag, name) in added.into_values() {
                catalogue.put(ROOT, format!("tag/{tag}"), name)?;
            }
            save(tx, 0, &mut catalogue)?;
        }
        if changed {
            save(tx, n, &mut items)?;
        }
        let tags = Self::read_selection(tx, kind, target, identity)?;
        Ok(EditResult {
            item: Some(id),
            tags,
        })
    }

    pub fn untag(&mut self, id: Uuid, input: &str) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let tag = resolve(&tx, &lookup(&label(input)?))?.context("unknown tag")?;
        let n = bucket(id);
        let mut doc = load(&tx, n)?;
        ensure!(
            doc.get(ROOT, format!("item/{id}"))?.is_some(),
            "unknown item"
        );
        ensure!(
            !tx.prepare("SELECT 1 FROM item_aliases WHERE source=?")?
                .exists([id.to_string()])?,
            "Duplicate item. Refresh the search and use the local item ID."
        );
        let changed = remove_tokens(&tx, &mut doc, id, &tag)?;
        if changed {
            save(&tx, n, &mut doc)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn rename(&mut self, old: &str, new: &str) -> Result<()> {
        self.change_tag(old, new, false, None).map(drop)
    }

    pub fn change_tag(
        &mut self,
        old: &str,
        new: &str,
        merge: bool,
        version: Option<i64>,
    ) -> Result<String> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(expected) = version {
            let current: i64 = tx.query_one("PRAGMA data_version", [], |r| r.get(0))?;
            ensure!(
                expected == current,
                "Library changed. Return to the tag manager and select again."
            );
        }
        let tag = resolve(&tx, &lookup(&label(old)?))?.context("unknown tag")?;
        let name = label(new)?;
        if version.is_some() {
            ensure!(
                current_name(&tx, &tag)? == old,
                "Select the current tag name"
            );
        }
        if merge {
            let target = resolve(&tx, &lookup(&name))?.context("Choose an existing tag")?;
            ensure!(
                target != tag && current_name(&tx, &target)? == name,
                "Choose a different current tag"
            );
            merge_tags(&tx, &tag, &target)?;
            let result = current_name(&tx, &target)?;
            tx.commit()?;
            return Ok(result);
        }
        ensure!(
            resolve(&tx, &lookup(&name))?.is_none_or(|other| other == tag),
            "name belongs to another tag"
        );
        let mut doc = load(&tx, 0)?;
        let key = format!("tag/{tag}");
        let values = doc.get_all(ROOT, &key)?;
        let previous: Vec<String> = values
            .iter()
            .map(|(v, _)| v.as_str().context("invalid tag").map(str::to_owned))
            .collect::<Result<_>>()?;
        if previous.len() != 1 || previous[0] != name {
            for prior in previous {
                doc.put(ROOT, format!("alias/{tag}/{}", Uuid::new_v4()), prior)?;
            }
            doc.put(ROOT, key, name.clone())?;
            save(&tx, 0, &mut doc)?;
        }
        tx.commit()?;
        Ok(name)
    }

    // Local, bounded, and independent of the replicated tag documents.
    // Create lazily so reading an older library never requires migration.
    pub fn remember_open(&mut self, item: &str) -> Result<()> {
        let tx = self.0.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS recent_opens(
            seq INTEGER PRIMARY KEY, item TEXT NOT NULL UNIQUE)",
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO recent_opens(item) VALUES(?)",
            [item],
        )?;
        tx.execute(
            "DELETE FROM recent_opens WHERE seq IN
            (SELECT seq FROM recent_opens ORDER BY seq DESC LIMIT -1 OFFSET 20)",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn recent_opens(&self) -> Result<Vec<String>> {
        if !self.0.table_exists(None, "recent_opens")? {
            return Ok(vec![]);
        }
        let mut stmt = self
            .0
            .prepare("SELECT item FROM recent_opens ORDER BY seq DESC LIMIT 20")?;
        Ok(stmt
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    #[cfg(any(unix, test))]
    pub fn canonical_label(&self, input: &str) -> Result<Option<String>> {
        let key = lookup(&label(input)?);
        resolve(&self.0, &key)?
            .map(|id| current_name(&self.0, &id))
            .transpose()
    }

    pub fn library_id(&self) -> Result<String> {
        Ok(self
            .0
            .query_one("SELECT id FROM library", [], |row| row.get(0))?)
    }

    pub fn data_version(&self) -> Result<i64> {
        Ok(self.0.query_one("PRAGMA data_version", [], |r| r.get(0))?)
    }

    pub fn aliases(&self) -> Result<Aliases> {
        let mut aliases = std::collections::HashMap::new();
        let mut stmt = self.0.prepare(
            "SELECT c.label,a.label,a.lookup FROM labels a JOIN labels c USING(tag)
            WHERE a.current=0 AND c.current=1 AND a.lookup<>c.lookup ORDER BY a.label",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            aliases
                .entry(row.get(0)?)
                .or_insert_with(Vec::new)
                .push((row.get(1)?, row.get(2)?));
        }
        Ok(aliases)
    }

    pub fn names(&self) -> Result<Vec<String>> {
        Ok(self
            .0
            .prepare("SELECT label FROM labels WHERE current=1 ORDER BY lookup,tag")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn suggest(&self, query: &str, limit: usize) -> Result<Suggestions> {
        ensure!(
            (1..=100).contains(&limit),
            "limit must be between 1 and 100"
        );
        // A partial path such as "home/" is a valid prefix, even though it
        // isn't a complete label. Treat SQL wildcard characters literally.
        let key = lookup(
            &query
                .split('/')
                .map(str::trim)
                .collect::<Vec<_>>()
                .join("/"),
        );
        let mut stmt = self.0.prepare(
            "WITH matches AS (
                SELECT tag, max(lookup=?1) AS exact FROM labels
                WHERE instr(lookup,?1)=1 GROUP BY tag
             )
             SELECT l.label, m.exact FROM matches m JOIN labels l USING(tag)
             WHERE l.current=1 ORDER BY m.exact DESC,
             (SELECT count(DISTINCT item) FROM assignments WHERE tag=m.tag) DESC,
             l.lookup,l.tag LIMIT ?2",
        )?;
        let mut rows = stmt.query(params![key, limit as i64])?;
        let mut suggestions = Vec::new();
        let exact = self.0.query_row("SELECT min(l.label) FROM labels l WHERE current=1 AND tag IN
            (SELECT tag FROM labels WHERE lookup=?1 AND current=(SELECT max(current) FROM labels WHERE lookup=?1))
            HAVING count(*)=1",[&key],|r|r.get(0)).optional()?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            suggestions.push(name);
        }
        Ok(Suggestions { suggestions, exact })
    }

    pub fn tags(&self) -> Result<Vec<(String, i64)>> {
        Ok(self
            .0
            .prepare(
                "SELECT label,count(DISTINCT item) FROM labels LEFT JOIN assignments USING(tag)
            WHERE current=1 GROUP BY labels.tag ORDER BY lookup,labels.tag",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn find(&self, names: &[String], exact: bool) -> Result<Vec<Hit>> {
        let keys: Vec<String> = names
            .iter()
            .map(|s| label(s).map(|v| lookup(&v)))
            .collect::<Result<_>>()?;
        let tx = self.0.unchecked_transaction()?;
        let source = assignment_source(&tx)?;
        let mut sql = format!(
            "SELECT i.id,i.kind,b.target,coalesce(b.identity,''),l.label,
            CASE WHEN b.target IS NULL THEN (SELECT target FROM shared_targets WHERE item=i.id) END
            FROM items i LEFT JOIN bindings b ON i.id=b.item {source_join} {source} a ON i.id=a.item
            JOIN labels l ON l.tag=a.tag AND l.current=1 WHERE 1",
            source_join = if source == "links" {
                "CROSS JOIN"
            } else {
                "JOIN"
            }
        );
        sql.push_str(&matching_items(keys.len(), exact, source));
        sql.push_str(" ORDER BY i.id,l.lookup,l.label");
        let mut stmt = tx.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(keys))?;
        let mut hits: Vec<Hit> = Vec::new();
        while let Some(row) = rows.next()? {
            let id = row.get_ref(0)?.as_str()?;
            if let Some(hit) = hits.last_mut().filter(|h| h.id == id) {
                // Multiple assignment tokens can represent the same label.
                let label = row.get(4)?;
                if hit.tags.last() != Some(&label) {
                    hit.tags.push(label);
                }
            } else {
                hits.push(Hit {
                    id: id.to_owned(),
                    kind: row.get(1)?,
                    target: row.get(2)?,
                    hint: row.get(5)?,
                    identity: row.get(3)?,
                    tags: vec![row.get(4)?],
                });
            }
        }
        Ok(hits)
    }

    pub fn reindex(&mut self) -> Result<()> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("DELETE FROM links; DELETE FROM items; DELETE FROM labels;")?;
        for n in 0..=BUCKETS {
            project(&tx, n, &load(&tx, n)?)?;
        }
        tx.commit()?;
        Ok(())
    }
}

// Filter on tag IDs before joining assignments. Both search surfaces include
// retired spellings, and a slash is the only hierarchy boundary.
fn matching_tags(n: usize, exact: bool) -> String {
    let mut sql = format!("SELECT tag FROM labels WHERE lookup=?{n}");
    if !exact {
        sql.push_str(&format!(" OR instr(lookup,?{n}||'/')=1"));
    }
    sql
}

// The normal indexed join avoids sorting an entire project on first open.
// Check and query in one read transaction so a concurrent sync cannot slip in.
fn assignment_source(db: &Connection) -> Result<&'static str> {
    let grouped = db
        .prepare("SELECT 1 FROM item_aliases LIMIT 1")?
        .exists([])?;
    Ok(if grouped { "assignments" } else { "links" })
}

fn matching_items(count: usize, exact: bool, source: &str) -> String {
    (1..=count)
        .map(|n| {
            format!(
                " AND i.id IN (SELECT item FROM {source} WHERE tag IN ({}))",
                matching_tags(n, exact)
            )
        })
        .collect()
}

fn current_name(db: &Connection, tag: &str) -> Result<String> {
    Ok(db.query_one(
        "SELECT label FROM labels WHERE tag=? AND current=1",
        [tag],
        |r| r.get(0),
    )?)
}

mod catalogue;
mod discovery;
mod references;
mod repair;
use catalogue::merge_tags;
pub use repair::Repair;

fn remove_tokens(
    tx: &rusqlite::Transaction<'_>,
    doc: &mut AutoCommit,
    id: Uuid,
    tag: &str,
) -> Result<bool> {
    // Gather first: saving a document rebuilds the links in its bucket.
    let mut groups = std::collections::BTreeMap::<u8, Vec<String>>::new();
    let mut keys = tx.prepare("SELECT source,token FROM assignments WHERE item=? AND tag=?")?;
    let mut rows = keys.query(params![id.to_string(), tag])?;
    while let Some(row) = rows.next()? {
        let source = Uuid::parse_str(row.get_ref(0)?.as_str()?)?;
        groups.entry(bucket(source)).or_default().push(row.get(1)?);
    }
    drop(rows);
    drop(keys);
    let local = groups.remove(&bucket(id)).unwrap_or_default();
    for key in &local {
        doc.delete(ROOT, key.as_str())?;
    }
    for (n, keys) in groups {
        let mut other = load(tx, n)?;
        for key in keys {
            other.delete(ROOT, key)?;
        }
        save(tx, n, &mut other)?;
    }
    Ok(!local.is_empty())
}

fn resolve(db: &Connection, key: &str) -> Result<Option<String>> {
    let mut stmt = db.prepare("SELECT DISTINCT tag FROM labels WHERE lookup=?1 AND current=(SELECT max(current) FROM labels WHERE lookup=?1) LIMIT 2")?;
    let mut tags = stmt.query([key])?;
    let id = tags.next()?.map(|r| r.get(0)).transpose()?;
    ensure!(tags.next()?.is_none(), "ambiguous tag name");
    Ok(id)
}

fn load(db: &Connection, n: u8) -> Result<AutoCommit> {
    let (bytes, author): (Vec<u8>, String) = db.query_one(
        "SELECT image,actor FROM documents CROSS JOIN library WHERE bucket=?",
        [n],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(AutoCommit::load(&bytes)?.with_actor(ActorId::from(*Uuid::parse_str(&author)?.as_bytes())))
}

fn save(db: &rusqlite::Transaction<'_>, n: u8, doc: &mut AutoCommit) -> Result<()> {
    ensure!(
        db.execute(
            "UPDATE documents SET image=? WHERE bucket=?",
            params![doc.save(), n]
        )? == 1,
        "missing document"
    );
    project(db, n, doc)
}

fn project(db: &rusqlite::Transaction<'_>, n: u8, doc: &AutoCommit) -> Result<()> {
    if n == 0 {
        catalogue::project_catalogue(db, doc)?;
    } else {
        db.execute(
            "DELETE FROM links WHERE item IN (SELECT id FROM items WHERE bucket=?)",
            [n],
        )?;
        db.execute("DELETE FROM items WHERE bucket=?", [n])?;
        let mut item = db.prepare("INSERT INTO items VALUES(?,?,?)")?;
        let mut link = db.prepare(if db.table_exists(None,"redirects")? {
            "INSERT INTO links VALUES(?1,?2,coalesce((SELECT destination FROM redirects WHERE source=?3),?3))"
        } else {"INSERT INTO links VALUES(?,?,?)"})?;
        for entry in doc.map_range(ROOT, ..) {
            let key = entry.key.as_ref();
            if let Some(id) = key.strip_prefix("item/") {
                let value = automerge::Value::from(entry.value);
                item.execute(params![id, value.as_str().context("invalid kind")?, n])?;
            } else if let Some(id) = key.strip_prefix("ref/") {
                references::project_reference(
                    db,
                    doc,
                    id,
                    automerge::Value::from(entry.value)
                        .as_str()
                        .context("invalid reference")?,
                )?;
            } else {
                let mut fields = key
                    .strip_prefix("link/")
                    .context("unknown item key")?
                    .split('/');
                let id = fields.next().context("invalid item")?;
                let tag = fields.next().context("invalid tag")?;
                link.execute(params![key, id, tag])?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod sync_pilot;

pub(crate) mod replication;
