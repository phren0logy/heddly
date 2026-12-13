//! Per-window snapshot. No directory traversal, document reads or persistent index.
use crate::{
    dashtext, interactive,
    store::{Aliases, Hit, Library},
};
use anyhow::{Context, Result, ensure};
use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    path::Path,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    Items,
    Preview,
    Missing,
    Files,
    Folders,
    Drafts,
}

#[derive(Default)]
pub struct Index {
    hits: Vec<Hit>,
    visible: Vec<usize>,
    offered: HashMap<String, usize>,
    recent: HashMap<String, usize>,
    pub scope: Scope,
    pins: Vec<String>,
    titles: HashMap<String, String>,
    loading: Option<Receiver<Result<Vec<dashtext::Draft>>>>,
    requested: bool,
    version: Option<i64>,
    failed: bool,
    aliases: Aliases,
    suggestions: Vec<(String, usize)>,
}

fn folder(file: &str) -> &str {
    Path::new(file)
        .parent()
        .and_then(Path::to_str)
        .unwrap_or("/")
}

pub fn copy(hit: &Hit, scope: Scope) -> Result<()> {
    ensure!(
        hit.kind == "file" && crate::status(hit) == "present",
        "File unavailable or changed"
    );
    let path = hit.target.as_deref().context("Missing file")?;
    let value = if scope == Scope::Folders {
        Path::new(folder(path)).join("").display().to_string()
    } else {
        path.to_owned()
    };
    interactive::copy_path(&value)
}

impl Index {
    pub fn selection(&self, id: &str) -> Result<&Hit> {
        self.visible
            .iter()
            .map(|&i| &self.hits[i])
            .find(|h| h.id == id)
            .context("Selection changed. Search again.")
    }

    pub fn load(&mut self, db: &Library, pins: Vec<String>, scope: Scope) -> Result<()> {
        let version = db.data_version()?;
        ensure!(pins.len() <= 64, "Too many tag filters");
        ensure!(
            scope != Scope::Preview || !pins.is_empty(),
            "Choose a project tag first"
        );
        if self.version == Some(version) && self.pins == pins {
            if self.scope == scope {
                return Ok(());
            }
            // The pinned search and its preview use exactly the same items.
            // Keep any in-flight draft lookup, but never reuse selection rights.
            if matches!(
                (self.scope, scope),
                (Scope::Items, Scope::Preview) | (Scope::Preview, Scope::Items)
            ) {
                self.scope = scope;
                self.offered.clear();
                self.visible.clear();
                return Ok(());
            }
        }
        self.offered.clear();
        if matches!(scope, Scope::Preview | Scope::Missing) {
            self.requested = false;
            self.loading = None;
            self.titles.clear();
            self.failed = false;
        }
        let mut hits = if scope == Scope::Drafts {
            dashtext::list()?
                .into_iter()
                .map(|d| {
                    let target = format!("default:{}", d.id);
                    self.titles.insert(target.clone(), d.title);
                    Hit {
                        id: d.id.to_string(),
                        kind: "draft".into(),
                        target: Some(target),
                        hint: None,
                        identity: String::new(),
                        tags: d.tags,
                    }
                })
                .collect()
        } else {
            db.find(&pins, false)?
        };
        if matches!(scope, Scope::Files | Scope::Folders) {
            hits.retain(|h| h.kind == "file" && h.target.is_some());
        }
        // Only check file identities when this explicit diagnostic view loads.
        if scope == Scope::Missing {
            hits.retain(|h| !matches!(self.availability(h), "present" | "web" | "appOnly"));
        }
        // Changing pinned tags must not spawn a new Dashtext process.
        if !self.requested
            && matches!(scope, Scope::Items | Scope::Preview | Scope::Missing)
            && hits.iter().any(|h| interactive::draft_id(h).is_some())
        {
            self.requested = true;
            let (send, receive) = mpsc::channel();
            self.loading = Some(receive);
            thread::spawn(move || {
                // Wake the shell only once the metadata is ready. This is a
                // private picker event, independent of the public API.
                if send.send(dashtext::list()).is_ok() {
                    let _ = std::io::stdout()
                        .lock()
                        .write_all(b"{\"event\":\"titles\"}\n");
                }
            });
        }
        let mut counts = HashMap::new();
        for h in &hits {
            for t in &h.tags {
                if !pins.contains(t) {
                    *counts.entry(t).or_insert(0usize) += 1;
                }
            }
        }
        let suggestions = counts.into_iter().map(|(t, n)| (t.clone(), n)).collect();
        self.recent.clear();
        if matches!(scope, Scope::Items | Scope::Preview | Scope::Missing) {
            for (rank, id) in db.recent_opens()?.into_iter().rev().enumerate() {
                self.recent.insert(id, rank + 1);
            }
        }
        self.aliases = if scope == Scope::Drafts {
            Aliases::default()
        } else {
            db.aliases()?
        };
        self.hits = hits;
        self.pins = pins;
        self.scope = scope;
        self.visible.clear();
        self.suggestions = suggestions;
        self.version = Some(version);
        Ok(())
    }

    fn fields<'a>(&'a self, h: &'a Hit) -> (&'a str, &'a str) {
        let Some(path) = h.target.as_deref() else {
            return (h.hint.as_deref().unwrap_or(&h.id[..8]), &h.kind);
        };
        if self.scope == Scope::Folders {
            return (folder(path), "");
        }
        match h.kind.as_str() {
            "file" => (
                Path::new(path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(path),
                folder(path),
            ),
            "draft" => (
                self.titles.get(path).map(String::as_str).unwrap_or(path),
                "Dashtext",
            ),
            "url" => (path, "Web"),
            _ => (path, &h.kind),
        }
    }

    fn collect_titles(&mut self) {
        let Some(rx) = &self.loading else { return };
        match rx.try_recv() {
            Ok(Ok(drafts)) => {
                for d in drafts {
                    self.titles.insert(format!("default:{}", d.id), d.title);
                }
            }
            Err(TryRecvError::Empty) => return,
            _ => self.failed = true,
        }
        self.loading = None;
    }
}

// Score each canonical label once per term, keeping the best former spelling
// for display. Current names win ties. An alias is never a second result.
fn best_label<'a>(
    aliases: &'a Aliases,
    name: &str,
    query: &str,
    mut score: impl FnMut(&str) -> Option<u32>,
) -> Option<(u32, Option<&'a str>)> {
    let mut best = score(name).map(|s| (s, None));
    if query.is_empty() {
        return best;
    }
    if let Some(previous) = aliases.get(name) {
        for (alias, key) in previous {
            if key == query {
                // One more than the maximum single fuzzy atom score.
                return Some((u32::from(u16::MAX) + 1, Some(alias)));
            }
            if let Some(s) = score(alias)
                && best.is_none_or(|(prior, _)| s > prior)
            {
                best = Some((s, Some(alias.as_str())));
            }
        }
    }
    best
}

pub struct Scorer {
    matcher: Matcher,
    buf: Vec<char>,
}

impl Default for Scorer {
    fn default() -> Self {
        Self {
            matcher: Matcher::new(Config::DEFAULT),
            buf: vec![],
        }
    }
}

// Keep matcher positions aligned with display graphemes even when every
// cluster starts with an ASCII character (for example decomposed accents).
fn haystack<'a>(text: &'a str, buf: &'a mut Vec<char>) -> Utf32Str<'a> {
    if text.is_ascii() && !text.contains("\r\n") {
        Utf32Str::Ascii(text.as_bytes())
    } else {
        buf.clear();
        buf.extend(nucleo_matcher::chars::graphemes(text));
        Utf32Str::Unicode(buf)
    }
}

impl Scorer {
    // Only compute positions for displayed rows. Return alternating plain and
    // matched runs, keeping whole graphemes across the Rust/Qt boundary.
    fn runs<'a>(&mut self, pattern: &Pattern, value: &'a str) -> Vec<&'a str> {
        if pattern.atoms.is_empty() {
            return vec![];
        }
        let mut indices = Vec::new();
        let haystack = haystack(value, &mut self.buf);
        for atom in &pattern.atoms {
            atom.indices(haystack, &mut self.matcher, &mut indices);
        }
        if indices.is_empty() {
            return vec![];
        }
        indices.sort_unstable();
        indices.dedup();
        let mut matches = indices.into_iter().peekable();
        let mut runs = Vec::new();
        let mut start = 0;
        for (i, (offset, _)) in value.grapheme_indices(true).enumerate() {
            let matched = matches.next_if_eq(&(i as u32)).is_some();
            if matched != (runs.len() % 2 == 1) {
                runs.push(&value[start..offset]);
                start = offset;
            }
        }
        runs.push(&value[start..]);
        runs
    }

    fn score(&mut self, pattern: &Pattern, s: &str) -> Option<u32> {
        pattern.score(haystack(s, &mut self.buf), &mut self.matcher)
    }
}

impl Index {
    fn availability(&self, h: &Hit) -> &'static str {
        if h.target.is_none() {
            return "unbound";
        }
        match h.kind.as_str() {
            "file" => crate::status(h),
            "url" => "web",
            "draft" if interactive::draft_id(h).is_none() => "otherProfile",
            "draft" if self.loading.is_some() => "checking",
            "draft" if self.failed => "draftError",
            "draft" if self.titles.contains_key(h.target.as_ref().unwrap()) => "present",
            "draft" => "missingDraft",
            _ => "appOnly",
        }
    }

    // Only accept IDs actually shown as openable in this project. A changed
    // snapshot invalidates the whole request before any opener runs.
    pub fn open_project(&mut self, db: &mut Library, ids: Vec<String>) -> Result<Value> {
        ensure!(
            self.scope == Scope::Preview && !ids.is_empty(),
            "Select project items first"
        );
        let mut seen = HashSet::new();
        let mut hits = vec![];
        for id in &ids {
            ensure!(seen.insert(id), "Repeated item");
            let index = *self
                .offered
                .get(id)
                .context("Review the project selection again")?;
            hits.push(&self.hits[index]);
        }
        ensure!(
            self.version == Some(db.data_version()?),
            "Library changed. Refresh the preview."
        );
        let failed = interactive::open_many(db, &hits);
        for id in &ids {
            self.offered.remove(id);
        }
        Ok(json!({"failed":failed,"opened":ids.len()-failed.len()}))
    }

    pub fn query(&mut self, text: &str, scorer: &mut Scorer, offset: usize) -> Result<Value> {
        self.collect_titles();
        let text = text.trim();
        let pattern = Pattern::new(
            text,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        ensure!(pattern.atoms.len() <= 16, "Use at most 16 search terms");
        let key = crate::store::lookup(text);
        let mut tags = Vec::new();
        for (t, n) in &self.suggestions {
            if let Some((score, _)) =
                best_label(&self.aliases, t, &key, |v| scorer.score(&pattern, v))
            {
                tags.push((std::cmp::Reverse((score, *n)), t));
            }
        }
        // Match each word independently. "quote kitchen" can span a tag
        // and a filename, in either order. Score shared tags once per word.
        let words: Vec<_> = pattern
            .atoms
            .iter()
            .map(|atom| {
                let mut scores = HashMap::new();
                let term = crate::store::lookup(&atom.needle_text().to_string());
                for (tag, _) in &self.suggestions {
                    if let Some(hit) = best_label(&self.aliases, tag, &term, |v| {
                        atom.score(haystack(v, &mut scorer.buf), &mut scorer.matcher)
                            .map(u32::from)
                    }) {
                        scores.insert(tag, hit);
                    }
                }
                (atom, scores)
            })
            .collect();
        if tags.len() > 5 {
            tags.select_nth_unstable(5);
            tags.truncate(5);
        }
        tags.sort_unstable();
        let mut ranked = Vec::new();
        let mut folders = HashSet::new();
        'items: for (i, h) in self.hits.iter().enumerate() {
            if self.scope == Scope::Missing
                && h.kind == "draft"
                && self.availability(h) == "present"
            {
                continue;
            }
            let (name, detail) = self.fields(h);
            if self.scope == Scope::Folders && !folders.insert(name) {
                continue;
            }
            let mut score = 0u32;
            for (atom, scores) in &words {
                let title = atom
                    .score(haystack(name, &mut scorer.buf), &mut scorer.matcher)
                    .map(|v| u32::from(v) + 12);
                let tag = h
                    .tags
                    .iter()
                    .filter_map(|t| scores.get(t).map(|s| s.0))
                    .max();
                let path = atom
                    .score(haystack(detail, &mut scorer.buf), &mut scorer.matcher)
                    .map(u32::from);
                let Some(best) = title.max(tag).max(path) else {
                    continue 'items;
                };
                score += best;
            }
            let prefix = !text.is_empty()
                && name
                    .get(..text.len())
                    .is_some_and(|v| v.eq_ignore_ascii_case(text));
            let recent = if text.is_empty() {
                self.recent.get(&h.id).copied().unwrap_or_default()
            } else {
                0
            };
            ranked.push((std::cmp::Reverse((prefix, score, recent)), name, i));
        }
        let total = ranked.len();
        let preview = matches!(self.scope, Scope::Preview | Scope::Missing);
        let offset = if preview {
            offset.min(total.saturating_sub(1) / 50 * 50)
        } else {
            0
        };
        if total > offset + 50 {
            ranked.select_nth_unstable(offset + 50);
            ranked.truncate(offset + 50);
        }
        if offset > 0 {
            ranked.select_nth_unstable(offset);
        }
        let ranked = &mut ranked[offset..];
        ranked.sort_unstable();
        let visible: Vec<_> = ranked.iter().map(|r| r.2).collect();
        let mut rows = visible
            .iter()
            .map(|&i| {
                let h = &self.hits[i];
                let (name, detail) = self.fields(h);
                let matched: Vec<_> = h
                    .tags
                    .iter()
                    .filter(|tag| words.iter().any(|(_, scores)| scores.contains_key(*tag)))
                    .map(|tag| {
                        let runs = scorer.runs(&pattern, tag);
                        if runs.is_empty() { vec![tag.as_str()] } else { runs }
                    })
                    .collect();
                let aliases = h.tags.iter().flat_map(|tag| {
                    words.iter().filter_map(move |(_, scores)| scores.get(tag)?.1)
                }).collect::<std::collections::BTreeSet<_>>();
                json!({"name":name,"detail":detail,"unbound":h.target.is_none(),"kind":h.kind,"id":h.id,
                    "recent":text.is_empty() && self.recent.contains_key(&h.id),
                    "nameRuns":scorer.runs(&pattern, name),
                    "detailRuns":scorer.runs(&pattern, detail),
                    "aliases":aliases,
                    "matchedTags":matched,
                    "tags":h.tags})
            })
            .collect::<Vec<_>>();
        if preview {
            for (&i, row) in visible.iter().zip(&mut rows) {
                let hit = &self.hits[i];
                let state = self.availability(hit);
                let selectable = self.scope == Scope::Preview && matches!(state, "present" | "web");
                row["availability"] = json!(state);
                row["selectable"] = json!(selectable);
                if selectable {
                    self.offered.insert(hit.id.clone(), i);
                } else {
                    self.offered.remove(&hit.id);
                }
            }
        }
        self.visible = visible;
        Ok(
            json!({"rows":rows,"total":total,"offset":offset,"version":self.version,
            "counts":tags.iter().map(|(std::cmp::Reverse((_, count)),_)|count).collect::<Vec<_>>(),
            "suggestions":tags.into_iter().map(|(_,t)|t).collect::<Vec<_>>(),
            "unavailable":self.failed}),
        )
    }
}

// The manager includes unused tags, so it cannot be derived from the item list.
#[derive(Default)]
pub struct Catalogue {
    aliases: Aliases,
    version: Option<i64>,
    tags: Vec<(String, i64)>,
}

impl Catalogue {
    pub fn page(
        &mut self,
        db: &Library,
        scorer: &mut Scorer,
        text: &str,
        unused: bool,
        offset: usize,
        exclude: Option<&str>,
    ) -> Result<Value> {
        let version = db.data_version()?;
        if self.version != Some(version) {
            self.tags = db.tags()?;
            self.aliases = db.aliases()?;
            self.version = Some(version);
        }
        let pattern = Pattern::new(
            text.trim(),
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        ensure!(pattern.atoms.len() <= 16, "Use at most 16 search terms");
        let key = crate::store::lookup(text.trim());
        let mut matches: Vec<_> = self
            .tags
            .iter()
            .enumerate()
            .filter(|(_, (name, count))| (!unused || *count == 0) && exclude != Some(name.as_str()))
            .filter_map(|(i, (name, _))| {
                best_label(&self.aliases, name, &key, |v| scorer.score(&pattern, v))
                    .map(|(s, alias)| (std::cmp::Reverse(s), i, alias))
            })
            .collect();
        matches.sort_unstable();
        let offset = offset.min(matches.len().saturating_sub(1) / 50 * 50);
        let rows: Vec<_> = matches
            .iter()
            .skip(offset)
            .take(50)
            .map(|(_, i,alias)| {
                let (name, count) = &self.tags[*i];
                json!({"id":name,"name":name,"aliases":alias.as_slice(),"count":count,"nameRuns":scorer.runs(&pattern,name)})
            })
            .collect();
        Ok(json!({"version":version,"rows":rows,"total":matches.len(),"offset":offset}))
    }
}
