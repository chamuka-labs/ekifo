//! Choosing the part of a journal that a scoped export carries.

use std::collections::{BTreeSet, HashMap};

use ekifo_core::{Body, Claim, Contract, Event, Problem, Rejection, World};
use serde::{Deserialize, Serialize};

use crate::error::Result;

const ARTIFACT_KIND: &str = "artifact.record";

/// The entities a bundle is about: every one that is named, and every one of a named kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    pub entities: BTreeSet<String>,
    pub kinds: BTreeSet<String>,
}

impl Scope {
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty() && self.kinds.is_empty()
    }

    /// Refuses names that `world` or the vocabulary does not know.
    pub fn check(&self, world: &World) -> Result<()> {
        let kinds = &Contract::v0().vocabulary.kinds;
        let unknown_entities = self
            .entities
            .iter()
            .filter(|id| !world.entities().contains_key(*id))
            .map(|id| Problem::new("unknown_entity", id));
        let unknown_kinds = self
            .kinds
            .iter()
            .filter(|kind| kinds.iter().all(|known| known.id != **kind))
            .map(|kind| Problem::new("unknown_kind", kind));
        let problems = unknown_entities.chain(unknown_kinds).collect();
        Ok(Rejection::check(problems)?)
    }
}

/// What a bundle, or the world restored from it, lacks compared with the original journal.
///
/// These are counts, because the IDs would say something about what was held back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Omitted {
    /// `None` for a complete journal.
    pub scope: Option<Scope>,
    pub excluded_events: usize,
    /// `artifact.record` entities that were left out.
    pub excluded_artifacts: usize,
    /// Events that were left out and had already been redacted.
    pub excluded_secrets: usize,
}

impl Omitted {
    /// Whether the counts can be true of any export.
    pub fn is_plausible(&self) -> bool {
        match &self.scope {
            None => *self == Self::default(),
            Some(scope) => {
                !scope.is_empty()
                    && self.excluded_artifacts <= self.excluded_events
                    && self.excluded_secrets <= self.excluded_events
            }
        }
    }
}

/// The events `scope` needs in journal order, and an account of the rest.
///
/// Claims about an entity in scope can name others. Those come along as bare entities, so that every
/// reference resolves, but without the claims about them.
pub fn select<'w>(world: &'w World, scope: &Scope) -> Result<(Vec<&'w Event>, Omitted)> {
    scope.check(world)?;
    let mut wanted = starting_points(world, scope);
    let links = links(world);
    let mut kept = vec![false; world.events().len()];
    while let Some(index) = wanted.pop() {
        if !std::mem::replace(&mut kept[index], true) {
            wanted.extend(&links[index]);
        }
    }
    let (inside, outside): (Vec<_>, Vec<_>) = world
        .events()
        .iter()
        .zip(kept)
        .partition(|(_, is_kept)| *is_kept);
    let is_artifact = |event: &Event| matches!(&event.body, Body::EntityCreated { kind, .. } if kind == ARTIFACT_KIND);
    let omitted = Omitted {
        scope: Some(scope.clone()),
        excluded_events: outside.len(),
        excluded_artifacts: outside.iter().filter(|(e, _)| is_artifact(e)).count(),
        excluded_secrets: outside.iter().filter(|(e, _)| e.content.is_none()).count(),
    };
    Ok((
        inside.into_iter().map(|(event, _)| event).collect(),
        omitted,
    ))
}

/// Everything said directly about the scope, and every policy, because policies apply to all claims.
fn starting_points(world: &World, scope: &Scope) -> Vec<usize> {
    let of_kind = world
        .entities()
        .iter()
        .filter(|(_, entity)| scope.kinds.contains(&entity.kind))
        .map(|(id, _)| id);
    let canonical: BTreeSet<&str> = scope
        .entities
        .iter()
        .chain(of_kind)
        .map(|id| world.canonical_id(id))
        .collect();
    let is_inside = |id: &String| canonical.contains(world.canonical_id(id));
    let is_wanted = |event: &Event| match &event.body {
        Body::PolicyActivated(_) => true,
        Body::EntityCreated { entity_id, .. } | Body::EntityAliased { entity_id, .. } => {
            is_inside(entity_id)
        }
        Body::Assertion(assertion) => claimed_entities(&assertion.claim).any(is_inside),
        Body::ConflictResolved(resolution) => is_inside(&resolution.entity_id),
        _ => false,
    };
    let events = world.events().iter().enumerate();
    events
        .filter(|(_, event)| is_wanted(event))
        .map(|(index, _)| index)
        .collect()
}

fn claimed_entities(claim: &Claim) -> impl Iterator<Item = &String> {
    let (first, second) = match claim {
        Claim::Property { entity_id, .. } => (entity_id, None),
        Claim::Relation {
            subject_id,
            object_id,
            ..
        } => (subject_id, Some(object_id)),
    };
    std::iter::once(first).chain(second)
}

/// For each event, the events that must accompany it.
///
/// That is what it refers to, and whatever later changed its meaning: without the revision, retraction,
/// redaction or alias that followed, a restored world would believe something the original does not.
fn links(world: &World) -> Vec<Vec<usize>> {
    let events = world.events();
    let mut links = vec![Vec::new(); events.len()];
    let mut link_both = |a: usize, b: usize| {
        links[a].push(b);
        links[b].push(a);
    };
    let created = |id: &String| world.entities()[id].event;
    let mut registrations: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut assertions: HashMap<&str, usize> = HashMap::new();
    let mut by_event_id: HashMap<&str, usize> = HashMap::new();
    let mut last_revision = HashMap::new();
    let mut references = vec![Vec::new(); events.len()];
    // The journal only refers backwards, so every lookup below finds its target.
    for (index, event) in events.iter().enumerate() {
        by_event_id.insert(&event.event_id, index);
        match &event.body {
            Body::SourceRegistered(source) => registrations
                .entry(&source.registered_source_id)
                .or_default()
                .push(index),
            Body::EntityAliased {
                entity_id,
                canonical_entity_id,
            } => {
                link_both(index, created(entity_id));
                references[index].push(created(canonical_entity_id));
            }
            Body::Assertion(assertion) => {
                assertions.insert(&assertion.assertion_id, index);
                references[index].extend(claimed_entities(&assertion.claim).map(created));
                let inputs = assertion.derivation_inputs.iter();
                references[index].extend(inputs.map(|id| assertions[id.as_str()]));
                let record = &event.record;
                let part = (&record.source_id, &record.record_key, record.record_part);
                if let Some(earlier) = last_revision.insert(part, index) {
                    link_both(index, earlier);
                }
            }
            Body::AssertionRetracted {
                target_assertion_id,
            } => link_both(index, assertions[target_assertion_id.as_str()]),
            Body::PayloadRedacted { target_event_id } => {
                link_both(index, by_event_id[target_event_id.as_str()]);
            }
            Body::ConflictResolved(resolution) => {
                references[index].push(created(&resolution.entity_id));
                let superseded = resolution.superseded_assertion_ids.iter();
                let named = superseded.chain([&resolution.chosen_assertion_id]);
                references[index].extend(named.map(|id| assertions[id.as_str()]));
            }
            Body::EntityCreated { .. } | Body::PolicyActivated(_) => {}
        }
    }
    for (index, event) in events.iter().enumerate() {
        links[index].append(&mut references[index]);
        links[index].extend(&registrations[event.record.source_id.as_str()]);
    }
    links
}
