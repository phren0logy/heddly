//! Repair is a local binding update. Never write the replicated reference.
use super::*;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

#[derive(PartialEq)]
struct Stamp {
    identity: String,
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(windows)]
    changed: std::time::SystemTime,
    size: u64,
}

fn inspect(path: &str) -> Result<Option<Stamp>> {
    let meta = match fs::symlink_metadata(path) {
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        other => other?,
    };
    if !meta.is_file() || crate::canonicalize(path)?.as_os_str() != path {
        return Ok(None);
    }
    Ok(Some(Stamp {
        identity: crate::path_identity(path.as_ref(), &meta)?,
        #[cfg(windows)]
        changed: meta.modified()?,
        #[cfg(unix)]
        changed: (meta.ctime(), meta.ctime_nsec()),
        size: meta.len(),
    }))
}

#[derive(serde::Serialize)]
pub struct Conflict {
    pub id: String,
    pub tags: Vec<String>,
    pub original_tags: Vec<String>,
}

#[derive(serde::Serialize)]
pub struct Repair {
    pub id: String,
    pub old: String,
    pub path: String,
    pub evidence: &'static str,
    pub conflict: Option<Conflict>,
    #[serde(skip)]
    previous: String,
    #[serde(skip)]
    candidate: Stamp,
    #[serde(skip)]
    old_at_review: Option<Stamp>,
}

fn binding(db: &Connection, id: &str) -> Result<(String, String)> {
    db.query_row(
        "SELECT target,identity FROM bindings WHERE item=? AND kind='file'",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .context("No local file binding")
}

fn owner(db: &Connection, path: &str, id: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT item FROM bindings WHERE kind='file' AND target=? AND item<>?",
            [path, id],
            |row| row.get(0),
        )
        .optional()?)
}

fn tags(db: &Connection, id: &str) -> Result<Vec<String>> {
    Ok(db
        .prepare(
            "SELECT DISTINCT label FROM links JOIN labels USING(tag)
        WHERE item=? AND current=1 ORDER BY label",
        )?
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

impl Library {
    pub fn replaced_item(&self, path: &str, identity: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT item,identity FROM bindings WHERE kind='file' AND target=?",
                [path],
                |r| Ok((r.get(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .and_then(|(id, stored)| (!crate::same_identity(&stored, identity)).then_some(id)))
    }

    pub fn review_file(&self, id: &str, path: String) -> Result<Repair> {
        let (old, previous) = binding(&self.0, id)?;
        ensure!(!path.chars().any(char::is_control), "Invalid file path");
        #[cfg(windows)]
        ensure!(
            crate::windows::local_drive(Path::new(&path)),
            "Choose a file on a local drive"
        );
        let candidate =
            inspect(&path)?.context("Choose an existing regular file without symlinks")?;
        let old_at_review = inspect(&old)?;
        ensure!(
            old_at_review
                .as_ref()
                .is_none_or(|s| !crate::same_identity(&previous, &s.identity)),
            "Original file is available again"
        );
        let conflict = if let Some(other) = owner(&self.0, &path, id)? {
            Some(Conflict {
                tags: tags(&self.0, &other)?,
                original_tags: tags(&self.0, id)?,
                id: other,
            })
        } else {
            None
        };
        let evidence = if crate::same_identity(&previous, &candidate.identity) {
            "sameFileNumber"
        } else if self.0.table_exists(None, "shared_targets")?
            && let Some(digest) = self
                .0
                .query_row(
                    "SELECT digest FROM shared_targets WHERE item=? AND digest IS NOT NULL",
                    [id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
            && super::references::fingerprint(&path)
                .is_some_and(|(identity, hash)| identity == candidate.identity && hash == digest)
        {
            "sameBytes"
        } else {
            "unverified"
        };
        Ok(Repair {
            id: id.to_owned(),
            old,
            previous,
            path,
            candidate,
            old_at_review,
            evidence,
            conflict,
        })
    }

    pub fn repair_file(&mut self, review: Repair) -> Result<()> {
        ensure!(
            review.conflict.is_none(),
            "File already belongs to another item"
        );
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            owner(&tx, &review.path, &review.id)?.is_none(),
            "File already linked. Review again."
        );
        ensure!(
            inspect(&review.old)? == review.old_at_review
                && inspect(&review.path)?.as_ref() == Some(&review.candidate),
            "File changed. Review again."
        );
        ensure!(
            tx.execute(
                "UPDATE bindings SET target=?,identity=?
            WHERE item=? AND kind='file' AND target=? AND identity=?",
                params![
                    review.path,
                    review.candidate.identity,
                    review.id,
                    review.old,
                    review.previous
                ]
            )? == 1,
            "Binding changed. Review again."
        );
        tx.commit()?;
        Ok(())
    }
}
