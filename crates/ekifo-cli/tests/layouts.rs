//! Room dimensions, two proposed layouts and the estimates worked out from the measurements.
//!
//! The room samples in `data/site-lab` are shared with other programs. The expected numbers here are
//! the ones fixed with them. Ekifo does not work out an area itself: a producer sends it as an
//! inferred value that names its inputs, and Ekifo says when those no longer stand.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{Value, json};

const ROOM: &str = "01900000-0000-7000-8000-000000000002";
const LAYOUT_A: &str = "01900000-0000-7000-8000-000000000003";
const LAYOUT_B: &str = "01900000-0000-7000-8000-000000000004";
/// The samples are dated 2030, so every question is asked about this time.
const THEN: &str = "1898500000000000";
const MEASURED_US: i64 = 1_898_000_000_000_000;

fn deliver(dir: &Path, sample: &str) {
    let file: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/site-lab")
        .join(sample);
    let file = file.to_str().unwrap();
    text(dir, &["ingest", "--source", "src:site-lab-fixture", file]);
}

fn first_visit() -> tempfile::TempDir {
    let dir = empty_world();
    deliver(dir.path(), "01-first-visit.ndjson");
    ingest(
        dir.path(),
        "source.ndjson",
        &batch("source", "partial", &setup(0)),
    );
    dir
}

/// A value another program sends: measured when `inputs` is empty, otherwise worked out from them.
fn claim(
    key: &str,
    rev: i64,
    (entity, property): (&str, &str),
    value: i64,
    inputs: &[&str],
) -> Value {
    let derived = !inputs.is_empty();
    let mut structure = json!({
        "entity_id": entity,
        "property": property,
        "unit": "mm",
        "assertion_id": format!("as:{key}-{rev}"),
        "epistemic_kind": if derived { "inferred" } else { "observed" },
        "quality": "good",
        "valid_from_us": MEASURED_US + rev,
        "derivation_inputs": inputs,
    });
    if derived {
        structure["derivation_rule"] = json!("length-times-width.v1");
    }
    line(
        "observation.recorded",
        key,
        rev,
        structure,
        json!({ "value": value }),
    )
}

fn send(dir: &Path, id: &str, records: &[Value]) {
    ingest(dir, &format!("{id}.ndjson"), &batch(id, "partial", records));
}

/// The command's arguments with the coordinates: then, and everything the journal holds.
fn then(dir: &Path, command: &[&str]) -> Vec<String> {
    let head = store(dir).world().head().to_string();
    let at = [
        "--valid-at",
        THEN,
        "--evaluated-at",
        THEN,
        "--known-at",
        &head,
    ];
    command.iter().chain(&at).map(|a| (*a).to_owned()).collect()
}

fn asked(dir: &Path, command: &[&str]) -> Value {
    let args = then(dir, command);
    json(dir, &args.iter().map(String::as_str).collect::<Vec<_>>())
}

fn evidence(dir: &Path, entity: &str, property: &str) -> Value {
    asked(dir, &["evidence", entity, property])["spine"].clone()
}

fn signals(dir: &Path, property: &str) -> Vec<String> {
    let radar = asked(dir, &["radar"]);
    let items = radar["items"].as_array().unwrap();
    items
        .iter()
        .filter(|item| item["property"] == property)
        .flat_map(|item| item["signals"].as_array().unwrap())
        .map(|signal| signal.as_str().unwrap().to_owned())
        .collect()
}

fn area(rev: i64, value: i64, inputs: &[&str]) -> Value {
    claim("area", rev, (LAYOUT_A, "layout.floor_area"), value, inputs)
}

#[test]
fn a_corrected_width_marks_the_area_worked_out_from_the_old_one() {
    let dir = first_visit();
    let here = dir.path();
    send(
        here,
        "estimate-1",
        &[area(1, 12_000_000, &["as:r1-length-1", "as:r1-width-1"])],
    );
    assert!(signals(here, "layout.floor_area").is_empty());

    deliver(here, "02-late-correction.ndjson");
    assert_eq!(signals(here, "layout.floor_area"), ["input_changed"]);
    let stale = evidence(here, LAYOUT_A, "layout.floor_area");
    // The number stays as it was sent. Ekifo does not recalculate it.
    assert_eq!(stale["resolution"]["value"]["value"], 12_000_000);
    assert_eq!(stale["claims"][0]["input_changed"], true);
    let args = then(here, &["evidence", LAYOUT_A, "layout.floor_area"]);
    let shown = text(here, &args.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(shown.contains(", an input has changed"), "{shown}");

    send(
        here,
        "estimate-2",
        &[area(2, 12_800_000, &["as:r1-length-1", "as:r1-width-2"])],
    );
    assert!(signals(here, "layout.floor_area").is_empty());
    let fresh = evidence(here, LAYOUT_A, "layout.floor_area");
    assert_eq!(fresh["resolution"]["value"]["value"], 12_800_000);
    assert_eq!(fresh["claims"][0].get("input_changed"), None);
    assert_eq!(
        fresh["claims"][0]["derivation_inputs"],
        json!(["as:r1-length-1", "as:r1-width-2"])
    );
    for (property, value, input) in [
        ("room.width", 3200, "as:r1-width-2"),
        ("room.length", 4000, "as:r1-length-1"),
    ] {
        let held = evidence(here, ROOM, property);
        assert_eq!(held["resolution"]["value"]["value"], value);
        assert_eq!(held["claims"][0]["evidence"]["assertion_id"], input);
    }
}

#[test]
fn a_withdrawn_dimension_is_told_apart_from_one_never_measured() {
    let dir = first_visit();
    let here = dir.path();
    deliver(here, "02-late-correction.ndjson");
    deliver(here, "03-withdrawal.ndjson");

    let door = evidence(here, ROOM, "door.width");
    assert_eq!(door["resolution"]["value"]["status"], "Unknown");
    assert_eq!(door["claims"], json!([]));
    assert_eq!(door["withdrawn"][0]["value"], 900);
    assert_eq!(door["withdrawn"].as_array().unwrap().len(), 1);

    let height = evidence(here, ROOM, "room.height");
    assert_eq!(height["resolution"]["value"]["status"], "Unknown");
    assert_eq!(height.get("withdrawn"), None);
}

#[test]
fn each_layout_can_be_checked_for_the_dimensions_it_still_lacks() {
    let dir = first_visit();
    let here = dir.path();
    deliver(here, "02-late-correction.ndjson");
    deliver(here, "03-withdrawal.ndjson");

    // The needs are intended values, so the current view does not hold them.
    let lacking = |layout: &str| -> Vec<String> {
        ["first", "second", "third"]
            .iter()
            .filter_map(|nth| {
                let property = format!("layout.needs.{nth}");
                assert_eq!(
                    evidence(here, layout, &property)["resolution"]["value"]["status"],
                    "Unknown"
                );
                let plan = asked(here, &["evidence", layout, &property, "--lens", "intended"]);
                let needed = plan["spine"]["resolution"]["value"]["value"].as_str()?;
                let held = evidence(here, ROOM, needed);
                (held["resolution"]["value"]["status"] == "Unknown").then(|| needed.to_owned())
            })
            .collect()
    };
    assert_eq!(lacking(LAYOUT_A), Vec::<String>::new());
    assert_eq!(lacking(LAYOUT_B), ["room.height"]);
}

#[test]
fn an_input_stands_only_while_its_property_still_answers_with_it() {
    let dir = first_visit();
    let here = dir.path();
    let depth = |rev, value| claim("depth", rev, (ROOM, "trench.depth"), value, &[]);
    let soil = claim("soil", 1, (ROOM, "trench.soil"), 600, &["as:depth-1"]);
    let haul = claim("haul", 1, (ROOM, "trench.haul"), 3, &["as:soil-1"]);
    send(here, "dug", &[depth(1, 400), soil, haul]);

    // The same reading taken again changes nothing worked out from the first one.
    send(here, "again", &[depth(2, 400)]);
    assert!(signals(here, "trench.soil").is_empty());
    assert!(signals(here, "trench.haul").is_empty());

    // A new reading does, for what used it and for what used that.
    send(here, "deeper", &[depth(3, 450)]);
    assert_eq!(signals(here, "trench.soil"), ["input_changed"]);
    assert_eq!(signals(here, "trench.haul"), ["input_changed"]);

    // So does a second source that disagrees.
    let width = claim("cut", 1, (ROOM, "cut.width"), 4000, &["as:r1-length-1"]);
    send(here, "cut", &[width]);
    assert!(signals(here, "cut.width").is_empty());
    let tape = claim("tape", 1, (ROOM, "room.length"), 4100, &[]);
    send(here, "disputed", &[tape]);
    assert_eq!(signals(here, "room.length"), ["conflict"]);
    assert_eq!(signals(here, "cut.width"), ["input_changed"]);
}
