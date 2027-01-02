//! Queries at an explicit `(valid_at, known_at_seq, evaluated_at)` (ADR-002, ADR-003).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::canonical::to_canonical;
use crate::model::{
    Assertion, Body, Claim, ConflictResolution, EpistemicKind, Event, Lens, Policy,
    SourceRegistration, content_text,
};
use crate::world::{Version, World, follow};

/// The three coordinates every query states. Nothing here reads a clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct At {
    pub valid_at_us: i64,
    pub known_at_seq: i64,
    pub evaluated_at_us: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status")]
pub enum ValueAxis {
    Known { value: Value, unit: Option<String> },
    Conflict { candidates: Vec<Candidate> },
    Unknown,
    Redacted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub assertion_id: String,
    pub source_id: String,
    pub value: Value,
    pub unit: Option<String>,
    pub epistemic_kind: EpistemicKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status")]
pub enum Freshness {
    Fresh,
    Stale { since_us: i64 },
    NotApplicable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status")]
pub enum SourceHealth {
    Reachable,
    Unreachable { since_us: i64 },
    NotMonitored,
}

/// The four orthogonal axes of an answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resolution {
    pub value: ValueAxis,
    pub freshness: Freshness,
    pub source_health: SourceHealth,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub epistemic_kind: Option<EpistemicKind>,
}

/// A resolution with the events behind it.
#[derive(Debug, Clone)]
pub struct Answer<'w> {
    pub resolution: Resolution,
    /// The events of the remaining candidates, in assertion ID order.
    pub evidence: Vec<&'w Event>,
    /// The `conflict.resolved` event in effect, when there is one.
    pub decided_by: Option<&'w Event>,
}

/// Caps on a neighborhood traversal.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub depth: u32,
    pub nodes: usize,
    pub edges: usize,
}

impl Limits {
    const NODES: usize = 256;
    const EDGES: usize = 1024;

    pub const fn hops(depth: u32) -> Self {
        Self {
            depth,
            nodes: Self::NODES,
            edges: Self::EDGES,
        }
    }

    pub const ONE_HOP: Self = Self::hops(1);
    pub const TWO_HOPS: Self = Self::hops(2);
}

impl Default for Limits {
    fn default() -> Self {
        Self::ONE_HOP
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Node {
    pub entity_id: String,
    pub kind: String,
    pub name: Option<String>,
    pub depth: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Edge {
    pub subject_id: String,
    pub predicate: String,
    pub object_id: String,
    /// The strongest kind among the assertions.
    pub epistemic_kind: EpistemicKind,
    pub assertion_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Neighborhood {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// A cap hid part of the graph.
    pub truncated: bool,
}

/// `(subject, predicate, object)` with canonical entity IDs.
pub type EdgeKey<'w> = (&'w str, &'w str, &'w str);

/// A world seen from one set of coordinates.
pub struct View<'w> {
    world: &'w World,
    at: At,
    aliases: HashMap<&'w str, &'w str>,
    /// Plans, forecasts and simulations recorded up to this position are left out.
    forward_after_seq: i64,
}

/// An assertion that holds at the view's coordinates.
#[derive(Clone, Copy)]
struct Held<'w> {
    event: &'w Event,
    assertion: &'w Assertion,
}

impl World {
    pub fn view(&self, at: At) -> View<'_> {
        let aliases = self
            .aliases
            .iter()
            .take_while(|alias| alias.seq <= at.known_at_seq)
            .map(|alias| (alias.entity_id.as_str(), alias.canonical_entity_id.as_str()))
            .collect();
        View {
            world: self,
            at,
            aliases,
            forward_after_seq: 0,
        }
    }
}

impl<'w> View<'w> {
    pub fn world(&self) -> &'w World {
        self.world
    }

    pub fn at(&self) -> At {
        self.at
    }

    /// The same view, but blind to plans, forecasts and simulations recorded up to `seq`.
    ///
    /// A scenario must not mix its claims with the forward claims its baseline already held.
    pub fn with_forward_after(mut self, seq: i64) -> Self {
        self.forward_after_seq = seq;
        self
    }

    pub fn canonical<'a>(&self, id: &'a str) -> &'a str
    where
        'w: 'a,
    {
        follow(id, |id| self.aliases.get(id).copied())
    }

    /// Whether the entity had been recorded by `known_at_seq`.
    pub fn knows(&self, entity_id: &str) -> bool {
        let entity = self.world.entities().get(entity_id);
        entity.is_some_and(|e| self.world.events()[e.event].seq <= self.at.known_at_seq)
    }

    /// Known entities as `(id, kind)`, without the IDs that an alias has joined to another.
    pub fn entities(&self) -> impl Iterator<Item = (&'w str, &'w str)> {
        let all = self.world.entities().iter();
        all.map(|(id, entity)| (id.as_str(), entity.kind.as_str()))
            .filter(|(id, _)| self.knows(id) && self.canonical(id) == *id)
    }

    pub fn name(&self, entity_id: &str) -> Option<&'w str> {
        let entity = self.world.entities().get(entity_id)?;
        content_text(&self.world.events()[entity.event], "name")
    }

    /// Answers what is known about one property (rules in `fixtures/golden-replay/README.md`).
    pub fn resolve(&self, entity_id: &str, property: &str, lens: Lens) -> Answer<'w> {
        let entity = self.canonical(entity_id);
        let live = self.live(entity, property, lens);
        let mut found = latest_per_source(&live);
        // An ineligible choice leaves no active resolution, so its suppression ends too.
        let decision = self
            .decision(entity, property)
            .filter(|(_, d)| live.iter().any(|h| h.is(&d.chosen_assertion_id)));
        if let Some((_, decision)) = decision {
            let superseded = &decision.superseded_assertion_ids;
            found.retain(|h| !superseded.contains(&h.assertion.assertion_id));
        }
        if lens == Lens::Current && found.iter().any(|h| h.assertion.epistemic_kind.is_direct()) {
            let is_chosen = |h: &Held| decision.is_some_and(|(_, d)| h.is(&d.chosen_assertion_id));
            found.retain(|h| h.assertion.epistemic_kind.is_direct() || is_chosen(h));
        }
        found.sort_by(|a, b| a.assertion.assertion_id.cmp(&b.assertion.assertion_id));
        let value = value_axis(&found);
        let has_winner = matches!(value, ValueAxis::Known { .. } | ValueAxis::Redacted);
        let strongest = found.iter().map(|h| h.assertion.epistemic_kind).min();
        Answer {
            resolution: Resolution {
                value,
                freshness: self.freshness(&found, property, lens),
                source_health: self.source_health(&found),
                epistemic_kind: strongest.filter(|_| has_winner),
            },
            evidence: found.iter().map(|h| h.event).collect(),
            decided_by: decision.map(|(event, _)| event),
        }
    }

    fn held(&self, version: &Version) -> Option<Held<'w>> {
        let holds = !version.clamped
            && version.is_known_at(self.at.known_at_seq)
            && version.is_valid_at(self.at.valid_at_us);
        let event = &self.world.events()[version.event];
        let assertion = event.assertion().filter(|_| holds)?;
        let hidden = assertion.epistemic_kind.is_forward() && event.seq <= self.forward_after_seq;
        (!hidden).then_some(Held { event, assertion })
    }

    fn live(&self, entity: &str, property: &str, lens: Lens) -> Vec<Held<'w>> {
        let versions = self.world.by_property.get(property);
        versions
            .into_iter()
            .flatten()
            .filter_map(|&i| self.held(&self.world.versions()[i]))
            .filter(|h| Lens::of(h.assertion.epistemic_kind) == lens)
            .filter(|h| {
                matches!(&h.assertion.claim,
                    Claim::Property { entity_id, .. } if self.canonical(entity_id) == entity)
            })
            .collect()
    }

    fn decision(
        &self,
        entity: &str,
        property: &str,
    ) -> Option<(&'w Event, &'w ConflictResolution)> {
        let world = self.world;
        let decisions = world.resolutions.iter().rev().map(|&i| &world.events()[i]);
        decisions
            .filter(|event| event.seq <= self.at.known_at_seq)
            .filter_map(|event| match &event.body {
                Body::ConflictResolved(decision) => Some((event, decision)),
                _ => None,
            })
            .find(|(_, d)| d.property == property && self.canonical(&d.entity_id) == entity)
    }

    /// The policy event in force at `known_at_seq`.
    pub fn policy_event(&self) -> Option<&'w Event> {
        let world = self.world;
        let index = world.latest_known(&world.policies, self.at.known_at_seq)?;
        Some(&world.events()[index])
    }

    /// The policy in force at `known_at_seq`.
    pub fn policy(&self) -> Option<&'w Policy> {
        let world = self.world;
        world.policy(world.latest_known(&world.policies, self.at.known_at_seq)?)
    }

    fn freshness(&self, found: &[Held], property: &str, lens: Lens) -> Freshness {
        let newest = found.iter().map(|h| h.assertion.valid_from_us).max();
        let ttl_us = self.policy().and_then(|policy| {
            let rule = policy.freshness_ttl.iter().find(|r| r.property == property);
            rule.map(|r| r.ttl_us)
        });
        let (Some(newest), Some(ttl_us), Lens::Current) = (newest, ttl_us, lens) else {
            return Freshness::NotApplicable;
        };
        let since_us = newest + ttl_us;
        if self.at.evaluated_at_us > since_us {
            Freshness::Stale { since_us }
        } else {
            Freshness::Fresh
        }
    }

    fn source_health(&self, found: &[Held]) -> SourceHealth {
        let deadlines = found
            .iter()
            .filter_map(|h| self.heartbeat_deadline(&h.event.record.source_id));
        match deadlines.min() {
            None => SourceHealth::NotMonitored,
            Some(since_us) if self.at.evaluated_at_us > since_us => {
                SourceHealth::Unreachable { since_us }
            }
            Some(_) => SourceHealth::Reachable,
        }
    }

    fn heartbeat_deadline(&self, source_id: &str) -> Option<i64> {
        let world = self.world;
        let (_, registration) = self.registration(source_id)?;
        let timeout_us = registration
            .heartbeat_timeout_us
            .filter(|_| registration.monitored)?;
        let seq = self.at.known_at_seq;
        let heard = world.latest_known(world.by_source.get(source_id)?, seq)?;
        Some(world.events()[heard].ingested_us + timeout_us)
    }

    /// Whether the assertion made by this event had been withdrawn by `known_at_seq`.
    pub(crate) fn is_retracted(&self, event: usize) -> bool {
        let world = self.world;
        let claim = world.events()[event].assertion().map(|a| &a.claim);
        let versions = match claim {
            Some(Claim::Property { property, .. }) => world.by_property.get(property),
            _ => Some(&world.relations),
        };
        // Only a retraction leaves a known assertion without an open version.
        let mut versions = versions
            .into_iter()
            .flatten()
            .map(|&i| &world.versions()[i]);
        !versions.any(|v| v.event == event && v.is_known_at(self.at.known_at_seq))
    }

    /// The latest known event that registers this source.
    pub(crate) fn registration(
        &self,
        source_id: &str,
    ) -> Option<(&'w Event, &'w SourceRegistration)> {
        let world = self.world;
        let registrations = world.registrations.iter().rev();
        registrations
            .map(|&i| &world.events()[i])
            .filter(|event| event.seq <= self.at.known_at_seq)
            .find_map(|event| match &event.body {
                Body::SourceRegistered(s) if s.registered_source_id == source_id => {
                    Some((event, s))
                }
                _ => None,
            })
    }

    /// Every relation that holds here, with the events that assert it.
    pub fn edges(&self, lens: Lens) -> BTreeMap<EdgeKey<'w>, Vec<&'w Event>> {
        let mut edges: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for &index in &self.world.relations {
            let Some(held) = self.held(&self.world.versions()[index]) else {
                continue;
            };
            let Claim::Relation {
                subject_id,
                predicate,
                object_id,
            } = &held.assertion.claim
            else {
                continue;
            };
            if Lens::of(held.assertion.epistemic_kind) != lens {
                continue;
            }
            let key = (
                self.canonical(subject_id),
                predicate.as_str(),
                self.canonical(object_id),
            );
            edges.entry(key).or_default().push(held.event);
        }
        edges
    }

    /// Breadth-first search in both directions from one entity. `None` when the entity is unknown here.
    pub fn neighborhood(
        &self,
        entity_id: &str,
        lens: Lens,
        limits: Limits,
    ) -> Option<Neighborhood> {
        if !self.knows(entity_id) {
            return None;
        }
        let edges = self.edges(lens);
        let mut incident: HashMap<&str, Vec<&EdgeKey>> = HashMap::new();
        for key in edges.keys() {
            incident.entry(key.0).or_default().push(key);
            if key.0 != key.2 {
                incident.entry(key.2).or_default().push(key);
            }
        }
        let start = self.canonical(entity_id);
        let mut depths = BTreeMap::from([(start, 0)]);
        let mut order = vec![start];
        let mut queue = VecDeque::from([start]);
        let mut taken: Vec<&EdgeKey> = Vec::new();
        let mut seen: HashSet<&EdgeKey> = HashSet::new();
        let mut truncated = false;
        while let Some(here) = queue.pop_front() {
            let depth = depths[here];
            for &key in incident.get(here).into_iter().flatten() {
                if seen.contains(key) {
                    continue;
                }
                let other = if key.0 == here { key.2 } else { key.0 };
                let is_new = !depths.contains_key(other);
                let node_fits = depth < limits.depth && order.len() < limits.nodes;
                if taken.len() >= limits.edges || (is_new && !node_fits) {
                    truncated = true;
                    continue;
                }
                if is_new {
                    depths.insert(other, depth + 1);
                    order.push(other);
                    queue.push_back(other);
                }
                seen.insert(key);
                taken.push(key);
            }
        }
        Some(Neighborhood {
            nodes: order.iter().map(|id| self.node(id, depths[id])).collect(),
            edges: taken
                .into_iter()
                .map(|key| edge(key, &edges[key]))
                .collect(),
            truncated,
        })
    }

    fn node(&self, entity_id: &str, depth: u32) -> Node {
        Node {
            entity_id: entity_id.to_owned(),
            kind: self.world.entities()[entity_id].kind.clone(),
            name: self.name(entity_id).map(str::to_owned),
            depth,
        }
    }
}

impl Held<'_> {
    fn is(&self, assertion_id: &str) -> bool {
        self.assertion.assertion_id == assertion_id
    }

    // Peer-independent order within one source: valid time, record_order, then origin (ADR-004).
    fn age_key(&self) -> (i64, i64, &str, i64) {
        let event = self.event;
        (
            self.assertion.valid_from_us,
            event.record_order,
            &event.origin_id,
            event.origin_seq,
        )
    }
}

fn latest_per_source<'w>(live: &[Held<'w>]) -> Vec<Held<'w>> {
    let mut latest: BTreeMap<&str, Held<'w>> = BTreeMap::new();
    for &held in live {
        let slot = latest.entry(&held.event.record.source_id).or_insert(held);
        if held.age_key() > slot.age_key() {
            *slot = held;
        }
    }
    latest.into_values().collect()
}

fn value_axis(found: &[Held]) -> ValueAxis {
    let mut candidates = Vec::with_capacity(found.len());
    for held in found {
        let Some(content) = &held.event.content else {
            return ValueAxis::Redacted;
        };
        let unit = match &held.assertion.claim {
            Claim::Property { unit, .. } => unit.clone(),
            Claim::Relation { .. } => None,
        };
        candidates.push(Candidate {
            assertion_id: held.assertion.assertion_id.clone(),
            source_id: held.event.record.source_id.clone(),
            value: content["value"].clone(),
            unit,
            epistemic_kind: held.assertion.epistemic_kind,
        });
    }
    let distinct: HashSet<String> = candidates
        .iter()
        .map(|c| to_canonical(&json!([c.value, c.unit])))
        .collect();
    match (distinct.len(), candidates.pop()) {
        (_, None) => ValueAxis::Unknown,
        (1, Some(agreed)) => ValueAxis::Known {
            value: agreed.value,
            unit: agreed.unit,
        },
        (_, Some(last)) => {
            candidates.push(last);
            ValueAxis::Conflict { candidates }
        }
    }
}

fn edge(&(subject_id, predicate, object_id): &EdgeKey, events: &[&Event]) -> Edge {
    let assertions = || events.iter().filter_map(|event| event.assertion());
    let mut assertion_ids: Vec<_> = assertions().map(|a| a.assertion_id.clone()).collect();
    let strongest = assertions().map(|a| a.epistemic_kind).min();
    assertion_ids.sort();
    Edge {
        subject_id: subject_id.to_owned(),
        predicate: predicate.to_owned(),
        object_id: object_id.to_owned(),
        epistemic_kind: strongest.expect("an edge has at least one assertion"),
        assertion_ids,
    }
}
