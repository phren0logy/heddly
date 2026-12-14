//! Single-request JSON interface for local applications. Never interpret commands from a target.
use crate::{Kind, store::Library};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Read;

pub const VERSION: u32 = 2;

#[derive(Deserialize)]
struct Request {
    version: u32,
    #[serde(flatten)]
    command: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Capabilities {},
    Find {
        kind: Option<Kind>,
        tags: Vec<String>,
        #[serde(default)]
        exact: bool,
        limit: Option<usize>,
    },
    Tags {},
    Counts {},
    Recommend {
        query: Option<String>,
        context: Option<crate::semantic::Excerpt>,
        limit: Option<usize>,
    },
    Suggest {
        query: String,
        limit: Option<usize>,
    },
    Create {
        name: String,
    },
    Rename {
        old: String,
        new: String,
    },
    Get {
        kind: Kind,
        target: String,
        query: Option<String>,
        limit: Option<usize>,
    },
    Edit {
        kind: Kind,
        target: String,
        #[serde(default)]
        add: Vec<String>,
        #[serde(default)]
        add_existing: Vec<String>,
        #[serde(default)]
        remove: Vec<String>,
    },
}

pub fn run(db: &mut Library) -> Result<Value> {
    let mut bytes = Vec::new();
    std::io::stdin().take(65537).read_to_end(&mut bytes)?;
    handle(db, &bytes)
}

/// Answer one versioned JSON request, as `heddly api` would.
pub fn handle(db: &mut Library, bytes: &[u8]) -> Result<Value> {
    ensure!(bytes.len() <= 65536, "request exceeds 64 KiB");
    let request: Request =
        serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!("invalid API request"))?;
    ensure!(request.version == VERSION, "unsupported API version");
    let mut reply = json!({"version":VERSION,"ok":true});
    match request.command {
        Operation::Capabilities {} => {
            let features = if cfg!(windows) || crate::flatpak() {
                json!(["add_existing", "find", "find_kind"])
            } else {
                json!([
                    "add_existing",
                    "draft_review",
                    "recommend",
                    "async_review",
                    "find",
                    "find_kind",
                    "item_review"
                ])
            };
            reply["features"] = features;
        }
        Operation::Find {
            tags,
            exact,
            limit,
            kind,
        } => {
            let limit = limit.unwrap_or(20);
            let hits = db.discover(&tags, exact, limit, kind.as_ref().map(Kind::as_str))?;
            reply["more"] = json!(hits.len() > limit);
            let items = hits.iter().take(limit).map(|hit| {
                json!({
                    "id": hit.id, "kind": hit.kind,
                    "matched": hit.tags, "status": crate::status(hit)
                })
            });
            reply["items"] = Value::Array(items.collect());
            ensure!(
                reply.to_string().len() <= 65536,
                "response too large, narrow the search"
            );
        }
        Operation::Tags {} => reply["tags"] = json!(db.names()?),
        Operation::Counts {} => {
            reply["counts"] = json!(
                db.tags()?
                    .into_iter()
                    .map(|(name, count)| json!({"name":name,"items":count}))
                    .collect::<Vec<_>>()
            )
        }
        Operation::Create { name } => db.create_tag(&name)?,
        Operation::Rename { old, new } => db.rename(&old, &new)?,
        Operation::Recommend {
            query,
            context,
            limit,
        } => return crate::semantic::recommend(db, query, context, limit),
        Operation::Suggest { query, limit } => suggestions(db, &mut reply, &query, limit)?,
        Operation::Get {
            kind,
            target,
            query,
            limit,
        } => {
            ensure!(query.is_some() || limit.is_none(), "limit requires query");
            if let Some(text) = query {
                suggestions(db, &mut reply, &text, limit)?;
            }
            let (kind, target, identity) = kind.binding(target)?;
            reply["tags"] = json!(db.selected(kind, &target, &identity)?);
        }
        Operation::Edit {
            kind,
            target,
            add,
            add_existing,
            remove,
        } => {
            ensure!(
                !add.is_empty() || !add_existing.is_empty() || !remove.is_empty(),
                "empty edit"
            );
            let (kind, target, identity) = kind.binding(target)?;
            let result = db
                .edit_checked(
                    (kind, &target, &identity),
                    None,
                    &add,
                    &remove,
                    &add_existing,
                )
                .context("cannot apply tag edit")?;
            reply["item"] = json!(result.item.map(|id| id.to_string()));
            reply["tags"] = json!(result.tags);
        }
    }
    Ok(reply)
}

fn suggestions(db: &Library, reply: &mut Value, query: &str, limit: Option<usize>) -> Result<()> {
    let matches = db.suggest(query, limit.unwrap_or(20))?;
    reply["suggestions"] = json!(matches.suggestions);
    reply["exact"] = json!(matches.exact);
    Ok(())
}
