//! Hot bucket with small repeated edits and four reconnecting replicas.
use automerge::{
    ActorId, AutoCommit, ChangeHash, ObjId, ObjType, ROOT, ReadDoc, transaction::Transactable,
};
use serde_json::{Value, json};
use std::{env, fs, path::PathBuf, time::Instant};

const ITEMS: usize = 100000 / 64;
const DAYS: usize = 180;
const BATCHES: [usize; 3] = [1, 5, 20];

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn peak_kib() -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|s| s.starts_with("VmHWM:")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn edit(index: usize) -> (String, &'static str) {
    let h = index / 2;
    let item = h % ITEMS;
    let tag = (7 * item + 100 + h / ITEMS) % 1000;
    let value = if index.is_multiple_of(2) { "1" } else { "0" };
    (format!("i{item}:t{tag}:h{h}"), value)
}

struct Peer {
    doc: AutoCommit,
    links: ObjId,
}

impl Peer {
    fn seed() -> Self {
        let mut doc = AutoCommit::new().with_actor(ActorId::from([1; 16]));
        let items = doc.put_object(ROOT, "items", ObjType::Map).unwrap();
        let links = doc.put_object(ROOT, "links", ObjType::Map).unwrap();
        for i in 0..ITEMS {
            doc.put(&items, format!("i{i}"), "file").unwrap();
        }
        for i in 0..ITEMS {
            for slot in 0..5 {
                let tag = (7 * i + slot) % 1000;
                doc.put(&links, format!("i{i}:t{tag}"), "1").unwrap();
            }
        }
        doc.commit().unwrap();
        Self { doc, links }
    }

    fn load(data: &[u8], actor: u8) -> Self {
        let doc = AutoCommit::load(data)
            .unwrap()
            .with_actor(ActorId::from([actor; 16]));
        let links = doc.get(ROOT, "links").unwrap().unwrap().1;
        Self { doc, links }
    }

    fn check(&self, key: &str, value: &str) {
        assert_eq!(
            self.doc.get(&self.links, key).unwrap().unwrap().0.as_str(),
            Some(value)
        );
    }

    fn verify(&self, count: usize) {
        self.check("i0:t0", "1");
        assert_eq!(self.doc.length(&self.links), 5 * ITEMS + count / 2);
        for j in (1..count).step_by(2) {
            self.check(&edit(j).0, "0");
        }
    }

    fn snapshot(&mut self, day: usize, count: usize) -> Value {
        let start = Instant::now();
        let image = self.doc.save();
        let save_ms = ms(start);
        let start = Instant::now();
        let peer = Self::load(&image, 3);
        peer.check("i0:t0", "1");
        if count > 0 {
            peer.check(&edit(count - 1).0, "0");
        }
        let load_ms = ms(start);
        json!({"day":day,"bytes":image.len(),"save_ms":save_ms,"load_ms":load_ms})
    }

    fn transfer(
        &mut self,
        receiver: &mut Self,
        heads: &[ChangeHash],
        count: usize,
    ) -> (Value, Vec<u8>) {
        let (key, value) = edit(count - 1);
        let start = Instant::now();
        let delta = self.doc.save_after(heads);
        let export_ms = ms(start);
        assert!(!delta.is_empty());
        let start = Instant::now();
        receiver.doc.load_incremental(&delta).unwrap();
        receiver.check(&key, value);
        let apply_ms = ms(start);
        assert_eq!(self.doc.get_heads(), receiver.doc.get_heads());
        (
            json!({"bytes":delta.len(),"export_ms":export_ms,"apply_ms":apply_ms}),
            delta,
        )
    }
}

fn main() {
    let args: Vec<_> = env::args_os().collect();
    assert_eq!(args.len(), 2);
    let dir = PathBuf::from(&args[1]);
    assert!(dir.is_absolute() && dir.read_dir().unwrap().next().is_none());
    let mut a = Peer::seed();
    let mut b = Peer::load(&a.doc.save(), 2);
    let mut offline = Vec::new();
    let mut snapshots = Vec::new();
    let mut batches = Vec::new();
    let mut reconnect = Vec::new();
    let mut count = 0;
    for day in 0..=DAYS {
        if day > 0 {
            for offset in 0..3 {
                let edits = BATCHES[(day - 1 + offset) % 3];
                let heads = a.doc.get_heads();
                let start = Instant::now();
                for j in count..count + edits {
                    let (key, value) = edit(j);
                    a.doc.put(&a.links, key, value).unwrap();
                }
                a.doc.commit().unwrap();
                let edit_ms = ms(start);
                count += edits;
                let (mut sample, _) = a.transfer(&mut b, &heads, count);
                sample["day"] = day.into();
                sample["edits"] = edits.into();
                sample["edit_ms"] = edit_ms.into();
                batches.push(sample);
            }
        }
        if matches!(day, 0 | 1 | 7 | 30 | 90 | 180) {
            snapshots.push(a.snapshot(day, count));
        }
        if matches!(day, 0 | 90 | 150 | 173) {
            let mut peer = Peer::load(&b.doc.save(), 4 + offline.len() as u8);
            let heads = a.doc.get_heads();
            assert_eq!(peer.doc.get_heads(), heads);
            offline.push((DAYS - day, heads, peer));
        }
    }
    assert_eq!(count, 4680);
    a.verify(count);
    b.verify(count);
    for (lag, heads, mut peer) in offline.into_iter().rev() {
        let (mut sample, delta) = a.transfer(&mut peer, &heads, count);
        peer.verify(count);
        peer.doc.load_incremental(&delta).unwrap();
        assert_eq!(peer.doc.get_heads(), a.doc.get_heads());
        peer.verify(count);
        sample["lag"] = lag.into();
        reconnect.push(sample);
    }
    println!(
        "{}",
        json!({"batches":batches,"snapshots":snapshots,"reconnect":reconnect,"verified":true,"peak_kib":peak_kib()})
    );
}
