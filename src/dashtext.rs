//! Opt-in adapter for the current Dashtext profile. Never open its database.
//! Only a draft UUID may be passed back to Dashtext, never a title or tag.

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    collections::HashSet,
    io::Read,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const LIMIT: u64 = 32 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);

pub struct Draft {
    pub id: Uuid,
    pub title: String,
    pub tags: Vec<String>,
}

fn command() -> Command {
    let mut cmd = Command::new("dashtext");
    cmd.stdin(Stdio::null()).stderr(Stdio::null());
    cmd
}

pub fn list() -> Result<Vec<Draft>> {
    let mut child = command()
        .args(["list", "--json"])
        .stdout(Stdio::piped())
        .spawn()
        .context("cannot run dashtext list, check that Dashtext is on PATH")?;
    let stdout = child
        .stdout
        .take()
        .context("missing Dashtext output pipe")?;
    // Drain while Dashtext runs so lists larger than the OS pipe cannot deadlock.
    let (tx, rx) = mpsc::channel();
    let deadline = Instant::now() + TIMEOUT;
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let result = (|| {
        let bytes = rx
            .recv_timeout(TIMEOUT)
            .context("Dashtext list timed out")??;
        ensure!(
            bytes.len() as u64 <= LIMIT,
            "Dashtext metadata exceeds 32 MiB"
        );
        loop {
            if let Some(status) = child.try_wait()? {
                ensure!(status.success(), "Dashtext list failed ({status})");
                return parse(&bytes);
            }
            ensure!(Instant::now() < deadline, "Dashtext list timed out");
            thread::sleep(Duration::from_millis(5));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn parse(bytes: &[u8]) -> Result<Vec<Draft>> {
    // Avoid echoing a metadata field in an error, even on incompatible CLI output.
    let data: Value = serde_json::from_slice(bytes).context("invalid Dashtext JSON")?;
    let rows = data.as_array().context("expected a Dashtext list")?;
    let mut seen = HashSet::new();
    let mut drafts = Vec::with_capacity(rows.len());
    for row in rows {
        // list --json currently excludes Trash. Fail closed on unknown folders.
        match row["folder"].as_str() {
            Some("inbox" | "archive") => {}
            Some("trash") => continue,
            _ => bail!("unexpected Dashtext folder"),
        }
        let id = row["id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .context("invalid Dashtext draft ID")?;
        ensure!(
            !id.is_nil() && seen.insert(id),
            "empty or duplicate Dashtext ID"
        );
        let title = row["title"]
            .as_str()
            .context("missing Dashtext title")?
            .replace(char::is_control, " ");
        let tags = row["tags"]
            .as_array()
            .context("missing Dashtext tags")?
            .iter()
            .map(|t| {
                let tag = t.as_str().context("invalid Dashtext tag")?;
                ensure!(
                    !tag.chars().any(char::is_control),
                    "control character in Dashtext tag"
                );
                Ok(tag.to_owned())
            })
            .collect::<Result<_>>()?;
        drafts.push(Draft { id, title, tags });
    }
    Ok(drafts)
}

pub fn open(id: Uuid) -> Result<()> {
    ensure!(
        list()?.iter().any(|d| d.id == id),
        "draft unavailable in the active Dashtext library"
    );
    open_verified(id)
}

pub(crate) fn open_verified(id: Uuid) -> Result<()> {
    // Dashtext may forward and exit or become the GUI for the whole session.
    let mut child = command()
        .arg("open")
        .arg(id.to_string())
        .stdout(Stdio::null())
        .spawn()
        .context("cannot launch Dashtext")?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn metadata_keeps_order_identity_and_native_tags() {
        let id = Uuid::new_v4();
        let other = Uuid::new_v4();
        let rows = json!([
            {"id":id.to_string(),"folder":"archive","title":"Same\tname","tags":["one","two"],"pinned":true},
            {"id":other.to_string(),"folder":"inbox","title":"Same name","tags":[]},
            {"folder":"trash"}
        ]);
        let drafts = parse(rows.to_string().as_bytes()).unwrap();
        assert_eq!(drafts.len(), 2);
        assert_eq!(drafts[0].id, id);
        assert_eq!(drafts[1].id, other);
        assert_eq!(drafts[0].title, "Same name");
        assert_eq!(drafts[0].tags, ["one", "two"]);
        assert!(parse(b"[]").unwrap().is_empty());
    }

    #[test]
    fn rejects_ambiguous_or_malformed_metadata_without_echoing_values() {
        let row =
            json!({"id":Uuid::new_v4().to_string(),"folder":"inbox","title":"private","tags":[]});
        assert!(parse(json!([row, row]).to_string().as_bytes()).is_err());
        for (field, value) in [
            ("tags", json!(["private\n"])),
            ("id", json!("private")),
            ("title", Value::Null),
            ("folder", json!("private")),
        ] {
            let mut bad = row.clone();
            bad[field] = value;
            let err = parse(json!([bad]).to_string().as_bytes()).err().unwrap();
            assert!(!format!("{err:#}").contains("private"));
        }
        assert!(parse(b"not JSON").is_err());
    }
}
