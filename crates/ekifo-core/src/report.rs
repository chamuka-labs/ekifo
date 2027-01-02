//! Radar (what needs attention) and diff (what changed between two knowledge positions).

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::model::{Body, Claim, EpistemicKind, Event, Lens};
use crate::spine::has_changed_input;
use crate::view::{Answer, EdgeKey, Freshness, Resolution, SourceHealth, ValueAxis, View};

pub(crate) const LENSES: [Lens; 4] = [
    Lens::Current,
    Lens::Intended,
    Lens::Predicted,
    Lens::Simulated,
];

/// A pointer from an answer back to the journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Evidence {
    pub seq: i64,
    pub event_id: String,
    pub event_type: String,
    pub source_id: String,
    pub content_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assertion_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub epistemic_kind: Option<EpistemicKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_from_us: Option<i64>,
}

impl Evidence {
    pub fn of(event: &Event) -> Self {
        let assertion = event.assertion();
        Self {
            seq: event.seq,
            event_id: event.event_id.clone(),
            event_type: event.event_type.clone(),
            source_id: event.record.source_id.clone(),
            content_hash: event.content_hash.clone(),
            assertion_id: assertion.map(|a| a.assertion_id.clone()),
            epistemic_kind: assertion.map(|a| a.epistemic_kind),
            valid_from_us: assertion.map(|a| a.valid_from_us),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    /// The policy expects a value and there is none.
    Gap,
    Conflict,
    Stale,
    Unreachable,
    /// The value was worked out from a claim that no longer stands.
    InputChanged,
}

#[derive(Debug, Clone, Serialize)]
pub struct RadarItem {
    pub entity_id: String,
    pub entity_name: Option<String>,
    pub property: String,
    pub signals: Vec<Signal>,
    pub resolution: Resolution,
    /// The candidates' events. For a gap, the policy event that expects the value.
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EntityChange {
    pub entity_id: String,
    pub name: Option<String>,
    pub evidence: Evidence,
}

#[derive(Debug, Clone, Serialize)]
pub struct ValueChange {
    pub entity_id: String,
    pub entity_name: Option<String>,
    pub property: String,
    pub lens: Lens,
    pub before: Side,
    pub after: Side,
}

#[derive(Debug, Clone, Serialize)]
pub struct Side {
    pub resolution: Resolution,
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RelationChange {
    pub subject_id: String,
    pub subject_name: Option<String>,
    pub predicate: String,
    pub object_id: String,
    pub object_name: Option<String>,
    pub lens: Lens,
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Diff {
    pub entities_added: Vec<EntityChange>,
    pub values_changed: Vec<ValueChange>,
    pub relations_added: Vec<RelationChange>,
    pub relations_removed: Vec<RelationChange>,
    /// Aliases, retractions, decisions, policies and redactions recorded in between.
    pub decisions: Vec<Evidence>,
}

impl Diff {
    pub fn is_empty(&self) -> bool {
        self.entities_added.is_empty()
            && self.values_changed.is_empty()
            && self.relations_added.is_empty()
            && self.relations_removed.is_empty()
            && self.decisions.is_empty()
    }
}

/// Lists every current property that is missing, disputed, stale, cut off from its source or worked
/// out from something that has since changed.
pub fn radar(view: &View) -> Vec<RadarItem> {
    let policy = view.policy_event();
    let expected = expected_properties(view);
    let mut subjects = properties(view, Lens::Current);
    subjects.extend(expected.iter().cloned());
    subjects
        .into_iter()
        .filter_map(|subject| {
            let (entity_id, property) = &subject;
            let answer = view.resolve(entity_id, property, Lens::Current);
            let mut signals = signals(&answer.resolution, expected.contains(&subject));
            if answer.evidence.iter().any(|e| has_changed_input(view, e)) {
                signals.push(Signal::InputChanged);
            }
            if signals.is_empty() {
                return None;
            }
            let mut evidence = evidence(&answer);
            if signals.contains(&Signal::Gap) {
                evidence.extend(policy.map(Evidence::of));
            }
            Some(RadarItem {
                entity_name: view.name(entity_id).map(str::to_owned),
                entity_id: subject.0,
                property: subject.1,
                signals,
                resolution: answer.resolution,
                evidence,
            })
        })
        .collect()
}

fn signals(resolution: &Resolution, is_expected: bool) -> Vec<Signal> {
    let is_gap = is_expected && resolution.value == ValueAxis::Unknown;
    let is_conflict = matches!(resolution.value, ValueAxis::Conflict { .. });
    let is_stale = matches!(resolution.freshness, Freshness::Stale { .. });
    let is_cut_off = matches!(resolution.source_health, SourceHealth::Unreachable { .. });
    [
        (is_gap, Signal::Gap),
        (is_conflict, Signal::Conflict),
        (is_stale, Signal::Stale),
        (is_cut_off, Signal::Unreachable),
    ]
    .into_iter()
    .filter_map(|(raised, signal)| raised.then_some(signal))
    .collect()
}

pub(crate) fn expected_properties(view: &View) -> BTreeSet<(String, String)> {
    let Some(policy) = view.policy() else {
        return BTreeSet::new();
    };
    let world = view.world();
    let expected = policy.expected.iter();
    expected
        // A scoped copy keeps whole policies, but nothing can be missing from an entity it left out.
        .filter(|e| !world.is_partial() || world.entities().contains_key(&e.entity_id))
        .map(|e| (view.canonical(&e.entity_id).to_owned(), e.property.clone()))
        .collect()
}

/// Every canonical entity and property that has been asserted in this lens so far.
pub(crate) fn properties(view: &View, lens: Lens) -> BTreeSet<(String, String)> {
    let events = view.world().events().iter();
    events
        .take_while(|event| event.seq <= view.at().known_at_seq)
        .filter_map(|event| event.assertion())
        .filter(|assertion| Lens::of(assertion.epistemic_kind) == lens)
        .filter_map(|assertion| match &assertion.claim {
            Claim::Property {
                entity_id,
                property,
                ..
            } => Some((view.canonical(entity_id).to_owned(), property.clone())),
            Claim::Relation { .. } => None,
        })
        .collect()
}

/// The current properties of each canonical entity, including the gaps a policy expects to be filled.
pub fn current_properties(view: &View) -> BTreeMap<String, Vec<String>> {
    let mut subjects = properties(view, Lens::Current);
    subjects.extend(expected_properties(view));
    let mut by_entity: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (entity_id, property) in subjects {
        by_entity.entry(entity_id).or_default().push(property);
    }
    by_entity
}

fn evidence(answer: &Answer) -> Vec<Evidence> {
    let events = answer.evidence.iter().copied().chain(answer.decided_by);
    events.map(Evidence::of).collect()
}

/// Compares two views of one world. Both should share `valid_at` and `evaluated_at`.
pub fn diff(before: &View, after: &View) -> Diff {
    let known = |view: &View| view.at().known_at_seq;
    let new_events: Vec<&Event> = after
        .world()
        .events()
        .iter()
        .filter(|event| event.seq > known(before) && event.seq <= known(after))
        .collect();
    let (relations_added, relations_removed) = LENSES
        .into_iter()
        .map(|lens| {
            (
                relations_missing_from(before, after, lens),
                relations_missing_from(after, before, lens),
            )
        })
        .fold((Vec::new(), Vec::new()), |mut all, (added, removed)| {
            all.0.extend(added);
            all.1.extend(removed);
            all
        });
    Diff {
        entities_added: new_events
            .iter()
            .filter_map(|event| entity_added(after, event))
            .collect(),
        values_changed: LENSES
            .into_iter()
            .flat_map(|lens| values_changed(before, after, lens))
            .collect(),
        relations_added,
        relations_removed,
        decisions: new_events
            .iter()
            .filter(|event| is_decision(event))
            .map(|event| Evidence::of(event))
            .collect(),
    }
}

fn is_decision(event: &Event) -> bool {
    matches!(
        event.body,
        Body::EntityAliased { .. }
            | Body::AssertionRetracted { .. }
            | Body::ConflictResolved(_)
            | Body::PolicyActivated(_)
            | Body::PayloadRedacted { .. }
    )
}

fn entity_added(view: &View, event: &Event) -> Option<EntityChange> {
    let Body::EntityCreated { entity_id, .. } = &event.body else {
        return None;
    };
    Some(EntityChange {
        entity_id: entity_id.clone(),
        name: view.name(entity_id).map(str::to_owned),
        evidence: Evidence::of(event),
    })
}

fn values_changed(before: &View, after: &View, lens: Lens) -> Vec<ValueChange> {
    let subjects = properties(after, lens);
    subjects
        .into_iter()
        .filter_map(|(entity_id, property)| {
            let old = before.resolve(&entity_id, &property, lens);
            let new = after.resolve(&entity_id, &property, lens);
            // Freshness and source health move with time alone, so they are not a change by themselves.
            // Evidence is compared because `todo -> doing -> todo` ends on an equal value.
            let ids = |answer: &Answer| evidence(answer).iter().map(|e| e.seq).collect::<Vec<_>>();
            let same = old.resolution.value == new.resolution.value && ids(&old) == ids(&new);
            (!same).then(|| ValueChange {
                entity_name: after.name(&entity_id).map(str::to_owned),
                entity_id,
                property,
                lens,
                before: side(old),
                after: side(new),
            })
        })
        .collect()
}

fn side(answer: Answer) -> Side {
    Side {
        evidence: evidence(&answer),
        resolution: answer.resolution,
    }
}

fn relations_missing_from(base: &View, other: &View, lens: Lens) -> Vec<RelationChange> {
    relations_not_in(&base.edges(lens), other, lens)
}

/// The relations `other` holds in `lens` that are not among `known`.
pub(crate) fn relations_not_in(
    known: &BTreeMap<EdgeKey, Vec<&Event>>,
    other: &View,
    lens: Lens,
) -> Vec<RelationChange> {
    let edges = other.edges(lens).into_iter();
    edges
        .filter(|(key, _)| !known.contains_key(key))
        .map(|(key, events)| relation_record(other, lens, key, &events))
        .collect()
}

pub(crate) fn relation_record(
    view: &View,
    lens: Lens,
    (subject_id, predicate, object_id): EdgeKey,
    events: &[&Event],
) -> RelationChange {
    RelationChange {
        subject_id: subject_id.to_owned(),
        subject_name: view.name(subject_id).map(str::to_owned),
        predicate: predicate.to_owned(),
        object_id: object_id.to_owned(),
        object_name: view.name(object_id).map(str::to_owned),
        lens,
        evidence: events.iter().copied().map(Evidence::of).collect(),
    }
}
