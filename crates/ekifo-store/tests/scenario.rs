//! Scenarios on a real database: what they leave alone, and what a rerun gives later.

mod common;

use std::path::Path;

use common::{START_US, Scratch, codes, draft, entity, note};
use ekifo_core::{Assumption, At, Cause, EnergyLoad, ScenarioSpec, World};
use ekifo_store::{Baseline, Error, ScenarioWriter, Store};
use rusqlite::Connection;
use serde_json::json;

const POWER: &str = "device.power";
const POWER_MW: i64 = 5_417_733;

fn now(world: &World) -> At {
    At {
        valid_at_us: world.last_ingested_us(),
        known_at_seq: world.head(),
        evaluated_at_us: world.last_ingested_us(),
    }
}

fn power(rev: i64, milliwatts: i64) -> ekifo_core::Draft {
    let mut structure = note(0, rev, "").structure;
    structure["assertion_id"] = format!("as:power-{rev}").into();
    structure["property"] = POWER.into();
    structure["unit"] = "mW".into();
    structure["valid_from_us"] = START_US.into();
    draft(
        "component.set",
        "power/0",
        rev,
        structure,
        json!({ "value": milliwatts }),
    )
}

fn one_minute() -> ScenarioSpec {
    ScenarioSpec {
        name: "One minute".into(),
        assume: vec![Assumption {
            entity_id: entity(1),
            property: "space.note".into(),
            value: json!("closed"),
            unit: None,
        }],
        energy: vec![EnergyLoad {
            entity_id: entity(0),
            power_property: POWER.into(),
            energy_property: "device.energy".into(),
            duration_s: 60,
        }],
    }
}

fn record(path: &Path, spec: ScenarioSpec) -> ekifo_store::Result<String> {
    let baseline = Baseline::open(path)?;
    let at = now(baseline.world());
    let mut writer = ScenarioWriter::open(path)?;
    let (saved, outcome) = writer.create(&baseline, spec, at, START_US)?;
    assert!(saved.is_reproduced_by(&outcome));
    Ok(saved.scenario.scenario_id)
}

#[test]
fn a_scenario_leaves_the_journal_and_its_projections_alone() {
    let scratch = Scratch::new();
    let path = scratch.path("spaces.db");
    let mut store = scratch.with_spaces(2);
    store.append(&[power(1, POWER_MW)], START_US).unwrap();
    let bundle = store.export().unwrap();
    let before = store.replay().unwrap();

    record(&path, one_minute()).unwrap();
    record(&path, one_minute()).unwrap();

    store.refresh().unwrap();
    assert_eq!(store.export().unwrap(), bundle);
    let after = store.replay().unwrap();
    assert_eq!(after, before);
    assert!(!after.repaired);
    assert_eq!(Baseline::open(&path).unwrap().scenarios().unwrap().len(), 2);
}

#[test]
fn a_rerun_ignores_everything_recorded_since() {
    let scratch = Scratch::new();
    let path = scratch.path("spaces.db");
    let mut store = scratch.with_spaces(2);
    store.append(&[power(1, POWER_MW)], START_US).unwrap();
    let id = record(&path, one_minute()).unwrap();
    let show = || {
        let baseline = Baseline::open(&path).unwrap();
        let saved = baseline.scenario(&id).unwrap();
        let outcome = saved.scenario.run(baseline.world()).unwrap();
        assert!(saved.is_reproduced_by(&outcome));
        json!([saved, outcome]).to_string()
    };
    let first = show();
    store.append(&[power(2, 1)], START_US + 1).unwrap();
    assert_eq!(show(), first);
}

#[test]
fn a_redacted_input_leaves_no_copy_and_becomes_a_gap() {
    let scratch = Scratch::new();
    let path = scratch.path("spaces.db");
    let mut store = scratch.with_spaces(2);
    let receipts = store.append(&[power(1, POWER_MW)], START_US).unwrap();
    let id = record(&path, one_minute()).unwrap();
    store
        .redact(
            &receipts[0].event_id,
            common::REGISTRY,
            "Request.",
            START_US,
        )
        .unwrap();

    let bytes = common::raw_bytes(&path);
    for copy in [POWER_MW, POWER_MW * 60] {
        assert!(!common::holds(&bytes, &copy.to_string()), "{copy} remains");
    }
    let baseline = Baseline::open(&path).unwrap();
    let saved = baseline.scenario(&id).unwrap();
    let outcome = saved.scenario.run(baseline.world()).unwrap();
    assert_eq!(outcome.energy.gaps[0].cause, Cause::Redacted);
    assert!(!saved.is_reproduced_by(&outcome));
}

#[test]
fn a_refused_scenario_records_nothing() {
    let scratch = Scratch::new();
    let path = scratch.path("spaces.db");
    drop(scratch.with_spaces(1));
    let error = record(&path, one_minute()).unwrap_err();
    assert_eq!(codes(&error), ["unknown_entity"]);
    assert!(
        Baseline::open(&path)
            .unwrap()
            .scenarios()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn the_stream_resists_changes_and_damage_is_reported() {
    let scratch = Scratch::new();
    let path = scratch.path("spaces.db");
    drop(scratch.with_spaces(2));
    let id = record(&path, one_minute()).unwrap();
    let raw = Connection::open(&path).unwrap();
    let copy = |position: &str, id: &str| {
        format!(
            "INSERT OR REPLACE INTO scenario_events
            SELECT {position}, {id}, event_type, recorded_us, 'forged', payload FROM scenario_events"
        )
    };
    for sql in [
        "UPDATE scenario_events SET payload = '{}'".to_owned(),
        "DELETE FROM scenario_events".to_owned(),
        copy("position", "'other'"),
        copy("99", "scenario_id"),
    ] {
        let error = raw.execute(&sql, []).unwrap_err().to_string();
        assert!(error.contains("append-only"), "{sql}: {error}");
    }
    raw.execute_batch(
        "DROP TRIGGER scenario_events_no_update;
        UPDATE scenario_events SET payload = replace(payload, 'closed', 'opened');",
    )
    .unwrap();
    let error = Baseline::open(&path).unwrap().scenario(&id).unwrap_err();
    assert!(matches!(&error, Error::Unusable(reason) if reason.contains("digest")));
    // The world itself is still fine.
    Store::open(&path).unwrap().replay().unwrap();
}
