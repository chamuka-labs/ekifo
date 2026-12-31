//! Append-only protection, redaction and graph rules.

mod common;

use std::collections::BTreeMap;

use common::{REGISTRY, START_US, Scratch, codes, contains, draft, entity, holds, note, raw_bytes};
use ekifo_core::{At, Lens, Placement, ValueAxis, World};
use ekifo_store::{Error, Store};
use rusqlite::Connection;
use serde_json::json;

const SECRET: &str = "sentinel-value-to-erase";

fn columns_with(seq: &str, event_id: &str, origin_seq: &str, record_key: &str) -> String {
    format!(
        "INSERT OR REPLACE INTO events SELECT {seq}, {event_id}, event_type, ingested_us, origin_id,
            {origin_seq}, source_id, {record_key}, record_rev, record_part, record_order, 'forged'
        FROM events WHERE seq = 3"
    )
}

/// Another tool may open the file without `recursive_triggers`, so both settings have to hold.
#[test]
fn the_journal_resists_update_delete_and_replace() {
    let scratch = Scratch::new();
    let mut store = scratch.load("golden-replay");
    let before = store.export().unwrap();
    let (new_seq, new_id, new_origin, new_key) = ("999", "'new'", "999", "'new'");
    let attempts = [
        "UPDATE events SET ingested_us = 0 WHERE seq = 3".to_owned(),
        "DELETE FROM events WHERE seq = 3".to_owned(),
        // Each of these collides on exactly one unique key.
        columns_with("seq", new_id, new_origin, new_key),
        columns_with(new_seq, "event_id", new_origin, new_key),
        columns_with(new_seq, new_id, "origin_seq", new_key),
        columns_with(new_seq, new_id, new_origin, "record_key"),
        "DELETE FROM event_payloads WHERE seq = 3".to_owned(),
        "INSERT OR REPLACE INTO event_payloads VALUES (3, '{}', '{}')".to_owned(),
        "UPDATE event_payloads SET content = '{}' WHERE seq = 3".to_owned(),
        "UPDATE event_payloads SET content = NULL WHERE seq = 3".to_owned(),
        "UPDATE event_payloads SET content = NULL, structure = '{}' WHERE seq = 26".to_owned(),
        "UPDATE event_payloads SET content = '{\"value\":1}' WHERE seq = 26".to_owned(),
    ];
    for recursive in [false, true] {
        let raw = Connection::open(scratch.path("golden-replay.db")).unwrap();
        raw.pragma_update(None, "recursive_triggers", recursive)
            .unwrap();
        for sql in &attempts {
            let error = raw.execute(sql, []).unwrap_err().to_string();
            assert!(error.contains("append-only"), "{sql}: {error}");
        }
    }
    let mut reopened = Store::open(&scratch.path("golden-replay.db")).unwrap();
    assert_eq!(reopened.export().unwrap(), before);
}

#[test]
fn redaction_erases_content_and_replay_still_works() {
    let scratch = Scratch::new();
    let path = scratch.path("spaces.db");
    let mut store = scratch.with_spaces(2);
    let secret = note(0, 1, SECRET);
    let receipt = store
        .append(std::slice::from_ref(&secret), START_US)
        .unwrap()
        .remove(0);
    store.append(&[note(1, 1, "kept")], START_US).unwrap();
    assert!(holds(&raw_bytes(&path), SECRET));
    let hash = store
        .world()
        .find_event(&receipt.event_id)
        .unwrap()
        .content_hash
        .clone();

    store
        .redact(&receipt.event_id, REGISTRY, "Erasure request.", START_US)
        .unwrap();
    assert!(
        !holds(&raw_bytes(&path), SECRET),
        "content survives on disk"
    );

    // A late copy of the original record must not bring the content back.
    assert!(store.append(&[secret], START_US).unwrap()[0].already_recorded);
    drop(store);
    assert!(!holds(&raw_bytes(&path), SECRET));

    let mut store = Store::open(&path).unwrap();
    assert!(!store.replay().unwrap().repaired);
    let event = store.world().find_event(&receipt.event_id).unwrap();
    assert_eq!(
        (event.content.is_none(), &event.content_hash),
        (true, &hash)
    );
    // Redaction reaches queries as of before it happened as well.
    for known_at_seq in [receipt.seq, store.world().head()] {
        let view = store.world().view(At {
            valid_at_us: START_US + 1,
            known_at_seq,
            evaluated_at_us: START_US + 1,
        });
        let answer = view.resolve(&entity(0), "space.note", Lens::Current);
        assert_eq!(answer.resolution.value, ValueAxis::Redacted);
    }
    let bundle = store.export().unwrap();
    assert!(!bundle.contains(SECRET));
    let copy = Store::import(&scratch.path("copy.db"), &bundle).unwrap();
    assert_eq!(copy.world().head(), store.world().head());
}

#[test]
fn redaction_says_when_a_reader_blocks_the_log() {
    let scratch = Scratch::new();
    let path = scratch.path("spaces.db");
    let mut store = scratch.with_spaces(1);
    let receipt = store
        .append(&[note(0, 1, SECRET)], START_US)
        .unwrap()
        .remove(0);
    let reader = Connection::open(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM events;")
        .unwrap();
    let blocked = store.redact(&receipt.event_id, REGISTRY, "Erasure.", START_US);
    assert!(matches!(blocked, Err(Error::RedactionNotFlushed)));

    reader.execute_batch("COMMIT").unwrap();
    store
        .redact(&receipt.event_id, REGISTRY, "Trying again.", START_US)
        .unwrap();
    assert!(!holds(&raw_bytes(&path), SECRET));
}

#[test]
fn only_known_events_can_be_redacted() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(1);
    let error = store
        .redact(&entity(7), REGISTRY, "Typo.", START_US)
        .unwrap_err();
    assert_eq!(codes(&error), ["unknown_event"]);
}

#[test]
fn a_cycle_needs_one_common_instant() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(3);
    let edges = [
        contains(("a", 1), (0, 1), (0, Some(100))),
        contains(("b", 1), (1, 2), (50, Some(200))),
    ];
    store.append(&edges, START_US).unwrap();
    // Every pair overlaps here, but no instant belongs to all three edges.
    let apart = contains(("c", 1), (2, 0), (100, Some(300)));
    store.append(&[apart], START_US).unwrap();

    let closing = contains(("d", 1), (2, 0), (99, Some(100)));
    let error = store.append(&[closing], START_US).unwrap_err();
    assert_eq!(codes(&error), ["containment_cycle"]);
}

#[test]
fn an_entity_has_one_spatial_parent_at_a_time() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(3);
    let first = contains(("a", 1), (0, 2), (0, Some(100)));
    let next = contains(("b", 1), (1, 2), (100, None));
    store.append(&[first, next], START_US).unwrap();
    let error = store
        .append(&[contains(("c", 1), (0, 2), (150, Some(151)))], START_US)
        .unwrap_err();
    assert_eq!(codes(&error), ["multiple_spatial_parents"]);
}

/// Withdrawing a move makes the earlier placement hold again, which can close a cycle.
#[test]
fn a_retraction_cannot_reopen_a_cycle() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(3);
    let history = [
        contains(("a", 1), (0, 1), (0, None)),
        contains(("a", 2), (2, 1), (100, None)),
        contains(("b", 1), (1, 0), (100, None)),
    ];
    store.append(&history, START_US).unwrap();
    let retraction = draft(
        "assertion.retracted",
        "a/retraction",
        1,
        json!({ "target_assertion_id": "as:a-2" }),
        json!({ "reason": "Recorded by mistake." }),
    );
    let error = store.append(&[retraction], START_US).unwrap_err();
    assert_eq!(codes(&error), ["containment_cycle"]);
    assert!(!store.replay().unwrap().repaired);
}

#[test]
fn an_alias_cannot_join_a_path_into_a_cycle() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(3);
    let edge = contains(("a", 1), (0, 1), (0, None));
    let tail = contains(("b", 1), (1, 2), (0, None));
    store.append(&[edge, tail], START_US).unwrap();
    let alias = draft(
        "entity.aliased",
        "alias/2",
        1,
        json!({ "entity_id": entity(2), "canonical_entity_id": entity(0) }),
        json!({}),
    );
    let error = store.append(&[alias], START_US).unwrap_err();
    assert_eq!(codes(&error), ["containment_cycle"]);
}

#[test]
fn replay_repairs_a_projection_that_drifted() {
    let scratch = Scratch::new();
    let mut store = scratch.load("mini-lab");
    let raw = Connection::open(scratch.path("mini-lab.db")).unwrap();
    raw.execute("DELETE FROM assertion_versions WHERE seq = 38", [])
        .unwrap();
    assert!(store.replay().unwrap().repaired);
    assert!(!store.replay().unwrap().repaired);
}

/// The rows are the bitemporal record itself: a correction closes one and opens another.
#[test]
fn projections_keep_what_was_known_before_a_correction() {
    let scratch = Scratch::new();
    drop(scratch.load("golden-replay"));
    let raw = Connection::open(scratch.path("golden-replay.db")).unwrap();
    let mut statement = raw
        .prepare(
            "SELECT value FROM assertion_versions WHERE property = 'intent.status'
                AND known_from <= ?1 AND (known_to IS NULL OR known_to > ?1)
                AND valid_from_us <= ?2 AND (valid_to_us IS NULL OR valid_to_us > ?2)",
        )
        .unwrap();
    let mut status = |seq: i64| {
        let instant = START_US + 600_000_000;
        let rows = statement
            .query_map([seq, instant], |row| row.get(0))
            .unwrap();
        rows.collect::<Result<Vec<String>, _>>().unwrap()
    };
    assert_eq!(status(14), ["\"todo\""]);
    assert_eq!(status(15), ["\"doing\""]);
    assert_eq!(status(16), ["\"todo\""]);
}

const SPACES: u32 = 5;
const INSTANTS: i64 = 10;

/// Whether some instant has an entity with two parents or one that contains itself, by brute force.
fn breaks_a_rule(world: &World) -> bool {
    (0..INSTANTS).any(|t| {
        let view = world.view(At {
            valid_at_us: START_US + t,
            known_at_seq: world.head(),
            evaluated_at_us: START_US,
        });
        let mut parents = BTreeMap::new();
        let edges = view.edges(Lens::Current).into_keys();
        let two_parents = edges
            .filter(|(parent, _, child)| parents.insert(*child, *parent).is_some())
            .count()
            > 0;
        let climbs_forever = parents.keys().any(|start| {
            let mut node = Some(start);
            (0..=SPACES).for_each(|_| node = node.and_then(|n| parents.get(n)));
            node.is_some()
        });
        two_parents || climbs_forever
    })
}

/// The SQL rules must refuse exactly the events that brute force over every instant refuses.
#[test]
fn graph_rules_agree_with_checking_every_instant() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(SPACES);
    let mut state = 7_u64;
    let mut random = |bound: i64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        i64::try_from((state >> 33) % bound.unsigned_abs()).unwrap()
    };
    let (mut accepted, mut refused) = (0, 0);
    for step in 0..400 {
        let from = random(INSTANTS);
        let to = (random(3) > 0).then(|| from + 1 + random(4));
        let ends = (random(5) as u32, random(5) as u32);
        let key = format!("move-{}", random(12));
        let known = store.world().events().iter().filter_map(|e| e.assertion());
        let known: Vec<_> = known.map(|a| a.assertion_id.clone()).collect();
        let draft = if step % 4 == 3 && !known.is_empty() {
            let target = &known[random(known.len() as i64) as usize];
            let structure = json!({ "target_assertion_id": target });
            let reason = json!({ "reason": "Random." });
            draft(
                "assertion.retracted",
                &format!("undo-{step}"),
                1,
                structure,
                reason,
            )
        } else {
            contains((&key, step + 1), ends, (from, to))
        };
        let events = store.world().events().to_vec();
        match store.append(std::slice::from_ref(&draft), START_US) {
            Ok(_) => {
                accepted += 1;
                assert!(!breaks_a_rule(store.world()), "step {step} was let through");
            }
            Err(error) => {
                refused += 1;
                assert!(!error.problems().is_empty(), "{error}");
                let mut without_rules = World::replay(events).unwrap();
                let place = Placement {
                    seq: without_rules.head() + 1,
                    origin_id: "origin:brute-force".into(),
                    origin_seq: 1,
                    event_id: entity(900),
                    ingested_us: START_US,
                };
                without_rules.apply(draft.place(place).unwrap()).unwrap();
                assert!(breaks_a_rule(&without_rules), "step {step}: {error}");
            }
        }
    }
    assert!(accepted > 50 && refused > 50, "{accepted} and {refused}");
    assert!(!store.replay().unwrap().repaired);
}
