//! The mappers against synthetic input, and the command as a user runs it.

use std::process::{Command, Output};

use ekifo_adapters::{ManifestOptions, SnapshotOptions, map_hq_snapshot, map_run_manifest};
use ekifo_core::{Batch, EpistemicKind};
use serde_json::{Value, json};

const SNAPSHOT: &str = include_str!("data/hq-snapshot.json");
const MANIFEST: &str = include_str!("../../../fixtures/mini-lab/run-manifest.json");
const EXPORTED_AT: &str = "2026-01-05T00:00:00Z";

fn map_tasks(text: &str, complete: bool) -> Result<String, String> {
    let options = SnapshotOptions {
        source_id: "src:tasks",
        exported_at: EXPORTED_AT,
        complete,
    };
    map_hq_snapshot(text, &options)
}

fn map_run(text: &str) -> Result<String, String> {
    let options = ManifestOptions {
        source_id: "src:runs",
        revision: 1,
        known: &[],
    };
    map_run_manifest(text, &options)
}

fn edited(text: &str, pointer: &str, value: Value) -> String {
    let mut json: Value = serde_json::from_str(text).unwrap();
    *json.pointer_mut(pointer).unwrap() = value;
    json.to_string()
}

#[test]
fn a_snapshot_maps_to_the_same_valid_batch_every_time() {
    let mapped = map_tasks(SNAPSHOT, true).unwrap();
    assert_eq!(mapped, map_tasks(SNAPSHOT, true).unwrap());
    let batch = Batch::read(mapped.as_bytes()).unwrap();
    assert_eq!(batch.source_id, "src:tasks");
    assert!(batch.complete_id.is_some());
    // The registration, three tasks and one initiative, then four claims about each listed task.
    assert_eq!(batch.drafts.len(), 1 + 4 + 2 * 4);
    let list = serde_json::from_str::<Value>(SNAPSHOT).unwrap()["tasks"].to_string();
    assert_eq!(mapped, map_tasks(&list, true).unwrap());
    let partial = map_tasks(SNAPSHOT, false).unwrap();
    assert_eq!(Batch::read(partial.as_bytes()).unwrap().complete_id, None);
}

#[test]
fn a_snapshot_gives_away_only_the_fields_that_are_mapped() {
    let mapped = map_tasks(SNAPSHOT, true).unwrap();
    for unread in ["host.example", "unread", "Free text", "LAB-001"] {
        assert!(!mapped.contains(unread), "{unread}");
    }
}

#[test]
fn bad_input_is_refused_without_quoting_it() {
    let marker = "quoted-marker";
    let repeated = edited(SNAPSHOT, "/tasks/1/id", json!("tk-synthetic-1"));
    for (text, expected) in [
        (marker.to_owned(), "not JSON"),
        (json!({ "a": marker }).to_string(), "no list"),
        (
            edited(SNAPSHOT, "/tasks/1/version", json!(marker)),
            "task 2",
        ),
        (edited(SNAPSHOT, "/tasks/1/version", json!(0)), "task 2"),
        (
            edited(SNAPSHOT, "/tasks/0/updated_at", json!(marker)),
            "task 1",
        ),
        (repeated, "repeats"),
        (json!({ "tasks": [] }).to_string(), "no tasks"),
    ] {
        let error = map_tasks(&text, true).unwrap_err();
        assert!(error.contains(expected), "{expected} in {error}");
        assert!(!error.contains(marker), "{error}");
    }
    let metric = json!({ "name": "run.mean_power", "value": 1, "unit": null });
    let mut extra: Value = serde_json::from_str(MANIFEST).unwrap();
    extra[marker] = json!(1);
    for (text, expected) in [
        (marker.to_owned(), "not JSON"),
        (extra.to_string(), "does not match"),
        (edited(MANIFEST, "/status", json!(marker)), "does not match"),
        (edited(MANIFEST, "/duration_s", json!(7)), "duration_s"),
        (edited(MANIFEST, "/power/mean_mw", json!(99_999)), "mean_mw"),
        (edited(MANIFEST, "/metrics/0", metric), "repeats a name"),
    ] {
        let error = map_run(&text).unwrap_err();
        assert!(error.contains(expected), "{expected} in {error}");
        assert!(!error.contains(marker), "{error}");
    }
}

#[test]
fn a_manifest_measures_metrics_and_reports_the_rest() {
    let mapped = map_run(MANIFEST).unwrap();
    let batch = Batch::read(mapped.as_bytes()).unwrap();
    assert_eq!(batch.complete_id, None);
    let measured = batch
        .drafts
        .iter()
        .filter(|draft| draft.structure["epistemic_kind"] == EpistemicKind::Observed.as_str());
    let mut names: Vec<_> = measured
        .map(|d| d.structure["property"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "run.mean_power",
            "run.peak_power",
            "throughput.tokens_per_second"
        ]
    );
    let without_power = map_run(&edited(MANIFEST, "/power", Value::Null)).unwrap();
    assert_eq!(without_power.lines().count(), mapped.lines().count() - 2);
}

fn ekifo_map(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ekifo-map"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn the_command_only_reads_its_input_and_writes_whole_batches() {
    let dir = tempfile::tempdir().unwrap();
    let tasks = dir.path().join("tasks.json");
    std::fs::write(&tasks, SNAPSHOT).unwrap();
    std::fs::write(dir.path().join("run.json"), MANIFEST).unwrap();
    let snapshot = ["hq-snapshot", "--source", "src:tasks", "--exported-at"];
    let args = [&snapshot[..], &[EXPORTED_AT, "--complete", "tasks.json"]].concat();
    let output = ekifo_map(dir.path(), &args);
    assert_eq!(
        output.stdout,
        map_tasks(SNAPSHOT, true).unwrap().into_bytes()
    );
    assert_eq!(std::fs::read_to_string(&tasks).unwrap(), SNAPSHOT);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);

    let output = ekifo_map(
        dir.path(),
        &["run-manifest", "--source", "src:runs", "run.json"],
    );
    assert_eq!(output.stdout, map_run(MANIFEST).unwrap().into_bytes());
    let failed = ekifo_map(dir.path(), &["run-manifest", "tasks.json"]);
    assert!(!failed.status.success() && failed.stdout.is_empty());
}
