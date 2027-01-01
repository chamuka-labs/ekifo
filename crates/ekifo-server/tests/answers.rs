//! GEN-09 (assumed from ADR-005): what Radar, World, Chronicle and the Inspector are given.

mod common;

use common::{NODE, ROOM, Served, TASK, draft};
use ekifo_store::{Scope, Store};
use serde_json::{Value, json};

const AT: &str = "valid_at=1900000500000000&evaluated_at=1900000500000000";

fn items(list: &Value) -> &Vec<Value> {
    list["items"].as_array().unwrap()
}

fn property<'a>(entity: &'a Value, name: &str, lens: &str) -> &'a Value {
    let mut all = items(&entity["properties"]).iter();
    all.find(|p| p["property"] == name && p["lens"] == lens)
        .unwrap()
}

#[test]
fn radar_keeps_the_four_axes_apart() {
    let served = Served::demo();
    let radar = served.json("/api/radar");
    assert_eq!(
        (&radar["world"], &radar["head"]),
        (&"mini-lab".into(), &45.into())
    );
    assert_eq!(radar["at"]["known_at_seq"], 45);
    assert_eq!(radar["page"]["truncated"], false);
    for item in items(&radar["page"]) {
        for axis in ["value", "freshness", "source_health"] {
            assert!(item["resolution"][axis]["status"].is_string(), "{item}");
        }
        assert!(!item["evidence"].as_array().unwrap().is_empty());
    }
}

#[test]
fn the_world_lists_entities_with_their_current_values() {
    let served = Served::demo();
    let world = served.json("/api/world");
    assert_eq!(items(&world["page"]).len(), 14);
    let mut rows = items(&world["page"]).iter();
    let node = rows.find(|row| row["entity_id"] == NODE).unwrap();
    let value = &items(&node["values"])[0];
    assert_eq!(value["resolution"]["value"]["status"], "Conflict");
    let hub = world["hub"].as_str().unwrap();
    let near = served.json(&format!("/api/graph?entity={hub}"));
    assert!(near["neighborhood"]["edges"].as_array().unwrap().len() > 2);
}

#[test]
fn a_graph_says_how_each_edge_is_known_and_what_it_cuts() {
    let served = Served::demo();
    let graph = served.json(&format!("/api/graph?entity={ROOM}&depth=1"));
    assert_eq!(graph["neighborhood"]["truncated"], true);
    for edge in graph["neighborhood"]["edges"].as_array().unwrap() {
        assert_eq!(edge["epistemic_kind"], "reported");
    }
    let planned = served.json(&format!("/api/graph?entity={ROOM}&lens=intended"));
    assert_eq!(planned["neighborhood"]["edges"], json!([]));
    for wrong in ["depth=0", "depth=4", "depth=-1", "depth=x", "lens=all"] {
        let reply = served.ask(&format!("/api/graph?entity={ROOM}&{wrong}"));
        assert_eq!(reply.status, 400, "{wrong}");
    }
    assert_eq!(served.ask("/api/graph").status, 400);
    assert_eq!(
        served.ask("/api/graph?entity=nobody").code(),
        "unknown_entity"
    );
}

#[test]
fn the_inspector_shows_every_assertion_and_which_ones_count() {
    let served = Served::demo();
    let node = served.json(&format!("/api/entity?entity={NODE}"));
    let current = property(&node, "node.state", "current");
    let assertions = items(&current["assertions"]);
    assert_eq!(assertions.len(), 2);
    assert!(assertions.iter().all(|a| a["is_used"] == true));
    let planned = property(&node, "node.state", "intended");
    assert_eq!(items(&planned["assertions"])[0]["value"], "offline");

    let task = served.json(&format!("/api/entity?entity={TASK}"));
    let status = property(&task, "intent.status", "current");
    let history: Vec<_> = items(&status["assertions"])
        .iter()
        .map(|a| (a["assertion_id"].as_str().unwrap(), a["is_used"] == true))
        .collect();
    let expected = [
        ("as:status-3", true),
        ("as:status-2", false),
        ("as:status-1", false),
    ];
    assert_eq!(history, expected);
    assert!(!items(&task["relations"]).is_empty());
}

#[test]
fn the_inspector_shows_a_gap_that_has_no_assertion() {
    let served = Served::demo();
    let radar = served.json("/api/radar");
    let mut gaps = items(&radar["page"]).iter();
    let gap = gaps.find(|i| i["signals"][0] == "gap").unwrap();
    let id = gap["entity_id"].as_str().unwrap();
    let entity = served.json(&format!("/api/entity?entity={id}"));
    let missing = property(&entity, gap["property"].as_str().unwrap(), "current");
    assert_eq!(missing["resolution"]["value"]["status"], "Unknown");
    assert!(items(&missing["assertions"]).is_empty());
}

#[test]
fn the_chronicle_compares_two_positions_at_fixed_instants() {
    let served = Served::demo();
    let diff = served.json(&format!("/api/diff?from=39&to=41&{AT}"));
    assert_eq!(diff["from"]["seq"], 39);
    assert_eq!(diff["to"]["recorded_us"], 1_900_000_480_000_000_i64);
    assert_eq!(items(&diff["values_changed"]).len(), 1);
    let nothing = served.json(&format!("/api/diff?from=0&to=0&{AT}"));
    assert_eq!(nothing["from"]["recorded_us"], Value::Null);
    assert!(items(&nothing["entities_added"]).is_empty());
    let all = served.json("/api/diff");
    assert_eq!(
        (&all["from"]["seq"], &all["to"]["seq"]),
        (&0.into(), &45.into())
    );
}

#[test]
fn a_scoped_copy_keeps_position_zero_apart_from_the_events_it_lacks() {
    let served = Served::scoped(&Scope {
        entities: [ROOM.to_owned()].into(),
        ..Scope::default()
    });
    let store = Store::open(&served.db()).unwrap();
    let held: Vec<i64> = store.world().events().iter().map(|e| e.seq).collect();
    let head = store.world().head();
    assert!((held.len() as i64) < head, "the scope left nothing out");
    for seq in 0..=head {
        let diff = served.json(&format!("/api/diff?from={seq}&to={seq}&{AT}"));
        let is_held = held.contains(&seq);
        assert_eq!(diff["from"]["seq"], seq);
        assert_eq!(diff["from"]["recorded_us"].is_i64(), is_held, "seq {seq}");
        assert_eq!(diff["from"]["event"].is_object(), is_held, "seq {seq}");
    }
}

#[test]
fn history_states_all_of_its_coordinates() {
    let served = Served::demo();
    let past = served.json(&format!("/api/radar?known_at=38&{AT}"));
    assert_eq!(past["at"]["known_at_seq"], 38);
    for partial in [
        "radar?known_at=38",
        "radar?valid_at=1900000500000000",
        "world?known_at=38&valid_at=1900000500000000",
        "diff?from=38",
        "diff?valid_at=1900000500000000",
    ] {
        assert_eq!(
            served.ask(&format!("/api/{partial}")).status,
            400,
            "{partial}"
        );
    }
    for outside in [
        format!("radar?known_at=46&{AT}"),
        format!("radar?known_at=-1&{AT}"),
        format!("diff?from=40&to=39&{AT}"),
        format!("diff?from=0&to=99&{AT}"),
    ] {
        assert_eq!(
            served.ask(&format!("/api/{outside}")).status,
            400,
            "{outside}"
        );
    }
}

#[test]
fn what_another_process_writes_or_redacts_shows_at_once() {
    let served = Served::demo();
    let mut other = Store::open(&served.db()).unwrap();
    let secret = draft(
        "component.set",
        "secret",
        json!({
            "assertion_id": "as:secret", "entity_id": ROOM, "property": "room.note", "unit": null,
            "epistemic_kind": "reported", "quality": "good", "valid_from_us": 1_900_000_500_000_000_i64,
            "derivation_inputs": [],
        }),
        json!({ "value": "hunter2" }),
    );
    let event_id = other.append(&[secret], 0).unwrap()[0].event_id.clone();
    let target = format!("/api/entity?entity={ROOM}");
    assert_eq!(served.json("/api/status")["head"], 46);
    assert!(served.ask(&target).body.contains("hunter2"));

    // The open server must not keep the log from being cleared either.
    other.redact(&event_id, "src:registry", "test", 0).unwrap();
    for target in [target.as_str(), "/api/world", "/api/radar", "/api/diff"] {
        assert!(!served.ask(target).body.contains("hunter2"), "{target}");
    }
    let room = served.json(&target);
    let note = property(&room, "room.note", "current");
    assert_eq!(note["resolution"]["value"]["status"], "Redacted");
    assert_eq!(items(&note["assertions"])[0]["is_redacted"], true);
}

#[test]
fn the_served_connection_cannot_write() {
    let served = Served::demo();
    let mut store = Store::open_read_only(&served.db()).unwrap();
    let refused = store.append(&[common::space(1, "New")], 0);
    assert!(refused.unwrap_err().to_string().contains("readonly"));
    assert_eq!(served.json("/api/status")["head"], 45);
}
