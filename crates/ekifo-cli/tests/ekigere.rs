//! Complete exports from the Ekigere field recorder, as its writer makes them.

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use common::*;
use ekifo_core::{At, Lens, ValueAxis};
use serde_json::Value;

const SOURCE_ID: &str = "src:ekigere-made-up";
/// The samples are dated 2030, and this is after all of them.
const THEN_US: i64 = 1_898_100_000_000_000;

fn sample(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/ekigere")
        .join(format!("{name}.ndjson"))
}

fn take(dir: &Path, name: &str, extra: &[&str]) -> Value {
    let file = sample(name);
    let args = ["ingest", "--source", SOURCE_ID, file.to_str().unwrap()];
    json(dir, &[&args[..], extra].concat())
}

fn held_back(dir: &Path, name: &str) -> String {
    let file = sample(name);
    let before = event_count(dir);
    let why = refusal(
        dir,
        &["ingest", "--source", SOURCE_ID, file.to_str().unwrap()],
    );
    assert_eq!(event_count(dir), before);
    why
}

/// The entity ID Ekigere gave one of its records, as a sample states it.
fn entity(record: &str) -> String {
    structure("1-first", &format!("entity/{record}"))["entity_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn records(name: &str) -> Vec<Value> {
    let lines = fs::read_to_string(sample(name)).unwrap();
    lines
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn structure(name: &str, key: &str) -> Value {
    let found = records(name).into_iter().find(|r| r["record_key"] == key);
    found.unwrap()["payload"]["structure"].clone()
}

fn value(dir: &Path, entity_id: &str, property: &str, lens: Lens) -> ValueAxis {
    let store = store(dir);
    let at = At {
        valid_at_us: THEN_US,
        known_at_seq: store.world().head(),
        evaluated_at_us: THEN_US,
    };
    let view = store.world().view(at);
    view.resolve(entity_id, property, lens).resolution.value
}

fn known_in(dir: &Path, record: &str, property: &str, lens: Lens) -> bool {
    value(dir, &entity(record), property, lens) != ValueAxis::Unknown
}

/// `(subject, object)` of every relation of one predicate that holds in a lens.
fn links(dir: &Path, predicate: &str, lens: Lens) -> BTreeSet<(String, String)> {
    let store = store(dir);
    let at = At {
        valid_at_us: THEN_US,
        known_at_seq: store.world().head(),
        evaluated_at_us: THEN_US,
    };
    let view = store.world().view(at);
    view.edges(lens)
        .into_keys()
        .filter(|(_, held, _)| *held == predicate)
        .map(|(subject, _, object)| (subject.to_owned(), object.to_owned()))
        .collect()
}

fn pair(subject: &str, object: &str) -> BTreeSet<(String, String)> {
    BTreeSet::from([(entity(subject), entity(object))])
}

fn wall(dir: &Path, which: &str) -> ValueAxis {
    let key = records("1-first")
        .into_iter()
        .map(|r| r["record_key"].as_str().unwrap().to_owned())
        .find(|key| key.starts_with("measurement.") && key.ends_with(which))
        .unwrap();
    let property = key.split('/').next().unwrap();
    value(dir, &entity("kraal"), property, Lens::Current)
}

fn metres(axis: &ValueAxis) -> Option<f64> {
    match axis {
        ValueAxis::Known { value, .. } => value["metres"].as_f64(),
        _ => None,
    }
}

#[test]
fn planned_layouts_stay_apart_from_what_exists() {
    let dir = empty_world();
    let here = dir.path();
    take(here, "1-first", &[]);

    assert!(known_in(here, "kraal", "geo.outline", Lens::Current));
    for layout in ["new-a", "new-b"] {
        assert!(!known_in(here, layout, "geo.outline", Lens::Current));
        assert!(!known_in(here, layout, "geo.area", Lens::Current));
        assert!(known_in(here, layout, "geo.outline", Lens::Intended));
        assert!(known_in(here, layout, "geo.area", Lens::Intended));
        // That somebody plans it is a fact about now.
        assert!(known_in(here, layout, "place.status", Lens::Current));
    }
    assert_eq!(
        links(here, "contains", Lens::Current),
        pair("kraal", "gate")
    );
}

#[test]
fn the_same_records_sent_twice_change_nothing() {
    let dir = empty_world();
    let here = dir.path();
    take(here, "1-first", &[]);
    let events = event_count(here);

    let again = take(here, "2-again", &[]);
    assert_eq!(event_count(here), events);
    assert_eq!(again["absence"], "applied");
    take(here, "1-first", &[]);
    assert_eq!(event_count(here), events);
}

#[test]
fn a_move_a_removal_and_a_late_export() {
    let dir = empty_world();
    let here = dir.path();
    take(here, "1-first", &[]);
    assert_eq!(metres(&wall(here, "long")), Some(12.0));

    take(here, "3-moved", &[]);
    assert_eq!(metres(&wall(here, "long")), Some(12.4));
    assert!(links(here, "contains", Lens::Current).is_empty());
    assert_eq!(
        links(here, "contains", Lens::Intended),
        pair("new-a", "gate")
    );

    assert_eq!(
        held_back(here, "2-again"),
        "error: refused: stale_snapshot\n"
    );

    assert_eq!(
        held_back(here, "4-withdrawn"),
        "error: refused: smaller_snapshot_needs_review\n"
    );
    assert_eq!(metres(&wall(here, "short")), Some(8.0));
    take(here, "4-withdrawn", &["--allow-smaller"]);
    assert_eq!(wall(here, "short"), ValueAxis::Unknown);
    assert_eq!(metres(&wall(here, "long")), Some(12.4));
}

#[test]
fn a_layout_that_gets_built_moves_to_what_exists_under_the_same_id() {
    let dir = empty_world();
    let here = dir.path();
    take(here, "1-first", &[]);
    take(here, "3-moved", &[]);
    take(here, "4-withdrawn", &["--allow-smaller"]);
    take(here, "5-built", &[]);

    assert!(known_in(here, "new-a", "geo.outline", Lens::Current));
    assert!(!known_in(here, "new-a", "geo.outline", Lens::Intended));
    assert!(!known_in(here, "new-b", "geo.outline", Lens::Current));
    assert_eq!(
        links(here, "contains", Lens::Current),
        pair("new-a", "gate")
    );
    assert!(links(here, "contains", Lens::Intended).is_empty());

    for name in ["1-first", "2-again", "3-moved", "4-withdrawn", "5-built"] {
        for record in ["kraal", "new-a", "new-b", "gate", "p"] {
            let key = format!("entity/{record}");
            assert_eq!(structure(name, &key)["entity_id"], entity(record).as_str());
        }
    }
}
