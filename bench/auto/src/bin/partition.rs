//! Automerge partition probe. See bench/partition.md for timing boundaries.
use automerge::{ActorId, AutoCommit, ObjId, ObjType, ROOT, ReadDoc, transaction::Transactable};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn memory_kib(field: &str) -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|s| s.starts_with(field)).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

struct Layout {
    n: usize,
    shards: usize,
    dir: PathBuf,
}

impl Layout {
    // Image 0 is always the catalogue. Only the unpartitioned case
    // combines it with bucket 0.
    fn bucket(&self, image: usize) -> Option<usize> {
        image.checked_sub(usize::from(self.shards > 1))
    }
    fn images(&self, touched: usize) -> usize {
        touched + usize::from(self.shards > 1)
    }
    fn path(&self, image: usize) -> PathBuf {
        self.dir.join(format!("{image}.am"))
    }
    fn seed(&self, image: usize) -> usize {
        let mut a = AutoCommit::new().with_actor(ActorId::from([1; 16]));
        let items = a.put_object(ROOT, "items", ObjType::Map).unwrap();
        let tags = a.put_object(ROOT, "tags", ObjType::Map).unwrap();
        let links = a.put_object(ROOT, "links", ObjType::Map).unwrap();
        if image == 0 {
            for t in 0..1000 {
                a.put(&tags, format!("t{t}"), format!("tag-{t}")).unwrap();
            }
        }
        if let Some(bucket) = self.bucket(image) {
            let width = self.n / self.shards;
            let start = bucket * width;
            let end = if bucket + 1 == self.shards {
                self.n
            } else {
                start + width
            };
            for i in start..end {
                a.put(&items, format!("i{i}"), "file").unwrap();
            }
            for i in start..end {
                for slot in 0..5 {
                    let tag = (7 * i + slot) % 1000;
                    a.put(&links, format!("i{i}:t{tag}"), "1").unwrap();
                }
            }
        }
        a.commit().unwrap();
        let snapshot = a.save();
        fs::write(self.path(image), &snapshot).unwrap();
        snapshot.len()
    }
}

struct Peer {
    doc: AutoCommit,
    tags: ObjId,
    items: ObjId,
    links: ObjId,
}

impl Peer {
    fn load(path: &Path, writer: u8) -> Self {
        let doc = AutoCommit::load(&fs::read(path).unwrap())
            .unwrap()
            .with_actor(ActorId::from([writer; 16]));
        let map = |name: &str| doc.get(ROOT, name).unwrap().unwrap().1;
        Self {
            tags: map("tags"),
            items: map("items"),
            links: map("links"),
            doc,
        }
    }
    fn read(&self, map: &ObjId, key: &str) -> String {
        self.doc
            .get(map, key)
            .unwrap()
            .unwrap()
            .0
            .as_str()
            .unwrap()
            .to_owned()
    }
    fn edit(&mut self, edits: &Edits, side: &str) {
        if edits.catalogue {
            self.doc
                .put(
                    &self.tags,
                    "t0",
                    if side == "a" { "home" } else { "renovation" },
                )
                .unwrap();
        }
        if edits.first_bucket {
            self.doc.put(&self.links, "i0:t0", "0").unwrap();
            if side == "b" {
                self.doc.put(&self.links, "i0:t0:b", "1").unwrap();
            }
        }
        for key in &edits.keys {
            self.doc
                .put(&self.links, format!("{key}:{side}"), "1")
                .unwrap();
        }
        self.doc.commit().unwrap();
    }
    fn readback(&self, edits: &Edits, remote: &str) -> String {
        if edits.catalogue {
            self.read(&self.tags, "t0")
        } else {
            self.read(&self.links, &format!("{}:{remote}", edits.keys[0]))
        }
    }
    fn verify(&self, edits: &Edits, winner: &str) {
        if edits.catalogue {
            assert_eq!(self.read(&self.tags, "t0"), winner);
        }
        if edits.first_bucket {
            assert_eq!(self.read(&self.links, "i0:t0"), "0");
            assert_eq!(self.read(&self.links, "i0:t0:b"), "1");
        }
        for key in &edits.keys {
            for side in ["a", "b"] {
                assert_eq!(self.read(&self.links, &format!("{key}:{side}")), "1");
            }
        }
    }
}

struct Edits {
    catalogue: bool,
    first_bucket: bool,
    keys: Vec<String>,
}

fn probe(layout: &Layout, touched: usize) {
    let start = Instant::now();
    let mut a = Peer::load(&layout.path(0), 1);
    let first = (layout.shards > 1).then(|| Peer::load(&layout.path(1), 1));
    let data = first.as_ref().unwrap_or(&a);
    assert_eq!(a.read(&a.tags, "t0"), "tag-0");
    assert_eq!(data.read(&data.links, "i0:t0"), "1");
    assert_eq!(data.read(&data.items, "i0"), "file");
    let open_ms = ms(start);
    let rss = memory_kib("VmRSS:");
    let mut b = Peer::load(&layout.path(0), 2);
    let mut warm_ms = Vec::new();
    for j in 0..21 {
        let value = format!("warm-{j}");
        let base = a.doc.get_heads();
        let start = Instant::now();
        a.doc.put(&a.tags, "t998", value.as_str()).unwrap();
        a.doc.commit().unwrap();
        let delta = a.doc.save_after(&base);
        b.doc.load_incremental(&delta).unwrap();
        assert_eq!(b.read(&b.tags, "t998"), value);
        warm_ms.push(ms(start));
    }
    drop((a, b, first));
    let mut load_ms = 0.;
    let mut edit_ms = 0.;
    let mut exchange_ms = 0.;
    let mut delta_bytes = 0;
    let mut winner = String::new();
    let mut both_names = false;
    let mut count = 0;
    let images = layout.images(touched);
    let start = Instant::now();
    for image in 0..images {
        let bucket = layout.bucket(image);
        let edits = Edits {
            catalogue: image == 0,
            first_bucket: bucket == Some(0),
            keys: (0..90)
                .filter(|d| Some(d % touched) == bucket)
                .map(|d| {
                    let item = (d % touched) * (layout.n / layout.shards) + d / touched;
                    format!("i{item}:t{}", 900 + d)
                })
                .collect(),
        };
        count += edits.keys.len();
        let timer = Instant::now();
        let mut a = Peer::load(&layout.path(image), 1);
        let mut b = Peer::load(&layout.path(image), 2);
        load_ms += ms(timer);
        let base = a.doc.get_heads();
        assert_eq!(base, b.doc.get_heads());
        let timer = Instant::now();
        a.edit(&edits, "a");
        b.edit(&edits, "b");
        edit_ms += ms(timer);
        let timer = Instant::now();
        let da = a.doc.save_after(&base);
        let db = b.doc.save_after(&base);
        a.doc.load_incremental(&db).unwrap();
        b.doc.load_incremental(&da).unwrap();
        let va = a.readback(&edits, "b");
        let vb = b.readback(&edits, "a");
        exchange_ms += ms(timer);
        assert_eq!(va, vb);
        assert!(!da.is_empty() && !db.is_empty());
        delta_bytes += da.len() + db.len();
        if edits.catalogue {
            winner = va;
            assert!(matches!(winner.as_str(), "home" | "renovation"));
        } else {
            assert_eq!(va, "1");
        }
        let heads = a.doc.get_heads();
        assert_eq!(heads, b.doc.get_heads());
        a.verify(&edits, &winner);
        b.verify(&edits, &winner);
        a.doc.load_incremental(&db).unwrap();
        b.doc.load_incremental(&da).unwrap();
        for peer in [&mut a, &mut b] {
            assert_eq!(peer.doc.get_heads(), heads);
            peer.verify(&edits, &winner);
        }
        if edits.catalogue {
            let values = a.doc.get_all(&a.tags, "t0").unwrap();
            let mut names: Vec<_> = values.iter().map(|(v, _)| v.as_str().unwrap()).collect();
            names.sort_unstable();
            both_names = names == ["home", "renovation"];
        }
    }
    let sync_ms = ms(start);
    assert_eq!(count, 90);
    println!(
        "{}",
        json!({
            "open_ms":open_ms,"rss_kib":rss,"peak_kib":memory_kib("VmHWM:"),"warm_ms":warm_ms,
            "sync_ms":sync_ms,"load_ms":load_ms,"edit_ms":edit_ms,
            "exchange_ms":exchange_ms,"delta_bytes":delta_bytes,
            "images":images,"converged":true,"replay_ok":true,
            "both_names":both_names,"winner":winner
        })
    );
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let layout = Layout {
        n: args[2].parse().unwrap(),
        shards: args[3].parse().unwrap(),
        dir: PathBuf::from(&args[4]),
    };
    assert!(matches!(layout.shards, 1 | 4 | 16 | 64));
    assert!(layout.n / layout.shards >= 90);
    match args[1].as_str() {
        "seed" => {
            let start = Instant::now();
            let bytes: usize = (0..layout.images(layout.shards))
                .map(|i| layout.seed(i))
                .sum();
            let seed_ms = ms(start);
            println!(
                "{}",
                json!({"seed_ms":seed_ms,"snapshot_bytes":bytes,"provision_ms":0})
            );
        }
        "probe" => {
            let touched = args[5].parse().unwrap();
            assert!((1..=layout.shards).contains(&touched));
            probe(&layout, touched);
        }
        _ => panic!("expected seed or probe"),
    }
}
