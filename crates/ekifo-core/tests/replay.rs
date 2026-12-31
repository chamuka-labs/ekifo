//! Replay parity with the frozen G0 fixtures.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use ekifo_core::{
    At, Event, Lens, Limits, Neighborhood, Resolution, Signal, ValueAxis, World, canonical, diff,
    radar,
};
use serde_json::Value;

const WORLDS: [&str; 3] = ["golden-replay", "mini-lab", "small-farm"];
const ROOM: &str = "01ba60d3-3800-780b-804e-6841936d5cee";
const TASK: &str = "01ba60d3-3800-754a-849f-165eb1c6e4f2";
const MINUTE_US: i64 = 60_000_000;

fn fixture(world: &str, file: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    fs::read_to_string(root.join(world).join(file)).unwrap()
}

fn json_lines(world: &str) -> Vec<Value> {
    let text = fixture(world, "events.ndjson");
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn events(world: &str) -> Vec<Event> {
    let lines = json_lines(world).into_iter();
    lines.map(|line| Event::from_json(line).unwrap()).collect()
}

fn replay(world: &str) -> World {
    World::replay(events(world)).unwrap()
}

struct Snapshot {
    id: String,
    entity_id: String,
    property: String,
    lens: Lens,
    at: At,
    expect: Value,
}

fn snapshots(world: &str) -> Vec<Snapshot> {
    let doc: Value = serde_json::from_str(&fixture(world, "snapshots.json")).unwrap();
    let list = doc["snapshots"].as_array().unwrap().iter();
    list.map(|s| {
        let query = &s["query"];
        let lens = query.get("lens").cloned();
        Snapshot {
            id: format!("{world}/{}", s["id"].as_str().unwrap()),
            entity_id: query["entity_id"].as_str().unwrap().to_owned(),
            property: query["property"].as_str().unwrap().to_owned(),
            lens: lens.map_or(Lens::Current, |l| serde_json::from_value(l).unwrap()),
            at: At {
                valid_at_us: query["valid_at_us"].as_i64().unwrap(),
                known_at_seq: query["known_at_seq"].as_i64().unwrap(),
                evaluated_at_us: query["evaluated_at_us"].as_i64().unwrap(),
            },
            expect: s["expect"].clone(),
        }
    })
    .collect()
}

fn resolve(world: &World, snapshot: &Snapshot) -> Resolution {
    let view = world.view(snapshot.at);
    view.resolve(&snapshot.entity_id, &snapshot.property, snapshot.lens)
        .resolution
}

#[test]
fn every_snapshot_matches_exactly() {
    let mut checked = 0;
    for name in WORLDS {
        let world = replay(name);
        for snapshot in snapshots(name) {
            let actual = serde_json::to_value(resolve(&world, &snapshot)).unwrap();
            assert_eq!(actual, snapshot.expect, "{}", snapshot.id);
            checked += 1;
        }
    }
    assert_eq!(checked, 40);
}

#[test]
fn events_round_trip_and_digests_hold() {
    for name in WORLDS {
        for (raw, event) in json_lines(name).into_iter().zip(events(name)) {
            let raw = canonical::normalize(raw).unwrap();
            assert_eq!(event.to_line(), canonical::to_canonical(&raw));
            let Some(content) = &event.content else {
                continue;
            };
            let digest = canonical::content_hash(&event.structure, content);
            assert_eq!(digest, event.content_hash, "{name} seq {}", event.seq);
        }
    }
}

/// Asking a full world about an earlier position must equal asking a world that stopped there.
#[test]
fn known_at_equals_replaying_a_prefix() {
    for name in WORLDS {
        let full = replay(name);
        // Redaction reaches back in time on purpose, so both sides start from redacted content.
        let all = full.events().to_vec();
        for cut in 1..=all.len() {
            let mut prefix = World::default();
            for event in &all[..cut] {
                prefix.apply(event.clone()).unwrap();
            }
            assert_same_answers(&full, &prefix, name);
        }
    }
}

fn assert_same_answers(full: &World, prefix: &World, name: &str) {
    let seq = prefix.head();
    let subjects: BTreeSet<_> = snapshots(name)
        .into_iter()
        .map(|s| (s.entity_id, s.property))
        .collect();
    let instants: BTreeSet<_> = full
        .events()
        .iter()
        .filter_map(|e| e.assertion())
        .flat_map(|a| [a.valid_from_us - 1, a.valid_from_us])
        .collect();
    for valid_at_us in instants {
        let at = At {
            valid_at_us,
            known_at_seq: seq,
            evaluated_at_us: valid_at_us,
        };
        let (a, b) = (full.view(at), prefix.view(at));
        for (entity, property) in &subjects {
            let left = a.resolve(entity, property, Lens::Current).resolution;
            let right = b.resolve(entity, property, Lens::Current).resolution;
            assert_eq!(left, right, "{name} seq {seq} {property} at {valid_at_us}");
        }
        let keys = |view: &ekifo_core::View| {
            let edges = view.edges(Lens::Current);
            edges.keys().map(|k| format!("{k:?}")).collect::<Vec<_>>()
        };
        assert_eq!(
            keys(&a),
            keys(&b),
            "{name} seq {seq} edges at {valid_at_us}"
        );
    }
}

#[test]
fn status_revert_keeps_all_three_states() {
    let world = replay("golden-replay");
    let head = world.head();
    let start = 1_900_000_000_000_000;
    let status = |minutes: i64| {
        let valid_at_us = start + minutes * MINUTE_US;
        let view = world.view(At {
            valid_at_us,
            known_at_seq: head,
            evaluated_at_us: valid_at_us,
        });
        let answer = view.resolve(TASK, "intent.status", Lens::Current);
        let assertion = answer.evidence[0].assertion().unwrap();
        let ValueAxis::Known { value, .. } = answer.resolution.value else {
            panic!("status is known");
        };
        (value, assertion.assertion_id.clone())
    };
    assert_eq!(status(1), ("todo".into(), "as:status-todo-1".into()));
    assert_eq!(status(2), ("doing".into(), "as:status-doing".into()));
    assert_eq!(status(3), ("todo".into(), "as:status-todo-2".into()));
}

#[test]
fn freshness_depends_only_on_evaluated_at() {
    let world = replay("mini-lab");
    let stale = snapshots("mini-lab").swap_remove(0);
    let at = |evaluated_at_us| Snapshot {
        id: String::new(),
        entity_id: stale.entity_id.clone(),
        property: stale.property.clone(),
        lens: stale.lens,
        at: At {
            evaluated_at_us,
            ..stale.at
        },
        expect: Value::Null,
    };
    let since_us = stale.expect["freshness"]["since_us"].as_i64().unwrap();
    let json = |e| serde_json::to_value(resolve(&world, &at(e))).unwrap();
    assert_eq!(json(since_us)["freshness"]["status"], "Fresh");
    assert_eq!(json(since_us + 1)["freshness"]["status"], "Stale");
    assert_eq!(json(since_us)["value"], json(since_us + 1)["value"]);
}

fn head_view_at(world: &World) -> At {
    At {
        valid_at_us: world.last_ingested_us(),
        known_at_seq: world.head(),
        evaluated_at_us: world.last_ingested_us(),
    }
}

fn around(world: &World, entity: &str, limits: Limits) -> Neighborhood {
    let view = world.view(head_view_at(world));
    view.neighborhood(entity, Lens::Current, limits).unwrap()
}

#[test]
fn neighborhood_is_bounded_and_says_when_it_is_cut() {
    let world = replay("mini-lab");
    let room = "01ba60d3-3800-7cb5-891f-1dd0404877d1";
    let one = around(&world, room, Limits::ONE_HOP);
    let two = around(&world, room, Limits::TWO_HOPS);
    assert_eq!((one.nodes.len(), one.edges.len()), (5, 4));
    assert!(one.truncated, "the graph goes on past one hop");
    assert!(two.nodes.len() > one.nodes.len());
    assert!(two.nodes.iter().all(|n| n.depth <= 2));

    let everything = around(&world, room, Limits::hops(20));
    assert!(!everything.truncated);
    // Goal and task hang together with the experiment, so the whole lab is one component.
    assert_eq!(everything.nodes.len(), world.entities().len());

    let few_nodes = Limits {
        nodes: 3,
        ..Limits::hops(20)
    };
    let few_edges = Limits {
        edges: 2,
        ..Limits::hops(20)
    };
    let cut = around(&world, room, few_nodes);
    assert!(cut.truncated && cut.nodes.len() == 3);
    let cut = around(&world, room, few_edges);
    assert!(cut.truncated && cut.edges.len() == 2);
}

#[test]
fn neighborhood_needs_a_known_entity() {
    let world = replay("golden-replay");
    let mut at = head_view_at(&world);
    at.known_at_seq = 6;
    let view = world.view(at);
    assert!(
        view.neighborhood(ROOM, Lens::Current, Limits::default())
            .is_none()
    );
}

#[test]
fn radar_reports_gap_conflict_and_staleness_with_evidence() {
    let world = replay("mini-lab");
    let items = radar(&world.view(head_view_at(&world)));
    let signals: BTreeSet<_> = items
        .iter()
        .flat_map(|i| &i.signals)
        .map(|s| format!("{s:?}"))
        .collect();
    for signal in [Signal::Gap, Signal::Conflict, Signal::Stale] {
        assert!(signals.contains(&format!("{signal:?}")), "{signal:?}");
    }
    assert!(items.iter().all(|item| !item.evidence.is_empty()));
}

#[test]
fn diff_shows_a_revert_even_though_the_value_is_equal() {
    let world = replay("golden-replay");
    let at = |known_at_seq| At {
        known_at_seq,
        ..head_view_at(&world)
    };
    let changes = diff(&world.view(at(14)), &world.view(at(16)));
    let [change] = changes.values_changed.as_slice() else {
        panic!("one change");
    };
    assert_eq!(
        change.before.resolution.value,
        change.after.resolution.value
    );
    assert_ne!(change.before.evidence, change.after.evidence);
    assert!(diff(&world.view(at(16)), &world.view(at(16))).is_empty());
}

/// Out-of-order revisions and retractions, checked against the rule applied from scratch.
#[test]
fn incremental_revisions_match_the_rule() {
    let base = events("golden-replay").swap_remove(14);
    let mut world = World::default();
    for event in events("golden-replay").into_iter().take(13) {
        world.apply(event).unwrap();
    }
    let start = 1_900_000_000_000_000;
    // (revision, start) pairs with late, early and equal starts. A negative number retracts that revision.
    let steps = [
        (5, 50),
        (2, 20),
        (9, 90),
        (7, 10),
        (3, 95),
        (-7, 0),
        (8, 85),
        (1, 1),
        (6, 60),
        (-9, 0),
        (4, 20),
        (-2, 0),
        (10, 55),
        (-8, 0),
        (-10, 0),
    ];
    let mut live: Vec<(i64, i64)> = Vec::new();
    for (rev, offset) in steps {
        let seq = world.head() + 1;
        let mut json = base.to_json();
        json["seq"] = seq.into();
        json["origin_seq"] = seq.into();
        json["event_id"] = format!("00000000-0000-7000-8000-{seq:012}").into();
        if rev > 0 {
            live.push((rev, offset));
            json["record_rev"] = (100 + rev).into();
            json["payload"]["structure"]["assertion_id"] = format!("as:r{rev}").into();
            json["payload"]["structure"]["valid_from_us"] = (start + offset).into();
        } else {
            live.retain(|(r, _)| *r != -rev);
            json["event_type"] = "assertion.retracted".into();
            json["record_key"] = format!("undo{rev}").into();
            json["payload"]["structure"] =
                serde_json::json!({ "target_assertion_id": format!("as:r{}", -rev) });
            json["payload"]["content"] = serde_json::json!({ "reason": "Test." });
        }
        let payload = &json["payload"];
        json["content_hash"] =
            canonical::content_hash(&payload["structure"], &payload["content"]).into();
        world.apply(Event::from_json(json).unwrap()).unwrap();

        let mut expected: Vec<_> = live
            .iter()
            .map(|&(rev, _)| {
                let later = live.iter().filter(|(r, _)| *r > rev);
                let end = later.map(|(_, from)| start + from).min();
                (format!("as:r{rev}"), end)
            })
            .collect();
        let open = world.versions().iter().filter(|v| v.known_to.is_none());
        let mut actual: Vec<_> = open
            .filter(|v| v.event >= 13)
            .map(|v| {
                let assertion = world.events()[v.event].assertion().unwrap();
                (assertion.assertion_id.clone(), v.valid_to_us)
            })
            .collect();
        expected.sort();
        actual.sort();
        assert_eq!(actual, expected, "after revision {rev}");
    }
}
