use loro::{ExportMode, LoroDoc, LoroMap, LoroValue, ValueOrContainer};
use serde_json::json;
use std::time::Instant;

fn timed<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let start = Instant::now();
    let result = f();
    (result, start.elapsed().as_secs_f64() * 1000.)
}

fn rss_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|s| s.strip_prefix("VmRSS:"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

fn scalar(map: &LoroMap, key: &str) -> String {
    match map.get(key) {
        Some(ValueOrContainer::Value(LoroValue::String(s))) => s.to_string(),
        _ => panic!("missing string {key}"),
    }
}

fn link(index: usize, slot: usize) -> String {
    format!("i{index}:t{}", (index * 7 + slot) % 1000)
}

fn offline(day: usize, actor: char) -> String {
    format!("i{day}:t{}:{actor}", 900 + day)
}

struct Peer {
    doc: LoroDoc,
    items: LoroMap,
    tags: LoroMap,
    links: LoroMap,
}

impl Peer {
    fn new(doc: LoroDoc, actor: u64) -> Self {
        doc.set_peer_id(actor).unwrap();
        Self {
            items: doc.get_map("items"),
            tags: doc.get_map("tags"),
            links: doc.get_map("links"),
            doc,
        }
    }

    fn load(image: &[u8], actor: u64) -> Self {
        let peer = Self::new(LoroDoc::from_snapshot(image).unwrap(), actor);
        assert_eq!(scalar(&peer.links, "i0:t0"), "1");
        assert_eq!(scalar(&peer.tags, "t0"), "tag-0");
        assert_eq!(scalar(&peer.items, "i0"), "file");
        peer
    }

    fn seed(&self, n: usize) {
        for i in 0..n {
            self.items.insert(&format!("i{i}"), "file").unwrap();
        }
        for t in 0..1000 {
            self.tags
                .insert(&format!("t{t}"), format!("tag-{t}"))
                .unwrap();
        }
        for i in 0..n {
            for s in 0..5 {
                self.links.insert(&link(i, s), "1").unwrap();
            }
        }
        self.doc.commit();
    }

    fn edit(&self, actor: char) {
        self.tags
            .insert("t0", if actor == 'b' { "renovation" } else { "home" })
            .unwrap();
        self.links.insert("i0:t0", "0").unwrap();
        if actor == 'b' {
            self.links.insert("i0:t0:b", "1").unwrap();
        }
        for d in 0..90 {
            self.links.insert(&offline(d, actor), "1").unwrap();
        }
        self.doc.commit();
    }

    fn apply(&self, delta: &[u8]) -> String {
        let status = self.doc.import(delta).unwrap();
        assert!(status.pending.is_none());
        self.doc.commit();
        scalar(&self.tags, "t0")
    }

    fn validate(&self, n: usize, winner: &str) {
        assert_eq!(scalar(&self.tags, "t0"), winner);
        assert_eq!(scalar(&self.links, "i0:t0"), "0");
        assert_eq!(scalar(&self.links, "i0:t0:b"), "1");
        for d in 0..90 {
            for actor in ['a', 'b'] {
                assert_eq!(scalar(&self.links, &offline(d, actor)), "1");
            }
        }
        assert_eq!(scalar(&self.links, "i1:t7"), "1");
        assert_eq!(scalar(&self.items, &format!("i{}", n - 1)), "file");
        assert_eq!(scalar(&self.tags, "t999"), "tag-999");
        assert_eq!(self.items.len(), n);
        assert_eq!(self.tags.len(), 1000);
        assert_eq!(self.links.len(), n * 5 + 181);
    }
}

fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .expect("expected N")
        .parse()
        .unwrap();
    assert!([1000, 10000, 100000].contains(&n));
    let a = Peer::new(LoroDoc::new(), 1);
    let (_, seed_ms) = timed(|| a.seed(n));
    let (_, lookup_ms) = timed(|| {
        for j in 0..10_000 {
            assert_eq!(scalar(&a.links, &link((j * 7919) % n, 0)), "1");
        }
    });
    let (image, snapshot_ms) = timed(|| a.doc.export(ExportMode::Snapshot).unwrap());
    let rss_kib = rss_kib();
    let (b, load_ms) = timed(|| Peer::load(&image, 2));
    let common = a.doc.oplog_vv();
    assert_eq!(b.doc.oplog_vv(), common);
    let (_, edit_ms) = timed(|| {
        a.edit('a');
        b.edit('b');
    });
    let ((da, db), export_ms) = timed(|| {
        (
            a.doc.export(ExportMode::updates(&common)).unwrap(),
            b.doc.export(ExportMode::updates(&common)).unwrap(),
        )
    });
    let ((wa, wb), merge_ms) = timed(|| (a.apply(&db), b.apply(&da)));
    assert!(matches!(wa.as_str(), "home" | "renovation"));
    assert_eq!(wa, wb);
    a.validate(n, &wa);
    b.validate(n, &wa);
    let merged = a.doc.oplog_vv();
    assert_eq!(merged, b.doc.oplog_vv());
    let (replay, duplicate_ms) = timed(|| (a.apply(&db), b.apply(&da)));
    assert_eq!(replay, (wa.clone(), wa.clone()));
    let c = Peer::load(&image, 3);
    c.apply(&db);
    assert_eq!(c.apply(&da), wa);
    assert_eq!(c.apply(&db), wa);
    for peer in [&a, &b, &c] {
        peer.validate(n, &wa);
        assert_eq!(peer.doc.oplog_vv(), merged);
    }
    // Only current native map entries count, never historical versions.
    let mut labels = Vec::new();
    a.tags.for_each(|key, value| {
        if key == "t0"
            && let ValueOrContainer::Value(LoroValue::String(name)) = value
        {
            labels.push(name.to_string());
        }
    });
    assert!(labels.contains(&wa));
    let both_names = ["home", "renovation"]
        .iter()
        .all(|label| labels.iter().any(|name| name == label));
    // Reconstruct from the base and A's isolated edits only.
    let ((rebuilt, retained), rebuild_ms) = timed(|| {
        let doc = Peer::load(&image, 4);
        let name = doc.apply(&da);
        (doc, name)
    });
    assert_eq!(retained, "home");
    assert_eq!(scalar(&rebuilt.links, "i0:t0"), "0");
    assert!(rebuilt.links.get("i0:t0:b").is_none());
    assert_eq!(scalar(&rebuilt.links, "i0:t900:a"), "1");
    assert!(rebuilt.links.get("i0:t900:b").is_none());
    // C saw B. Can C's unrelated edit apply when B is deliberately excluded?
    c.tags.insert("t999", "trusted-C").unwrap();
    c.doc.commit();
    assert_eq!(scalar(&c.tags, "t999"), "trusted-C");
    let third = c.doc.export(ExportMode::updates(&merged)).unwrap();
    let dependent_visible = match rebuilt.doc.import(&third) {
        Ok(status) => {
            status.pending.is_none()
                && scalar(&rebuilt.tags, "t999") == "trusted-C"
                && rebuilt.links.get("i0:t0:b").is_none()
        }
        Err(_) => false,
    };
    let mut warm_ms = Vec::new();
    let mut warm_bytes = Vec::new();
    for j in 0..21 {
        let value = format!("warm-{j}");
        let base = a.doc.oplog_vv();
        let start = Instant::now();
        a.tags.insert("t998", value.as_str()).unwrap();
        a.doc.commit();
        let delta = a.doc.export(ExportMode::updates(&base)).unwrap();
        let status = b.doc.import(&delta).unwrap();
        assert!(status.pending.is_none());
        b.doc.commit();
        assert_eq!(scalar(&b.tags, "t998"), value);
        warm_ms.push(start.elapsed().as_secs_f64() * 1000.);
        warm_bytes.push(delta.len());
    }
    println!(
        "{}",
        json!({
            "warm_ms":warm_ms, "warm_bytes":warm_bytes,
            "engine":"loro", "n":n, "seed_ms":seed_ms, "lookup_ms":lookup_ms,
            "snapshot_ms":snapshot_ms, "snapshot_bytes":image.len(), "rss_kib":rss_kib,
            "load_ms":load_ms, "edit_ms":edit_ms, "export_ms":export_ms,
            "delta_bytes":da.len()+db.len(), "merge_ms":merge_ms,
            "duplicate_ms":duplicate_ms, "winner":wa, "both_names":both_names,
            "converged":true, "replay_ok":true, "rebuild_ms":rebuild_ms, "excluded_ok":true, "dependent_visible":dependent_visible
        })
    );
}
