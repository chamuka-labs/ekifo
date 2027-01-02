//! Runs the command, and builds ingest batches for it.
#![allow(dead_code)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use ekifo_core::{At, Draft, Lens, RecordId, ValueAxis};
use ekifo_store::Store;
use serde_json::{Value, json as value};
use tempfile::TempDir;

pub const SOURCE: &str = "src:tracker";
/// A valid time after every fixture and test record.
const LATER_US: i64 = 2_000_000_000_000_000;

pub fn ekifo(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ekifo"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

pub fn text(dir: &Path, args: &[&str]) -> String {
    let output = ekifo(dir, args);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{args:?}: {stderr}");
    String::from_utf8(output.stdout).unwrap()
}

pub fn json(dir: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&text(dir, &[args, &["--json"]].concat())).unwrap()
}

pub fn refusal(dir: &Path, args: &[&str]) -> String {
    let output = ekifo(dir, args);
    assert!(!output.status.success(), "{args:?} should fail");
    String::from_utf8(output.stderr).unwrap()
}

pub fn demo() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    text(dir.path(), &["init", "--demo"]);
    dir
}

pub fn empty_world() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    text(dir.path(), &["init"]);
    dir
}

pub fn store(dir: &Path) -> Store {
    Store::open(&dir.join(".ekifo/world.db")).unwrap()
}

pub fn event_count(dir: &Path) -> usize {
    store(dir).world().events().len()
}

/// What the world currently holds for a property.
pub fn current(dir: &Path, entity_id: &str, property: &str) -> ValueAxis {
    let store = store(dir);
    let at = At {
        valid_at_us: LATER_US,
        known_at_seq: store.world().head(),
        evaluated_at_us: LATER_US,
    };
    let view = store.world().view(at);
    view.resolve(entity_id, property, Lens::Current)
        .resolution
        .value
}

pub fn known(value: Value) -> ValueAxis {
    ValueAxis::Known { value, unit: None }
}

pub fn ingest(dir: &Path, name: &str, batch: &str) -> Value {
    fs::write(dir.join(name), batch).unwrap();
    json(dir, &["ingest", "--source", SOURCE, name])
}

/// For a complete batch that rightly has fewer records than before.
pub fn ingest_smaller(dir: &Path, name: &str, batch: &str) -> Value {
    fs::write(dir.join(name), batch).unwrap();
    let args = ["ingest", "--source", SOURCE, "--allow-smaller", name];
    json(dir, &args)
}

pub fn task(n: u32) -> String {
    format!("00000000-0000-7000-8000-{n:012}")
}

pub fn line(event_type: &str, key: &str, rev: i64, structure: Value, content: Value) -> Value {
    let record = RecordId {
        source_id: SOURCE.into(),
        record_key: key.into(),
        record_rev: rev,
        record_part: 0,
    };
    let draft = Draft::new(event_type, record, structure, content).unwrap();
    value!({
        "schema": "ekifo.ingest.v0",
        "event_type": event_type,
        "source_id": SOURCE,
        "record_key": key,
        "record_rev": rev,
        "record_part": 0,
        "record_order": rev,
        "content_hash": draft.content_hash,
        "payload": { "structure": draft.structure, "content": draft.content },
    })
}

/// The source and `tasks` tasks.
pub fn setup(tasks: u32) -> Vec<Value> {
    let registration = value!({ "registered_source_id": SOURCE, "monitored": false, "heartbeat_timeout_us": null });
    let label = value!({ "label": "Synthetic tracker" });
    let mut lines = vec![line("source.registered", "source", 1, registration, label)];
    lines.extend((1..=tasks).map(|n| {
        let structure = value!({ "entity_id": task(n), "kind": "intent.item" });
        let name = value!({ "name": format!("Task {n}") });
        line("entity.created", &format!("entity/{n}"), 1, structure, name)
    }));
    lines
}

pub fn status(n: u32, rev: i64, status: &str) -> Value {
    let structure = value!({
        "assertion_id": format!("as:task-{n}-status-{rev}"),
        "entity_id": task(n),
        "property": "intent.status",
        "unit": null,
        "epistemic_kind": "reported",
        "quality": "good",
        "valid_from_us": 1_000_000 * rev,
        "derivation_inputs": [],
    });
    let key = format!("task/{n}/status");
    line(
        "component.set",
        &key,
        rev,
        structure,
        value!({ "value": status }),
    )
}

pub fn lines(records: &[Value]) -> String {
    records.iter().map(|record| format!("{record}\n")).collect()
}

pub fn batch(id: &str, completeness: &str, records: &[Value]) -> String {
    let mut records = records.to_vec();
    for record in &mut records {
        record["batch"] = value!({ "batch_id": id, "completeness": completeness });
    }
    lines(&records)
}
