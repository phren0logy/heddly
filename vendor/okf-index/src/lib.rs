//! Read-only OKF metadata discovery over caller-selected notes. No I/O or clock.
use caseless::Caseless;
use chrono::{DateTime, NaiveDate};
use std::collections::{BTreeMap, BTreeSet};
use unicode_normalization::UnicodeNormalization;
use yaml_rust2::{
    Yaml as Value, YamlLoader,
    parser::{Event, Parser},
};

pub fn fold(s: &str) -> String {
    s.nfd().default_case_fold().nfc().collect()
}

fn matches(key: &str, query: &str, exact: bool) -> bool {
    key == query || (!exact && key.strip_prefix(query).is_some_and(|s| s.starts_with('/')))
}

/// With exact=false, work also selects work/design.
pub fn tag_matches(tag: &str, query: &str, exact: bool) -> bool {
    matches(&fold(tag), &fold(query), exact)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metadata {
    pub kind: String,
    pub title: Option<String>,
    pub tags: Vec<String>,
    pub status: String,
    pub explicit_status: bool,
    pub stale_after: Option<String>,
    pub stale: bool,
    pub malformed_date: bool,
    pub description: Option<String>,
    pub resource: Option<String>,
    pub superseded_by: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    Unclosed,
    InvalidYaml,
    NotMapping,
    TooLarge,
    InvalidUtf8,
}
impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unclosed => "front matter has no closing line (still uploading?)",
            Self::InvalidYaml => "front matter is not valid YAML",
            Self::NotMapping => "front matter is not a mapping",
            Self::TooLarge => "front matter exceeds 256 KiB",
            Self::InvalidUtf8 => "front matter is not UTF-8",
        })
    }
}
impl std::error::Error for ParseError {}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::String(s) | Value::Real(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Integer(n) => Some(n.to_string()),
        Value::Boolean(b) => Some(b.to_string()),
        _ => None,
    }
}
fn unique(tags: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    tags.into_iter()
        .filter(|s| !s.is_empty() && seen.insert(fold(s)))
        .collect()
}

fn deadline(s: &str) -> Option<(i64, u32)> {
    if s.len() == 10 {
        let t = NaiveDate::parse_from_str(s, "%Y-%m-%d")
            .ok()?
            .and_hms_opt(0, 0, 0)?;
        return Some((t.and_utc().timestamp(), 0));
    }
    let t = DateTime::parse_from_rfc3339(s).ok()?;
    Some((t.timestamp(), t.timestamp_subsec_nanos()))
}

/// Supply a complete file or a prefix ending on a line boundary. A host truncating
/// mid-line should omit the partial last line. Only frontmatter is decoded.
/// Non-concepts return None. Malformed metadata is never treated as stable.
pub fn parse(filename: &str, prefix: &[u8], now_unix: i64) -> Result<Option<Metadata>, ParseError> {
    let name = filename.rsplit(['/', '\\']).next().unwrap_or("");
    if matches!(name, "index.md" | "log.md") {
        return Ok(None);
    }
    let raw = prefix.strip_prefix(b"\xef\xbb\xbf").unwrap_or(prefix);
    let Some(body) = raw
        .strip_prefix(b"---\n")
        .or_else(|| raw.strip_prefix(b"---\r\n"))
    else {
        return if raw == b"---" {
            Err(ParseError::Unclosed)
        } else {
            Ok(None)
        };
    };
    let mut len = 0;
    for line in body.split_inclusive(|&b| b == b'\n') {
        if matches!(line, b"---\n" | b"---\r\n" | b"---") {
            break;
        }
        len += line.len();
        if len > 256 * 1024 {
            return Err(ParseError::TooLarge);
        }
    }
    if len == body.len() {
        return Err(ParseError::Unclosed);
    }
    let yaml = std::str::from_utf8(&body[..len]).map_err(|_| ParseError::InvalidUtf8)?;
    // The YAML loader clones aliases. Bound depth before recursive loading
    // and accept aliases only for scalars, within a shared byte budget.
    let mut parser = Parser::new_from_str(yaml);
    let mut depth = 0;
    let mut anchors = BTreeMap::new();
    let mut remaining = 256 * 1024usize;
    loop {
        match parser.next_token().map_err(|_| ParseError::InvalidYaml)?.0 {
            Event::StreamEnd => break,
            Event::MappingStart(..) | Event::SequenceStart(..) => {
                depth += 1;
                if depth > 64 {
                    return Err(ParseError::TooLarge);
                }
            }
            Event::MappingEnd | Event::SequenceEnd => depth -= 1,
            Event::Scalar(s, _, id, _) if id != 0 => {
                anchors.insert(id, s.len());
            }
            Event::Alias(id) => {
                let size = anchors.get(&id).ok_or(ParseError::InvalidYaml)?;
                remaining = remaining.checked_sub(*size).ok_or(ParseError::TooLarge)?;
            }
            _ => {}
        }
    }
    let docs = YamlLoader::load_from_str(yaml).map_err(|_| ParseError::InvalidYaml)?;
    let v = match docs.as_slice() {
        [] => return Ok(None),
        [doc] => doc,
        _ => return Err(ParseError::InvalidYaml),
    };
    if v.is_null() {
        return Ok(None);
    }
    if v.as_hash().is_none() {
        return Err(ParseError::NotMapping);
    }
    let Some(kind) = scalar(&v["type"]) else {
        return Ok(None);
    };
    let tags = &v["tags"];
    let tags = unique(
        tags.as_vec()
            .map(Vec::as_slice)
            .unwrap_or(std::slice::from_ref(tags))
            .iter()
            .filter_map(scalar),
    );
    let status = scalar(&v["status"]);
    let stale_after = scalar(&v["stale_after"]);
    let date = stale_after.as_deref().and_then(deadline);
    Ok(Some(Metadata {
        kind,
        title: scalar(&v["title"]),
        tags,
        explicit_status: status.is_some(),
        status: status.unwrap_or_else(|| "stable".into()),
        malformed_date: stale_after.is_some() && date.is_none(),
        stale: stale_after.is_some() && date.is_none_or(|d| (now_unix, 0) >= d),
        stale_after,
        description: scalar(&v["description"]),
        resource: scalar(&v["resource"]),
        superseded_by: scalar(&v["superseded_by"]),
    }))
}

struct Row {
    name: String,
    title: String,
    tags: Vec<(String, String)>,
}

/// One disposable snapshot per authorized collection. IDs are opaque and case sensitive.
#[derive(Default)]
pub struct Index(BTreeMap<String, Row>);
impl Index {
    /// Replace any prior row for this exact ID.
    pub fn insert(&mut self, id: &str, title: &str, tags: &[String]) {
        let tags = unique(tags.iter().cloned())
            .into_iter()
            .map(|s| (fold(&s), s))
            .collect();
        self.0.insert(
            id.to_owned(),
            Row {
                name: fold(id),
                title: fold(title),
                tags,
            },
        );
    }
    pub fn remove(&mut self, id: &str) -> bool {
        self.0.remove(id).is_some()
    }
    /// One count per note. First spelling by lexical ID, sorted by folded tag.
    pub fn tags(&self) -> Vec<(&str, usize)> {
        let mut counts = BTreeMap::new();
        for row in self.0.values() {
            for (k, v) in &row.tags {
                counts.entry(k).or_insert((v.as_str(), 0)).1 += 1;
            }
        }
        counts.into_values().collect()
    }
    /// Substring in ID, title or tag, AND all requested tags. Lexical ID order.
    pub fn search(&self, text: &str, tags: &[String], exact: bool) -> Vec<&str> {
        self.find(text, tags, exact, true)
    }
    /// As search, but only ID and title participate in free text matching.
    pub fn search_names(&self, text: &str, tags: &[String], exact: bool) -> Vec<&str> {
        self.find(text, tags, exact, false)
    }
    fn find(&self, text: &str, tags: &[String], exact: bool, include_tags: bool) -> Vec<&str> {
        let q = fold(text);
        let keys: Vec<_> = tags.iter().map(|s| fold(s)).collect();
        self.0
            .iter()
            .filter(|(_, r)| {
                (r.name.contains(&q)
                    || r.title.contains(&q)
                    || include_tags && r.tags.iter().any(|(k, _)| k.contains(&q)))
                    && keys
                        .iter()
                        .all(|key| r.tags.iter().any(|(k, _)| matches(k, key, exact)))
            })
            .map(|(id, _)| id.as_str())
            .collect()
    }
}
