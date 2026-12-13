use loro::{ExportMode, LoroDoc, LoroMap, LoroValue, ValueOrContainer};
use serde_json::json;
use std::{path::Path, time::Instant};

const ITEMS: usize = 100_000 / 64;
const DAYS: usize = 180;
const TOKENS: usize = DAYS * 13;

fn timed<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let start = Instant::now();
    let result = f();
    (result, start.elapsed().as_secs_f64() * 1000.)
}

fn token(h: usize) -> String {
    let i = h % ITEMS;
    let t = (7 * i + 100 + h / ITEMS) % 1000;
    format!("i{i}:t{t}:h{h}")
}

fn value(j: usize) -> &'static str {
    if j.is_multiple_of(2) { "1" } else { "0" }
}

struct Peer {
    doc: LoroDoc,
    links: LoroMap,
}

impl Peer {
    fn new(doc: LoroDoc, actor: u64) -> Self {
        doc.set_peer_id(actor).unwrap();
        let links = doc.get_map("links");
        Self { doc, links }
    }

    fn seeded() -> Self {
        let a = Self::new(LoroDoc::new(), 1);
        let items = a.doc.get_map("items");
        for i in 0..ITEMS {
            items.insert(&format!("i{i}"), "file").unwrap();
        }
        for i in 0..ITEMS {
            for slot in 0..5 {
                let tag = (7 * i + slot) % 1000;
                a.links.insert(&format!("i{i}:t{tag}"), "1").unwrap();
            }
        }
        a.doc.commit();
        a
    }

    fn copy(&self, actor: u64) -> Self {
        let bytes = self.doc.export(ExportMode::Snapshot).unwrap();
        let peer = Self::new(LoroDoc::from_snapshot(&bytes).unwrap(), actor);
        assert_eq!(self.doc.oplog_vv(), peer.doc.oplog_vv());
        peer
    }

    fn edit(&self, start: usize, end: usize) {
        for j in start..end {
            self.links.insert(&token(j / 2), value(j)).unwrap();
        }
        self.doc.commit();
    }

    fn check(&self, key: &str, expected: &str) {
        match self.links.get(key) {
            Some(ValueOrContainer::Value(LoroValue::String(s))) => assert_eq!(s.as_str(), expected),
            _ => panic!("missing string {key}"),
        }
    }

    fn apply(&self, delta: &[u8], last: usize) {
        assert!(self.doc.import(delta).unwrap().pending.is_none());
        self.doc.commit();
        self.check(&token(last / 2), value(last));
    }

    fn verify(&self) {
        self.check("i0:t0", "1");
        assert_eq!(self.links.len(), 5 * ITEMS + TOKENS);
        for h in 0..TOKENS {
            self.check(&token(h), "0");
        }
    }
}

fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    assert_eq!(args.len(), 2);
    let dir = Path::new(&args[1]);
    assert!(dir.is_absolute() && dir.read_dir().unwrap().next().is_none());
    let a = Peer::seeded();
    // Bootstrap from updates so the timed day-zero snapshot is the first export of its kind.
    let b = Peer::new(LoroDoc::new(), 2);
    let status = b
        .doc
        .import(&a.doc.export(ExportMode::all_updates()).unwrap())
        .unwrap();
    assert!(status.pending.is_none());
    b.doc.commit();
    assert_eq!(a.doc.oplog_vv(), b.doc.oplog_vv());
    b.check("i0:t0", "1");
    let mut offline = Vec::new();
    let mut batches = Vec::new();
    let mut snapshots = Vec::new();
    let mut reconnect = Vec::new();
    let mut next = 0;
    for day in 0..=DAYS {
        if day > 0 {
            let mut sizes = [1, 5, 20];
            sizes.rotate_left((day - 1) % 3);
            for edits in sizes {
                let base = a.doc.oplog_vv();
                let (_, edit_ms) = timed(|| a.edit(next, next + edits));
                next += edits;
                let (delta, export_ms) =
                    timed(|| a.doc.export(ExportMode::updates(&base)).unwrap());
                let (_, apply_ms) = timed(|| b.apply(&delta, next - 1));
                assert_eq!(a.doc.oplog_vv(), b.doc.oplog_vv());
                batches.push(json!({"day":day,"edits":edits,"edit_ms":edit_ms,"export_ms":export_ms,"apply_ms":apply_ms,"bytes":delta.len()}));
            }
        }
        if matches!(day, 0 | 1 | 7 | 30 | 90 | 180) {
            let (bytes, save_ms) = timed(|| a.doc.export(ExportMode::Snapshot).unwrap());
            let (loaded, load_ms) = timed(|| {
                let p = Peer::new(LoroDoc::from_snapshot(&bytes).unwrap(), 1000 + day as u64);
                p.check("i0:t0", "1");
                if next > 0 {
                    p.check(&token(next / 2 - 1), "0");
                }
                p
            });
            assert_eq!(a.doc.oplog_vv(), loaded.doc.oplog_vv());
            snapshots
                .push(json!({"day":day,"save_ms":save_ms,"load_ms":load_ms,"bytes":bytes.len()}));
        }
        if matches!(day, 0 | 90 | 150 | 173) {
            offline.push((DAYS - day, b.copy(3 + day as u64), a.doc.oplog_vv()));
        }
    }
    assert_eq!(next, 2 * TOKENS);
    a.verify();
    b.verify();
    for (lag, p, base) in offline.into_iter().rev() {
        assert_eq!(base, p.doc.oplog_vv());
        let (delta, export_ms) = timed(|| a.doc.export(ExportMode::updates(&base)).unwrap());
        let (_, apply_ms) = timed(|| p.apply(&delta, next - 1));
        p.verify();
        p.apply(&delta, next - 1);
        p.verify();
        assert_eq!(a.doc.oplog_vv(), p.doc.oplog_vv());
        reconnect
            .push(json!({"lag":lag,"bytes":delta.len(),"export_ms":export_ms,"apply_ms":apply_ms}));
    }
    let peak: u64 = std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|s| s.strip_prefix("VmHWM:"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    println!(
        "{}",
        json!({"batches":batches,"snapshots":snapshots,"reconnect":reconnect,"verified":true,"peak_kib":peak})
    );
}
