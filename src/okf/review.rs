//! What a reader should know about each note before trusting it: lifecycle,
//! overdue review dates, conflicting copies and replacement chains. This only
//! reports. It never resolves, retires or rewrites anything.
use super::Concept;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

/// One note with the facts a reader needs to judge it.
#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    #[serde(flatten)]
    pub concept: Concept,
    /// `draft`, `stable`, `deprecated`, or the raw value when it is something
    /// else (which OKF 5.4 says is not stable).
    pub lifecycle: String,
    /// Short labels for review: `pending-review` (a draft), `unknown-status`,
    /// `overdue`, `stale-after-malformed`, `incomplete`, `conflict-copy`,
    /// `has-conflict-copies`, `replacement-pending-review` (the chain ends
    /// at a draft), and the broken-chain labels `replacement-missing`,
    /// `replacement-circular`, `replacement-outside`,
    /// `replacement-not-current`, `replacement-external`.
    pub labels: Vec<&'static str>,
    /// Where `superseded_by` finally leads, when it resolves to a stable
    /// note or to a draft awaiting review.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
    /// In a filtered search: the retired notes whose `superseded_by` chain
    /// led here (OKF 5.4).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<String>,
    /// For a conflict copy, the note it is a copy of. For an original, its copies.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
}

impl Entry {
    /// Ready for use (OKF 5.4 `stable`, also when `status` is absent).
    pub fn ready(&self) -> bool {
        self.lifecycle == "stable"
    }

    /// Current knowledge: stable, or a draft awaiting review. Deprecated
    /// notes and unknown statuses are not current.
    pub fn current(&self) -> bool {
        self.ready() || self.lifecycle == "draft"
    }
}

/// Seconds since the Unix epoch for an OKF timestamp (OKF 5): an RFC 3339
/// date-time with an offset, or a full date meaning the start of that day UTC.
pub fn timestamp(value: &str) -> Option<i64> {
    let v = value.trim();
    let b = v.as_bytes();
    let num = |s: &str| -> Option<i64> {
        s.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse().ok())?
    };
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (y, m, d) = (num(&v[0..4])?, num(&v[5..7])?, num(&v[8..10])?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days_in = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=12).contains(&m) || d < 1 || d > days_in[(m - 1) as usize] {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm).
    let (yy, mm) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    if v.len() == 10 {
        return Some(days * 86400);
    }
    if !matches!(b[10], b'T' | b't') || v.len() < 20 || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (h, mi, s) = (num(&v[11..13])?, num(&v[14..16])?, num(&v[17..19])?);
    if h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let mut rest = &v[19..];
    if let Some(frac) = rest.strip_prefix('.') {
        let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        rest = &frac[digits..];
    }
    let offset = match rest {
        "Z" | "z" => 0,
        _ if rest.len() == 6
            && matches!(rest.as_bytes()[0], b'+' | b'-')
            && rest.as_bytes()[3] == b':' =>
        {
            let (oh, om) = (num(&rest[1..3])?, num(&rest[4..6])?);
            if oh > 23 || om > 59 {
                return None;
            }
            let o = oh * 3600 + om * 60;
            if rest.starts_with('-') { -o } else { o }
        }
        _ => return None,
    };
    Some(days * 86400 + h * 3600 + mi * 60 + s.min(59) - offset)
}

/// If `path` names a sync tool's conflict copy, the path of the original.
/// Covers Syncthing, Dropbox and Nextcloud/ownCloud naming. Other tools'
/// duplicates are not guessed at.
pub fn conflict_original(path: &str) -> Option<String> {
    let (dir, name) = match path.rsplit_once('/') {
        Some((d, n)) => (Some(d), n),
        None => (None, path),
    };
    let stem = name.strip_suffix(".md")?;
    // Syncthing: name.sync-conflict-YYYYMMDD-HHMMSS-DEVICE.md
    let base = if let Some(i) = stem.find(".sync-conflict-") {
        let tail = &stem[i + ".sync-conflict-".len()..];
        let parts: Vec<&str> = tail.split('-').collect();
        (parts.len() == 3
            && parts[0].len() == 8
            && parts[1].len() == 6
            && parts[0]
                .bytes()
                .chain(parts[1].bytes())
                .all(|c| c.is_ascii_digit())
            && !parts[2].is_empty())
        .then(|| stem[..i].to_owned())?
    } else {
        // Dropbox: "name (Someone's conflicted copy 2026-12-19).md"
        // Nextcloud: "name (conflicted copy 2026-12-19 101010).md"
        let i = stem.find(" (")?;
        let tail = &stem[i..];
        (tail.ends_with(')') && tail.to_lowercase().contains("conflicted copy"))
            .then(|| stem[..i].to_owned())?
    };
    if base.is_empty() {
        return None;
    }
    Some(match dir {
        Some(d) => format!("{d}/{base}.md"),
        None => format!("{base}.md"),
    })
}

/// Resolve a path field (OKF 6) against the note at `from`. `None` means it
/// leaves the bundle. Fragments and percent-encoding are handled.
fn resolve(from: &str, value: &str, legacy: bool, exists: &dyn Fn(&str) -> bool) -> Resolved {
    let v = value.trim();
    let scheme = v.split_once(':').is_some_and(|(s, _)| {
        !s.is_empty()
            && s.chars().next().unwrap().is_ascii_alphabetic()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    });
    if scheme {
        return Resolved::External;
    }
    let v = v.split('#').next().unwrap_or("");
    let Some(v) = percent_decode(v) else {
        return Resolved::Missing;
    };
    let dir = from.rsplit_once('/').map_or("", |(d, _)| d);
    let join = |base: &str, rel: &str| -> Option<String> {
        let mut parts: Vec<&str> = if base.is_empty() {
            vec![]
        } else {
            base.split('/').collect()
        };
        for seg in rel.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    parts.pop()?;
                }
                s => parts.push(s),
            }
        }
        Some(parts.join("/"))
    };
    let (base, rel) = match v.strip_prefix('/') {
        Some(rel) => ("", rel),
        None => (dir, v.as_str()),
    };
    match join(base, rel) {
        Some(p) if exists(&p) => Resolved::Path(p),
        // OKF 6.2: bundles from 0.2 or earlier may mean root-relative.
        _ if legacy && !v.starts_with('/') => match join("", &v) {
            Some(p) if exists(&p) => Resolved::Path(p),
            Some(_) => Resolved::Missing,
            None => Resolved::Outside,
        },
        Some(_) => Resolved::Missing,
        None => Resolved::Outside,
    }
}

enum Resolved {
    Path(String),
    Missing,
    Outside,
    External,
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Label every note. `now` is Unix seconds; `version` is the bundle's
/// declared `okf_version`, if any.
pub fn annotate(concepts: Vec<Concept>, now: i64, version: Option<&str>) -> Vec<Entry> {
    let legacy = version.is_none_or(|v| {
        let mut it = v.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
        (it.next().unwrap_or(0), it.next().unwrap_or(0)) <= (0, 2)
    });
    let by_path: HashMap<String, Concept> = concepts
        .iter()
        .map(|c| (c.path.clone(), c.clone()))
        .collect();
    let mut copies: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in &concepts {
        if let Some(orig) = conflict_original(&c.path) {
            copies.entry(orig).or_default().push(c.path.clone());
        }
    }
    let exists = |p: &str| by_path.contains_key(p);
    let mut out = Vec::with_capacity(concepts.len());
    for c in concepts {
        let mut labels = vec![];
        let lifecycle = match c.status.as_deref() {
            None => "stable".to_owned(),
            Some(s) => s.to_owned(),
        };
        match lifecycle.as_str() {
            "stable" | "deprecated" => {}
            "draft" => labels.push("pending-review"),
            _ => labels.push("unknown-status"),
        }
        if let Some(stale) = &c.stale_after {
            match timestamp(stale) {
                Some(t) if now >= t => labels.push("overdue"),
                Some(_) => {}
                // OKF 5.5: never treat an unreadable date as fresh.
                None => labels.extend(["stale-after-malformed", "overdue"]),
            }
        }
        if c.problem.is_some() {
            labels.push("incomplete");
        }
        let mut conflicts = vec![];
        if let Some(orig) = conflict_original(&c.path) {
            labels.push("conflict-copy");
            conflicts.push(orig);
        }
        if let Some(list) = copies.get(&c.path) {
            labels.push("has-conflict-copies");
            conflicts.extend(list.iter().cloned());
        }
        let mut replacement = None;
        if lifecycle == "deprecated"
            && let Some(first) = &c.superseded_by
        {
            let mut seen = HashSet::from([c.path.clone()]);
            let mut at = c.path.clone();
            let mut value = first.clone();
            loop {
                match resolve(&at, &value, legacy, &exists) {
                    Resolved::External => {
                        labels.push("replacement-external");
                        break;
                    }
                    Resolved::Outside => {
                        labels.push("replacement-outside");
                        break;
                    }
                    Resolved::Missing => {
                        labels.push("replacement-missing");
                        break;
                    }
                    Resolved::Path(p) => {
                        if !seen.insert(p.clone()) {
                            labels.push("replacement-circular");
                            replacement = None;
                            break;
                        }
                        let next = &by_path[&p];
                        replacement = Some(p.clone());
                        match (next.status.as_deref(), &next.superseded_by) {
                            (Some("deprecated"), Some(v)) => {
                                at = p;
                                value = v.clone();
                            }
                            (None | Some("stable"), _) => break,
                            // A draft is the proposed replacement: pending
                            // review, not broken. Nothing approves it here.
                            (Some("draft"), _) => {
                                labels.push("replacement-pending-review");
                                break;
                            }
                            _ => {
                                labels.push("replacement-not-current");
                                break;
                            }
                        }
                    }
                }
            }
        }
        out.push(Entry {
            concept: c,
            lifecycle,
            labels,
            replacement,
            replaces: vec![],
            conflicts,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(path: &str, status: Option<&str>, sup: Option<&str>) -> Concept {
        Concept {
            path: path.into(),
            kind: "Note".into(),
            title: path.into(),
            description: None,
            resource: None,
            status: status.map(Into::into),
            stale_after: None,
            superseded_by: sup.map(Into::into),
            tags: vec![],
            problem: None,
        }
    }

    #[test]
    fn timestamps_follow_okf() {
        assert_eq!(timestamp("1970-01-01"), Some(0));
        assert_eq!(timestamp("2026-12-18T00:00:00Z"), Some(1_797_552_000));
        assert_eq!(timestamp("2026-12-18"), timestamp("2026-12-18T00:00:00Z"));
        assert_eq!(
            timestamp("2026-12-18T01:00:00+01:00"),
            timestamp("2026-12-18T00:00:00Z")
        );
        assert_eq!(
            timestamp("2026-12-18T00:00:00.250Z"),
            timestamp("2026-12-18T00:00:00Z")
        );
        assert_eq!(timestamp("2024-02-29"), Some(1_709_164_800));
        for bad in [
            "2026-12-18T00:00:00",
            "2023-02-29",
            "18/12/2026",
            "soon",
            "2026-13-01",
            "",
        ] {
            assert_eq!(timestamp(bad), None, "{bad}");
        }
    }

    #[test]
    fn conflict_copies_are_recognised_by_tool_naming() {
        assert_eq!(
            conflict_original("a/orchard.sync-conflict-20261219-101010-ABCDEFG.md").as_deref(),
            Some("a/orchard.md")
        );
        assert_eq!(
            conflict_original("plan (Sam's conflicted copy 2026-12-19).md").as_deref(),
            Some("plan.md")
        );
        assert_eq!(
            conflict_original("plan (conflicted copy 2026-12-19 101010).md").as_deref(),
            Some("plan.md")
        );
        for not in [
            "plan (draft).md",
            "plan 2.md",
            "x.sync-conflict-1-2-3.md",
            "orchard.md",
            "notes.txt",
        ] {
            assert_eq!(conflict_original(not), None, "{not}");
        }
    }

    #[test]
    fn lifecycle_overdue_conflicts_and_replacement_chains() {
        let now = timestamp("2026-12-19T12:00:00Z").unwrap();
        let mut trial = c("trial.md", Some("draft"), None);
        trial.stale_after = Some("2026-12-18T00:00:00Z".into());
        let mut later = c("later.md", None, None);
        later.stale_after = Some("2027-01-01".into());
        let mut bad = c("bad-date.md", None, None);
        bad.stale_after = Some("next week".into());
        let entries = annotate(
            vec![
                c("orchard.md", None, None),
                c("old.md", Some("deprecated"), Some("orchard.md")),
                c("older.md", Some("deprecated"), Some("old.md")),
                c("a/x.md", Some("deprecated"), Some("../a/y.md#top")),
                c("a/y.md", Some("deprecated"), Some("/a/x.md")),
                c("gone.md", Some("deprecated"), Some("missing.md")),
                c("up.md", Some("deprecated"), Some("../../etc/passwd.md")),
                c(
                    "web.md",
                    Some("deprecated"),
                    Some("https://example.test/new"),
                ),
                c("draftnext.md", Some("deprecated"), Some("trial.md")),
                c(
                    "orchard.sync-conflict-20261219-101010-ABCDEFG.md",
                    None,
                    None,
                ),
                c("encoded.md", Some("deprecated"), Some("my%20note.md")),
                c("my note.md", None, None),
                trial,
                later,
                bad,
                c("odd.md", Some("archived"), None),
                c("toodd.md", Some("deprecated"), Some("odd.md")),
            ],
            now,
            Some("0.3"),
        );
        let get = |p: &str| entries.iter().find(|e| e.concept.path == p).unwrap();
        assert_eq!(get("orchard.md").labels, ["has-conflict-copies"]);
        assert_eq!(
            get("orchard.md").conflicts,
            ["orchard.sync-conflict-20261219-101010-ABCDEFG.md"]
        );
        assert_eq!(
            get("orchard.sync-conflict-20261219-101010-ABCDEFG.md").conflicts,
            ["orchard.md"]
        );
        assert_eq!(get("old.md").replacement.as_deref(), Some("orchard.md"));
        assert_eq!(
            get("older.md").replacement.as_deref(),
            Some("orchard.md"),
            "chains are followed"
        );
        assert!(get("older.md").labels.is_empty());
        assert_eq!(get("a/x.md").labels, ["replacement-circular"]);
        assert_eq!(get("a/x.md").replacement, None);
        assert_eq!(get("gone.md").labels, ["replacement-missing"]);
        assert_eq!(get("up.md").labels, ["replacement-outside"]);
        assert_eq!(get("web.md").labels, ["replacement-external"]);
        // A chain ending at a draft is pending review, not broken; the
        // draft is named but nothing makes it current or ready.
        assert_eq!(get("draftnext.md").labels, ["replacement-pending-review"]);
        assert_eq!(get("draftnext.md").replacement.as_deref(), Some("trial.md"));
        // An unknown status at the end of a chain is still not current.
        assert_eq!(get("toodd.md").labels, ["replacement-not-current"]);
        assert_eq!(get("encoded.md").replacement.as_deref(), Some("my note.md"));
        assert_eq!(
            (
                get("trial.md").lifecycle.as_str(),
                get("trial.md").labels.as_slice()
            ),
            ("draft", ["pending-review", "overdue"].as_slice())
        );
        assert!(get("trial.md").current() && !get("trial.md").ready());
        assert!(get("orchard.md").ready() && get("orchard.md").current());
        assert!(
            !get("old.md").current(),
            "deprecated is history, not current"
        );
        assert!(get("later.md").labels.is_empty() && get("later.md").current());
        assert_eq!(
            get("bad-date.md").labels,
            ["stale-after-malformed", "overdue"]
        );
        assert!(!get("odd.md").current(), "unknown status is not stable");
        assert_eq!(
            (
                get("odd.md").lifecycle.as_str(),
                get("odd.md").labels.as_slice()
            ),
            ("archived", ["unknown-status"].as_slice()),
            "the raw value is kept"
        );
        // A 0.2 bundle may mean root-relative.
        let legacy = annotate(
            vec![
                c("orchard.md", None, None),
                c("d/old.md", Some("deprecated"), Some("orchard.md")),
            ],
            now,
            None,
        );
        assert_eq!(legacy[1].replacement.as_deref(), Some("orchard.md"));
        let strict = annotate(
            vec![
                c("orchard.md", None, None),
                c("d/old.md", Some("deprecated"), Some("orchard.md")),
            ],
            now,
            Some("0.3"),
        );
        assert_eq!(strict[1].labels, ["replacement-missing"]);
    }
}
