//! The evidence spine (what an answer rests on) and the comparison of a plan or scenario with the present.

use std::collections::{HashSet, VecDeque};

use serde::Serialize;
use serde_json::Value;

use crate::model::{Claim, Event, Lens};
use crate::report::{Evidence, RelationChange, expected_properties, properties, relations_not_in};
use crate::view::{Resolution, ValueAxis, View};

/// Most claims one spine lists before it says that it was cut off.
const MAX_LINKS: usize = 256;

/// `subject predicate object`, with the entity IDs the source used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Relation {
    pub subject_id: String,
    pub predicate: String,
    pub object_id: String,
}

/// One claim an answer rests on, directly or through a derivation.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Link {
    /// 0 for the answer's own candidates, 1 for their inputs, and so on.
    pub depth: u32,
    pub evidence: Evidence,
    pub record_key: String,
    pub record_rev: i64,
    /// Set when the claim is a relation, which has no value.
    pub relation: Option<Relation>,
    /// Absent for a relation and when the content was redacted.
    pub value: Option<Value>,
    pub unit: Option<String>,
    pub redacted: bool,
    /// Retracted by the time of the view, so what was derived from it has lost its ground.
    pub retracted: bool,
    /// Worked out from a claim that no longer stands, directly or further down.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub input_changed: bool,
    pub derivation_rule: Option<String>,
    pub derivation_inputs: Vec<String>,
    /// The event that registered the claim's source.
    pub source: Option<Evidence>,
}

/// An answer with every recorded claim behind it, down to claims that were not derived.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Spine {
    pub entity_id: String,
    pub entity_name: Option<String>,
    pub property: String,
    pub lens: Lens,
    pub resolution: Resolution,
    pub claims: Vec<Link>,
    /// For an unknown value, the claims that were withdrawn. Empty when none ever was.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub withdrawn: Vec<Link>,
    /// The conflict decision in effect, when there is one.
    pub decided_by: Option<Evidence>,
    /// The policy that set the clock skew and freshness limits.
    pub policy: Option<Evidence>,
    /// A cap hid part of the claims.
    pub truncated: bool,
}

/// Answers a question and follows each claim behind the answer back to its roots.
pub fn spine(view: &View, entity_id: &str, property: &str, lens: Lens) -> Spine {
    let answer = view.resolve(entity_id, property, lens);
    let roots = answer.evidence.iter().filter_map(|event| event.assertion());
    let (claims, truncated) = trace(view, roots.map(|a| a.assertion_id.as_str()));
    let entity_id = view.canonical(entity_id);
    let withdrawn = match answer.resolution.value {
        ValueAxis::Unknown => withdrawn(view, entity_id, property, lens),
        _ => Vec::new(),
    };
    Spine {
        entity_id: entity_id.to_owned(),
        entity_name: view.name(entity_id).map(str::to_owned),
        property: property.to_owned(),
        lens,
        resolution: answer.resolution,
        claims,
        withdrawn,
        decided_by: answer.decided_by.map(Evidence::of),
        policy: view.policy_event().map(Evidence::of),
        truncated,
    }
}

/// The retracted claims about one property, latest first.
fn withdrawn(view: &View, entity_id: &str, property: &str, lens: Lens) -> Vec<Link> {
    let events = view.world().events();
    let mut links: Vec<Link> = events
        .iter()
        .enumerate()
        .take_while(|(_, event)| event.seq <= view.at().known_at_seq)
        .filter(|(_, event)| {
            event.assertion().is_some_and(|a| {
                Lens::of(a.epistemic_kind) == lens
                    && matches!(&a.claim, Claim::Property { entity_id: subject, property: name, .. }
                        if view.canonical(subject) == entity_id && name == property)
            })
        })
        .filter(|(index, _)| view.is_retracted(*index))
        .map(|(_, event)| link(view, event, 0, true))
        .collect();
    links.sort_by_key(|l| std::cmp::Reverse((l.evidence.valid_from_us, l.evidence.seq)));
    links.truncate(MAX_LINKS);
    links
}

/// Whether anything this claim was worked out from, however far down, no longer stands.
pub(crate) fn has_changed_input(view: &View, event: &Event) -> bool {
    let world = view.world();
    let inputs_of = |event: &'_ Event| match event.assertion() {
        Some(a) => a.derivation_inputs.clone(),
        None => Vec::new(),
    };
    let mut queue = inputs_of(event);
    let mut seen: HashSet<String> = queue.iter().cloned().collect();
    while let Some(id) = queue.pop() {
        let index = world.assertion_index(&id);
        let index = index.expect("the reducer refuses unknown derivation inputs");
        let input = &world.events()[index];
        if !stands(view, index, input) {
            return true;
        }
        let further = inputs_of(input);
        queue.extend(further.into_iter().filter(|id| seen.insert(id.clone())));
    }
    false
}

/// An input stands while it is not retracted and its property still answers with it, undisputed. A
/// later reading of the same value changes nothing that was worked out from the earlier one.
fn stands(view: &View, index: usize, event: &Event) -> bool {
    if view.is_retracted(index) {
        return false;
    }
    let Some(assertion) = event.assertion() else {
        return false;
    };
    let Claim::Property {
        entity_id,
        property,
        unit,
    } = &assertion.claim
    else {
        return true;
    };
    let answer = view.resolve(entity_id, property, Lens::of(assertion.epistemic_kind));
    let is_used = answer.evidence.iter().any(|used| used.seq == event.seq);
    match &answer.resolution.value {
        ValueAxis::Conflict { .. } => false,
        ValueAxis::Known {
            value,
            unit: held_unit,
        } => {
            let content = event.content.as_ref();
            is_used || (held_unit == unit && content.and_then(|c| c.get("value")) == Some(value))
        }
        ValueAxis::Redacted | ValueAxis::Unknown => is_used,
    }
}

/// Breadth-first search over derivation inputs. Each claim is listed once, at its smallest depth.
fn trace<'w>(view: &View<'w>, roots: impl Iterator<Item = &'w str>) -> (Vec<Link>, bool) {
    let world = view.world();
    let mut queue: VecDeque<(u32, &str)> = roots.map(|id| (0, id)).collect();
    let mut seen: HashSet<&str> = queue.iter().map(|(_, id)| *id).collect();
    let mut links = Vec::new();
    while let Some((depth, id)) = queue.pop_front() {
        if links.len() == MAX_LINKS {
            return (links, true);
        }
        let index = world.assertion_index(id);
        let index = index.expect("the reducer refuses unknown derivation inputs");
        let event = &world.events()[index];
        let inputs = event.assertion().map(|a| a.derivation_inputs.as_slice());
        for input in inputs.unwrap_or_default() {
            if seen.insert(input) {
                queue.push_back((depth + 1, input));
            }
        }
        links.push(link(view, event, depth, view.is_retracted(index)));
    }
    (links, false)
}

fn link(view: &View, event: &Event, depth: u32, retracted: bool) -> Link {
    let assertion = event.assertion();
    let (relation, unit) = match assertion.map(|a| &a.claim) {
        Some(Claim::Relation {
            subject_id,
            predicate,
            object_id,
        }) => {
            let relation = Relation {
                subject_id: subject_id.clone(),
                predicate: predicate.clone(),
                object_id: object_id.clone(),
            };
            (Some(relation), None)
        }
        Some(Claim::Property { unit, .. }) => (None, unit.clone()),
        None => (None, None),
    };
    let content = event.content.as_ref();
    let registration = view.registration(&event.record.source_id);
    Link {
        depth,
        evidence: Evidence::of(event),
        record_key: event.record.record_key.clone(),
        record_rev: event.record.record_rev,
        relation,
        value: content.and_then(|content| content.get("value")).cloned(),
        unit,
        redacted: content.is_none(),
        retracted,
        input_changed: has_changed_input(view, event),
        derivation_rule: assertion.and_then(|a| a.derivation_rule.clone()),
        derivation_inputs: assertion.map_or_else(Vec::new, |a| a.derivation_inputs.clone()),
        source: registration.map(|(event, _)| Evidence::of(event)),
    }
}

/// How a planned, predicted or simulated value stands against the present one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Finding {
    Agrees,
    Differs,
    /// Nothing is known about the present value.
    Missing,
    /// One side is disputed or redacted, so the two cannot be compared.
    Undecided,
}

#[derive(Debug, Clone, Serialize)]
pub struct ComparisonRow {
    pub finding: Finding,
    pub current: Spine,
    /// `Unknown` for a value that the policy expects and nobody has given.
    pub proposed: Spine,
}

/// The present next to one forward lens. The two are shown side by side and never merged.
#[derive(Debug, Clone, Serialize)]
pub struct Comparison {
    pub lens: Lens,
    pub values: Vec<ComparisonRow>,
    /// Relations that hold in the lens and not in the present.
    pub relations_missing: Vec<RelationChange>,
}

/// Compares every value and relation of `lens` with the present, and adds the gaps the policy names.
pub fn compare(view: &View, lens: Lens) -> Comparison {
    let expected = expected_properties(view);
    let mut subjects = properties(view, lens);
    subjects.extend(expected.iter().cloned());
    let values = subjects
        .iter()
        .filter_map(|subject| {
            let (entity_id, property) = subject;
            let current = spine(view, entity_id, property, Lens::Current);
            let proposed = spine(view, entity_id, property, lens);
            let sides = (&current.resolution.value, &proposed.resolution.value);
            let finding = judge(sides, expected.contains(subject))?;
            Some(ComparisonRow {
                finding,
                current,
                proposed,
            })
        })
        .collect();
    Comparison {
        lens,
        values,
        relations_missing: relations_not_in(&view.edges(Lens::Current), view, lens),
    }
}

/// `None` when nothing is proposed, unless the policy expects a present value and there is none.
fn judge(sides: (&ValueAxis, &ValueAxis), is_expected: bool) -> Option<Finding> {
    use ValueAxis::{Known, Unknown};
    Some(match sides {
        (Unknown, Unknown) if !is_expected => return None,
        (Unknown, _) => Finding::Missing,
        (_, Unknown) => return None,
        (Known { .. }, Known { .. }) if sides.0 == sides.1 => Finding::Agrees,
        (Known { .. }, Known { .. }) => Finding::Differs,
        _ => Finding::Undecided,
    })
}
