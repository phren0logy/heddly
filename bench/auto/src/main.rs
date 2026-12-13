use automerge::{ActorId, AutoCommit, ObjId, ObjType, ROOT, ReadDoc, transaction::Transactable};
use serde_json::json;
use std::time::Instant;

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn rss_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|s| s.starts_with("VmRSS:")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn restore(snapshot: &[u8], writer: u8) -> AutoCommit {
    AutoCommit::load(snapshot)
        .unwrap()
        .with_actor(ActorId::from([writer; 16]))
}

fn read(doc: &AutoCommit, map: &ObjId, key: &str) -> String {
    doc.get(map, key)
        .unwrap()
        .unwrap()
        .0
        .as_str()
        .unwrap()
        .to_owned()
}

fn edit(doc: &mut AutoCommit, tags: &ObjId, links: &ObjId, side: &str) {
    doc.put(tags, "t0", if side == "a" { "home" } else { "renovation" })
        .unwrap();
    doc.put(links, "i0:t0", "0").unwrap();
    if side == "b" {
        doc.put(links, "i0:t0:b", "1").unwrap();
    }
    for d in 0..90 {
        doc.put(links, format!("i{d}:t{}:{side}", 900 + d), "1")
            .unwrap();
    }
    doc.commit().unwrap();
}

fn main() {
    let n = std::env::args().nth(1).unwrap().parse::<usize>().unwrap();
    assert!(n >= 90);
    let mut a = AutoCommit::new().with_actor(ActorId::from([1; 16]));
    let items = a.put_object(ROOT, "items", ObjType::Map).unwrap();
    let tags = a.put_object(ROOT, "tags", ObjType::Map).unwrap();
    let links = a.put_object(ROOT, "links", ObjType::Map).unwrap();
    a.commit().unwrap();

    let start = Instant::now();
    for i in 0..n {
        a.put(&items, format!("i{i}"), "file").unwrap();
    }
    for t in 0..1000 {
        a.put(&tags, format!("t{t}"), format!("tag-{t}")).unwrap();
    }
    for i in 0..n {
        for s in 0..5 {
            let t = (7 * i + s) % 1000;
            a.put(&links, format!("i{i}:t{t}"), "1").unwrap();
        }
    }
    a.commit().unwrap();
    let seed_ms = ms(start);

    let start = Instant::now();
    for j in 0..10_000 {
        let i = (j * 7919) % n;
        let key = format!("i{i}:t{}", (7 * i) % 1000);
        assert_eq!(
            a.get(&links, key.as_str()).unwrap().unwrap().0.as_str(),
            Some("1")
        );
    }
    let lookup_ms = ms(start);

    let start = Instant::now();
    let snapshot = a.save();
    let snapshot_ms = ms(start);
    let rss = rss_kib();

    let start = Instant::now();
    let mut b = restore(&snapshot, 2);
    let load_ms = ms(start);
    assert_eq!(read(&b, &tags, "t0"), "tag-0");
    assert_eq!(read(&b, &links, "i0:t0"), "1");
    let base = a.get_heads();
    assert_eq!(base, b.get_heads());

    let start = Instant::now();
    edit(&mut a, &tags, &links, "a");
    edit(&mut b, &tags, &links, "b");
    let edit_ms = ms(start);

    let start = Instant::now();
    let delta_a = a.save_after(&base);
    let delta_b = b.save_after(&base);
    let export_ms = ms(start);
    let start = Instant::now();
    a.load_incremental(&delta_b).unwrap();
    b.load_incremental(&delta_a).unwrap();
    let winner = read(&a, &tags, "t0");
    let other = read(&b, &tags, "t0");
    let merge_ms = ms(start);
    assert_eq!(winner, other);
    assert!(matches!(winner.as_str(), "home" | "renovation"));

    let check = |doc: &AutoCommit| {
        assert_eq!(read(doc, &tags, "t0"), winner);
        assert_eq!(read(doc, &links, "i0:t0"), "0");
        assert_eq!(read(doc, &links, "i0:t0:b"), "1");
        for side in ["a", "b"] {
            for d in 0..90 {
                assert_eq!(read(doc, &links, &format!("i{d}:t{}:{side}", 900 + d)), "1");
            }
        }
        assert_eq!(read(doc, &links, "i1:t7"), "1");
        assert_eq!(read(doc, &items, &format!("i{}", n - 1)), "file");
        assert_eq!(read(doc, &tags, "t999"), "tag-999");
        assert_eq!(doc.length(&links), 5 * n + 181);
    };
    check(&a);
    check(&b);
    let heads = a.get_heads();
    assert_eq!(b.get_heads(), heads);
    let start = Instant::now();
    a.load_incremental(&delta_b).unwrap();
    b.load_incremental(&delta_a).unwrap();
    let duplicate_ms = ms(start);

    let mut c = restore(&snapshot, 3);
    c.load_incremental(&delta_b).unwrap();
    c.load_incremental(&delta_a).unwrap();
    check(&c);
    assert_eq!(c.get_heads(), heads);
    c.load_incremental(&delta_b).unwrap();
    for peer in [&mut a, &mut b, &mut c] {
        check(peer);
        assert_eq!(peer.get_heads(), heads);
    }
    let candidates = a.get_all(&tags, "t0").unwrap();
    let mut names: Vec<_> = candidates
        .iter()
        .map(|(v, _)| v.as_str().unwrap())
        .collect();
    names.sort_unstable();
    let both_names = names == ["home", "renovation"];
    // Simulate a previously accepted checkpoint with B's later batch withheld.
    let start = Instant::now();
    let mut rebuilt = restore(&snapshot, 4);
    rebuilt.load_incremental(&delta_a).unwrap();
    let rebuild_ms = ms(start);
    assert_eq!(read(&rebuilt, &tags, "t0"), "home");
    assert_eq!(read(&rebuilt, &links, "i0:t0"), "0");
    assert_eq!(read(&rebuilt, &links, "i0:t900:a"), "1");
    assert!(rebuilt.get(&links, "i0:t0:b").unwrap().is_none());
    assert!(rebuilt.get(&links, "i0:t900:b").unwrap().is_none());
    // C has observed both offline branches. Only its subsequent edit is sent.
    c.put(&tags, "t999", "trusted-C").unwrap();
    c.commit().unwrap();
    assert_eq!(read(&c, &tags, "t999"), "trusted-C");
    let delta_c = c.save_after(&heads);
    let dependent_visible = rebuilt.load_incremental(&delta_c).is_ok()
        && read(&rebuilt, &tags, "t999") == "trusted-C"
        && rebuilt.get(&links, "i0:t0:b").unwrap().is_none();
    let mut warm_ms = Vec::new();
    let mut warm_bytes = Vec::new();
    for j in 0..21 {
        let value = format!("warm-{j}");
        let base = a.get_heads();
        let start = Instant::now();
        a.put(&tags, "t998", value.as_str()).unwrap();
        a.commit().unwrap();
        let delta = a.save_after(&base);
        b.load_incremental(&delta).unwrap();
        assert_eq!(read(&b, &tags, "t998"), value);
        warm_ms.push(start.elapsed().as_secs_f64() * 1000.);
        warm_bytes.push(delta.len());
    }
    println!(
        "{}",
        json!({
            "warm_ms":warm_ms, "warm_bytes":warm_bytes,
            "seed_ms":seed_ms, "lookup_ms":lookup_ms, "snapshot_ms":snapshot_ms,
            "snapshot_bytes":snapshot.len(), "rss_kib":rss, "load_ms":load_ms,
            "edit_ms":edit_ms, "export_ms":export_ms, "delta_bytes":delta_a.len()+delta_b.len(),
            "merge_ms":merge_ms,"duplicate_ms":duplicate_ms,"winner":winner,
            "dependent_visible":dependent_visible, "rebuild_ms":rebuild_ms, "excluded_ok":true, "both_names":both_names,"converged":true,"replay_ok":true
        })
    );
}
