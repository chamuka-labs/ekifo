//! GEN-12: the drop folder takes in valid batches and quarantines the rest without repeating a secret.

mod common;

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use common::*;
use ekifo_adapters::{ManifestOptions, SnapshotOptions, map_hq_snapshot, map_run_manifest};
use ekifo_core::{MAX_BATCH_BYTES, ValueAxis};
use serde_json::{Value, json};
use tempfile::TempDir;

const SNAPSHOT: &str = include_str!("../../ekifo-adapters/tests/data/hq-snapshot.json");
const MANIFEST: &str = include_str!("../../../fixtures/mini-lab/run-manifest.json");

fn with_drop_folder(world: TempDir) -> TempDir {
    fs::create_dir(world.path().join("drop")).unwrap();
    world
}

fn publish(dir: &Path, name: &str, content: impl AsRef<[u8]>) {
    fs::write(dir.join("drop").join(name), content).unwrap();
}

fn harvest(dir: &Path) -> Value {
    common::json(dir, &["harvest", "drop"])
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).unwrap();
    let mut files: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
    files.sort();
    files
}

/// Assembled at run time, so that this file does not look like it holds a credential.
fn fake_token() -> String {
    format!("ghp{}{}", "_", "Z9".repeat(18))
}

#[test]
fn gen_12_valid_files_are_ingested_in_name_order_and_removed() {
    let world = with_drop_folder(empty_world());
    let dir = world.path();
    publish(dir, "2-status.ndjson", lines(&[status(1, 1, "todo")]));
    publish(dir, "1-setup.ndjson", lines(&setup(1)));
    publish(dir, "half.ndjson.tmp", "{");
    publish(dir, ".hidden.ndjson", "{");
    let report = harvest(dir);
    let names: Vec<_> = report["ingested"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["file"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["1-setup.ndjson", "2-status.ndjson"]);
    assert_eq!(report["ignored"], 2);
    assert_eq!(
        current(dir, &task(1), "intent.status"),
        known(json!("todo"))
    );
    assert!(!dir.join("drop/1-setup.ndjson").exists());
    assert!(dir.join("drop/half.ndjson.tmp").exists());

    publish(dir, "again.ndjson", lines(&setup(1)));
    assert_eq!(harvest(dir)["ingested"][0]["appended"], 0);
    assert_eq!(event_count(dir), 3);
}

#[test]
fn gen_12_bad_files_are_quarantined_and_do_not_stop_the_others() {
    let world = with_drop_folder(empty_world());
    let dir = world.path();
    File::create(dir.join("drop/a-big.ndjson"))
        .unwrap()
        .set_len(MAX_BATCH_BYTES as u64 + 1)
        .unwrap();
    let mut invalid = status(1, 1, "todo");
    invalid["record_rev"] = json!(0);
    publish(dir, "b-schema.ndjson", lines(&[invalid]));
    publish(dir, "c-json.ndjson", "{\"schema\":");
    publish(dir, "d-utf8.ndjson", [0xff, 0xfe]);
    publish(dir, "e-empty.ndjson", "");
    publish(dir, "f-unknown.ndjson", lines(&[status(1, 1, "todo")]));
    publish(dir, "g-good.ndjson", lines(&setup(1)));
    let report = harvest(dir);
    let quarantined = report["quarantined"].as_array().unwrap();
    let codes: Vec<_> = quarantined
        .iter()
        .map(|file| file["codes"].clone())
        .collect();
    assert_eq!(
        codes,
        [
            json!(["oversized"]),
            json!(["schema_violation"]),
            json!(["malformed_json"]),
            json!(["invalid_utf8"]),
            json!(["empty_batch"]),
            json!(["unknown_source"]),
        ],
    );
    assert_eq!(report["ingested"].as_array().unwrap().len(), 1);
    assert_eq!(event_count(dir), 2);
    for file in quarantined {
        let base = dir
            .join("drop/_quarantine")
            .join(file["id"].as_str().unwrap());
        let sidecar = fs::read(base.with_extension("json")).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&sidecar).unwrap(), *file);
        let kept = fs::metadata(base.with_extension("rejected")).unwrap();
        assert_eq!(kept.len(), file["bytes"].as_u64().unwrap());
    }
    // Only the lock stays in staging.
    assert_eq!(files_in(&dir.join("drop/_staging")).len(), 1);
}

#[test]
fn gen_12_a_secret_is_never_repeated() {
    let token = fake_token();
    let escaped = format!("\\u0067{}", &token[1..]);
    let mut in_field = status(1, 1, "todo");
    in_field[&token] = json!(1);
    let mut in_key = status(1, 1, "todo");
    in_key["record_key"] = json!(token);
    let mut in_term = status(1, 1, "todo");
    in_term["payload"]["structure"]["epistemic_kind"] = json!(token);
    let hidden = lines(&[status(1, 1, "MARK")]).replace("MARK", &escaped);
    let behind_bad_line = format!("{{\n{hidden}");
    let world = with_drop_folder(empty_world());
    let dir = world.path();
    ingest(dir, "setup.ndjson", &lines(&setup(1)));
    let name = format!("{token}.ndjson");
    let inputs = [
        ("value.ndjson", lines(&[status(1, 1, &token)])),
        ("field.ndjson", lines(&[in_field])),
        ("key.ndjson", lines(&[in_key])),
        ("term.ndjson", lines(&[in_term])),
        ("escaped.ndjson", hidden),
        ("behind.ndjson", behind_bad_line),
        ("cut.ndjson", format!("{{\"a\":\"{token}")),
        (name.as_str(), "{".to_owned()),
    ];
    for as_json in [true, false] {
        for (name, content) in &inputs {
            publish(dir, name, content);
            if *name != inputs[7].0 {
                let direct = format!("drop/{name}");
                let output = ekifo(dir, &["ingest", "--source", SOURCE, &direct]);
                assert!(!output.status.success());
                assert_clean(&token, "ingest", &[output.stdout, output.stderr].concat());
            }
        }
        let format = if as_json { &["--json"][..] } else { &[] };
        let output = ekifo(dir, &[&["harvest", "drop"][..], format].concat());
        assert!(output.status.success());
        let shown = String::from_utf8_lossy(&output.stdout).into_owned();
        assert_eq!(shown.matches("secret_pattern").count(), 7, "{shown}");
        assert_eq!(shown.matches("malformed_json").count(), 1, "{shown}");
        assert_clean(&token, "harvest", &[output.stdout, output.stderr].concat());
    }

    let quarantined = files_in(&dir.join("drop/_quarantine"));
    assert_eq!(quarantined.len(), 2 * 2 * inputs.len());
    for path in quarantined {
        assert_clean(
            &token,
            "a quarantine name",
            path.to_str().unwrap().as_bytes(),
        );
        if path.extension().unwrap() == "json" {
            assert_clean(&token, "a sidecar", &fs::read(&path).unwrap());
        }
    }
    for path in files_in(&dir.join(".ekifo")) {
        assert_clean(&token, "the world", &fs::read(&path).unwrap());
    }
    assert_eq!(event_count(dir), 2);
}

fn assert_clean(token: &str, what: &str, bytes: &[u8]) {
    // Most of the token is enough, in case its start was escaped or cut.
    let needle = &token.as_bytes()[1..];
    let leaked = bytes.windows(needle.len()).any(|part| part == needle);
    assert!(!leaked, "{what} repeats the secret");
}

#[cfg(unix)]
#[test]
fn quarantine_is_private_and_links_are_left_alone() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let world = with_drop_folder(empty_world());
    let dir = world.path();
    fs::write(dir.join("outside.ndjson"), lines(&setup(1))).unwrap();
    symlink(dir.join("outside.ndjson"), dir.join("drop/link.ndjson")).unwrap();
    assert_eq!(harvest(dir)["ignored"], 1);
    assert_eq!(event_count(dir), 0);
    let mode = fs::metadata(dir.join("drop/_quarantine"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);

    fs::remove_dir(dir.join("drop/_quarantine")).unwrap();
    symlink(dir, dir.join("drop/_quarantine")).unwrap();
    assert!(refusal(dir, &["harvest", "drop"]).contains("not a folder"));
}

#[test]
fn a_harvest_that_was_cut_off_is_resumed_and_never_doubled() {
    let world = with_drop_folder(empty_world());
    let dir = world.path();
    harvest(dir);
    let left_behind = dir.join("drop/_staging/a.ndjson");
    fs::write(&left_behind, lines(&setup(1))).unwrap();
    let lock = File::open(dir.join("drop/_staging/.lock")).unwrap();
    lock.lock().unwrap();
    assert!(refusal(dir, &["harvest", "drop"]).contains("another harvest"));
    drop(lock);
    assert_eq!(harvest(dir)["ingested"][0]["appended"], 2);
    assert!(!left_behind.exists());
}

#[test]
fn without_a_world_no_file_is_touched() {
    let world = with_drop_folder(tempfile::tempdir().unwrap());
    publish(world.path(), "a.ndjson", lines(&setup(1)));
    assert!(refusal(world.path(), &["harvest", "drop"]).contains("no world"));
    assert_eq!(files_in(&world.path().join("drop")).len(), 1);
}

fn snapshot(text: &str, exported_at: &str) -> String {
    let options = SnapshotOptions {
        source_id: SOURCE,
        exported_at,
        complete: true,
    };
    map_hq_snapshot(text, &options).unwrap()
}

/// The entity whose title is `title`.
fn titled(dir: &Path, title: &str) -> String {
    let store = store(dir);
    let events = store.world().events().iter();
    let mut named = events.filter(|event| {
        let content = event.content.as_ref();
        content.is_some_and(|content| content["value"] == title)
    });
    named.next().unwrap().structure["entity_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn gen_12_a_task_snapshot_goes_through_harvest_and_ingest() {
    let world = with_drop_folder(empty_world());
    let dir = world.path();
    let first = snapshot(SNAPSHOT, "2026-01-05T00:00:00Z");
    publish(dir, "1.ndjson", &first);
    let report = harvest(dir);
    assert_eq!(report["quarantined"], json!([]), "{report}");
    assert_eq!(ingest(dir, "again.ndjson", &first)["appended"], 0);
    let calibrate = titled(dir, "Calibrate the synthetic probe");
    let publish_task = titled(dir, "Publish the synthetic report");
    assert_eq!(
        current(dir, &calibrate, "intent.status"),
        known(json!("doing"))
    );

    // One task goes back to an earlier status, another is gone.
    let mut next: Value = serde_json::from_str(SNAPSHOT).unwrap();
    next["tasks"].as_array_mut().unwrap().truncate(1);
    next["tasks"][0]["status"] = json!("todo");
    next["tasks"][0]["title"] = json!("Calibrate both probes");
    next["tasks"][0]["version"] = json!(9);
    next["tasks"][0]["updated_at"] = json!("2026-01-06T00:00:00Z");
    let next = snapshot(&next.to_string(), "2026-01-06T01:00:00Z");
    publish(dir, "2.ndjson", &next);
    // A task is gone, so the drop folder does not take it on its word.
    let report = harvest(dir);
    assert_eq!(report["ingested"], json!([]), "{report}");
    assert!(
        report["quarantined"]
            .to_string()
            .contains("smaller_snapshot_needs_review"),
        "{report}"
    );
    fs::write(dir.join("reviewed.ndjson"), &next).unwrap();
    let reviewed = [
        "ingest",
        "--source",
        SOURCE,
        "--allow-smaller",
        "reviewed.ndjson",
    ];
    // Its title, status, dependency and initiative.
    assert_eq!(common::json(dir, &reviewed)["retracted"], 4);
    assert_eq!(
        current(dir, &calibrate, "intent.status"),
        known(json!("todo"))
    );
    assert_eq!(
        current(dir, &calibrate, "intent.title"),
        known(json!("Calibrate both probes"))
    );
    assert_eq!(
        current(dir, &publish_task, "intent.status"),
        ValueAxis::Unknown
    );
}

fn manifest_batch(text: &str, revision: i64, known: &[String]) -> String {
    let options = ManifestOptions {
        source_id: SOURCE,
        revision,
        known,
    };
    map_run_manifest(text, &options).unwrap()
}

#[test]
fn gen_12_a_run_manifest_goes_through_harvest_and_ingest() {
    let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
    let id = |value: &Value| value.as_str().unwrap().to_owned();
    let run = id(&manifest["run_ref"]);
    let declared = [
        run.clone(),
        id(&manifest["experiment_ref"]),
        id(&manifest["node_ref"]),
        id(&manifest["device_refs"][0]),
        id(&manifest["artifacts"][0]["artifact_ref"]),
    ];
    // The demo has declared these entities already. An empty world has not.
    for (world, known_ids) in [(demo(), &declared[..]), (empty_world(), &[])] {
        let world = with_drop_folder(world);
        let dir = world.path();
        let mapped = manifest_batch(MANIFEST, 1, known_ids);
        publish(dir, "run.ndjson", &mapped);
        let report = harvest(dir);
        assert_eq!(report["quarantined"], json!([]), "{report}");
        assert_eq!(ingest(dir, "again.ndjson", &mapped)["appended"], 0);
        assert_eq!(current(dir, &run, "run.status"), known(json!("succeeded")));
        let power = ValueAxis::Known {
            value: json!(41500),
            unit: Some("mW".into()),
        };
        assert_eq!(current(dir, &run, "run.mean_power"), power);

        let mut corrected = manifest.clone();
        corrected["status"] = json!("failed");
        let corrected = manifest_batch(&corrected.to_string(), 2, known_ids);
        ingest(dir, "corrected.ndjson", &corrected);
        assert_eq!(current(dir, &run, "run.status"), known(json!("failed")));
    }
}
