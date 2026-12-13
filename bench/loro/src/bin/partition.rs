use loro::{ExportMode, LoroDoc, LoroMap, LoroValue, ValueOrContainer};
use serde_json::json;
use std::time::Instant;

fn timed<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let start = Instant::now();
    let result = f();
    (result, start.elapsed().as_secs_f64() * 1000.)
}

fn memory_kib(field: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|s| s.strip_prefix(field))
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

use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

struct Layout {
    dir: PathBuf,
    size: usize,
    parts: usize,
}

struct Image {
    path: PathBuf,
    catalogue: bool,
    bucket: Option<usize>,
    items: Range<usize>,
}

impl Layout {
    fn images(&self, k: usize) -> impl Iterator<Item = Image> + '_ {
        let offset = usize::from(self.parts > 1);
        let width = self.size / self.parts;
        (0..k + offset).map(move |index| {
            let bucket = index.checked_sub(offset);
            let items = bucket.map_or(0..0, |b| {
                let end = if b + 1 == self.parts {
                    self.size
                } else {
                    (b + 1) * width
                };
                (b * width)..end
            });
            Image {
                path: self.dir.join(format!("loro-{index}.snapshot")),
                catalogue: index == 0,
                bucket,
                items,
            }
        })
    }

    fn seed(&self) {
        let (bytes, seed_ms) = timed(|| {
            let mut total = 0;
            for image in self.images(self.parts) {
                let a = Peer::new(LoroDoc::new(), 1);
                for i in image.items.clone() {
                    a.items.insert(&format!("i{i}"), "file").unwrap();
                }
                if image.catalogue {
                    for t in 0..1000 {
                        a.tags.insert(&format!("t{t}"), format!("tag-{t}")).unwrap();
                    }
                }
                for i in image.items {
                    for slot in 0..5 {
                        a.links.insert(&link(i, slot), "1").unwrap();
                    }
                }
                a.doc.commit();
                let bytes = a.doc.export(ExportMode::Snapshot).unwrap();
                total += bytes.len();
                fs::write(image.path, bytes).unwrap();
            }
            total
        });
        println!(
            "{}",
            json!({"seed_ms":seed_ms,"snapshot_bytes":bytes,"provision_ms":0})
        );
    }

    fn opening(&self) -> (f64, u64, Vec<f64>) {
        let start = Instant::now();
        let mut images = self.images(1);
        let cat = images.next().unwrap();
        let a = Peer::load(&cat.path, 1);
        let first = images.next().map(|img| Peer::load(&img.path, 1));
        let bucket = first.as_ref().unwrap_or(&a);
        assert_eq!(scalar(&a.tags, "t0"), "tag-0");
        assert_eq!(scalar(&bucket.items, "i0"), "file");
        assert_eq!(scalar(&bucket.links, "i0:t0"), "1");
        let open_ms = start.elapsed().as_secs_f64() * 1000.;
        let rss = memory_kib("VmRSS:");
        drop(first);
        let b = Peer::load(&cat.path, 2);
        let warm = (0..21)
            .map(|j| {
                let value = format!("warm-{j}");
                let base = a.doc.oplog_vv();
                let (_, ms) = timed(|| {
                    a.tags.insert("t998", value.as_str()).unwrap();
                    a.doc.commit();
                    let bytes = a.doc.export(ExportMode::updates(&base)).unwrap();
                    b.apply(&bytes);
                    assert_eq!(scalar(&b.tags, "t998"), value);
                });
                ms
            })
            .collect();
        (open_ms, rss, warm)
    }

    fn probe(&self, k: usize) {
        let (open_ms, rss, warm) = self.opening();
        let mut load = 0.;
        let mut edit = 0.;
        let mut exchange = 0.;
        let mut delta_bytes = 0;
        let mut winner = String::new();
        let mut both_names = false;
        let mut images = 0;
        let mut new_links = 0;
        let start = Instant::now();
        for img in self.images(k) {
            images += 1;
            let ((a, b), ms) = timed(|| (Peer::load(&img.path, 1), Peer::load(&img.path, 2)));
            load += ms;
            let base = a.doc.oplog_vv();
            assert_eq!(base, b.doc.oplog_vv());
            let (_, ms) = timed(|| {
                a.edit(&img, k, 'a');
                b.edit(&img, k, 'b');
            });
            edit += ms;
            let ((da, db), ms) = timed(|| {
                let da = a.doc.export(ExportMode::updates(&base)).unwrap();
                let db = b.doc.export(ExportMode::updates(&base)).unwrap();
                a.apply(&db);
                b.apply(&da);
                if img.catalogue {
                    winner = scalar(&a.tags, "t0");
                    assert_eq!(scalar(&b.tags, "t0"), winner);
                } else {
                    let d = img.bucket.unwrap();
                    assert_eq!(scalar(&a.links, &img.token(d, k, 'b')), "1");
                    assert_eq!(scalar(&b.links, &img.token(d, k, 'a')), "1");
                }
                (da, db)
            });
            exchange += ms;
            delta_bytes += da.len() + db.len();
            let merged = a.doc.oplog_vv();
            assert_ne!(merged, base);
            for replay in [false, true] {
                if replay {
                    a.apply(&db);
                    b.apply(&da);
                }
                for peer in [&a, &b] {
                    assert_eq!(peer.doc.oplog_vv(), merged);
                    peer.verify(&img, k, &winner);
                }
            }
            if img.catalogue {
                let mut names = Vec::new();
                a.tags.for_each(|key, v| {
                    if key == "t0"
                        && let ValueOrContainer::Value(LoroValue::String(s)) = v
                    {
                        names.push(s.to_string());
                    }
                });
                assert!(names.contains(&winner));
                both_names = ["home", "renovation"]
                    .iter()
                    .all(|name| names.iter().any(|n| n == name));
            }
            new_links += 2 * img.days(k).count();
        }
        let sync_ms = start.elapsed().as_secs_f64() * 1000.;
        assert_eq!(new_links, 180);
        assert!(delta_bytes > 0);
        println!(
            "{}",
            json!({
                "peak_kib":memory_kib("VmHWM:"),"open_ms":open_ms,"rss_kib":rss,"warm_ms":warm,"sync_ms":sync_ms,
                "load_ms":load,"edit_ms":edit,"exchange_ms":exchange,"delta_bytes":delta_bytes,
                "images":images,"converged":true,"replay_ok":true,"both_names":both_names,"winner":winner
            })
        );
    }
}

impl Image {
    fn days(&self, k: usize) -> impl Iterator<Item = usize> {
        (self.bucket.unwrap_or(90)..90).step_by(k)
    }

    fn token(&self, d: usize, k: usize, side: char) -> String {
        format!("i{}:t{}:{side}", self.items.start + d / k, 900 + d)
    }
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

    fn load(path: &Path, actor: u64) -> Self {
        Self::new(
            LoroDoc::from_snapshot(&fs::read(path).unwrap()).unwrap(),
            actor,
        )
    }

    fn edit(&self, img: &Image, k: usize, side: char) {
        if img.catalogue {
            self.tags
                .insert("t0", if side == 'a' { "home" } else { "renovation" })
                .unwrap();
        }
        if img.bucket == Some(0) {
            self.links.insert("i0:t0", "0").unwrap();
            if side == 'b' {
                self.links.insert("i0:t0:b", "1").unwrap();
            }
        }
        for d in img.days(k) {
            self.links.insert(&img.token(d, k, side), "1").unwrap();
        }
        self.doc.commit();
    }

    fn apply(&self, delta: &[u8]) {
        let status = self.doc.import(delta).unwrap();
        assert!(status.pending.is_none());
        self.doc.commit();
    }

    fn verify(&self, img: &Image, k: usize, winner: &str) {
        if img.catalogue {
            assert!(matches!(winner, "home" | "renovation"));
            assert_eq!(scalar(&self.tags, "t0"), winner);
        }
        if img.bucket == Some(0) {
            assert_eq!(scalar(&self.links, "i0:t0"), "0");
            assert_eq!(scalar(&self.links, "i0:t0:b"), "1");
        }
        for d in img.days(k) {
            for side in ['a', 'b'] {
                assert_eq!(scalar(&self.links, &img.token(d, k, side)), "1");
            }
        }
        assert_eq!(
            self.links.len(),
            5 * img.items.len() + 2 * img.days(k).count() + usize::from(img.bucket == Some(0))
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let layout = Layout {
        dir: PathBuf::from(&args[4]),
        size: args[2].parse().unwrap(),
        parts: args[3].parse().unwrap(),
    };
    assert!(matches!(layout.parts, 1 | 4 | 16 | 64));
    match args[1].as_str() {
        "seed" => layout.seed(),
        "probe" => {
            let k = args[5].parse().unwrap();
            assert!(
                (1..=layout.parts).contains(&k)
                    && layout.size / layout.parts >= 90usize.div_ceil(k)
            );
            layout.probe(k);
        }
        _ => panic!("expected seed or probe"),
    }
}
