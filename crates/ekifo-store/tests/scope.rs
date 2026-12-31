//! Scoped export: what comes along, what is reported as missing, and what a restored copy believes.

mod common;

use std::collections::BTreeSet;

use common::{REGISTRY, START_US, Scratch, codes, contains, draft, entity, fixture_events, note};
use ekifo_core::{At, Body, Claim, Lens, World, canonical};
use ekifo_store::{Error, Manifest, Scope, Store};
use serde_json::{Value, json};

const WORLDS: [&str; 3] = ["golden-replay", "mini-lab", "small-farm"];
const ROOM: &str = "01ba60d3-3800-780b-804e-6841936d5cee";

fn scope(entities: &[&str], kinds: &[&str]) -> Scope {
    let set = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    Scope {
        entities: set(entities),
        kinds: set(kinds),
    }
}

fn event_ids(world: &World) -> BTreeSet<&str> {
    world.events().iter().map(|e| e.event_id.as_str()).collect()
}

/// Every version of every assertion in `world` that `copy` also holds, on both time axes.
fn versions(world: &World, copy: &World) -> Vec<String> {
    let shared = event_ids(copy);
    let mut versions: Vec<_> = world
        .versions()
        .iter()
        .map(|version| (&world.events()[version.event], version))
        .filter(|(event, _)| shared.contains(event.event_id.as_str()))
        .map(|(event, v)| {
            let valid = (v.valid_from_us, v.valid_to_us, v.clamped);
            format!(
                "{} {valid:?} {:?}",
                event.event_id,
                (v.known_from, v.known_to)
            )
        })
        .collect();
    versions.sort();
    versions
}

/// What `world` answers about the properties of `entity_id`, at every position of the original journal.
fn answers(
    world: &World,
    head: i64,
    entity_id: &str,
    properties: &BTreeSet<String>,
) -> Vec<String> {
    let mut answers = Vec::new();
    for known_at_seq in 1..=head {
        let view = world.view(At {
            valid_at_us: START_US + 2_500_000_000,
            known_at_seq,
            evaluated_at_us: START_US + 2_500_000_000,
        });
        for property in properties {
            let value = view.resolve(entity_id, property, Lens::Current).resolution;
            answers.push(format!("{known_at_seq} {property} {:?}", value.value));
        }
    }
    answers
}

fn properties(world: &World) -> BTreeSet<String> {
    let claims = world.events().iter().filter_map(|e| e.assertion());
    claims
        .filter_map(|assertion| match &assertion.claim {
            Claim::Property { property, .. } => Some(property.clone()),
            Claim::Relation { .. } => None,
        })
        .collect()
}

/// Exports `scope`, restores it, reopens it from disk and checks it against the original.
fn assert_faithful(scratch: &Scratch, original: &mut Store, scope: &Scope, id: usize) {
    let bundle = original.export_scoped(scope).unwrap();
    assert_eq!(original.export_scoped(scope).unwrap(), bundle);
    let path = scratch.path(&format!("copy-{id}.db"));
    drop(Store::import(&path, &bundle).unwrap());
    let mut copy = Store::open(&path).unwrap();
    assert!(!copy.replay().unwrap().repaired);
    assert_eq!(copy.export().unwrap(), bundle);

    let (whole, part) = (original.world(), copy.world());
    for event in part.events() {
        let source = whole.find_event(&event.event_id).unwrap();
        assert_eq!(event.to_line(), source.to_line());
    }
    assert_eq!(versions(whole, part), versions(part, part), "{scope:?}");
    let named = scope.entities.iter();
    let of_kind = whole.entities().iter();
    let of_kind = of_kind.filter(|(_, entity)| scope.kinds.contains(&entity.kind));
    let properties = properties(whole);
    for entity_id in named.chain(of_kind.map(|(id, _)| id)) {
        assert_eq!(
            answers(whole, whole.head(), entity_id, &properties),
            answers(part, whole.head(), entity_id, &properties),
            "{entity_id}"
        );
    }

    let manifest = Manifest::of(&bundle).unwrap();
    let missing: Vec<_> = whole
        .events()
        .iter()
        .filter(|event| part.find_event(&event.event_id).is_none())
        .collect();
    let artifacts = missing.iter().filter(
        |event| matches!(&event.body, Body::EntityCreated { kind, .. } if kind == "artifact.record"),
    );
    let secrets = missing.iter().filter(|event| event.content.is_none());
    let redacted = part.events().iter().filter(|e| e.content.is_none());
    assert_eq!(manifest.omitted.scope.as_ref(), Some(scope));
    assert_eq!(manifest.event_count, part.events().len());
    assert_eq!(manifest.omitted.excluded_events, missing.len());
    assert_eq!(manifest.omitted.excluded_artifacts, artifacts.count());
    assert_eq!(manifest.omitted.excluded_secrets, secrets.count());
    assert_eq!(manifest.redacted_secrets, redacted.count());
}

#[test]
fn every_scope_restores_with_the_same_history_and_answers() {
    for name in WORLDS {
        let scratch = Scratch::new();
        let mut original = scratch.load(name);
        let entities = original.world().entities();
        let kinds: BTreeSet<_> = entities.values().map(|e| e.kind.clone()).collect();
        let by_entity = entities.keys().map(|id| scope(&[id], &[]));
        let by_kind = kinds.iter().map(|kind| scope(&[], &[kind]));
        let scopes: Vec<_> = by_entity.chain(by_kind).collect();
        for (id, scope) in scopes.iter().enumerate() {
            assert_faithful(&scratch, &mut original, scope, id);
        }
    }
}

#[test]
fn a_full_export_reports_nothing_missing() {
    let scratch = Scratch::new();
    let mut store = scratch.load("golden-replay");
    let bundle = store.export().unwrap();
    assert_eq!(store.export_scoped(&Scope::default()).unwrap(), bundle);
    let manifest: Value = serde_json::from_str(bundle.lines().next().unwrap()).unwrap();
    assert_eq!(manifest["scope"], Value::Null);
    assert_eq!(manifest["excluded_events"], 0);
    assert_eq!(manifest["excluded_artifacts"], 0);
    assert_eq!(manifest["excluded_secrets"], 0);
    assert_eq!(manifest["redacted_secrets"], 1);
    assert_eq!(manifest["event_count"], 42);
}

#[test]
fn a_manifest_reports_excluded_artifacts_and_secrets() {
    let scratch = Scratch::new();
    let operator = "01ba60d3-3800-712c-8ec6-24601c86f96e";
    let bundle = scratch
        .load("mini-lab")
        .export_scoped(&scope(&[operator], &[]));
    let manifest = Manifest::of(&bundle.unwrap()).unwrap();
    assert_eq!(manifest.omitted.excluded_artifacts, 1);
    assert_eq!(manifest.event_count + manifest.omitted.excluded_events, 45);

    let mut golden = scratch.load("golden-replay");
    let tasks = golden.export_scoped(&scope(&[], &["intent.item"])).unwrap();
    let tasks = Manifest::of(&tasks).unwrap();
    assert_eq!(
        (tasks.omitted.excluded_secrets, tasks.redacted_secrets),
        (1, 0)
    );
    let room = golden.export_scoped(&scope(&[ROOM], &[])).unwrap();
    let room = Manifest::of(&room).unwrap();
    assert_eq!(
        (room.omitted.excluded_secrets, room.redacted_secrets),
        (0, 1)
    );
}

/// Without the later revision, the copy would still place the child in its old parent.
#[test]
fn a_move_out_of_scope_still_ends_the_earlier_relation() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(4);
    let history = [
        contains(("a", 1), (0, 1), (0, None)),
        contains(("a", 2), (2, 1), (100, None)),
        note(3, 1, "unrelated"),
    ];
    store.append(&history, START_US).unwrap();
    let bundle = store.export_scoped(&scope(&[&entity(0)], &[])).unwrap();
    assert!(!bundle.contains("unrelated"));
    let copy = Store::import(&scratch.path("copy.db"), &bundle).unwrap();
    let view = copy.world().view(At {
        valid_at_us: START_US + 200,
        known_at_seq: copy.world().head(),
        evaluated_at_us: START_US + 200,
    });
    let parents: Vec<_> = view.edges(Lens::Current).into_keys().map(|e| e.0).collect();
    assert_eq!(parents, [entity(2)]);
}

#[test]
fn a_redaction_never_leaves_its_target_behind() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(2);
    let receipt = store
        .append(&[note(0, 1, "sentinel")], START_US)
        .unwrap()
        .remove(0);
    let scope = scope(&[&entity(0)], &[]);
    assert!(store.export_scoped(&scope).unwrap().contains("sentinel"));
    store
        .redact(&receipt.event_id, REGISTRY, "Erasure.", START_US)
        .unwrap();
    let bundle = store.export_scoped(&scope).unwrap();
    assert!(!bundle.contains("sentinel"));
    assert_eq!(Manifest::of(&bundle).unwrap().redacted_secrets, 1);
    Store::import(&scratch.path("copy.db"), &bundle).unwrap();
}

#[test]
fn a_scoped_copy_stays_usable_and_keeps_its_exclusions() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(3);
    store
        .append(&[note(2, 1, "other"), note(0, 1, "kept")], START_US)
        .unwrap();
    let bundle = store.export_scoped(&scope(&[&entity(0)], &[])).unwrap();
    let path = scratch.path("copy.db");
    let mut copy = Store::import(&path, &bundle).unwrap();

    // A refused write rebuilds the state in memory, which has to accept the gaps again.
    let error = copy.append(&[note(2, 1, "other")], START_US).unwrap_err();
    assert_eq!(codes(&error), ["unknown_entity"]);
    copy.append(&[common::space(7), note(0, 2, "new")], START_US)
        .unwrap();
    let exclusions = |bundle: &str| Manifest::of(bundle).unwrap().omitted;
    let again = Store::open(&path).unwrap().export().unwrap();
    assert_eq!(exclusions(&again), exclusions(&bundle));
    Store::import(&scratch.path("second.db"), &again).unwrap();

    let nested = copy.export_scoped(&scope(&[&entity(0)], &[]));
    assert!(matches!(nested, Err(Error::Unusable(_))));
}

#[test]
fn unknown_names_are_refused() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(1);
    let error = store
        .export_scoped(&scope(&[&entity(9)], &["physical.spaces"]))
        .unwrap_err();
    assert_eq!(codes(&error), ["unknown_entity", "unknown_kind"]);
}

/// Changes manifest fields and signs the result again, as a careless tool would.
fn resigned(bundle: &str, changes: Value) -> String {
    let (first, lines) = bundle.split_once('\n').unwrap();
    let mut manifest: Value = serde_json::from_str(first).unwrap();
    let fields = manifest.as_object_mut().unwrap();
    fields.extend(changes.as_object().unwrap().clone());
    fields.remove("manifest_hash");
    let hash = canonical::sha256(canonical::to_canonical(&manifest).as_bytes());
    manifest["manifest_hash"] = hash.into();
    canonical::to_canonical(&manifest) + "\n" + lines
}

#[test]
fn a_manifest_that_does_not_fit_is_refused() {
    let scratch = Scratch::new();
    let mut store = scratch.load("golden-replay");
    let bundle = store.export_scoped(&scope(&[ROOM], &[])).unwrap();
    let path = scratch.path("copy.db");
    let excluded = Manifest::of(&bundle).unwrap().omitted.excluded_events;
    let field = format!("\"excluded_events\":{excluded}");
    let edited = bundle.replace(&field, "\"excluded_events\":1");
    assert_ne!(edited, bundle);
    let nowhere = json!({ "entities": [entity(9)], "kinds": [] });
    let damaged = [
        edited,
        resigned(&bundle, json!({ "redacted_secrets": 0 })),
        resigned(&bundle, json!({ "scope": null })),
        resigned(&bundle, json!({ "scope": { "entities": [], "kinds": [] } })),
        resigned(&bundle, json!({ "scope": nowhere })),
        resigned(&bundle, json!({ "excluded_artifacts": excluded + 1 })),
        resigned(&bundle, json!({ "unexpected": 1 })),
    ];
    for (index, damaged) in damaged.iter().enumerate() {
        assert!(Store::import(&path, damaged).is_err(), "case {index}");
        assert!(!path.exists());
    }
    // The helper itself is sound: signing without a change gives the same bundle.
    assert_eq!(resigned(&bundle, json!({})), bundle);
}

#[test]
fn a_bundle_cannot_hide_a_gap_by_claiming_to_be_complete() {
    let scratch = Scratch::new();
    let mut events = fixture_events("mini-lab");
    events.remove(40);
    let path = scratch.path("gap.db");
    let error = Store::create_with(&path, "gap", events).err().unwrap();
    assert_eq!(codes(&error), ["origin_seq_order"]);

    let mut store = scratch.load("golden-replay");
    let bundle = store.export_scoped(&scope(&[ROOM], &[])).unwrap();
    let none = json!({
        "scope": null, "excluded_events": 0, "excluded_artifacts": 0, "excluded_secrets": 0
    });
    let error = Store::import(&path, &resigned(&bundle, none))
        .err()
        .unwrap();
    assert_eq!(codes(&error), ["origin_seq_order"]);
}

/// A claim derived from another entity needs that input, but not the rest about that entity.
#[test]
fn derivation_inputs_come_along() {
    let scratch = Scratch::new();
    let mut store = scratch.with_spaces(2);
    let mut derived = note(0, 1, "derived").structure;
    derived["epistemic_kind"] = "inferred".into();
    derived["derivation_inputs"] = json!(["as:note-1-1"]);
    derived["derivation_rule"] = "rule:test".into();
    let derived = draft(
        "component.set",
        "derived",
        1,
        derived,
        json!({ "value": 1 }),
    );
    let mut other = note(1, 1, "beside the point").structure;
    other["assertion_id"] = "as:other".into();
    other["property"] = "space.other".into();
    let other = draft("component.set", "other", 1, other, json!({ "value": 2 }));
    store
        .append(&[note(1, 1, "input"), other, derived], START_US)
        .unwrap();
    let bundle = store.export_scoped(&scope(&[&entity(0)], &[])).unwrap();
    assert!(bundle.contains("as:note-1-1") && !bundle.contains("as:other"));
    Store::import(&scratch.path("copy.db"), &bundle).unwrap();
}
