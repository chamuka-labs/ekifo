//! The command as a user runs it.

use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use serde_json::Value;
use tempfile::TempDir;

const DEMO_BUDGET: Duration = Duration::from_secs(5);
const ROOM: &str = "01ba60d3-3800-7cb5-891f-1dd0404877d1";

fn ekifo(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ekifo"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

fn text(dir: &Path, args: &[&str]) -> String {
    let output = ekifo(dir, args);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{args:?}: {stderr}");
    String::from_utf8(output.stdout).unwrap()
}

fn json(dir: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&text(dir, &[args, &["--json"]].concat())).unwrap()
}

fn refusal(dir: &Path, args: &[&str]) -> String {
    let output = ekifo(dir, args);
    assert!(!output.status.success(), "{args:?} should fail");
    String::from_utf8(output.stderr).unwrap()
}

fn demo() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    text(dir.path(), &["init", "--demo"]);
    dir
}

#[test]
fn the_demo_is_ready_within_its_budget() {
    let dir = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let created = json(dir.path(), &["init", "--demo"]);
    assert!(started.elapsed() < DEMO_BUDGET);
    assert_eq!(created["events"], 45);
    assert!(refusal(dir.path(), &["init", "--demo"]).contains("already exists"));
}

#[test]
fn radar_finds_the_demo_problems_and_cites_them() {
    let dir = demo();
    let radar = json(dir.path(), &["radar"]);
    let items = radar["items"].as_array().unwrap();
    let mut signals: Vec<_> = items
        .iter()
        .flat_map(|item| item["signals"].as_array().unwrap())
        .map(|signal| signal.as_str().unwrap())
        .collect();
    signals.sort_unstable();
    signals.dedup();
    assert_eq!(signals, ["conflict", "gap", "stale", "unreachable"]);
    for item in items {
        let evidence = item["evidence"].as_array().unwrap();
        assert!(!evidence.is_empty(), "{item}");
        assert!(evidence.iter().all(|e| e["event_id"].is_string()));
    }
    let shown = text(dir.path(), &["radar"]);
    for expected in [
        "GAP",
        "CONFLICT",
        "as:node-state-monitor",
        "src:operator-log",
    ] {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
}

#[test]
fn diff_covers_everything_by_default_and_a_range_on_request() {
    let dir = demo();
    let all = json(dir.path(), &["diff"]);
    assert_eq!(
        all["changes"]["entities_added"].as_array().unwrap().len(),
        14
    );
    assert_eq!(
        all["changes"]["relations_added"].as_array().unwrap().len(),
        16
    );
    assert!(text(dir.path(), &["diff"]).contains("as:status-3"));

    let instants = [
        "--valid-at",
        "1900000500000000",
        "--evaluated-at",
        "1900000500000000",
    ];
    let range = [&["diff", "--from", "39", "--to", "41"][..], &instants].concat();
    let revert = json(dir.path(), &range);
    let changed = revert["changes"]["values_changed"].as_array().unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(
        changed[0]["after"]["evidence"][0]["assertion_id"],
        "as:status-3"
    );
}

#[test]
fn history_needs_all_three_coordinates() {
    let dir = demo();
    assert!(refusal(dir.path(), &["radar", "--known-at", "38"]).contains("--valid-at"));
    assert!(refusal(dir.path(), &["diff", "--from", "38"]).contains("--evaluated-at"));
    let past = [
        "radar",
        "--known-at",
        "38",
        "--valid-at",
        "1900000190000000",
        "--evaluated-at",
        "1900000190000000",
    ];
    let items = json(dir.path(), &past)["items"].clone();
    // Only the expected power reading is missing. The probe has just reported.
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["signals"][0], "gap");
}

#[test]
fn world_lists_entities_and_explores_around_one() {
    let dir = demo();
    let world = json(dir.path(), &["world"]);
    assert_eq!(world["entities"].as_array().unwrap().len(), 14);
    let near = json(dir.path(), &["world", "--entity", ROOM]);
    let far = json(dir.path(), &["world", "--entity", ROOM, "--depth", "2"]);
    let count = |found: &Value| found["neighborhood"]["nodes"].as_array().unwrap().len();
    assert!(count(&near) > 1 && count(&far) > count(&near));
    assert!(refusal(dir.path(), &["world", "--entity", "nobody"]).contains("not known"));
}

#[test]
fn a_world_moves_through_a_bundle_unchanged() {
    let dir = demo();
    let here = dir.path();
    text(here, &["export", "lab.ndjson"]);
    assert!(refusal(here, &["export", "lab.ndjson"]).contains("lab.ndjson"));
    text(here, &["--db", "copy.db", "import", "lab.ndjson"]);
    assert_eq!(
        text(here, &["export", "-"]),
        text(here, &["--db", "copy.db", "export", "-"])
    );
    assert_eq!(
        json(here, &["replay"]),
        json(here, &["--db", "copy.db", "replay"])
    );
    assert_eq!(json(here, &["replay"])["projections_repaired"], false);
}

#[test]
fn a_missing_world_is_not_created_by_reading() {
    let dir = tempfile::tempdir().unwrap();
    assert!(refusal(dir.path(), &["radar"]).contains("no world"));
    assert!(!dir.path().join(".ekifo").exists());
}
