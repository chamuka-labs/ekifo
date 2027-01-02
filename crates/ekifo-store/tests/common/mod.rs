//! Helpers shared by the store tests.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use ekifo_core::{At, Claim, Draft, Event, Lens, RecordId, Resolution, View, World};
use ekifo_store::{Error, Store};
use serde_json::{Value, json};
use tempfile::TempDir;

pub const REGISTRY: &str = "src:registry";
pub const START_US: i64 = 1_900_000_000_000_000;

pub fn fixture(world: &str, file: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    fs::read_to_string(root.join(world).join(file)).unwrap()
}

pub fn fixture_events(world: &str) -> Vec<Event> {
    ekifo_store::parse_events(&fixture(world, "events.ndjson")).unwrap()
}

pub struct Scratch {
    dir: TempDir,
}

impl Scratch {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self { dir }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn load(&self, world: &str) -> Store {
        let path = self.path(&format!("{world}.db"));
        Store::create_with(&path, world, fixture_events(world)).unwrap()
    }

    /// A world with one registered source and `spaces` physical spaces.
    pub fn with_spaces(&self, spaces: u32) -> Store {
        let mut store = Store::create(&self.path("spaces.db"), "spaces").unwrap();
        let mut drafts = vec![register(REGISTRY)];
        drafts.extend((0..spaces).map(space));
        store.append(&drafts, START_US).unwrap();
        store
    }
}

pub fn entity(n: u32) -> String {
    format!("00000000-0000-7000-8000-{n:012}")
}

pub fn draft(event_type: &str, key: &str, rev: i64, structure: Value, content: Value) -> Draft {
    let record = RecordId {
        source_id: REGISTRY.into(),
        record_key: key.into(),
        record_rev: rev,
        record_part: 0,
    };
    Draft::new(event_type, record, structure, content).unwrap()
}

pub fn register(source_id: &str) -> Draft {
    draft(
        "source.registered",
        &format!("source/{source_id}"),
        1,
        json!({ "registered_source_id": source_id, "monitored": false, "heartbeat_timeout_us": null }),
        json!({ "label": "Synthetic source" }),
    )
}

pub fn space(n: u32) -> Draft {
    draft(
        "entity.created",
        &format!("entity/{n}"),
        1,
        json!({ "entity_id": entity(n), "kind": "physical.space" }),
        json!({ "name": format!("Space {n}") }),
    )
}

/// `parent contains child` during `[from, to)`, as revision `rev` of `key`.
pub fn contains(
    (key, rev): (&str, i64),
    (parent, child): (u32, u32),
    (from, to): (i64, Option<i64>),
) -> Draft {
    let structure = json!({
        "assertion_id": format!("as:{key}-{rev}"),
        "subject_id": entity(parent),
        "predicate": "contains",
        "object_id": entity(child),
        "epistemic_kind": "reported",
        "quality": "good",
        "valid_from_us": START_US + from,
        "valid_to_us": to.map(|to| START_US + to),
        "derivation_inputs": [],
    });
    draft("relation.added", key, rev, structure, json!({}))
}

pub fn note(n: u32, rev: i64, value: &str) -> Draft {
    let structure = json!({
        "assertion_id": format!("as:note-{n}-{rev}"),
        "entity_id": entity(n),
        "property": "space.note",
        "unit": null,
        "epistemic_kind": "reported",
        "quality": "good",
        "valid_from_us": START_US + rev,
        "derivation_inputs": [],
    });
    let key = format!("note/{n}");
    draft(
        "component.set",
        &key,
        rev,
        structure,
        json!({ "value": value }),
    )
}

pub fn codes(error: &Error) -> Vec<&'static str> {
    let mut codes: Vec<_> = error.problems().iter().map(|p| p.code).collect();
    codes.sort_unstable();
    codes.dedup();
    codes
}

/// The database and its log as raw bytes.
pub fn raw_bytes(path: &Path) -> Vec<u8> {
    let mut bytes = fs::read(path).unwrap();
    for suffix in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{}{suffix}", path.display()));
        bytes.extend(fs::read(side).unwrap_or_default());
    }
    bytes
}

pub fn holds(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
}

const LENSES: [Lens; 4] = [
    Lens::Current,
    Lens::Intended,
    Lens::Predicted,
    Lens::Simulated,
];

pub type State = BTreeMap<&'static str, Value>;

fn subjects_of<'w>(view: &View<'w>) -> BTreeSet<(&'w str, &'w str)> {
    let claims = view.world().events().iter().filter_map(Event::assertion);
    claims
        .filter_map(|assertion| match &assertion.claim {
            Claim::Property {
                entity_id,
                property,
                ..
            } => Some((entity_id.as_str(), property.as_str())),
            Claim::Relation { .. } => None,
        })
        .collect()
}

/// Every answer and relation a world gives at one instant, without local positions.
pub fn state(world: &World, at_us: i64) -> State {
    let view = world.view(At {
        valid_at_us: at_us,
        known_at_seq: world.head(),
        evaluated_at_us: at_us,
    });
    let subjects = subjects_of(&view);
    let resolutions: Vec<_> = subjects
        .iter()
        .flat_map(|(entity_id, property)| {
            LENSES.map(|lens| view.resolve(entity_id, property, lens).resolution)
        })
        .collect();
    let part = |read: fn(&Resolution) -> Value| resolutions.iter().map(read).collect();
    let edges = LENSES.map(|lens| view.edges(lens).into_keys().collect::<Vec<_>>());
    BTreeMap::from([
        ("subjects", json!(subjects)),
        ("value", part(|r| json!(r.value))),
        ("freshness", part(|r| json!(r.freshness))),
        ("source_health", part(|r| json!(r.source_health))),
        ("epistemic_kind", part(|r| json!(r.epistemic_kind))),
        ("relations", json!(edges)),
    ])
}

pub fn differences(a: &State, b: &State) -> Vec<&'static str> {
    let parts = a.keys().copied();
    parts.filter(|part| a[part] != b[part]).collect()
}
