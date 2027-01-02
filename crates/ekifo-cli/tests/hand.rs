//! GEN-09: things are written down and corrected by hand, with no network, and stay across restarts.
//! Each command here is its own process.

mod common;

use common::{current, empty_world, event_count, json, known, refusal, text};
use serde_json::{Value, json as value};

fn id(answer: &Value, name: &str) -> String {
    answer[name].as_str().unwrap().to_owned()
}

#[test]
fn a_task_is_added_changed_and_corrected() {
    let dir = empty_world();
    let dir = dir.path();
    let task = id(
        &json(dir, &["add", "intent.item", "Fix the pump"]),
        "entity_id",
    );
    json(dir, &["set", "Fix the pump", "intent.status", "open"]);
    let done = json(dir, &["set", &task, "intent.status", "done"]);
    assert_eq!(current(dir, &task, "intent.status"), known(value!("done")));

    json(
        dir,
        &["set", &task, "intent.status", "dropped", "--as", "intended"],
    );
    assert_eq!(current(dir, &task, "intent.status"), known(value!("done")));

    let mistake = id(&done, "assertion_id");
    text(dir, &["retract", &mistake, "--reason", "not finished yet"]);
    assert_eq!(current(dir, &task, "intent.status"), known(value!("open")));
    let again = refusal(dir, &["retract", &mistake, "--reason", "twice"]);
    assert!(again.contains("already withdrawn"), "{again}");
    assert!(text(dir, &["replay"]).contains("Digests hold"));
}

#[test]
fn things_are_linked_by_name_and_a_number_stays_a_number() {
    let dir = empty_world();
    let dir = dir.path();
    let room = id(
        &json(dir, &["add", "physical.space", "Store room"]),
        "entity_id",
    );
    json(dir, &["add", "physical.device", "Thermometer"]);
    json(dir, &["link", "Store room", "contains", "Thermometer"]);
    json(
        dir,
        &[
            "set",
            "Store room",
            "room.temperature",
            "21.5",
            "--unit",
            "Cel",
        ],
    );
    json(dir, &["link", "Store room", "contains", "Thermometer"]);
    let around = json(dir, &["world", "--entity", &room]);
    assert!(around.to_string().contains("Thermometer"), "{around}");
    let shown = json(dir, &["evidence", &room, "room.temperature"]);
    assert_eq!(shown["spine"]["resolution"]["value"]["value"], 21.5);
}

#[test]
fn what_cannot_be_meant_writes_nothing() {
    let dir = empty_world();
    let dir = dir.path();
    json(dir, &["add", "intent.item", "Twin"]);
    json(dir, &["add", "intent.item", "Twin"]);
    let before = event_count(dir);
    let refused = |args: &[&str], why: &str| {
        let said = refusal(dir, args);
        assert!(said.contains(why), "{args:?}: {said}");
    };
    refused(&["set", "Twin", "intent.status", "open"], "several things");
    refused(
        &["set", "Nobody", "intent.status", "open"],
        "nothing is known",
    );
    refused(&["add", "intent.unicorn", "x"], "unknown_kind");
    refused(
        &["retract", "as:none", "--reason", "x"],
        "unknown_assertion",
    );
    assert_eq!(event_count(dir), before);
}

#[test]
fn a_credential_written_by_hand_is_refused_and_not_repeated() {
    let dir = empty_world();
    let dir = dir.path();
    json(dir, &["add", "compute.node", "Box"]);
    let before = event_count(dir);
    // Assembled at run time, so that no file in the repository looks like it holds a credential.
    let secret = format!("DB_PASSWORD={}", "correct-horse");
    for args in [
        ["set", "Box", "node.note", secret.as_str()],
        ["set", "Box", "node.password", "correct-horse"],
    ] {
        let said = refusal(dir, &args);
        assert!(said.contains("secret_pattern"), "{said}");
        assert!(!said.contains("correct-horse"), "{said}");
    }
    assert_eq!(event_count(dir), before);
}
