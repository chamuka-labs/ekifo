//! The bitemporal reducer: journal events in, assertion versions out (ADR-002, ADR-003, ADR-004).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::canonical::content_hash;
use crate::contract::Contract;
use crate::model::{Assertion, Body, Claim, ConflictResolution, Event, Policy, RecordId};
use crate::problem::{Problem, Rejection};

/// One row on both time axes. A later event closes it and opens another, it never edits it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// Index of the asserting event in [`World::events`].
    pub event: usize,
    pub valid_from_us: i64,
    /// Exclusive end after later revisions of the same record. `None` is open.
    pub valid_to_us: Option<i64>,
    /// Dated too far after its ingest time to count (ADR-003, clock skew clamp).
    pub clamped: bool,
    pub known_from: i64,
    pub known_to: Option<i64>,
}

impl Version {
    pub fn is_known_at(&self, seq: i64) -> bool {
        self.known_from <= seq && self.known_to.is_none_or(|end| seq < end)
    }

    pub fn is_valid_at(&self, instant_us: i64) -> bool {
        self.valid_from_us <= instant_us && self.valid_to_us.is_none_or(|end| instant_us < end)
    }
}

/// What applying one event changed, as indexes into [`World::versions`].
#[derive(Debug, Default)]
pub struct Delta {
    pub closed: Vec<usize>,
    pub opened: Vec<usize>,
    /// Index of the event whose content this one removed. `None` when it was already gone.
    pub redacted: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Entity {
    pub kind: String,
    /// Index of the event that created it.
    pub event: usize,
}

/// Everything a journal says, held in memory.
// The whole journal stays in memory. Load a snapshot and a tail once worlds outgrow RAM.
#[derive(Default)]
pub struct World {
    events: Vec<Event>,
    versions: Vec<Version>,
    entities: BTreeMap<String, Entity>,
    pub(crate) aliases: Vec<Alias>,
    pub(crate) by_property: HashMap<String, Vec<usize>>,
    pub(crate) relations: Vec<usize>,
    pub(crate) policies: Vec<usize>,
    pub(crate) resolutions: Vec<usize>,
    pub(crate) registrations: Vec<usize>,
    pub(crate) by_source: HashMap<String, Vec<usize>>,
    by_event_id: HashMap<String, usize>,
    by_record: HashMap<RecordId, usize>,
    assertions: HashMap<String, usize>,
    retracted: HashSet<usize>,
    /// Assertion events per record, in `record_rev` order.
    revisions: BTreeMap<RecordPart, Vec<usize>>,
    open: HashMap<usize, usize>,
    origin_heads: HashMap<String, i64>,
    canonical: HashMap<String, String>,
    unexplained: BTreeSet<usize>,
    is_partial: bool,
}

/// The earliest start among later revisions.
///
/// A clamped revision does not count for properties. It does for relations, so that the graph rules
/// cover the same intervals whether or not an edge is clamped.
#[derive(Clone, Copy, Default)]
struct Ends {
    of_relations: Option<i64>,
    of_properties: Option<i64>,
}

fn earliest(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    [a, b].into_iter().flatten().min()
}

/// A record without its revision: source, key and part.
type RecordPart = (String, String, i64);

pub(crate) struct Alias {
    pub seq: i64,
    pub entity_id: String,
    pub canonical_entity_id: String,
}

impl World {
    /// An empty world for a scoped copy, whose journal may skip positions of an origin.
    ///
    /// Everywhere else a skipped position means that an event was lost.
    pub fn partial() -> Self {
        Self {
            is_partial: true,
            ..Self::default()
        }
    }

    /// Whether this is a scoped copy that can lack entities its policies name.
    pub fn is_partial(&self) -> bool {
        self.is_partial
    }

    /// An empty world that accepts the same journals as this one.
    pub fn emptied(&self) -> Self {
        Self {
            is_partial: self.is_partial,
            ..Self::default()
        }
    }

    /// Rebuilds a world from a complete journal in `seq` order.
    pub fn replay(events: Vec<Event>) -> Result<Self, Rejection> {
        Self::default().replay_all(events)
    }

    /// Applies a whole journal in `seq` order to this empty world.
    pub fn replay_all(mut self, events: Vec<Event>) -> Result<Self, Rejection> {
        Self::check_redactions(&events)?;
        for event in events {
            self.apply(event)?;
        }
        self.check_complete()?;
        Ok(self)
    }

    /// Refuses a journal that records a redaction but still carries the content.
    pub fn check_redactions(events: &[Event]) -> Result<(), Rejection> {
        let targets: HashSet<&str> = events
            .iter()
            .filter_map(|event| match &event.body {
                Body::PayloadRedacted { target_event_id } => Some(target_event_id.as_str()),
                _ => None,
            })
            .collect();
        let problems = events
            .iter()
            .filter(|e| e.content.is_some() && targets.contains(e.event_id.as_str()))
            .map(|e| Problem::new("redaction_not_applied", format!("seq {}", e.seq)))
            .collect();
        Rejection::check(problems)
    }

    /// Refuses missing content that no `payload.redacted` event accounts for.
    pub fn check_complete(&self) -> Result<(), Rejection> {
        let problems = self
            .unexplained
            .iter()
            .map(|&i| {
                Problem::new(
                    "unexplained_redaction",
                    format!("seq {}", self.events[i].seq),
                )
            })
            .collect();
        Rejection::check(problems)
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    pub fn versions(&self) -> &[Version] {
        &self.versions
    }

    pub fn entities(&self) -> &BTreeMap<String, Entity> {
        &self.entities
    }

    /// The last journal position, or 0 for an empty world.
    pub fn head(&self) -> i64 {
        self.events.last().map_or(0, |event| event.seq)
    }

    pub fn last_ingested_us(&self) -> i64 {
        self.events.last().map_or(0, |event| event.ingested_us)
    }

    pub fn origin_head(&self, origin_id: &str) -> i64 {
        self.origin_heads.get(origin_id).copied().unwrap_or(0)
    }

    pub fn find_record(&self, record: &RecordId) -> Option<&Event> {
        self.by_record.get(record).map(|&i| &self.events[i])
    }

    /// The latest revision recorded for the same source, key and part as `record`.
    pub fn latest_revision(&self, record: &RecordId) -> Option<i64> {
        let last = *self.revisions.get(&record_part(record))?.last()?;
        Some(self.events[last].record.record_rev)
    }

    /// Assertions of one source that nothing has retracted, with their records.
    pub fn standing_assertions(&self, source_id: &str) -> impl Iterator<Item = (&RecordId, &str)> {
        let events = self.by_source.get(source_id).into_iter().flatten();
        events
            .filter(|index| !self.retracted.contains(index))
            .filter_map(|&index| {
                let event = &self.events[index];
                Some((&event.record, event.assertion()?.assertion_id.as_str()))
            })
    }

    pub fn is_retracted(&self, assertion_id: &str) -> bool {
        let index = self.assertions.get(assertion_id);
        index.is_some_and(|index| self.retracted.contains(index))
    }

    pub fn find_event(&self, event_id: &str) -> Option<&Event> {
        self.by_event_id.get(event_id).map(|&i| &self.events[i])
    }

    /// The entity `id` stands for once every known alias is followed.
    pub fn canonical_id<'a>(&'a self, id: &'a str) -> &'a str {
        follow(id, |id| self.canonical.get(id).map(String::as_str))
    }

    /// Checks one event against everything before it, then records it. A refused event changes nothing.
    ///
    /// Graph rules (cycles and spatial parents) belong to the write path, which runs them in SQL (ADR-003).
    pub fn apply(&mut self, event: Event) -> Result<Delta, Rejection> {
        self.check_envelope(&event)?;
        Rejection::check(self.reference_problems(&event))?;
        Ok(self.record(event))
    }

    fn check_envelope(&self, event: &Event) -> Result<(), Rejection> {
        let mut problems = Vec::new();
        let mut require = |ok: bool, code: &'static str| {
            if !ok {
                problems.push(Problem::new(code, format!("seq {}", event.seq)));
            }
        };
        if let Some(earlier) = self.find_record(&event.record) {
            // A conflicting record is refused at intake, before its claims are looked at.
            if earlier.content_hash != event.content_hash {
                return Err(record_conflict(event.seq, earlier));
            }
            require(false, "duplicate_record");
        }
        let source = &event.record.source_id;
        let registers_itself = matches!(&event.body,
            Body::SourceRegistered(s) if s.registered_source_id == *source);
        require(event.seq > self.head(), "seq_order");
        let next = self.origin_head(&event.origin_id) + 1;
        let skips = event.origin_seq > next;
        require(
            event.origin_seq == next || (self.is_partial && skips),
            "origin_seq_order",
        );
        require(
            event.ingested_us >= self.last_ingested_us(),
            "ingest_time_order",
        );
        require(
            !self.by_event_id.contains_key(&event.event_id),
            "duplicate_event_id",
        );
        require(
            registers_itself || self.is_registered(source),
            "unknown_source",
        );
        let digest_holds = event
            .content
            .as_ref()
            .is_none_or(|content| content_hash(&event.structure, content) == event.content_hash);
        require(digest_holds, "content_hash_mismatch");
        Rejection::check(problems)
    }

    fn is_registered(&self, source_id: &str) -> bool {
        self.registrations.iter().any(|&i| {
            matches!(&self.events[i].body,
                Body::SourceRegistered(s) if s.registered_source_id == source_id)
        })
    }

    fn reference_problems(&self, event: &Event) -> Vec<Problem> {
        match &event.body {
            Body::EntityCreated { entity_id, .. } if self.entities.contains_key(entity_id) => {
                vec![Problem::new("duplicate_entity", entity_id)]
            }
            Body::EntityAliased {
                entity_id,
                canonical_entity_id,
            } => self.alias_problems(entity_id, canonical_entity_id),
            Body::AssertionRetracted {
                target_assertion_id,
            } if !self.assertions.contains_key(target_assertion_id) => {
                vec![Problem::new("unknown_assertion", target_assertion_id)]
            }
            Body::PayloadRedacted { target_event_id }
                if !self.by_event_id.contains_key(target_event_id) =>
            {
                vec![Problem::new("unknown_event", target_event_id)]
            }
            Body::ConflictResolved(resolution) => self.resolution_problems(resolution),
            Body::Assertion(assertion) => self.assertion_problems(assertion),
            _ => Vec::new(),
        }
    }

    fn alias_problems(&self, entity_id: &str, canonical_id: &str) -> Vec<Problem> {
        let kind = |id: &str| self.entities.get(id).map(|entity| &entity.kind);
        let same_kind = kind(entity_id).is_some() && kind(entity_id) == kind(canonical_id);
        let already_aliased = self.canonical.contains_key(entity_id);
        let loops = self.canonical_id(canonical_id) == entity_id;
        if same_kind && !already_aliased && !loops {
            return Vec::new();
        }
        vec![Problem::new("invalid_alias", entity_id)]
    }

    fn resolution_problems(&self, resolution: &ConflictResolution) -> Vec<Problem> {
        let entity = self.canonical_id(&resolution.entity_id);
        let chosen = &resolution.chosen_assertion_id;
        let superseded = &resolution.superseded_assertion_ids;
        let concerns_property = |id: &String| {
            let claim = self.assertion(id).map(|assertion| &assertion.claim);
            matches!(claim, Some(Claim::Property { entity_id, property, .. })
                if *property == resolution.property && self.canonical_id(entity_id) == entity)
        };
        std::iter::once(chosen)
            .chain(superseded)
            .filter(|id| !concerns_property(id))
            .chain(superseded.iter().filter(|id| *id == chosen))
            .map(|id| Problem::new("invalid_resolution", id))
            .collect()
    }

    fn assertion(&self, id: &str) -> Option<&Assertion> {
        self.events[self.assertion_index(id)?].assertion()
    }

    /// Index of the event that made this assertion.
    pub(crate) fn assertion_index(&self, id: &str) -> Option<usize> {
        self.assertions.get(id).copied()
    }

    fn assertion_problems(&self, assertion: &Assertion) -> Vec<Problem> {
        let id = &assertion.assertion_id;
        let kind = assertion.epistemic_kind;
        let inputs = &assertion.derivation_inputs;
        let mut problems = Vec::new();
        if self.assertions.contains_key(id) {
            problems.push(Problem::new("duplicate_assertion_id", id));
        }
        if assertion
            .valid_to_us
            .is_some_and(|end| end <= assertion.valid_from_us)
        {
            problems.push(Problem::new("invalid_interval", id));
        }
        if kind == crate::EpistemicKind::Inferred && inputs.is_empty() {
            problems.push(Problem::new("missing_derivation_inputs", id));
        }
        if self.is_laundered(assertion) {
            problems.push(Problem::new("epistemic_laundering", id));
        }
        let unknown = inputs.iter().filter(|i| !self.assertions.contains_key(*i));
        problems.extend(unknown.map(|input| Problem::new("unknown_assertion", input)));
        problems.extend(self.claim_problems(&assertion.claim));
        problems
    }

    // A derived claim must not look better known than its inputs (ADR-002).
    fn is_laundered(&self, assertion: &Assertion) -> bool {
        let kind = assertion.epistemic_kind;
        let inputs = &assertion.derivation_inputs;
        let uses_forward = inputs
            .iter()
            .filter_map(|id| self.assertion(id))
            .any(|input| input.epistemic_kind.is_forward());
        !inputs.is_empty() && (kind.is_direct() || (uses_forward && !kind.is_forward()))
    }

    fn claim_problems(&self, claim: &Claim) -> Vec<Problem> {
        let unknown = |ids: &[&String]| -> Vec<Problem> {
            ids.iter()
                .filter(|id| !self.entities.contains_key(**id))
                .map(|id| Problem::new("unknown_entity", *id))
                .collect()
        };
        let (subject_id, predicate, object_id) = match claim {
            Claim::Property { entity_id, .. } => return unknown(&[entity_id]),
            Claim::Relation {
                subject_id,
                predicate,
                object_id,
            } => (subject_id, predicate, object_id),
        };
        let missing = unknown(&[subject_id, object_id]);
        if !missing.is_empty() {
            return missing;
        }
        let fits = Contract::v0()
            .vocabulary
            .predicate(predicate)
            .is_some_and(|rule| {
                rule.subject_kinds.contains(&self.entities[subject_id].kind)
                    && rule.object_kinds.contains(&self.entities[object_id].kind)
            });
        if fits {
            return Vec::new();
        }
        let message = format!("{subject_id} {predicate} {object_id}");
        vec![Problem::new("predicate_kind_mismatch", message)]
    }

    fn record(&mut self, event: Event) -> Delta {
        let index = self.events.len();
        let seq = event.seq;
        self.by_event_id.insert(event.event_id.clone(), index);
        self.by_record.insert(event.record.clone(), index);
        self.origin_heads
            .insert(event.origin_id.clone(), event.origin_seq);
        self.by_source
            .entry(event.record.source_id.clone())
            .or_default()
            .push(index);
        if event.content.is_none() {
            self.unexplained.insert(index);
        }
        let body = event.body.clone();
        let part = record_part(&event.record);
        self.events.push(event);
        match body {
            Body::EntityCreated { entity_id, kind } => {
                self.entities
                    .insert(entity_id, Entity { kind, event: index });
            }
            Body::EntityAliased {
                entity_id,
                canonical_entity_id,
            } => {
                self.canonical
                    .insert(entity_id.clone(), canonical_entity_id.clone());
                self.aliases.push(Alias {
                    seq,
                    entity_id,
                    canonical_entity_id,
                });
            }
            Body::Assertion(assertion) => {
                self.assertions.insert(assertion.assertion_id, index);
                self.add_revision(part, index);
                return self.revise_around(seq, index);
            }
            Body::AssertionRetracted {
                target_assertion_id,
            } => {
                let target = self.assertions[&target_assertion_id];
                self.retracted.insert(target);
                return self.revise_around(seq, target);
            }
            Body::ConflictResolved(_) => self.resolutions.push(index),
            Body::SourceRegistered(_) => self.registrations.push(index),
            Body::PolicyActivated(_) => {
                self.policies.push(index);
                return self.revise_everything(seq);
            }
            Body::PayloadRedacted { target_event_id } => {
                let target = self.by_event_id[&target_event_id];
                let erased = self.events[target].content.take().is_some();
                self.unexplained.remove(&target);
                return Delta {
                    redacted: erased.then_some(target),
                    ..Delta::default()
                };
            }
        }
        Delta::default()
    }

    fn add_revision(&mut self, part: RecordPart, index: usize) {
        let rev = self.events[index].record.record_rev;
        let group = self.revisions.entry(part).or_default();
        let position = group.partition_point(|&i| self.events[i].record.record_rev < rev);
        group.insert(position, index);
    }

    /// Updates the versions that adding or retracting `changed` can affect: its own and earlier revisions.
    fn revise_around(&mut self, seq: i64, changed: usize) -> Delta {
        let group = &self.revisions[&record_part(&self.events[changed].record)];
        let start = self.events[changed].assertion().map(|a| a.valid_from_us);
        let mut wanted = Vec::new();
        let mut ends = Ends::default();
        let mut ends_without_changed = Ends::default();
        let mut reached = false;
        for &event in group.iter().rev() {
            reached |= event == changed;
            // Everything from here on already ends at or before the place where `changed` begins.
            let settled = ends_without_changed.of_properties;
            if reached && event != changed && settled.is_some() && settled <= start {
                break;
            }
            if reached {
                wanted.push((event, self.current_version(event, seq, ends)));
            }
            ends = self.ends_before(event, ends);
            if event != changed {
                ends_without_changed = self.ends_before(event, ends_without_changed);
            }
        }
        self.revise(seq, wanted)
    }

    fn revise_everything(&mut self, seq: i64) -> Delta {
        let mut wanted = Vec::new();
        for group in self.revisions.values() {
            let mut ends = Ends::default();
            for &event in group.iter().rev() {
                wanted.push((event, self.current_version(event, seq, ends)));
                ends = self.ends_before(event, ends);
            }
        }
        self.revise(seq, wanted)
    }

    fn revise(&mut self, seq: i64, wanted: Vec<(usize, Option<Version>)>) -> Delta {
        let mut delta = Delta::default();
        for (event, wanted) in wanted {
            let open = self.open.get(&event).copied();
            let unchanged = match (&wanted, open.map(|i| &self.versions[i])) {
                (Some(new), Some(old)) => {
                    (new.valid_to_us, new.clamped) == (old.valid_to_us, old.clamped)
                }
                (None, None) => true,
                _ => false,
            };
            if unchanged {
                continue;
            }
            if let Some(old) = open {
                self.versions[old].known_to = Some(seq);
                self.open.remove(&event);
                delta.closed.push(old);
            }
            if let Some(new) = wanted {
                delta.opened.push(self.open_version(new));
            }
        }
        delta
    }

    fn open_version(&mut self, version: Version) -> usize {
        let index = self.versions.len();
        self.open.insert(version.event, index);
        let claim = self.events[version.event].assertion().map(|a| &a.claim);
        match claim {
            Some(Claim::Property { property, .. }) => {
                let property = property.clone();
                self.by_property.entry(property).or_default().push(index);
            }
            _ => self.relations.push(index),
        }
        self.versions.push(version);
        index
    }

    // A later revision of a record ends the earlier one where the later one begins (ADR-003).
    fn current_version(&self, event: usize, seq: i64, ends: Ends) -> Option<Version> {
        if self.retracted.contains(&event) {
            return None;
        }
        let assertion = self.events[event].assertion()?;
        let next_start = match assertion.claim {
            Claim::Relation { .. } => ends.of_relations,
            Claim::Property { .. } => ends.of_properties,
        };
        Some(Version {
            event,
            valid_from_us: assertion.valid_from_us,
            valid_to_us: earliest(assertion.valid_to_us, next_start),
            clamped: self.is_clamped(event),
            known_from: seq,
            known_to: None,
        })
    }

    /// Where revisions before `event` end, given where those after it make them end.
    fn ends_before(&self, event: usize, ends: Ends) -> Ends {
        if self.retracted.contains(&event) {
            return ends;
        }
        let start = self.events[event].assertion().map(|a| a.valid_from_us);
        Ends {
            of_relations: earliest(ends.of_relations, start),
            of_properties: if self.is_clamped(event) {
                ends.of_properties
            } else {
                earliest(ends.of_properties, start)
            },
        }
    }

    fn is_clamped(&self, event: usize) -> bool {
        let Some(policy) = self.policies.last().and_then(|&i| self.policy(i)) else {
            return false;
        };
        let event = &self.events[event];
        event.assertion().is_some_and(|assertion| {
            assertion.epistemic_kind.is_direct()
                && assertion.valid_from_us > event.ingested_us + policy.clock_skew_us
        })
    }

    pub(crate) fn policy(&self, event: usize) -> Option<&Policy> {
        match &self.events[event].body {
            Body::PolicyActivated(policy) => Some(policy),
            _ => None,
        }
    }

    /// The latest of `indexes` (ascending event indexes) known at `seq`.
    pub(crate) fn latest_known(&self, indexes: &[usize], seq: i64) -> Option<usize> {
        let known = indexes.partition_point(|&i| self.events[i].seq <= seq);
        known.checked_sub(1).map(|last| indexes[last])
    }
}

/// The error for a record that reuses an identity with different content (ADR-004).
pub fn record_conflict(seq: i64, earlier: &Event) -> Rejection {
    let record = &earlier.record;
    Rejection::one(
        "record_conflict",
        format!(
            "seq {seq}: {} {} revision {} part {} was recorded at seq {} with other content",
            record.source_id, record.record_key, record.record_rev, record.record_part, earlier.seq
        ),
    )
}

pub(crate) fn follow<'a>(id: &'a str, next: impl Fn(&'a str) -> Option<&'a str>) -> &'a str {
    let mut current = id;
    // Aliases cannot loop: `alias_problems` refuses the one that would close a loop.
    while let Some(target) = next(current) {
        current = target;
    }
    current
}

fn record_part(record: &RecordId) -> RecordPart {
    (
        record.source_id.clone(),
        record.record_key.clone(),
        record.record_part,
    )
}
