//! Standalone Automerge adapter for bench/durable.md.
use automerge::{ActorId, AutoCommit, ObjId, ObjType, ROOT, ReadDoc, transaction::Transactable};
use serde_json::json;
use std::{fs, path::Path, time::Instant};

const WIDTH: usize = 1562;

fn seed(image: usize) -> Vec<u8> {
    let mut doc = AutoCommit::new().with_actor(ActorId::from([1; 16]));
    let items = doc.put_object(ROOT, "items", ObjType::Map).unwrap();
    let tags = doc.put_object(ROOT, "tags", ObjType::Map).unwrap();
    let links = doc.put_object(ROOT, "links", ObjType::Map).unwrap();
    if image == 0 {
        for t in 0..1000 {
            doc.put(&tags, format!("t{t}"), format!("tag-{t}")).unwrap();
        }
    } else {
        let range = (image - 1) * WIDTH..image * WIDTH;
        for i in range.clone() {
            doc.put(&items, format!("i{i}"), "file").unwrap();
        }
        for i in range {
            for slot in 0..5 {
                let tag = (7 * i + slot) % 1000;
                doc.put(&links, format!("i{i}:t{tag}"), "1").unwrap();
            }
        }
    }
    doc.commit().unwrap();
    doc.save()
}

fn load(bytes: &[u8], side: &str) -> AutoCommit {
    let actor = if side == "a" { 2 } else { 3 };
    AutoCommit::load(bytes)
        .unwrap()
        .with_actor(ActorId::from([actor; 16]))
}

fn map(doc: &AutoCommit, key: &str) -> ObjId {
    doc.get(ROOT, key).unwrap().unwrap().1
}

fn token(image: usize, day: usize, side: &str) -> String {
    let i = WIDTH * (image - 1) + day;
    format!("i{i}:t900:{side}")
}

fn prepare(dir: &Path) {
    for image in 0..3 {
        let bytes = seed(image);
        for side in ["a", "b"] {
            let mut doc = load(&bytes, side);
            let base = doc.get_heads();
            let links = map(&doc, "links");
            if image == 0 {
                let tags = map(&doc, "tags");
                doc.put(&tags, "t0", if side == "a" { "home" } else { "renovation" })
                    .unwrap();
                doc.commit().unwrap();
            } else {
                if image == 1 {
                    if side == "a" {
                        doc.put(&links, "i0:t0", "0").unwrap();
                    } else {
                        doc.put(&links, "i0:t0:b", "1").unwrap();
                    }
                }
                for day in 0..90 {
                    doc.put(&links, token(image, day, side), "1").unwrap();
                    doc.commit().unwrap();
                }
            }
            fs::write(dir.join(format!("{side}1.{image}")), doc.save_after(&base)).unwrap();
            if image > 0 {
                let sent = doc.get_heads();
                doc.put(&links, token(image, 90, side), "1").unwrap();
                doc.commit().unwrap();
                fs::write(dir.join(format!("{side}2.{image}")), doc.save_after(&sent)).unwrap();
            }
            fs::write(dir.join(format!("{side}0.{image}")), doc.save()).unwrap();
        }
    }
    println!("{}", json!({"ok":true}));
}

fn input(dir: &Path, image: usize, side: &str) -> AutoCommit {
    load(&fs::read(dir.join(format!("input.{image}"))).unwrap(), side)
}

fn merge(dir: &Path, side: &str, stage: u8) {
    let other = if side == "a" { "b" } else { "a" };
    let start = Instant::now();
    for image in 0..3 {
        let mut doc = input(dir, image, side);
        let heads = doc.get_heads();
        if stage <= 3 {
            for round in 1..=2 {
                if (stage == round || stage == 3) && (round == 1 || image > 0) {
                    let bytes = fs::read(dir.join(format!("{other}{round}.{image}"))).unwrap();
                    doc.load_incremental(&bytes).unwrap();
                }
            }
            if stage == 3 {
                assert_eq!(doc.get_heads(), heads);
            }
        } else if image < 2 {
            let path = dir.join(format!("r.{image}"));
            if stage == 4 {
                let (key, prop, value) = if image == 0 {
                    ("tags", "t0", "resolved")
                } else {
                    ("links", "i0:t0:b", "0")
                };
                let obj = map(&doc, key);
                doc.put(&obj, prop, value).unwrap();
                doc.commit().unwrap();
                fs::write(path, doc.save_after(&heads)).unwrap();
            } else {
                doc.load_incremental(&fs::read(path).unwrap()).unwrap();
            }
        }
        fs::write(dir.join(format!("output.{image}")), doc.save()).unwrap();
    }
    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
    println!("{}", json!({"ok":true,"merge_ms":elapsed}));
}

fn verify(dir: &Path, side: &str, stage: u8) {
    let catalogue = input(dir, 0, side);
    let tags = map(&catalogue, "tags");
    assert_eq!(catalogue.length(&tags), 1000);
    let values = catalogue.get_all(&tags, "t0").unwrap();
    let mut names: Vec<_> = values.iter().map(|(v, _)| v.as_str().unwrap()).collect();
    names.sort_unstable();
    match stage {
        0 => assert_eq!(names, [if side == "a" { "home" } else { "renovation" }]),
        1..=3 => assert_eq!(names, ["home", "renovation"]),
        _ => assert_eq!(names, ["resolved"]),
    }
    let visible = catalogue.get(&tags, "t0").unwrap().unwrap();
    let winner = visible.0.as_str().unwrap();
    assert!(names.contains(&winner));
    let mut active = std::collections::BTreeMap::new();
    for image in 1..3 {
        let doc = input(dir, image, side);
        let links = map(&doc, "links");
        let items = map(&doc, "items");
        assert_eq!(doc.length(&items), WIDTH);
        let last = doc
            .get(&items, format!("i{}", image * WIDTH - 1))
            .unwrap()
            .unwrap();
        assert_eq!(last.0.as_str(), Some("file"));
        let check = |key: &str, expected: Option<&str>| {
            let value = doc.get(&links, key).unwrap();
            assert_eq!(
                value.as_ref().map(|(v, _)| v.as_str().unwrap()),
                expected,
                "{key}"
            );
        };
        let mut count = 5 * WIDTH;
        if image == 1 {
            check("i1:t7", Some("1"));
            check(
                "i0:t0",
                Some(if stage == 0 && side == "b" { "1" } else { "0" }),
            );
            let extra = match stage {
                0 if side == "a" => None,
                4..=5 => Some("0"),
                _ => Some("1"),
            };
            check("i0:t0:b", extra);
            count += usize::from(extra.is_some());
        }
        for writer in ["a", "b"] {
            for d in 0..=90 {
                let present = writer == side || stage >= 2 || (stage == 1 && d < 90);
                check(&token(image, d, writer), present.then_some("1"));
                count += usize::from(present);
            }
        }
        assert_eq!(doc.length(&links), count);
        for entry in doc.map_range(&links, ..) {
            assert!(!entry.conflict);
            match automerge::Value::from(entry.value).as_str() {
                Some("1") => assert!(active.insert(entry.key.into_owned(), image).is_none()),
                Some("0") => {
                    assert!(image == 1 && matches!(entry.key.as_ref(), "i0:t0" | "i0:t0:b"))
                }
                _ => panic!("invalid assignment"),
            }
        }
    }
    println!(
        "{}",
        json!({"ok":true,"winner":winner,"both_names":names.len()==2,"links":active})
    );
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let dir = Path::new(&args[2]);
    assert!(dir.is_absolute() && dir.is_dir());
    if args[1] == "prepare" {
        assert_eq!(args.len(), 3);
        return prepare(dir);
    }
    assert_eq!(args.len(), 5);
    let side = args[3].as_str();
    let stage: u8 = args[4].parse().unwrap();
    assert!(matches!(side, "a" | "b") && stage <= 5);
    assert!(stage != 4 || side == "a");
    assert!(stage != 5 || side == "b");
    match args[1].as_str() {
        "merge" if stage > 0 => merge(dir, side, stage),
        "verify" => verify(dir, side, stage),
        _ => panic!("expected prepare, merge or verify"),
    }
}
