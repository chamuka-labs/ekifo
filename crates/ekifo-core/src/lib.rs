#![forbid(unsafe_code)]
//! Ekifo's pure engine. It turns journal events into a bitemporal world and answers questions about it.
//!
//! Nothing here touches a database, a clock or the file system. Callers pass in events and instants.

mod batch;
pub mod canonical;
mod contract;
mod coordinates;
pub mod guard;
mod inspect;
mod model;
mod problem;
mod report;
mod scenario;
mod spine;
mod view;
mod world;

pub use batch::{Batch, MAX_BATCH_BYTES, RESERVED_KEY_PREFIX, Refusal};
pub use contract::{Contract, Predicate, VOCABULARY_VERSION, Vocabulary};
pub use coordinates::{Asked, AskedRange};
pub use inspect::{InspectedAssertion, InspectedProperty, Inspection, inspect};
pub use model::{
    Assertion, Body, Claim, ConflictResolution, Draft, EpistemicKind, Event, Lens, Placement,
    Policy, RecordId, SourceRegistration, content_text,
};
pub use problem::{Problem, Rejection};
pub use report::{
    Diff, EntityChange, Evidence, RadarItem, RelationChange, Side, Signal, ValueChange,
    current_properties, diff, radar,
};
pub use scenario::{
    Anchors, Assumption, Cause, Energy, EnergyGap, EnergyLoad, JournalPosition, Outcome,
    SCENARIO_MODEL, Scenario, ScenarioSpec,
};
pub use spine::{Comparison, ComparisonRow, Finding, Link, Relation, Spine, compare, spine};
pub use view::{
    Answer, At, Candidate, Edge, EdgeKey, Freshness, Limits, Neighborhood, Node, Resolution,
    SourceHealth, ValueAxis, View,
};
pub use world::{Delta, Entity, Version, World, record_conflict};
