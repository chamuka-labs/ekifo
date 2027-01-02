//! ADR-010: a late or shrunken complete batch is not taken on its word.
//!
//! The samples in `data/site-lab` are shared with other programs, so their outcomes are fixed there.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::*;
use ekifo_core::ValueAxis;
use serde_json::{Value, json};

const INVENTORY: &str = "src:site-lab-inventory";
const ROOM: &str = "01900000-0000-7000-8000-000000000002";

fn sample(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/site-lab")
        .join(name)
}

fn room() -> tempfile::TempDir {
    let dir = empty_world();
    let first = sample("01-first-visit.ndjson");
    let first = first.to_str().unwrap();
    text(
        dir.path(),
        &["ingest", "--source", "src:site-lab-fixture", first],
    );
    dir
}

fn send(name: &str, extra: &[&str]) -> Vec<String> {
    let file = sample(name);
    let args = ["ingest", "--source", INVENTORY, file.to_str().unwrap()];
    args.iter()
        .chain(extra)
        .map(|arg| (*arg).to_owned())
        .collect()
}

fn accepted(dir: &Path, name: &str, extra: &[&str]) -> Value {
    let args = send(name, extra);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    json(dir, &args)
}

fn refused(dir: &Path, name: &str, extra: &[&str]) -> String {
    let args = send(name, extra);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let before = event_count(dir);
    let why = refusal(dir, &args);
    assert_eq!(event_count(dir), before);
    why
}

fn inventory(dir: &Path) -> [ValueAxis; 4] {
    ["bench", "shelf", "stool", "lamp"]
        .map(|thing| current(dir, ROOM, &format!("inventory.{thing}")))
}

fn newest_inventory() -> [ValueAxis; 4] {
    [
        known(json!(1)),
        known(json!(3)),
        known(json!(1)),
        ValueAxis::Unknown,
    ]
}

#[test]
fn a_late_snapshot_is_refused_and_a_smaller_one_waits_for_a_person() {
    let dir = room();
    let here = dir.path();
    assert_eq!(accepted(here, "newer.ndjson", &[])["absence"], "applied");

    assert_eq!(
        refused(here, "older.ndjson", &[]),
        "error: refused: stale_snapshot\n"
    );
    // Looking at it does not make an old snapshot current.
    assert_eq!(
        refused(here, "older.ndjson", &["--allow-smaller"]),
        "error: refused: stale_snapshot\n"
    );
    assert_eq!(
        refused(here, "smaller.ndjson", &[]),
        "error: refused: smaller_snapshot_needs_review\n"
    );
    let again = accepted(here, "newer.ndjson", &[]);
    assert_eq!(
        (&again["absence"], &again["appended"]),
        (&json!("already_applied"), &json!(0))
    );
    assert_eq!(inventory(here), newest_inventory());

    let reviewed = accepted(here, "smaller.ndjson", &["--allow-smaller"]);
    assert_eq!(reviewed["retracted"], 2);
    assert_eq!(inventory(here)[0], ValueAxis::Unknown);
    assert_eq!(inventory(here)[1], known(json!(3)));
}

#[test]
fn a_drop_folder_sets_a_smaller_snapshot_aside() {
    let dir = room();
    let here = dir.path();
    accepted(here, "newer.ndjson", &[]);
    fs::create_dir(here.join("drop")).unwrap();
    fs::copy(sample("smaller.ndjson"), here.join("drop/smaller.ndjson")).unwrap();

    let harvested = json(here, &["harvest", "drop"]);

    let reason = fs::read_dir(here.join("drop/_quarantine"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|e| e == "json"))
        .unwrap();
    let reason = fs::read_to_string(reason).unwrap();
    assert!(
        reason.contains("smaller_snapshot_needs_review"),
        "{harvested} {reason}"
    );
    assert_eq!(inventory(here), newest_inventory());
}
