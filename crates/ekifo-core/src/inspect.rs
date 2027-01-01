//! Everything known about one entity, with the assertions and provenance behind it.

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;

use crate::model::{Claim, Event, Lens};
use crate::report::{
    Evidence, LENSES, RelationChange, expected_properties, properties, relation_record,
};
use crate::view::{Resolution, View};
use crate::world::Version;

#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    pub entity_id: String,
    pub kind: String,
    pub name: Option<String>,
    /// IDs that an alias has joined to this entity.
    pub also_known_as: Vec<String>,
    pub created: Evidence,
    pub properties: Vec<InspectedProperty>,
    pub relations: Vec<RelationChange>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InspectedProperty {
    pub property: String,
    pub lens: Lens,
    pub resolution: Resolution,
    /// The `conflict.resolved` event in effect, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<Evidence>,
    /// Every assertion held at this knowledge position, latest first, whether or not it counts here.
    pub assertions: Vec<InspectedAssertion>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InspectedAssertion {
    #[serde(flatten)]
    pub evidence: Evidence,
    /// `None` once redacted.
    pub value: Option<Value>,
    pub is_redacted: bool,
    pub unit: Option<String>,
    pub quality: String,
    pub valid_to_us: Option<i64>,
    pub derivation_inputs: Vec<String>,
    pub derivation_rule: Option<String>,
    /// Dated too far after its ingest time to count (ADR-003).
    pub is_clamped: bool,
    /// Whether the resolution rests on this assertion.
    pub is_used: bool,
}

/// Inspects one entity. `None` when it is unknown at the view's coordinates.
pub fn inspect(view: &View, entity_id: &str) -> Option<Inspection> {
    if !view.knows(entity_id) {
        return None;
    }
    let world = view.world();
    let entity_id = view.canonical(entity_id);
    let entity = world.entities().get(entity_id)?;
    let is_alias = |id: &&String| *id != entity_id && view.canonical(id) == entity_id;
    let aliases = world.entities().keys().filter(is_alias);
    Some(Inspection {
        entity_id: entity_id.to_owned(),
        kind: entity.kind.clone(),
        name: view.name(entity_id).map(str::to_owned),
        also_known_as: aliases.filter(|id| view.knows(id)).cloned().collect(),
        created: Evidence::of(&world.events()[entity.event]),
        properties: LENSES
            .into_iter()
            .flat_map(|lens| inspected_properties(view, entity_id, lens))
            .collect(),
        relations: LENSES
            .into_iter()
            .flat_map(|lens| relations_of(view, entity_id, lens))
            .collect(),
    })
}

fn inspected_properties(view: &View, entity_id: &str, lens: Lens) -> Vec<InspectedProperty> {
    let mut subjects = properties(view, lens);
    if lens == Lens::Current {
        subjects.extend(expected_properties(view));
    }
    let own: BTreeSet<String> = subjects
        .into_iter()
        .filter(|(id, _)| id == entity_id)
        .map(|(_, property)| property)
        .collect();
    own.into_iter()
        .map(|property| inspected_property(view, entity_id, property, lens))
        .collect()
}

fn inspected_property(
    view: &View,
    entity_id: &str,
    property: String,
    lens: Lens,
) -> InspectedProperty {
    let answer = view.resolve(entity_id, &property, lens);
    let used: BTreeSet<i64> = answer.evidence.iter().map(|event| event.seq).collect();
    let world = view.world();
    let versions = world.by_property.get(&property).into_iter().flatten();
    let mut assertions: Vec<_> = versions
        .map(|&i| &world.versions()[i])
        .filter(|version| version.is_known_at(view.at().known_at_seq))
        .filter_map(|version| {
            inspected_assertion(
                view,
                entity_id,
                lens,
                version,
                &world.events()[version.event],
            )
        })
        .collect();
    for assertion in &mut assertions {
        assertion.is_used = used.contains(&assertion.evidence.seq);
    }
    assertions.sort_by_key(|a| std::cmp::Reverse((a.evidence.valid_from_us, a.evidence.seq)));
    InspectedProperty {
        property,
        lens,
        resolution: answer.resolution,
        decided_by: answer.decided_by.map(Evidence::of),
        assertions,
    }
}

fn inspected_assertion(
    view: &View,
    entity_id: &str,
    lens: Lens,
    version: &Version,
    event: &Event,
) -> Option<InspectedAssertion> {
    let assertion = event.assertion()?;
    let Claim::Property {
        entity_id: subject,
        unit,
        ..
    } = &assertion.claim
    else {
        return None;
    };
    if view.canonical(subject) != entity_id || Lens::of(assertion.epistemic_kind) != lens {
        return None;
    }
    Some(InspectedAssertion {
        evidence: Evidence::of(event),
        value: event
            .content
            .as_ref()
            .map(|content| content["value"].clone()),
        is_redacted: event.content.is_none(),
        unit: unit.clone(),
        quality: assertion.quality.clone(),
        valid_to_us: version.valid_to_us,
        derivation_inputs: assertion.derivation_inputs.clone(),
        derivation_rule: assertion.derivation_rule.clone(),
        is_clamped: version.clamped,
        is_used: false,
    })
}

fn relations_of(view: &View, entity_id: &str, lens: Lens) -> Vec<RelationChange> {
    let edges = view.edges(lens).into_iter();
    edges
        .filter(|((subject, _, object), _)| *subject == entity_id || *object == entity_id)
        .map(|(key, events)| relation_record(view, lens, key, &events))
        .collect()
}
