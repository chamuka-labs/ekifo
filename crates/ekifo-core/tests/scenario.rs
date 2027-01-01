//! Scenarios, the evidence spine and the comparison with the present, without a database.

use std::fs;
use std::path::PathBuf;

use ekifo_core::{
    Anchors, Assumption, At, Cause, EnergyLoad, EpistemicKind, Event, Finding, Lens, Outcome,
    Rejection, Scenario, ScenarioSpec, ValueAxis, World, canonical, compare, spine,
};
use serde_json::{Value, json};

const NODE: &str = "01ba60d3-3800-7179-8324-169b915b3f38";
const RUN_WITHOUT_POWER: &str = "01ba60d3-3800-7df1-81b4-fcf27b77fa90";
const HEATED_ROOM: &str = "01ba60d3-3800-780b-804e-6841936d5cee";
const SCENARIO_ID: &str = "01ba60d3-3800-7000-8000-000000000001";
const HOUR_S: i64 = 3_600;

fn replay(world: &str) -> World {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let text = fs::read_to_string(root.join(world).join("events.ndjson")).unwrap();
    let events = text.lines().map(|line| {
        let json = serde_json::from_str(line).unwrap();
        Event::from_json(json).unwrap()
    });
    World::replay(events.collect()).unwrap()
}

fn end_of(world: &World) -> At {
    At {
        valid_at_us: world.last_ingested_us(),
        known_at_seq: world.head(),
        evaluated_at_us: world.last_ingested_us(),
    }
}

fn run_with_power(world: &World) -> String {
    let events = world.events().iter();
    let mut measured = events.filter(|event| event.structure["property"] == "run.mean_power");
    let entity_id = &measured.next().unwrap().structure["entity_id"];
    entity_id.as_str().unwrap().to_owned()
}

fn assume(entity_id: &str, property: &str, value: Value, unit: Option<&str>) -> Assumption {
    Assumption {
        entity_id: entity_id.into(),
        property: property.into(),
        value,
        unit: unit.map(str::to_owned),
    }
}

fn load(entity_id: &str, duration_s: i64) -> EnergyLoad {
    EnergyLoad {
        entity_id: entity_id.into(),
        power_property: "run.mean_power".into(),
        energy_property: "run.energy".into(),
        duration_s,
    }
}

fn scenario(world: &World, at: At, assume: &[Assumption], energy: &[EnergyLoad]) -> Scenario {
    Scenario {
        scenario_id: SCENARIO_ID.into(),
        anchors: Anchors::pin(world, at).unwrap(),
        spec: ScenarioSpec {
            name: "Test".into(),
            assume: assume.to_vec(),
            energy: energy.to_vec(),
        },
    }
}

fn run(world: &World, assume: &[Assumption], energy: &[EnergyLoad]) -> Result<Outcome, Rejection> {
    scenario(world, end_of(world), assume, energy).run(world)
}

fn codes(result: Result<Outcome, Rejection>) -> Vec<&'static str> {
    let problems = result.unwrap_err().0;
    problems.iter().map(|problem| problem.code).collect()
}

fn known(value: Value, unit: Option<&str>) -> ValueAxis {
    ValueAxis::Known {
        value,
        unit: unit.map(str::to_owned),
    }
}

#[test]
fn energy_is_exact_and_traced_to_the_measurement() {
    let world = replay("mini-lab");
    let run_id = run_with_power(&world);
    let outcome = run(&world, &[], &[load(&run_id, HOUR_S)]).unwrap();
    assert_eq!(outcome.energy.known_mj, 41_500 * HOUR_S);
    assert!(outcome.energy.complete);

    let rows = &outcome.comparison.values;
    let row = rows.iter().find(|row| row.current.entity_id == run_id);
    let proposed = &row.unwrap().proposed;
    assert_eq!(
        proposed.resolution.value,
        known(json!(149_400_000), Some("mJ"))
    );
    let [result, measured] = proposed.claims.as_slice() else {
        panic!("two claims expected: {:?}", proposed.claims);
    };
    assert_eq!(result.depth, 0);
    assert_eq!(
        result.evidence.epistemic_kind,
        Some(EpistemicKind::Simulated)
    );
    assert_eq!(result.derivation_rule.as_deref(), Some("ekifo.energy.v1"));
    assert_eq!(measured.depth, 1);
    assert_eq!(
        measured.evidence.assertion_id.as_deref(),
        Some("as:run1-power")
    );
    assert_eq!(measured.value, Some(json!(41_500)));
    assert!(measured.source.is_some());
}

#[test]
fn an_assumed_power_is_used_before_the_recorded_one() {
    let world = replay("mini-lab");
    let run_id = run_with_power(&world);
    let assumed = assume(&run_id, "run.mean_power", json!(20_000), Some("mW"));
    let outcome = run(&world, &[assumed], &[load(&run_id, 2)]).unwrap();
    assert_eq!(outcome.energy.known_mj, 40_000);
    let differs = outcome.comparison.values.iter();
    let differs: Vec<_> = differs.filter(|r| r.finding == Finding::Differs).collect();
    assert_eq!(differs.len(), 1);
    assert_eq!(
        differs[0].current.resolution.value,
        known(json!(41_500), Some("mW"))
    );
}

#[test]
fn a_power_that_cannot_be_used_is_a_gap_and_never_zero() {
    let world = replay("mini-lab");
    let run_id = run_with_power(&world);
    let energy = [load(&run_id, 1), load(RUN_WITHOUT_POWER, 1)];
    let outcome = run(&world, &[], &energy).unwrap();
    assert_eq!(outcome.energy.known_mj, 41_500);
    assert!(!outcome.energy.complete);
    assert_eq!(outcome.energy.gaps[0].entity_id, RUN_WITHOUT_POWER);
    assert_eq!(outcome.energy.gaps[0].cause, Cause::Unknown);

    let cause_of = |assumed: &[Assumption], load: EnergyLoad| {
        let mut gaps = run(&world, assumed, &[load]).unwrap().energy.gaps;
        let gap = gaps.remove(0);
        assert!(!gap.evidence.is_empty());
        gap.cause
    };
    let disputed = EnergyLoad {
        power_property: "node.state".into(),
        ..load(NODE, 1)
    };
    assert_eq!(cause_of(&[], disputed), Cause::Conflict);
    let watts = assume(&run_id, "run.mean_power", json!(41), Some("W"));
    assert_eq!(cause_of(&[watts], load(&run_id, 1)), Cause::WrongUnit);
    let fraction = assume(&run_id, "run.mean_power", json!(41.5), Some("mW"));
    assert_eq!(cause_of(&[fraction], load(&run_id, 1)), Cause::NotInteger);
}

#[test]
fn a_scenario_that_cannot_be_exact_or_clear_is_refused() {
    let world = replay("mini-lab");
    let run_id = run_with_power(&world);
    let power = |mw: i64| assume(&run_id, "run.mean_power", json!(mw), Some("mW"));
    let largest = canonical::MAX_SAFE_INTEGER;
    let overflow = ["arithmetic_overflow"];
    assert_eq!(
        codes(run(&world, &[power(largest)], &[load(&run_id, 2)])),
        overflow
    );
    assert_eq!(
        codes(run(&world, &[power(largest)], &[load(&run_id, i64::MAX)])),
        overflow
    );
    assert_eq!(
        codes(run(&world, &[power(1)], &[load(&run_id, i64::MAX)])),
        overflow
    );
    // Each load fits, their sum does not.
    let second = EnergyLoad {
        energy_property: "run.more_energy".into(),
        ..load(&run_id, 1)
    };
    assert_eq!(
        codes(run(&world, &[power(largest)], &[load(&run_id, 1), second])),
        overflow
    );

    assert_eq!(
        codes(run(&world, &[], &[load(&run_id, 0)])),
        ["invalid_duration"]
    );
    assert_eq!(codes(run(&world, &[], &[])), ["invalid_scenario"]);
    assert_eq!(
        codes(run(&world, &[power(1), power(2)], &[])),
        ["duplicate_result"]
    );
    assert_eq!(
        codes(run(&world, &[], &[load(SCENARIO_ID, 1)])),
        ["unknown_entity"]
    );
}

#[test]
fn the_baseline_keeps_its_answers_and_its_own_simulations_stay_out() {
    let world = replay("golden-replay");
    let at = end_of(&world);
    let view = world.view(at);
    let recorded = view.resolve(HEATED_ROOM, "room.temperature", Lens::Simulated);
    assert_eq!(recorded.resolution.value, known(json!(40), Some("Cel")));

    let before = view.resolve(HEATED_ROOM, "room.temperature", Lens::Current);
    let assumed = assume(HEATED_ROOM, "room.temperature", json!(50), Some("Cel"));
    let outcome = run(&world, &[assumed], &[]).unwrap();
    let rows = outcome.comparison.values.iter();
    let row = rows
        .filter(|row| row.current.property == "room.temperature")
        .collect::<Vec<_>>();
    assert_eq!(row.len(), 1);
    // Were the recorded simulation let in, this would be a conflict between 40 and 50.
    assert_eq!(
        row[0].proposed.resolution.value,
        known(json!(50), Some("Cel"))
    );
    assert_eq!(row[0].current.resolution, before.resolution);
    assert_eq!(world.head(), at.known_at_seq);
}

#[test]
fn a_scenario_sees_only_what_was_known_at_its_anchor() {
    let world = replay("mini-lab");
    let run_id = run_with_power(&world);
    let mut events = world.events().iter();
    let measured = events.find(|e| e.structure["property"] == "run.mean_power");
    let before = At {
        known_at_seq: measured.unwrap().seq - 1,
        ..end_of(&world)
    };
    let outcome = scenario(&world, before, &[], &[load(&run_id, 1)]).run(&world);
    assert_eq!(outcome.unwrap().energy.gaps[0].cause, Cause::Unknown);
}

#[test]
fn every_earlier_position_of_every_fixture_can_be_a_baseline() {
    for name in ["golden-replay", "mini-lab", "small-farm"] {
        let world = replay(name);
        for event in world.events() {
            let at = At {
                known_at_seq: event.seq,
                ..end_of(&world)
            };
            let view = world.view(at);
            let Some(entity) = world.entities().keys().find(|id| view.knows(id)) else {
                continue;
            };
            let assumed = assume(entity, "test.note", json!("x"), None);
            let scenario = scenario(&world, at, &[assumed], &[]);
            let outcome = scenario.run(&world).unwrap();
            let again = scenario.run(&world).unwrap();
            assert_eq!(json!(outcome), json!(again), "{name} seq {}", event.seq);
        }
    }
}

#[test]
fn another_baseline_or_model_is_refused() {
    let world = replay("mini-lab");
    let assumed = [assume(NODE, "node.state", json!("offline"), None)];
    let original = scenario(&world, end_of(&world), &assumed, &[]);

    let mut elsewhere = original.clone();
    elsewhere.anchors.known_at.origin_seq += 1;
    assert_eq!(codes(elsewhere.run(&world)), ["anchor_mismatch"]);
    let mut older_model = original.clone();
    older_model.anchors.model_version = "ekifo.energy.v0".into();
    assert_eq!(codes(older_model.run(&world)), ["anchor_mismatch"]);
    let mut other_policy = original.clone();
    other_policy.anchors.policy_version = Some(99);
    assert_eq!(codes(other_policy.run(&world)), ["anchor_mismatch"]);
    assert_eq!(codes(original.run(&World::default())), ["unknown_position"]);
}

#[test]
fn the_result_digest_ignores_ids_and_covers_values() {
    let world = replay("mini-lab");
    let run_id = run_with_power(&world);
    let original = scenario(&world, end_of(&world), &[], &[load(&run_id, 60)]);
    let digest = |scenario: &Scenario| scenario.run(&world).unwrap().result_hash;
    let mut renamed = original.clone();
    renamed.scenario_id = "01ba60d3-3800-7000-8000-000000000002".into();
    assert_eq!(digest(&original), digest(&renamed));
    let mut longer = original.clone();
    longer.spec.energy[0].duration_s = 61;
    assert_ne!(digest(&original), digest(&longer));
}

#[test]
fn a_spine_names_the_decision_and_everything_inferred_claims_rest_on() {
    let world = replay("golden-replay");
    let mut events = world.events().iter();
    let decision = events.find(|e| e.event_type == "conflict.resolved");
    let decision = decision.unwrap();
    let view = world.view(At {
        valid_at_us: decision.ingested_us,
        known_at_seq: decision.seq,
        evaluated_at_us: decision.ingested_us,
    });
    let decided = spine(&view, HEATED_ROOM, "room.temperature", Lens::Current);
    let decided_by = decided.decided_by.map(|evidence| evidence.event_id);
    assert_eq!(decided_by.as_ref(), Some(&decision.event_id));
    assert!(decided.policy.is_some());

    let mut derived = 0;
    for event in world.events() {
        let Some(assertion) = event.assertion() else {
            continue;
        };
        let (Some(entity), Some(property)) = (
            event.structure["entity_id"].as_str(),
            event.structure["property"].as_str(),
        ) else {
            continue;
        };
        let at = At {
            valid_at_us: assertion.valid_from_us,
            known_at_seq: event.seq,
            evaluated_at_us: assertion.valid_from_us,
        };
        let lens = Lens::of(assertion.epistemic_kind);
        let found = spine(&world.view(at), entity, property, lens);
        for link in &found.claims {
            for input in &link.derivation_inputs {
                let cited = found.claims.iter();
                let mut cited = cited.filter_map(|link| link.evidence.assertion_id.as_ref());
                assert!(cited.any(|id| id == input), "{input} is not in the spine");
                derived += 1;
            }
        }
    }
    assert!(derived > 0, "the fixture has derived claims");
}

#[test]
fn a_spine_says_when_an_input_was_retracted() {
    let mut world = replay("golden-replay");
    let events = world.events().iter();
    let mut derived = events.filter(|e| {
        let inputs = e.assertion().map(|a| a.derivation_inputs.len());
        inputs.is_some_and(|inputs| inputs > 0) && e.structure["property"].is_string()
    });
    let derived = derived.next().unwrap().clone();
    let assertion = derived.assertion().unwrap();
    let input = assertion.derivation_inputs[0].clone();
    let subject = |name: &str| derived.structure[name].as_str().unwrap().to_owned();
    let lens = Lens::of(assertion.epistemic_kind);
    let at = At {
        valid_at_us: assertion.valid_from_us,
        known_at_seq: derived.seq,
        evaluated_at_us: assertion.valid_from_us,
    };
    let retracted = |world: &World, at: At| {
        let found = spine(
            &world.view(at),
            &subject("entity_id"),
            &subject("property"),
            lens,
        );
        let mut claims = found.claims.into_iter();
        let link = claims.find(|l| l.evidence.assertion_id.as_ref() == Some(&input));
        link.map(|link| link.retracted)
    };
    assert_eq!(retracted(&world, at), Some(false));

    // A fresh world that ends at the derived claim, so that nothing later hides it.
    let mut shorter = World::default();
    for event in world.events().iter().take_while(|e| e.seq <= derived.seq) {
        shorter.apply(event.clone()).unwrap();
    }
    world = shorter;
    let target = json!({ "target_assertion_id": input });
    let reason = json!({ "reason": "Synthetic." });
    append(&mut world, "assertion.retracted", target, reason);
    let after = At {
        known_at_seq: world.head(),
        ..at
    };
    assert_eq!(retracted(&world, after), Some(true));
}

/// Adds an event of the fixture's own writer.
fn append(world: &mut World, event_type: &str, structure: Value, content: Value) {
    let mut json = world.events().last().unwrap().to_json();
    let next = world.head() + 1;
    json["seq"] = next.into();
    json["origin_seq"] = (json["origin_seq"].as_i64().unwrap() + 1).into();
    json["event_id"] = format!("01ba60d3-3800-7000-8000-{next:012}").into();
    json["event_type"] = event_type.into();
    json["record_key"] = format!("test/{next}").into();
    json["record_rev"] = 1.into();
    json["content_hash"] = canonical::content_hash(&structure, &content).into();
    json["payload"] = json!({ "structure": structure, "content": content });
    world.apply(Event::from_json(json).unwrap()).unwrap();
}

#[test]
fn a_relation_can_be_an_input_and_is_named_in_the_spine() {
    let mut world = replay("mini-lab");
    let mut events = world.events().iter();
    let relation = events.find(|e| e.event_type == "relation.added").unwrap();
    let relation = relation.structure.clone();
    let room = relation["subject_id"].as_str().unwrap();
    let inferred = json!({
        "assertion_id": "as:test-occupied",
        "entity_id": room,
        "property": "room.in_use",
        "unit": null,
        "epistemic_kind": "inferred",
        "quality": "unrated",
        "valid_from_us": world.last_ingested_us(),
        "derivation_inputs": [relation["assertion_id"]],
        "derivation_rule": "test.v1",
    });
    append(
        &mut world,
        "component.set",
        inferred,
        json!({ "value": true }),
    );
    let found = spine(
        &world.view(end_of(&world)),
        room,
        "room.in_use",
        Lens::Current,
    );
    let input = &found.claims[1];
    let named = input.relation.as_ref().unwrap();
    assert_eq!(json!(named.subject_id), relation["subject_id"]);
    assert_eq!(json!(named.predicate), relation["predicate"]);
    assert_eq!(json!(named.object_id), relation["object_id"]);
    assert!(!input.redacted);
    assert!(found.claims[0].relation.is_none());
}

#[test]
fn plans_are_set_against_the_present() {
    let farm = replay("small-farm");
    let found = compare(&farm.view(end_of(&farm)), Lens::Intended);
    let rows: Vec<_> = found.values.iter().collect();
    let target = rows.iter().find(|r| !r.proposed.claims.is_empty()).unwrap();
    assert_eq!(
        target.proposed.resolution.value,
        known(json!(35), Some("%"))
    );
    // Two sources disagree about the present, so neither is picked for the comparison.
    assert_eq!(target.finding, Finding::Undecided);

    let lab = replay("mini-lab");
    let found = compare(&lab.view(end_of(&lab)), Lens::Intended);
    let gaps = found
        .values
        .iter()
        .filter(|r| r.finding == Finding::Missing);
    let gaps: Vec<_> = gaps.map(|r| r.current.entity_id.as_str()).collect();
    assert_eq!(gaps, [RUN_WITHOUT_POWER]);
}
