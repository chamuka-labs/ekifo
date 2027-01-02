//! ADR-009: one database writes a world. Others hold copies of its journal and send it claims.

mod common;

use common::{START_US, Scratch, differences, draft, entity, register, space, state};
use ekifo_core::{At, Batch, Draft, Freshness, Lens, RecordId, SourceHealth, ValueAxis};
use ekifo_store::{Absence, Store};
use serde_json::{Value, json};

const SECOND_US: i64 = 1_000_000;
const MINUTE_US: i64 = 60 * SECOND_US;
const NOTE: &str = "space.note";

/// An assertion ID of `source`, which may not hold the colon of a source ID.
fn claim_id(source: &str, rest: &str) -> String {
    format!("as:{}-{rest}", source.trim_start_matches("src:"))
}

/// One line of input, as a device would send it.
fn line(
    source: &str,
    event_type: &str,
    (key, rev): (&str, i64),
    (structure, content): (Value, Value),
) -> Value {
    let record = RecordId {
        source_id: source.into(),
        record_key: key.into(),
        record_rev: rev,
        record_part: 0,
    };
    let draft = Draft::new(event_type, record, structure, content).unwrap();
    json!({
        "schema": "ekifo.ingest.v0",
        "event_type": event_type,
        "source_id": source,
        "record_key": key,
        "record_rev": rev,
        "record_part": 0,
        "record_order": 0,
        "content_hash": draft.content_hash,
        "payload": { "structure": draft.structure, "content": draft.content },
    })
}

fn registration(source: &str) -> Value {
    let draft = register(source);
    line(
        source,
        "source.registered",
        (&format!("source/{source}"), 1),
        (draft.structure, draft.content),
    )
}

/// What a source says about space `n`, valid from `from_us` after the start.
fn said(source: &str, n: u32, rev: i64, value: &str, from_us: i64) -> Value {
    let structure = json!({
        "assertion_id": claim_id(source, &format!("{n}-{rev}")),
        "entity_id": entity(n),
        "property": NOTE,
        "unit": null,
        "epistemic_kind": "reported",
        "quality": "good",
        "valid_from_us": START_US + from_us,
        "derivation_inputs": [],
    });
    let key = format!("note/{n}");
    let content = json!({ "value": value });
    line(source, "component.set", (&key, rev), (structure, content))
}

fn related(source: &str, key: &str, (parent, child): (u32, u32)) -> Value {
    let structure = json!({
        "assertion_id": claim_id(source, "inside"),
        "subject_id": entity(parent),
        "predicate": "contains",
        "object_id": entity(child),
        "epistemic_kind": "reported",
        "quality": "good",
        "valid_from_us": START_US,
        "derivation_inputs": [],
    });
    line(source, "relation.added", (key, 1), (structure, json!({})))
}

fn batch(lines: &[Value]) -> Batch {
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    Batch::read(text.as_bytes()).unwrap()
}

fn snapshot(id: &str, lines: &[Value]) -> Batch {
    let mut lines = lines.to_vec();
    for line in &mut lines {
        line["batch"] = json!({ "batch_id": id, "completeness": "complete" });
    }
    batch(&lines)
}

/// A writer that knows two rooms.
fn writer(scratch: &Scratch, name: &str) -> Store {
    let mut store = Store::create(&scratch.path(name), "writer").unwrap();
    let drafts = [register("src:registry"), space(0), space(1)];
    store.append(&drafts, START_US).unwrap();
    store
}

fn at(store: &Store, us: i64, seq: i64) -> At {
    assert!(seq <= store.world().head());
    At {
        valid_at_us: us,
        known_at_seq: seq,
        evaluated_at_us: us,
    }
}

fn note_of(store: &Store, n: u32) -> ValueAxis {
    let now_us = START_US + 60 * MINUTE_US;
    let view = store.world().view(at(store, now_us, store.world().head()));
    let answer = view.resolve(&entity(n), NOTE, Lens::Current);
    answer.resolution.value
}

fn from_registry(event_type: &str, key: &str, rev: i64, structure: Value) -> Draft {
    let content = match event_type {
        "conflict.resolved" => json!({ "reason": "Synthetic decision." }),
        _ => json!({ "description": "Synthetic policy." }),
    };
    draft(event_type, key, rev, structure, content)
}

fn decision(rev: i64, chosen: &str, superseded: &str) -> Draft {
    let structure = json!({
        "entity_id": entity(0),
        "property": NOTE,
        "chosen_assertion_id": claim_id(chosen, "0-1"),
        "superseded_assertion_ids": [claim_id(superseded, "0-1")],
    });
    from_registry("conflict.resolved", "decision/0", rev, structure)
}

fn policy(version: i64, ttl_us: i64) -> Draft {
    let structure = json!({
        "policy_id": "pol:writer",
        "policy_version": version,
        "clock_skew_us": MINUTE_US,
        "freshness_ttl": [{ "property": NOTE, "ttl_us": ttl_us }],
        "expected": [],
    });
    from_registry("policy.activated", "policy", version, structure)
}

#[test]
fn a_copy_answers_like_its_writer_at_every_position() {
    let scratch = Scratch::new();
    let mut original = writer(&scratch, "writer.db");
    // The four cases that diverged when two journals were merged: decisions, policies, a claim dated
    // ahead of its writer's clock and a monitored source.
    let monitored = json!({
        "registered_source_id": "src:watched",
        "monitored": true,
        "heartbeat_timeout_us": 5 * MINUTE_US,
    });
    let label = json!({ "label": "Synthetic source" });
    let watched = draft("source.registered", "source/watched", 1, monitored, label);
    original
        .append(&[watched, policy(1, SECOND_US)], START_US)
        .unwrap();
    for (source, value) in [("src:a", "left"), ("src:b", "right")] {
        let claims = [registration(source), said(source, 0, 1, value, 1)];
        original.ingest(&batch(&claims), START_US + 1).unwrap();
    }
    let early = [said("src:a", 1, 1, "early", 5 * MINUTE_US)];
    original.ingest(&batch(&early), START_US + 2).unwrap();
    let decisions = [
        decision(1, "src:a", "src:b"),
        decision(2, "src:b", "src:a"),
        policy(2, 60 * MINUTE_US),
    ];
    original.append(&decisions, START_US + MINUTE_US).unwrap();
    let heard = [said("src:watched", 0, 1, "right", 2)];
    original
        .ingest(&batch(&heard), START_US + MINUTE_US)
        .unwrap();

    let bundle = original.export().unwrap();
    let copy = Store::import(&scratch.path("copy.db"), &bundle).unwrap();

    // The four effects are there to be copied.
    let head = copy.world().head();
    let settled = copy
        .world()
        .view(at(&copy, START_US + 120 * MINUTE_US, head));
    let answer = settled.resolve(&entity(0), NOTE, Lens::Current);
    let right = ValueAxis::Known {
        value: json!("right"),
        unit: None,
    };
    assert_eq!(answer.resolution.value, right);
    assert!(matches!(
        answer.resolution.freshness,
        Freshness::Stale { .. }
    ));
    assert!(matches!(
        answer.resolution.source_health,
        SourceHealth::Unreachable { .. }
    ));
    assert_eq!(note_of(&copy, 1), ValueAxis::Unknown);

    assert_eq!(copy.world().head(), original.world().head());
    let instants = [1, MINUTE_US + 1, 10 * MINUTE_US, 120 * MINUTE_US].map(|us| START_US + us);
    for us in instants {
        let found = differences(&state(original.world(), us), &state(copy.world(), us));
        assert_eq!(found, Vec::<&str>::new(), "at {us}");
        for seq in 1..=original.world().head() {
            let answers = |store: &Store| {
                let view = store.world().view(at(store, us, seq));
                [0, 1].map(|n| {
                    view.knows(&entity(n))
                        .then(|| view.resolve(&entity(n), NOTE, Lens::Current).resolution)
                })
            };
            assert_eq!(answers(&copy), answers(&original), "seq {seq} at {us}");
        }
    }
}

#[test]
fn batches_sent_late_twice_and_out_of_order_arrive_once() {
    let scratch = Scratch::new();
    // Written while the two devices and the writer could not reach each other.
    let a_first = batch(&[registration("src:a"), said("src:a", 0, 1, "closed", 1)]);
    let a_second = batch(&[said("src:a", 0, 2, "left", 2)]);
    let b_only = batch(&[registration("src:b"), said("src:b", 0, 1, "right", 2)]);
    let now = START_US + MINUTE_US;

    let mut straight = writer(&scratch, "straight.db");
    for sent in [&a_first, &b_only, &a_second] {
        straight.ingest(sent, now).unwrap();
    }
    for again in [&a_first, &b_only] {
        assert_eq!(straight.ingest(again, now).unwrap().appended, 0);
    }

    let mut jumbled = writer(&scratch, "jumbled.db");
    jumbled.ingest(&b_only, now).unwrap();
    let head = jumbled.world().head();
    let refused = jumbled.ingest(&a_second, now).unwrap_err();
    assert_eq!(refused.to_string(), "refused: line 1: unknown_source");
    assert_eq!(jumbled.world().head(), head);
    for sent in [&a_first, &a_second, &a_first] {
        jumbled.ingest(sent, now).unwrap();
    }

    let later = START_US + 2 * MINUTE_US;
    let found = differences(
        &state(straight.world(), later),
        &state(jumbled.world(), later),
    );
    assert_eq!(found, Vec::<&str>::new());
    assert!(matches!(note_of(&jumbled, 0), ValueAxis::Conflict { .. }));
}

#[test]
fn a_device_cannot_send_a_decision_a_policy_or_a_redaction() {
    for event_type in ["conflict.resolved", "policy.activated", "payload.redacted"] {
        let mut sent = said("src:a", 0, 1, "text", 1);
        sent["event_type"] = event_type.into();
        let refused = Batch::read(sent.to_string().as_bytes()).unwrap_err();
        assert_eq!(refused.codes, ["schema_violation"], "{event_type}");
    }
}

#[test]
fn only_a_journal_that_continues_the_copy_may_replace_it() {
    let scratch = Scratch::new();
    let mut original = writer(&scratch, "writer.db");
    let claim = [registration("src:a"), said("src:a", 0, 1, "first", 1)];
    original.ingest(&batch(&claim), START_US).unwrap();
    let older = original.export().unwrap();
    let mut copy = Store::import(&scratch.path("copy.db"), &older).unwrap();
    let mut fork = Store::import(&scratch.path("fork.db"), &older).unwrap();

    let more = [said("src:a", 0, 2, "second", 2)];
    original.ingest(&batch(&more), START_US + 1).unwrap();
    let newer = original.export().unwrap();
    copy.continued_by(&older).unwrap();
    copy.continued_by(&newer).unwrap();

    let mut current = Store::import(&scratch.path("current.db"), &newer).unwrap();
    let behind = current.continued_by(&older).unwrap_err();
    assert!(behind.to_string().contains("does not continue"), "{behind}");

    // Written to apart, even with the very same claim: another writer history.
    fork.ingest(&batch(&more), START_US + 2).unwrap();
    let apart = fork.continued_by(&newer).unwrap_err();
    assert!(apart.to_string().contains("does not continue"), "{apart}");
}

/// What ADR-010 cannot tell: an old snapshot that is no smaller and lists no older revision.
#[test]
fn a_late_snapshot_that_looks_current_still_takes_back_newer_records() {
    let scratch = Scratch::new();
    let mut store = writer(&scratch, "writer.db");
    let registered = registration("src:a");
    let older = snapshot("one", &[registered.clone(), said("src:a", 0, 1, "then", 1)]);
    let newer = snapshot("two", &[registered, said("src:a", 1, 1, "now", 2)]);

    store.ingest(&newer, START_US).unwrap();
    let late = store.ingest(&older, START_US + 1).unwrap();

    assert_eq!((late.absence, late.retracted), (Absence::Applied, 1));
    assert_eq!(note_of(&store, 1), ValueAxis::Unknown);
}

#[test]
fn of_two_relations_that_cannot_both_hold_the_later_batch_is_refused() {
    let scratch = Scratch::new();
    let a = batch(&[registration("src:a"), related("src:a", "in/1", (0, 1))]);
    let b = batch(&[registration("src:b"), related("src:b", "in/0", (1, 0))]);
    for (name, first, second) in [("ab.db", &a, &b), ("ba.db", &b, &a)] {
        let mut store = writer(&scratch, name);
        store.ingest(first, START_US).unwrap();
        let head = store.world().head();
        let refused = store.ingest(second, START_US).unwrap_err();
        assert_eq!(refused.to_string(), "refused: line 2: containment_cycle");
        assert_eq!(store.world().head(), head);
    }
}
