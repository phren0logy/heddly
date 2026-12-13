//! Bounded project discovery. Keep targets and unrelated labels inside Heddly.
use super::*;

fn binding(row: &rusqlite::Row<'_>) -> rusqlite::Result<Hit> {
    Ok(Hit {
        id: row.get(0)?,
        kind: row.get(1)?,
        target: row.get(2)?,
        identity: row.get(3)?,
        hint: None,
        tags: vec![],
    })
}

impl Library {
    pub fn discover(
        &self,
        names: &[String],
        exact: bool,
        limit: usize,
        kind: Option<&str>,
    ) -> Result<Vec<Hit>> {
        ensure!((1..=8).contains(&names.len()), "expected 1 to 8 tags");
        ensure!((1..=50).contains(&limit), "expected limit from 1 to 50");
        let mut keys = names
            .iter()
            .map(|s| label(s).map(|v| lookup(&v)))
            .collect::<Result<Vec<_>>>()?;
        // One current display name witnesses each filter, even for alias matches.
        // Limit items before doing any filesystem checks.
        let tx = self.0.unchecked_transaction()?;
        let source = assignment_source(&tx)?;
        let mut sql = String::from("SELECT i.id,i.kind,b.target,coalesce(b.identity,'')");
        for n in 1..=keys.len() {
            sql.push_str(&format!(
                ",(SELECT min(c.label) FROM {source} x JOIN labels c ON c.tag=x.tag AND c.current=1
                WHERE x.item=i.id AND x.tag IN ({}))",
                matching_tags(n, exact)
            ));
        }
        sql.push_str(" FROM items i LEFT JOIN bindings b ON b.item=i.id WHERE 1");
        sql.push_str(&matching_items(keys.len(), exact, source));
        if let Some(kind) = kind {
            sql.push_str(" AND i.kind=?");
            keys.push(kind.to_owned());
        }
        sql.push_str(&format!(" ORDER BY i.id LIMIT {}", limit + 1));
        let mut stmt = tx.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(keys), |row| {
            let mut hit = binding(row)?;
            for i in 0..names.len() {
                hit.tags.push(row.get(4 + i)?);
            }
            Ok(hit)
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn review_target(&self, id: &str) -> Result<Hit> {
        let hit = self
            .0
            .query_row(
                "SELECT i.id,i.kind,b.target,b.identity FROM items i
            JOIN bindings b ON b.item=i.id WHERE i.id=?",
                [id],
                binding,
            )
            .context("Item unavailable")?;
        ensure!(
            matches!(crate::status(&hit), "present" | "reference"),
            "Item unavailable or changed"
        );
        Ok(hit)
    }
}
