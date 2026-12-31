//! The frozen fixtures, driven through the real database.

mod common;

use std::fs;

use common::{REGISTRY, START_US, Scratch, codes, fixture, fixture_events, note};
use ekifo_core::{At, Draft, Event, Lens, World, canonical::content_hash};
use ekifo_store::{Error, Store};
use serde_json::{Value, json};

const WORLDS: [&str; 3] = ["golden-replay", "mini-lab", "small-farm"];

fn assert_snapshots(world: &World, name: &str) {
    let doc: Value = serde_json::from_str(&fixture(name, "snapshots.json")).unwrap();
    for snapshot in doc["snapshots"].as_array().unwrap() {
        let query = &snapshot["query"];
        let at: At = serde_json::from_value(json!({
            "valid_at_us": query["valid_at_us"],
            "known_at_seq": query["known_at_seq"],
            "evaluated_at_us": query["evaluated_at_us"],
        }))
        .unwrap();
        let lens = query.get("lens").cloned();
        let lens = lens.map_or(Lens::Current, |l| serde_json::from_value(l).unwrap());
        let text = |field: &str| query[field].as_str().unwrap();
        let view = world.view(at);
        let answer = view.resolve(text("entity_id"), text("property"), lens);
        let actual = serde_json::to_value(answer.resolution).unwrap();
        assert_eq!(actual, snapshot["expect"], "{name}/{}", snapshot["id"]);
    }
}

#[test]
fn snapshots_hold_after_a_round_trip_through_sqlite() {
    let scratch = Scratch::new();
    for name in WORLDS {
        assert_snapshots(scratch.load(name).world(), name);
        let mut reopened = Store::open(&scratch.path(&format!("{name}.db"))).unwrap();
        assert_snapshots(reopened.world(), name);
        assert!(!reopened.replay().unwrap().repaired, "{name}");
        assert_snapshots(reopened.world(), name);
    }
}

/// Turns a journal event back into the ingest record that would have produced it.
fn as_draft(event: &Event) -> Draft {
    Draft {
        event_type: event.event_type.clone(),
        record: event.record.clone(),
        record_order: event.record_order,
        content_hash: event.content_hash.clone(),
        structure: event.structure.clone(),
        content: event.content.clone().unwrap_or(json!({ "value": "gone" })),
    }
}

#[test]
fn redelivery_changes_nothing() {
    let scratch = Scratch::new();
    for name in WORLDS {
        let mut store = scratch.load(name);
        let before = store.export().unwrap();
        let drafts: Vec<_> = fixture_events(name).iter().rev().map(as_draft).collect();
        let receipts = store.append(&drafts, START_US).unwrap();
        assert!(receipts.iter().all(|r| r.already_recorded));
        // The redacted note was redelivered too. Its content must not come back.
        assert_eq!(store.export().unwrap(), before);
        assert_snapshots(store.world(), name);
    }
}

#[test]
fn ingest_candidates_rebuild_the_same_payloads() {
    let events = fixture_events("mini-lab");
    for line in fixture("mini-lab", "candidates.ndjson").lines() {
        let draft = Draft::from_ingest(serde_json::from_str(line).unwrap()).unwrap();
        let event = events.iter().find(|e| e.record == draft.record).unwrap();
        assert_eq!(event.structure, draft.structure);
        assert_eq!(event.content_hash, draft.content_hash);
    }
}

fn mutate(lines: &str, mutation: &Value) -> Result<Vec<Event>, Error> {
    let target = mutation["origin_seq"].as_i64().unwrap();
    let path = mutation["path"].as_str().unwrap();
    let mutated = lines.lines().map(|line| {
        let mut event: Value = serde_json::from_str(line).unwrap();
        if event["origin_seq"] != target {
            return line.to_owned();
        }
        let (parent, field) = path.rsplit_once('.').unwrap_or(("", path));
        let pointer = parent.split('.').filter(|p| !p.is_empty());
        let pointer: String = pointer.map(|p| format!("/{p}")).collect();
        let parent = event.pointer_mut(&pointer).unwrap();
        if mutation["remove"] == true {
            parent.as_object_mut().unwrap().remove(field);
        } else {
            parent[field] = mutation["value"].clone();
        }
        if path.starts_with("payload.structure.") {
            let payload = &event["payload"];
            event["content_hash"] = content_hash(&payload["structure"], &payload["content"]).into();
        }
        event.to_string()
    });
    ekifo_store::parse_events(&mutated.collect::<Vec<_>>().join("\n"))
}

fn append_records(store: &mut Store, records: &[Value]) -> Result<(), Error> {
    let drafts: Result<Vec<_>, _> = records
        .iter()
        .map(|record| Draft::from_ingest(record.clone()))
        .collect();
    store.append(&drafts?, START_US).map(|_| ())
}

#[test]
fn every_invalid_case_is_refused_with_its_exact_code() {
    let scratch = Scratch::new();
    let mut store = scratch.load("golden-replay");
    let before = store.export().unwrap();
    let lines = fixture("golden-replay", "events.ndjson");
    let doc: Value = serde_json::from_str(&fixture("golden-replay", "invalid-cases.json")).unwrap();
    let cases = doc["cases"].as_array().unwrap();
    for case in cases {
        let id = case["id"].as_str().unwrap();
        let path = scratch.path("mutated.db");
        let error = match case["records"].as_array() {
            Some(records) => append_records(&mut store, records).unwrap_err(),
            None => mutate(&lines, &case["mutate"])
                .and_then(|events| Store::create_with(&path, id, events))
                .err()
                .unwrap_or_else(|| panic!("{id} was accepted")),
        };
        assert_eq!(
            codes(&error),
            [case["expect_error"].as_str().unwrap()],
            "{id}"
        );
        assert!(!path.exists(), "{id} left a database behind");
        assert_eq!(store.export().unwrap(), before, "{id} changed the journal");
    }
    assert_eq!(cases.len(), 25);
}

#[test]
fn a_refused_batch_writes_nothing() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(1);
    let before = store.export().unwrap();
    let bad = note(9, 1, "unknown entity");
    let error = store
        .append(&[note(0, 1, "fine"), bad], START_US)
        .unwrap_err();
    assert_eq!(codes(&error), ["unknown_entity"]);
    assert_eq!(store.export().unwrap(), before);
    store.append(&[note(0, 1, "fine")], START_US).unwrap();
}

/// Committed without its redaction, such an event would keep the world from ever opening again.
#[test]
fn an_event_cannot_arrive_without_content() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(1);
    let before = store.export().unwrap();
    let mut empty = note(0, 1, "never recorded");
    empty.content = Value::Null;
    let error = store.append(&[empty], START_US).unwrap_err();
    assert_eq!(codes(&error), ["unexplained_redaction"]);
    let mut reopened = Store::open(&scratch.path("spaces.db")).unwrap();
    assert_eq!(reopened.export().unwrap(), before);
}

#[test]
fn a_record_cannot_change_its_content() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(1);
    store.append(&[note(0, 1, "todo")], START_US).unwrap();
    let again = store.append(&[note(0, 1, "todo")], START_US).unwrap();
    assert!(again[0].already_recorded);
    let error = store.append(&[note(0, 1, "doing")], START_US).unwrap_err();
    assert_eq!(codes(&error), ["record_conflict"]);
}

#[test]
fn a_status_revert_is_three_events() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(1);
    let head = store.world().head();
    for (rev, value) in [(1, "todo"), (2, "doing"), (3, "todo")] {
        store.append(&[note(0, rev, value)], START_US).unwrap();
    }
    assert_eq!(store.world().head(), head + 3);
    let values = store.world().events()[head as usize..].iter();
    let values: Vec<_> = values
        .map(|e| e.content.as_ref().unwrap()["value"].clone())
        .collect();
    assert_eq!(values, ["todo", "doing", "todo"]);
}

#[test]
fn time_never_runs_backwards_in_the_journal() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(1);
    store.append(&[note(0, 1, "early clock")], 5).unwrap();
    assert_eq!(store.world().last_ingested_us(), START_US);
}

#[test]
fn two_connections_see_each_others_events() {
    let scratch = Scratch::new();
    let mut first = scratch.with_spaces(1);
    let mut second = Store::open(&scratch.path("spaces.db")).unwrap();
    for rev in 1..=6 {
        let writer = if rev % 2 == 0 {
            &mut first
        } else {
            &mut second
        };
        writer.append(&[note(0, rev, "shared")], START_US).unwrap();
    }
    assert_eq!(first.export().unwrap(), second.export().unwrap());
    assert!(!first.replay().unwrap().repaired);
}

#[test]
fn a_bundle_restores_exactly_and_repeats_byte_for_byte() {
    let scratch = Scratch::new();
    for name in WORLDS {
        let mut original = scratch.load(name);
        let bundle = original.export().unwrap();
        assert_eq!(original.export().unwrap(), bundle);

        let path = scratch.path(&format!("{name}-restored.db"));
        let mut restored = Store::import(&path, &bundle).unwrap();
        assert_eq!(restored.name(), name);
        assert_eq!(restored.export().unwrap(), bundle);
        assert_eq!(restored.replay().unwrap(), original.replay().unwrap());
        assert_snapshots(restored.world(), name);
    }
}

#[test]
fn a_restored_world_writes_under_its_own_origin() {
    let scratch = Scratch::new();
    let mut original = scratch.with_spaces(1);
    let path = scratch.path("copy.db");
    let mut copy = Store::import(&path, &original.export().unwrap()).unwrap();
    original.append(&[note(0, 1, "here")], START_US).unwrap();
    copy.append(&[note(0, 1, "there")], START_US).unwrap();
    let origin = |store: &Store| store.world().events().last().unwrap().origin_id.clone();
    assert_ne!(origin(&original), origin(&copy));
}

#[test]
fn a_damaged_bundle_or_taken_path_is_refused() {
    let scratch = Scratch::new();
    let bundle = scratch.load("mini-lab").export().unwrap();
    let path = scratch.path("restored.db");
    let cut = &bundle[..bundle.len() - 10];
    for damaged in [&bundle.replace("22.4", "22.5"), cut, "", "{}"] {
        assert!(Store::import(&path, damaged).is_err());
        assert!(!path.exists());
    }
    fs::write(&path, "someone else's file").unwrap();
    assert!(matches!(Store::import(&path, &bundle), Err(Error::Io(_))));
    assert_eq!(fs::read_to_string(&path).unwrap(), "someone else's file");
    assert!(Store::open(&path).is_err());
}

#[test]
fn the_registry_source_must_exist_before_it_is_used() {
    let scratch = Scratch::new();
    let mut store = Store::create(&scratch.path("empty.db"), "empty").unwrap();
    let error = store.append(&[common::space(0)], START_US).unwrap_err();
    assert_eq!(codes(&error), ["unknown_source"]);
    store
        .append(&[common::register(REGISTRY)], START_US)
        .unwrap();
}
