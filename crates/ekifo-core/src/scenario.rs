//! Scenarios: simulated claims on a scratch copy of the baseline, never in its journal (ADR-006).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::canonical::{MAX_SAFE_INTEGER, sha256, to_canonical};
use crate::model::{Draft, Event, Lens, Placement, RecordId};
use crate::problem::{Problem, Rejection};
use crate::report::Evidence;
use crate::spine::{Comparison, compare};
use crate::view::{At, ValueAxis, View};
use crate::world::World;

/// The model that turns power and duration into energy. Change it whenever the arithmetic changes.
pub const SCENARIO_MODEL: &str = "ekifo.energy.v1";
const POWER_UNIT: &str = "mW";
const ENERGY_UNIT: &str = "mJ";
const MICROS_PER_SECOND: i64 = 1_000_000;
const MAX_STEPS: usize = 256;

/// What a person asks for: assumed values, and loads whose energy should be worked out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioSpec {
    pub name: String,
    #[serde(default)]
    pub assume: Vec<Assumption>,
    #[serde(default)]
    pub energy: Vec<EnergyLoad>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assumption {
    pub entity_id: String,
    pub property: String,
    pub value: Value,
    pub unit: Option<String>,
}

/// Energy of one entity drawing constant power. The power is read from the scenario or the baseline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnergyLoad {
    pub entity_id: String,
    /// Holds integer milliwatts.
    pub power_property: String,
    /// Receives integer millijoules.
    pub energy_property: String,
    pub duration_s: i64,
}

/// A journal position that means the same in every copy of the journal. `seq` does not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalPosition {
    pub event_id: String,
    pub origin_id: String,
    pub origin_seq: i64,
}

/// The baseline a scenario was built on. Together with the spec it fixes the result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchors {
    pub known_at_seq: i64,
    pub known_at: JournalPosition,
    pub valid_at_us: i64,
    pub evaluated_at_us: i64,
    /// Absent when no policy was in force.
    pub policy_version: Option<i64>,
    pub model_version: String,
}

/// A spec pinned to a baseline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scenario {
    /// A UUIDv7. The IDs of the simulated claims are derived from it.
    pub scenario_id: String,
    pub anchors: Anchors,
    pub spec: ScenarioSpec,
}

/// Why a load has no energy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    Unknown,
    Conflict,
    Redacted,
    /// The power is not in milliwatts.
    WrongUnit,
    /// The power is not a whole number of milliwatts. Rounding it would hide a choice.
    NotInteger,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EnergyGap {
    pub entity_id: String,
    pub power_property: String,
    pub energy_property: String,
    pub cause: Cause,
    /// The claims that could not be used. Empty when there are none.
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Energy {
    /// Sum over the loads that could be worked out, in millijoules.
    pub known_mj: i64,
    /// Whether that sum covers every load.
    pub complete: bool,
    pub gaps: Vec<EnergyGap>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub energy: Energy,
    /// The scenario next to its baseline.
    pub comparison: Comparison,
    /// Digest of the results without IDs, so the same question on the same baseline gives the same digest.
    pub result_hash: String,
}

impl Anchors {
    /// Pins a baseline. Refuses a position without an event, because it could not be found again.
    pub fn pin(world: &World, at: At) -> Result<Self, Rejection> {
        let mut events = world.events().iter();
        let event = events
            .find(|event| event.seq == at.known_at_seq)
            .ok_or_else(|| {
                let message = format!("there is no event at seq {}", at.known_at_seq);
                Rejection::one("unknown_position", message)
            })?;
        Ok(Self {
            known_at_seq: at.known_at_seq,
            known_at: JournalPosition {
                event_id: event.event_id.clone(),
                origin_id: event.origin_id.clone(),
                origin_seq: event.origin_seq,
            },
            valid_at_us: at.valid_at_us,
            evaluated_at_us: at.evaluated_at_us,
            policy_version: world.view(at).policy().map(|policy| policy.policy_version),
            model_version: SCENARIO_MODEL.to_owned(),
        })
    }

    pub fn at(&self) -> At {
        At {
            valid_at_us: self.valid_at_us,
            known_at_seq: self.known_at_seq,
            evaluated_at_us: self.evaluated_at_us,
        }
    }
}

impl Scenario {
    /// Works the scenario out. `baseline` is only read, and the same anchors always give the same outcome.
    ///
    /// The one thing that can change it is a later redaction of an input, which then shows as a gap.
    pub fn run(&self, baseline: &World) -> Result<Outcome, Rejection> {
        if Anchors::pin(baseline, self.anchors.at())? != self.anchors {
            let message = "the baseline or the model is not the one this scenario was built on";
            return Err(Rejection::one("anchor_mismatch", message));
        }
        self.check_spec(&baseline.view(self.anchors.at()))?;
        let mut scratch = Scratch::new(self, baseline)?;
        for assumption in &self.spec.assume {
            scratch.assume(assumption)?;
        }
        let mut energy = Energy {
            known_mj: 0,
            complete: true,
            gaps: Vec::new(),
        };
        for load in &self.spec.energy {
            match scratch.work_out(load)? {
                Ok(millijoules) => energy.known_mj = add_energy(energy.known_mj, millijoules)?,
                Err(gap) => energy.gaps.push(gap),
            }
        }
        energy.complete = energy.gaps.is_empty();
        Ok(Outcome {
            result_hash: scratch.result_hash(&energy),
            comparison: compare(&scratch.view(), Lens::Simulated),
            energy,
        })
    }

    fn check_spec(&self, view: &View) -> Result<(), Rejection> {
        let spec = &self.spec;
        let mut problems = Vec::new();
        let steps = spec.assume.len() + spec.energy.len();
        if steps == 0 || steps > MAX_STEPS {
            let message = format!("a scenario takes 1 to {MAX_STEPS} steps, not {steps}");
            problems.push(Problem::new("invalid_scenario", message));
        }
        let assumed = spec.assume.iter().map(|a| (&a.entity_id, &a.property));
        let computed = spec.energy.iter();
        let computed = computed.map(|load| (&load.entity_id, &load.energy_property));
        let mut results = BTreeSet::new();
        for (entity_id, property) in assumed.chain(computed) {
            if !view.knows(entity_id) {
                problems.push(Problem::new("unknown_entity", entity_id));
            }
            // Two claims about one value would leave the later one to win without anyone choosing it.
            if !results.insert((view.canonical(entity_id), property)) {
                let message = format!("{entity_id} {property}");
                problems.push(Problem::new("duplicate_result", message));
            }
        }
        for load in spec.energy.iter().filter(|load| load.duration_s < 1) {
            let message = format!("duration_s {} is not positive", load.duration_s);
            problems.push(Problem::new("invalid_duration", message));
        }
        Rejection::check(problems)
    }
}

/// The baseline as it was known at the anchor, plus the scenario's own events.
struct Scratch<'s> {
    scenario: &'s Scenario,
    world: World,
    source_id: String,
}

impl<'s> Scratch<'s> {
    fn new(scenario: &'s Scenario, baseline: &World) -> Result<Self, Rejection> {
        let mut world = baseline.emptied();
        let known = baseline.events().iter();
        // Applied one by one, because content redacted after the anchor is gone without its redaction event here.
        for event in known.take_while(|event| event.seq <= scenario.anchors.known_at_seq) {
            world.apply(event.clone())?;
        }
        let source_id = format!("src:scenario.{}", scenario.scenario_id);
        let mut scratch = Self {
            scenario,
            world,
            source_id,
        };
        let registration = json!({
            "registered_source_id": scratch.source_id,
            "monitored": false,
            "heartbeat_timeout_us": null,
        });
        let content = json!({ "label": "Scenario" });
        scratch.append("source.registered", "source".into(), registration, content)?;
        Ok(scratch)
    }

    /// The baseline without its own simulations, next to those of this scenario.
    fn view(&self) -> View<'_> {
        let at = At {
            known_at_seq: self.world.head(),
            ..self.scenario.anchors.at()
        };
        let view = self.world.view(at);
        view.with_forward_after(self.scenario.anchors.known_at_seq)
    }

    fn assume(&mut self, assumption: &Assumption) -> Result<(), Rejection> {
        let claim = json!({
            "entity_id": assumption.entity_id,
            "property": assumption.property,
            "unit": assumption.unit,
            "valid_from_us": self.scenario.anchors.valid_at_us,
            "derivation_inputs": [],
        });
        self.simulate(claim, &assumption.value)
    }

    /// Energy in millijoules, or the reason there is none.
    fn work_out(&mut self, load: &EnergyLoad) -> Result<Result<i64, EnergyGap>, Rejection> {
        let view = self.view();
        let property = &load.power_property;
        let assumed = view.resolve(&load.entity_id, property, Lens::Simulated);
        let answer = if assumed.resolution.value == ValueAxis::Unknown {
            view.resolve(&load.entity_id, property, Lens::Current)
        } else {
            assumed
        };
        let power_mw = match milliwatts(&answer.resolution.value) {
            Ok(power_mw) => power_mw,
            Err(cause) => {
                return Ok(Err(EnergyGap {
                    entity_id: load.entity_id.clone(),
                    power_property: property.clone(),
                    energy_property: load.energy_property.clone(),
                    cause,
                    evidence: answer.evidence.into_iter().map(Evidence::of).collect(),
                }));
            }
        };
        let inputs: Vec<String> = answer
            .evidence
            .iter()
            .filter_map(|event| event.assertion())
            .map(|assertion| assertion.assertion_id.clone())
            .collect();
        let energy_mj = energy_mj(power_mw, load.duration_s)?;
        let valid_from_us = self.scenario.anchors.valid_at_us;
        let end = load.duration_s.checked_mul(MICROS_PER_SECOND);
        let end = end.and_then(|length| valid_from_us.checked_add(length));
        let claim = json!({
            "entity_id": load.entity_id,
            "property": load.energy_property,
            "unit": ENERGY_UNIT,
            "valid_from_us": valid_from_us,
            "valid_to_us": end.ok_or_else(|| overflow("the end of the load"))?,
            "derivation_inputs": inputs,
            "derivation_rule": SCENARIO_MODEL,
        });
        self.simulate(claim, &json!(energy_mj))?;
        Ok(Ok(energy_mj))
    }

    fn simulate(&mut self, mut claim: Value, value: &Value) -> Result<(), Rejection> {
        let id = format!("{}.{}", self.scenario.scenario_id, self.world.head() + 1);
        claim["assertion_id"] = format!("as:scenario.{id}").into();
        // The only kind a scenario can write, whatever its inputs are (ADR-002).
        claim["epistemic_kind"] = "simulated".into();
        claim["quality"] = "unrated".into();
        self.append(
            "component.set",
            format!("claim/{id}"),
            claim,
            json!({ "value": value }),
        )
    }

    fn append(
        &mut self,
        event_type: &str,
        record_key: String,
        structure: Value,
        content: Value,
    ) -> Result<(), Rejection> {
        let record = RecordId {
            source_id: self.source_id.clone(),
            record_key,
            record_rev: 1,
            record_part: 0,
        };
        let scenario_id = &self.scenario.scenario_id;
        let origin_id = format!("origin:scenario.{scenario_id}");
        let origin_seq = self.world.origin_head(&origin_id) + 1;
        let placement = Placement {
            seq: self.world.head() + 1,
            event_id: derived_event_id(scenario_id, origin_seq),
            origin_id,
            origin_seq,
            ingested_us: self.world.last_ingested_us(),
        };
        let draft = Draft::new(event_type, record, structure, content)?;
        self.world.apply(draft.place(placement)?)?;
        Ok(())
    }

    fn own_events(&self) -> impl Iterator<Item = &Event> {
        let anchor = self.scenario.anchors.known_at_seq;
        let events = self.world.events().iter();
        events.filter(move |event| event.seq > anchor && event.assertion().is_some())
    }

    fn result_hash(&self, energy: &Energy) -> String {
        let claims: Vec<_> = self
            .own_events()
            .map(|event| {
                let claim = &event.structure;
                json!([
                    claim["entity_id"],
                    claim["property"],
                    event.content.as_ref().map(|content| &content["value"]),
                    claim["unit"],
                    claim["valid_from_us"],
                    claim["valid_to_us"],
                    claim["derivation_rule"],
                ])
            })
            .collect();
        let gaps: Vec<_> = energy
            .gaps
            .iter()
            .map(|gap| json!([gap.entity_id, gap.energy_property, gap.cause]))
            .collect();
        let results = json!({ "claims": claims, "gaps": gaps });
        sha256(to_canonical(&results).as_bytes())
    }
}

/// A stable ID in the shape of a UUIDv7, so that running a scenario again cites the same events.
fn derived_event_id(scenario_id: &str, position: i64) -> String {
    let digest = sha256(format!("{scenario_id}/{position}").as_bytes());
    let hex = digest.trim_start_matches("sha256:");
    format!(
        "{}-{}-7{}-8{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..15],
        &hex[15..18],
        &hex[18..30]
    )
}

fn milliwatts(value: &ValueAxis) -> Result<i64, Cause> {
    match value {
        ValueAxis::Unknown => Err(Cause::Unknown),
        ValueAxis::Conflict { .. } => Err(Cause::Conflict),
        ValueAxis::Redacted => Err(Cause::Redacted),
        ValueAxis::Known { unit, .. } if unit.as_deref() != Some(POWER_UNIT) => {
            Err(Cause::WrongUnit)
        }
        ValueAxis::Known { value, .. } => value.as_i64().ok_or(Cause::NotInteger),
    }
}

/// Milliwatts times seconds are millijoules, so nothing is ever rounded.
fn energy_mj(power_mw: i64, duration_s: i64) -> Result<i64, Rejection> {
    let product = power_mw.checked_mul(duration_s);
    product.filter(is_exact).ok_or_else(|| overflow("energy"))
}

fn add_energy(a: i64, b: i64) -> Result<i64, Rejection> {
    let sum = a.checked_add(b);
    sum.filter(is_exact).ok_or_else(|| overflow("total energy"))
}

// JSON readers keep integers exact only up to this size.
fn is_exact(integer: &i64) -> bool {
    integer.unsigned_abs() <= MAX_SAFE_INTEGER.unsigned_abs()
}

fn overflow(what: &str) -> Rejection {
    Rejection::one("arithmetic_overflow", format!("{what} is too large"))
}
