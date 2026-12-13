use loro::{ExportMode, LoroDoc, LoroMap, LoroValue, ValueOrContainer};
use serde_json::json;
use std::{fs, path::Path, time::Instant};

const WIDTH: usize = 100_000 / 64;
const DAYS: usize = 90;

fn name(side: &str) -> &'static str {
    match side {
        "a" => "home",
        "b" => "renovation",
        _ => panic!("unknown side"),
    }
}

fn token(i: usize, side: &str) -> String {
    format!("i{i}:t900:{side}")
}

fn restore(bytes: &[u8], side: &str) -> LoroDoc {
    let doc = LoroDoc::from_snapshot(bytes).unwrap();
    doc.set_peer_id(if side == "a" { 2 } else { 3 }).unwrap();
    doc
}

fn seed(image: usize) -> Vec<u8> {
    let doc = LoroDoc::new();
    doc.set_peer_id(1).unwrap();
    if image == 0 {
        let tags = doc.get_map("tags");
        for t in 0..1000 {
            tags.insert(&format!("t{t}"), format!("tag-{t}")).unwrap();
        }
    } else {
        let items = doc.get_map("items");
        let links = doc.get_map("links");
        let first = (image - 1) * WIDTH;
        for i in first..first + WIDTH {
            items.insert(&format!("i{i}"), "file").unwrap();
        }
        for i in first..first + WIDTH {
            for slot in 0..5 {
                links
                    .insert(&format!("i{i}:t{}", (7 * i + slot) % 1000), "1")
                    .unwrap();
            }
        }
    }
    doc.commit();
    doc.export(ExportMode::Snapshot).unwrap()
}

fn prepare(dir: &Path) {
    for image in 0..3 {
        let common = seed(image);
        for side in ["a", "b"] {
            let doc = restore(&common, side);
            let base = doc.oplog_vv();
            if image == 0 {
                doc.get_map("tags").insert("t0", name(side)).unwrap();
                doc.commit();
            } else {
                let links = doc.get_map("links");
                if image == 1 {
                    if side == "a" {
                        links.insert("i0:t0", "0").unwrap();
                    } else {
                        links.insert("i0:t0:b", "1").unwrap();
                    }
                }
                for day in 0..DAYS {
                    links
                        .insert(&token((image - 1) * WIDTH + day, side), "1")
                        .unwrap();
                    doc.commit();
                }
            }
            fs::write(
                dir.join(format!("{side}1.{image}")),
                doc.export(ExportMode::updates(&base)).unwrap(),
            )
            .unwrap();
            if image != 0 {
                let sent = doc.oplog_vv();
                doc.get_map("links")
                    .insert(&token((image - 1) * WIDTH + DAYS, side), "1")
                    .unwrap();
                doc.commit();
                fs::write(
                    dir.join(format!("{side}2.{image}")),
                    doc.export(ExportMode::updates(&sent)).unwrap(),
                )
                .unwrap();
            }
            fs::write(
                dir.join(format!("{side}0.{image}")),
                doc.export(ExportMode::Snapshot).unwrap(),
            )
            .unwrap();
        }
    }
    println!("{}", json!({"ok":true}));
}

fn load(dir: &Path, side: &str, image: usize) -> LoroDoc {
    restore(&fs::read(dir.join(format!("input.{image}"))).unwrap(), side)
}

fn merge(dir: &Path, side: &str, stage: usize) {
    assert!((1..=5).contains(&stage));
    let remote = if side == "a" { "b" } else { "a" };
    let start = Instant::now();
    for image in 0..3 {
        let doc = load(dir, side, image);
        let base = doc.oplog_vv();
        let apply = |prefix: &str| {
            let bytes = fs::read(dir.join(format!("{prefix}.{image}"))).unwrap();
            assert!(doc.import(&bytes).unwrap().pending.is_none());
            doc.commit();
        };
        if matches!(stage, 1 | 3) {
            apply(&format!("{remote}1"));
        }
        if matches!(stage, 2 | 3) && image != 0 {
            apply(&format!("{remote}2"));
        }
        if stage == 3 {
            assert_eq!(base, doc.oplog_vv());
        }
        if stage == 4 && image < 2 {
            if image == 0 {
                doc.get_map("tags").insert("t0", "resolved").unwrap();
            } else {
                doc.get_map("links").insert("i0:t0:b", "0").unwrap();
            }
            doc.commit();
            fs::write(
                dir.join(format!("r.{image}")),
                doc.export(ExportMode::updates(&base)).unwrap(),
            )
            .unwrap();
        }
        if stage == 5 && image < 2 {
            apply("r");
        }
        fs::write(
            dir.join(format!("output.{image}")),
            doc.export(ExportMode::Snapshot).unwrap(),
        )
        .unwrap();
    }
    let ms = start.elapsed().as_secs_f64() * 1000.;
    println!("{}", json!({"ok":true,"merge_ms":ms}));
}

fn scalar(map: &LoroMap, key: &str) -> String {
    match map.get(key) {
        Some(ValueOrContainer::Value(LoroValue::String(s))) => s.to_string(),
        _ => panic!("missing {key}"),
    }
}

fn verify(dir: &Path, side: &str, stage: usize) {
    let catalogue = load(dir, side, 0);
    let tags = catalogue.get_map("tags");
    assert_eq!(tags.len(), 1000);
    assert_eq!(catalogue.get_map("links").len(), 0);
    let winner = scalar(&tags, "t0");
    match stage {
        0 => assert_eq!(winner, name(side)),
        1..=3 => assert!(matches!(winner.as_str(), "home" | "renovation")),
        _ => assert_eq!(winner, "resolved"),
    }
    let mut names = Vec::new();
    tags.for_each(|key, value| {
        if key == "t0"
            && let ValueOrContainer::Value(LoroValue::String(s)) = value
        {
            names.push(s.to_string());
        }
    });
    assert!(names.contains(&winner));
    let both_names = ["home", "renovation"]
        .iter()
        .all(|n| names.iter().any(|s| s == n));
    let mut active = std::collections::BTreeMap::new();
    for image in 1..=2 {
        let doc = load(dir, side, image);
        let first = (image - 1) * WIDTH;
        let items = doc.get_map("items");
        assert_eq!(items.len(), WIDTH);
        assert_eq!(scalar(&items, &format!("i{}", first + WIDTH - 1)), "file");
        let links = doc.get_map("links");
        let mut count = WIDTH * 5;
        if image == 1 {
            assert_eq!(scalar(&links, "i1:t7"), "1");
            assert_eq!(
                scalar(&links, "i0:t0"),
                if stage == 0 && side == "b" { "1" } else { "0" }
            );
            if stage == 0 && side == "a" {
                assert!(links.get("i0:t0:b").is_none());
            } else {
                assert_eq!(
                    scalar(&links, "i0:t0:b"),
                    if stage >= 4 { "0" } else { "1" }
                );
                count += 1;
            }
        }
        for writer in ["a", "b"] {
            for day in 0..=DAYS {
                let k = token(first + day, writer);
                if writer == side || stage >= 2 || (stage == 1 && day < DAYS) {
                    assert_eq!(scalar(&links, &k), "1");
                    count += 1;
                } else {
                    assert!(links.get(&k).is_none());
                }
            }
        }
        assert_eq!(links.len(), count);
        links.for_each(|key, value| {
            let ValueOrContainer::Value(LoroValue::String(s)) = value else {
                panic!("non-string link {key}");
            };
            match s.as_str() {
                "1" => assert!(active.insert(key.to_string(), image).is_none()),
                "0" => assert!(matches!(key, "i0:t0" | "i0:t0:b")),
                _ => panic!("invalid token {key}"),
            }
        });
    }
    println!(
        "{}",
        json!({"ok":true,"winner":winner,"both_names":both_names,"links":active})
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
    let stage = args[4].parse().unwrap();
    assert!(matches!((side, stage), ("a", 0..=4) | ("b", 0..=3 | 5)));
    match args[1].as_str() {
        "merge" => merge(dir, side, stage),
        "verify" => verify(dir, side, stage),
        _ => panic!("unknown command"),
    }
}
