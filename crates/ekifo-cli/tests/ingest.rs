//! GEN-07: ingestion is idempotent, keeps status reverts and knows what absence means.

mod common;

use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

use common::*;
use ekifo_core::ValueAxis;
use serde_json::{Value, json};

#[test]
fn gen_07_the_same_input_twice_adds_nothing() {
    let world = empty_world();
    let dir = world.path();
    let input = lines(&[setup(1), vec![status(1, 1, "todo")]].concat());
    let first = ingest(dir, "a.ndjson", &input);
    assert_eq!(first["appended"], 3);
    let again = ingest(dir, "a.ndjson", &input);
    assert_eq!(again["appended"], 0);
    assert_eq!(again["already_recorded"], 3);
    assert_eq!(event_count(dir), 3);
    assert_eq!(json_of(dir, "replay")["projections_repaired"], false);
}

fn json_of(dir: &std::path::Path, command: &str) -> Value {
    common::json(dir, &[command])
}

#[test]
fn gen_07_a_status_revert_is_kept_in_the_journal_and_wins() {
    let world = empty_world();
    let dir = world.path();
    ingest(dir, "setup.ndjson", &lines(&setup(1)));
    for (rev, value) in [(1, "todo"), (2, "doing"), (3, "todo")] {
        ingest(dir, "a.ndjson", &lines(&[status(1, rev, value)]));
        assert_eq!(current(dir, &task(1), "intent.status"), known(json!(value)));
    }
    let store = store(dir);
    let events = store.world().events().iter();
    let history: Vec<_> = events
        .filter(|event| event.event_type == "component.set")
        .map(|event| event.content.as_ref().unwrap()["value"].clone())
        .collect();
    assert_eq!(history, ["todo", "doing", "todo"]);
}

#[test]
fn gen_07_a_reused_identity_with_other_content_is_refused_whole() {
    let world = empty_world();
    let dir = world.path();
    ingest(
        dir,
        "a.ndjson",
        &lines(&[setup(2), vec![status(1, 1, "todo")]].concat()),
    );
    let before = event_count(dir);
    let conflicting = lines(&[status(2, 1, "todo"), status(1, 1, "done")]);
    fs::write(dir.join("b.ndjson"), conflicting).unwrap();
    let refused = refusal(dir, &["ingest", "--source", SOURCE, "b.ndjson"]);
    assert_eq!(refused, "error: refused: line 2: record_conflict\n");
    assert_eq!(event_count(dir), before);
}

#[test]
fn gen_07_only_a_complete_batch_retracts_what_it_lacks() {
    let world = empty_world();
    let dir = world.path();
    let revisions = vec![
        status(1, 1, "todo"),
        status(2, 1, "todo"),
        status(2, 2, "doing"),
    ];
    ingest(
        dir,
        "a.ndjson",
        &batch("one", "complete", &[setup(2), revisions].concat()),
    );

    let rest = [setup(2), vec![status(1, 1, "todo")]].concat();
    for input in [lines(&rest), batch("two", "partial", &rest)] {
        let partial = ingest(dir, "b.ndjson", &input);
        assert_eq!(partial["retracted"], 0);
        assert_eq!(partial["absence"], "ignored");
        assert_eq!(
            current(dir, &task(2), "intent.status"),
            known(json!("doing"))
        );
    }

    // Both revisions go. Retracting only the latest would bring "todo" back.
    let three = batch("three", "complete", &rest);
    fs::write(dir.join("c.ndjson"), &three).unwrap();
    let held = refusal(dir, &["ingest", "--source", SOURCE, "c.ndjson"]);
    assert_eq!(held, "error: refused: smaller_snapshot_needs_review\n");
    let complete = ingest_smaller(dir, "c.ndjson", &three);
    assert_eq!(complete["retracted"], 2);
    assert_eq!(current(dir, &task(2), "intent.status"), ValueAxis::Unknown);
    assert_eq!(
        current(dir, &task(1), "intent.status"),
        known(json!("todo"))
    );
    let head = event_count(dir);
    let store = store(dir);
    let retractions = &store.world().events()[head - 2..];
    assert!(
        retractions
            .iter()
            .all(|e| e.event_type == "assertion.retracted")
    );
}

#[test]
fn gen_07_a_record_comes_back_with_a_new_revision() {
    let world = empty_world();
    let dir = world.path();
    let with = |rev| [setup(1), vec![status(1, rev, "todo")]].concat();
    ingest(dir, "a.ndjson", &batch("one", "complete", &with(1)));
    ingest_smaller(dir, "a.ndjson", &batch("two", "complete", &setup(1)));
    let unchanged = ingest(dir, "a.ndjson", &batch("three", "complete", &with(1)));
    assert_eq!(unchanged["still_retracted"], 1);
    assert_eq!(current(dir, &task(1), "intent.status"), ValueAxis::Unknown);
    ingest(dir, "a.ndjson", &batch("four", "complete", &with(2)));
    assert_eq!(
        current(dir, &task(1), "intent.status"),
        known(json!("todo"))
    );
}

#[test]
fn gen_07_an_old_complete_batch_retracts_nothing_new() {
    let world = empty_world();
    let dir = world.path();
    let old = batch(
        "one",
        "complete",
        &[setup(1), vec![status(1, 1, "todo")]].concat(),
    );
    let newer = [setup(2), vec![status(1, 2, "doing"), status(2, 1, "todo")]].concat();
    ingest(dir, "a.ndjson", &old);
    ingest(dir, "b.ndjson", &batch("two", "complete", &newer));
    let before = event_count(dir);

    let replayed = ingest(dir, "a.ndjson", &old);
    assert_eq!(replayed["absence"], "already_applied");
    let late = [setup(1), vec![status(1, 1, "todo")]].concat();
    fs::write(dir.join("c.ndjson"), batch("late", "complete", &late)).unwrap();
    let stale = refusal(dir, &["ingest", "--source", SOURCE, "c.ndjson"]);
    assert_eq!(stale, "error: refused: stale_snapshot\n");
    assert_eq!(event_count(dir), before);
    assert_eq!(
        current(dir, &task(2), "intent.status"),
        known(json!("todo"))
    );

    fs::write(dir.join("d.ndjson"), batch("two", "complete", &setup(1))).unwrap();
    let refused = refusal(dir, &["ingest", "--source", SOURCE, "d.ndjson"]);
    assert!(refused.contains("batch_conflict"), "{refused}");
    assert_eq!(event_count(dir), before);
}

#[test]
fn gen_07_a_batch_with_several_revisions_is_judged_by_its_newest() {
    // The world holds revision 3 of task 1, and task 2 is gone from every later batch.
    for (revisions, absence, retracted) in [
        (vec![1, 3], "applied", 1),
        (vec![3, 1], "applied", 1),
        (vec![1, 3, 4], "applied", 1),
        (vec![1, 4], "applied", 1),
        (vec![4, 1], "applied", 1),
        (vec![1, 2], "stale_snapshot", 0),
    ] {
        let world = empty_world();
        let dir = world.path();
        let first = [setup(2), vec![status(1, 3, "doing"), status(2, 1, "todo")]].concat();
        ingest(dir, "a.ndjson", &batch("one", "complete", &first));
        let listed = revisions.iter().map(|rev| status(1, *rev, "doing"));
        let next = [setup(2), listed.collect()].concat();
        let next = batch("two", "complete", &next);
        if absence == "stale_snapshot" {
            fs::write(dir.join("b.ndjson"), next).unwrap();
            let refused = refusal(dir, &["ingest", "--source", SOURCE, "b.ndjson"]);
            assert!(refused.contains(absence), "{revisions:?}: {refused}");
            continue;
        }
        let result = ingest_smaller(dir, "b.ndjson", &next);
        assert_eq!(result["absence"], absence, "{revisions:?}");
        assert_eq!(result["retracted"], retracted, "{revisions:?}");
    }
}

#[test]
fn gen_07_a_refused_complete_batch_retracts_nothing() {
    let world = empty_world();
    let dir = world.path();
    let all = [setup(2), vec![status(1, 1, "todo"), status(2, 1, "todo")]].concat();
    ingest(dir, "a.ndjson", &batch("one", "complete", &all));
    let before = event_count(dir);
    let unknown_entity = [setup(1), vec![status(1, 2, "doing"), status(9, 1, "todo")]].concat();
    let input = batch("two", "complete", &unknown_entity);
    fs::write(dir.join("b.ndjson"), input).unwrap();
    let refused = refusal(dir, &["ingest", "--source", SOURCE, "b.ndjson"]);
    assert!(refused.contains("line 4: unknown_entity"), "{refused}");
    assert_eq!(event_count(dir), before);

    // The refused batch was not remembered, so its corrected form still counts.
    let fixed = [setup(1), vec![status(1, 2, "doing")]].concat();
    let fixed = ingest_smaller(dir, "b.ndjson", &batch("two", "complete", &fixed));
    assert_eq!(fixed["retracted"], 1);
}

fn relation(key: &str, [subject, predicate, object]: [&str; 3]) -> Value {
    let structure = json!({
        "assertion_id": format!("as:{key}"),
        "subject_id": subject,
        "predicate": predicate,
        "object_id": object,
        "epistemic_kind": "reported",
        "quality": "good",
        "valid_from_us": 1_000_000,
        "derivation_inputs": [],
    });
    line("relation.added", key, 1, structure, json!({}))
}

#[test]
fn gen_07_a_complete_batch_can_replace_a_relation_that_excludes_the_new_one() {
    let space = |n: u32| {
        let structure = json!({ "entity_id": task(n), "kind": "physical.space" });
        let name = json!({ "name": format!("Space {n}") });
        line("entity.created", &format!("space/{n}"), 1, structure, name)
    };
    let entities = [setup(2), vec![space(11), space(12), space(13)]].concat();
    let [a, b] = [task(1), task(2)];
    let [room, other_room, shelf] = [task(11), task(12), task(13)];
    // A flipped dependency would close a cycle, and a moved shelf would have two parents.
    for (before, after) in [
        ([&a, "depends_on", &b], [&b, "depends_on", &a]),
        (
            [&room, "contains", &shelf],
            [&other_room, "contains", &shelf],
        ),
    ] {
        let world = empty_world();
        let dir = world.path();
        let with = |claim| [entities.clone(), vec![claim]].concat();
        let old = with(relation("old", before));
        ingest(dir, "a.ndjson", &batch("one", "complete", &old));
        let new = with(relation("new", after));
        let replaced = ingest(dir, "b.ndjson", &batch("two", "complete", &new));
        assert_eq!(
            (&replaced["appended"], &replaced["retracted"]),
            (&json!(1), &json!(1))
        );
    }
}

#[test]
fn absence_leaves_other_sources_alone() {
    let world = demo();
    let dir = world.path();
    let input = batch(
        "one",
        "complete",
        &[setup(1), vec![status(1, 1, "todo")]].concat(),
    );
    ingest(dir, "a.ndjson", &input);
    let emptied = ingest_smaller(dir, "b.ndjson", &batch("two", "complete", &setup(1)));
    assert_eq!(emptied["retracted"], 1);
    assert_eq!(event_count(dir), 45 + 4);
}

#[test]
fn a_batch_must_be_consistent_and_from_the_named_source() {
    let world = empty_world();
    let dir = world.path();
    let mut reserved = status(1, 1, "todo");
    reserved["record_key"] = json!("ekifo.absence/as:x");
    let mut other = status(1, 1, "todo");
    other["source_id"] = json!("src:other");
    let mixed = lines(&setup(1)) + &batch("one", "complete", &[status(1, 1, "todo")]);
    let mut hash = status(1, 1, "todo");
    hash["payload"]["content"]["value"] = json!("done");
    let mut version = status(1, 1, "todo");
    version["schema"] = json!("ekifo.ingest.v9");
    for (input, expected) in [
        (String::new(), "refused: empty_batch"),
        (mixed, "line 3: batch_mismatch"),
        (
            lines(&[status(2, 1, "todo"), other.clone()]),
            "line 2: source_mismatch",
        ),
        (lines(&[other]), "refused: source_mismatch"),
        (lines(&[reserved]), "line 1: reserved_record_key"),
        (lines(&[hash]), "line 1: content_hash_mismatch"),
        (lines(&[version]), "line 1: schema_violation"),
        (
            lines(&[status(1, 1, "todo")]) + "{\n",
            "line 2: malformed_json",
        ),
    ] {
        fs::write(dir.join("a.ndjson"), input).unwrap();
        let refused = refusal(dir, &["ingest", "--source", SOURCE, "a.ndjson"]);
        assert!(refused.contains(expected), "{expected} in {refused}");
    }
    assert_eq!(event_count(dir), 0);
}

#[test]
fn ingest_reads_standard_input() {
    let world = empty_world();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ekifo"))
        .current_dir(world.path())
        .args(["ingest", "--source", SOURCE, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(lines(&setup(1)).as_bytes()).unwrap();
    drop(input);
    assert!(child.wait().unwrap().success());
    assert_eq!(event_count(world.path()), 2);
}
