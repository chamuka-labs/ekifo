//! The sync spike of ADR-008: a report on whether two worlds could exchange journals. It ships no feature.
//!
//! `cargo test -p ekifo-store --test sync_spike -- --nocapture` prints the report.
//! Findings are in `docs/sync-spike.md`.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use common::{START_US, Scratch, draft, entity, note, register, space};
use ekifo_core::{At, Claim, Draft, Event, Lens, Resolution, View, World, canonical::sha256};
use ekifo_store::{Store, parse_events};
use serde_json::{Value, json};

const SEGMENT_BYTES: usize = 64 * 1024;
const BUNDLE_BYTES: usize = 512 * 1024;
const SPACES: u32 = 4;
const SECOND_US: i64 = 1_000_000;
const MINUTE_US: i64 = 60 * SECOND_US;
/// When each peer's clock reads what it reads while accepting the other's events.
const ACCEPT_US: i64 = START_US + 10 * MINUTE_US;
const NOTE: &str = "space.note";
const LENSES: [Lens; 4] = [
    Lens::Current,
    Lens::Intended,
    Lens::Predicted,
    Lens::Simulated,
];

/// Three separate answers, because the first does not imply the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Report {
    bytes_arrived: bool,
    events_accepted: bool,
    state_converged: bool,
}

const ALL_HOLD: Report = Report {
    bytes_arrived: true,
    events_accepted: true,
    state_converged: true,
};

#[derive(Clone)]
struct Segment {
    bundle: usize,
    index: usize,
    /// Segments in the bundle.
    count: usize,
    bundle_hash: String,
    bytes: Vec<u8>,
}

/// One writer's events as bundles of whole lines, each cut into segments.
fn send(events: &[Event]) -> Vec<Segment> {
    let mut bundles = vec![String::new()];
    for event in events {
        let line = event.to_line() + "\n";
        assert!(line.len() <= BUNDLE_BYTES, "an event must fit in a bundle");
        if bundles.last().unwrap().len() + line.len() > BUNDLE_BYTES {
            bundles.push(String::new());
        }
        bundles.last_mut().unwrap().push_str(&line);
    }
    let cut = |(bundle, text): (usize, String)| {
        let chunks = text.as_bytes().chunks(SEGMENT_BYTES);
        let count = chunks.len();
        let hash = sha256(text.as_bytes());
        chunks
            .enumerate()
            .map(|(index, bytes)| Segment {
                bundle,
                index,
                count,
                bundle_hash: hash.clone(),
                bytes: bytes.to_vec(),
            })
            .collect::<Vec<_>>()
    };
    bundles.into_iter().enumerate().flat_map(cut).collect()
}

/// Puts segments together in any order and with repeats. `None` when bytes are missing or damaged.
fn reassemble(segments: &[Segment], bundles: usize) -> Option<String> {
    let parts: BTreeMap<_, _> = segments.iter().map(|s| ((s.bundle, s.index), s)).collect();
    let mut text = String::new();
    for bundle in 0..bundles {
        let first = parts.get(&(bundle, 0))?;
        let indexes = 0..first.count;
        let bytes: Option<Vec<&[u8]>> = indexes
            .map(|index| parts.get(&(bundle, index)).map(|s| s.bytes.as_slice()))
            .collect();
        let bytes = bytes?.concat();
        if sha256(&bytes) != first.bundle_hash {
            return None;
        }
        text += &String::from_utf8(bytes).ok()?;
    }
    Some(text)
}

/// The events a world's own writer recorded, which is the only stream it may send.
fn own_events(world: &World, origin_id: &str) -> Vec<Event> {
    let events = world.events().iter();
    events
        .filter(|e| e.origin_id == origin_id)
        .cloned()
        .collect()
}

fn newest_origin(world: &World) -> String {
    world.events().last().unwrap().origin_id.clone()
}

/// A replica holding `world` and then `incoming`, at this database's own positions and time.
fn accept(path: PathBuf, world: &World, incoming: Vec<Event>) -> ekifo_store::Result<Store> {
    let mut events = world.events().to_vec();
    for mut event in incoming {
        event.seq = events.len() as i64 + 1;
        event.ingested_us = ACCEPT_US;
        events.push(event);
    }
    Store::create_with(&path, "replica", events)
}

type State = BTreeMap<&'static str, Value>;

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
fn state(world: &World, at_us: i64) -> State {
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

fn differences(a: &State, b: &State) -> Vec<&'static str> {
    let parts = a.keys().copied();
    parts.filter(|part| a[part] != b[part]).collect()
}

/// Two worlds with the same first events, each about to become the single writer of its own stream.
struct Peers {
    scratch: Scratch,
    alpha: Store,
    beta: Store,
}

impl Peers {
    fn new(shared: &[Draft]) -> Self {
        let scratch = Scratch::new();
        let mut alpha = Store::create(&scratch.path("alpha.db"), "alpha").unwrap();
        let mut drafts = vec![
            register("src:registry"),
            register("src:a"),
            register("src:b"),
        ];
        drafts.extend((0..SPACES).map(space));
        drafts.extend(shared.iter().cloned());
        alpha.append(&drafts, START_US).unwrap();
        let events = alpha.world().events().to_vec();
        let beta = Store::create_with(&scratch.path("beta.db"), "beta", events).unwrap();
        Self {
            scratch,
            alpha,
            beta,
        }
    }

    /// Lets both write without hearing from each other.
    fn diverge(&mut self, alpha: &[Draft], beta: &[Draft]) {
        self.alpha.append(alpha, START_US + MINUTE_US).unwrap();
        self.beta.append(beta, START_US + MINUTE_US).unwrap();
    }

    /// Exchanges the two streams and reports. `transport` stands for whatever carries the segments.
    fn exchange(&self, case: &str, transport: impl Fn(Vec<Segment>) -> Vec<Segment>) -> Report {
        self.exchange_and_compare(case, transport).0
    }

    /// Also names the parts of the state that differ, so that a case cannot diverge for another reason.
    fn exchange_and_compare(
        &self,
        case: &str,
        transport: impl Fn(Vec<Segment>) -> Vec<Segment>,
    ) -> (Report, Vec<&'static str>) {
        let (alpha, beta) = (self.alpha.world(), self.beta.world());
        let shared = beta.events().iter().zip(alpha.events());
        let shared = shared.take_while(|(b, a)| b.event_id == a.event_id).count();
        let carry = |world: &World| {
            let mut events = own_events(world, &newest_origin(world));
            events.retain(|event| event.seq as usize > shared);
            let sent = send(&events);
            assert!(sent.iter().all(|s| s.bytes.len() <= SEGMENT_BYTES));
            let bundles = sent.last().unwrap().bundle + 1;
            let size: usize = sent.iter().map(|s| s.bytes.len()).sum();
            println!(
                "{case}: {} events, {size} bytes, {} segments, {bundles} bundles",
                events.len(),
                sent.len()
            );
            reassemble(&transport(sent), bundles)
        };
        let mut report = Report {
            bytes_arrived: false,
            events_accepted: false,
            state_converged: false,
        };
        let mut differing = Vec::new();
        if let (Some(from_alpha), Some(from_beta)) = (carry(alpha), carry(beta)) {
            report.bytes_arrived = true;
            let path = |name: &str| self.scratch.path(&format!("{case}-{name}.db"));
            let at_alpha = parse_events(&from_beta).and_then(|e| accept(path("alpha"), alpha, e));
            let at_beta = parse_events(&from_alpha).and_then(|e| accept(path("beta"), beta, e));
            if let (Ok(at_alpha), Ok(at_beta)) = (at_alpha, at_beta) {
                report.events_accepted = true;
                let now_us = ACCEPT_US + MINUTE_US;
                differing = differences(
                    &state(at_alpha.world(), now_us),
                    &state(at_beta.world(), now_us),
                );
                report.state_converged = differing.is_empty();
            }
        }
        println!("{case}: {report:?}, differing: {differing:?}");
        (report, differing)
    }
}

fn from_source(source_id: &str, mut draft: Draft) -> Draft {
    draft.record.source_id = source_id.into();
    draft
}

/// A note about space `n`, whose assertion ID is unique to `source`.
fn claim(source: &str, n: u32, rev: i64, value: &str) -> Draft {
    let mut structure = note(n, rev, value).structure;
    structure["assertion_id"] = assertion_id(source, n, rev).into();
    let key = format!("note/{n}");
    let draft = draft(
        "component.set",
        &key,
        rev,
        structure,
        json!({ "value": value }),
    );
    from_source(&format!("src:{source}"), draft)
}

fn assertion_id(source: &str, n: u32, rev: i64) -> String {
    format!("as:{source}-{n}-{rev}")
}

fn decide(source: &str, chosen: &str, superseded: &str) -> Draft {
    let structure = json!({
        "entity_id": entity(0),
        "property": NOTE,
        "chosen_assertion_id": chosen,
        "superseded_assertion_ids": [superseded],
    });
    let content = json!({ "reason": "Synthetic decision." });
    let draft = draft("conflict.resolved", "decision/0", 1, structure, content);
    from_source(&format!("src:{source}"), draft)
}

fn policy(source: &str, version: i64, ttl_us: i64) -> Draft {
    let structure = json!({
        "policy_id": "pol:spike",
        "policy_version": version,
        "clock_skew_us": MINUTE_US,
        "freshness_ttl": [{ "property": NOTE, "ttl_us": ttl_us }],
        "expected": [],
    });
    let content = json!({ "description": "Synthetic policy." });
    let draft = draft("policy.activated", "policy", version, structure, content);
    from_source(&format!("src:{source}"), draft)
}

/// Claims large enough to need more than one bundle.
fn bulk(source: &str) -> Vec<Draft> {
    const REVISIONS: i64 = 180;
    let text = "synthetic ".repeat(100);
    (0..SPACES)
        .flat_map(|n| (1..=REVISIONS).map(move |rev| (n, rev)))
        .map(|(n, rev)| claim(source, n, rev, &format!("{text}{source} {rev}")))
        .collect()
}

#[test]
fn independent_claims_converge_over_an_unordered_repeating_transport() {
    let mut peers = Peers::new(&[]);
    peers.diverge(&bulk("a"), &bulk("b"));
    let report = peers.exchange("independent", |mut segments| {
        assert!(segments.last().unwrap().bundle > 0, "needs several bundles");
        let repeated = segments[..3].to_vec();
        segments.reverse();
        segments.extend(repeated);
        segments
    });
    assert_eq!(report, ALL_HOLD);
}

#[test]
fn a_lost_or_damaged_segment_means_the_bytes_did_not_arrive() {
    let mut peers = Peers::new(&[]);
    peers.diverge(&bulk("a"), &bulk("b"));
    let nothing = Report {
        bytes_arrived: false,
        events_accepted: false,
        state_converged: false,
    };
    let lost = peers.exchange("lost", |mut segments| {
        segments.remove(1);
        segments
    });
    assert_eq!(lost, nothing);
    let damaged = peers.exchange("damaged", |mut segments| {
        segments[1].bytes[0] ^= 1;
        segments
    });
    assert_eq!(damaged, nothing);
}

/// The bytes are exactly what was sent, but the sender left out one of its events.
#[test]
fn a_gap_in_origin_seq_arrives_and_is_refused() {
    let mut peers = Peers::new(&[]);
    let notes = |source: &str| [1, 2, 3].map(|rev| claim(source, 0, rev, "text"));
    peers.diverge(&notes("a"), &notes("b"));
    let report = peers.exchange("gap", |segments| {
        let text = reassemble(&segments, 1).unwrap();
        let mut events = parse_events(&text).unwrap();
        events.remove(1);
        send(&events)
    });
    let arrived_only = Report {
        bytes_arrived: true,
        events_accepted: false,
        state_converged: false,
    };
    assert_eq!(report, arrived_only);
}

/// Everything is accepted on both sides and the worlds still answer differently.
///
/// These are open problems for a real sync feature. A case that starts to converge should fail here, so
/// that the findings in `docs/sync-spike.md` get updated.
#[test]
fn accepted_events_do_not_always_converge() {
    let accepted_only = Report {
        state_converged: false,
        ..ALL_HOLD
    };
    let expect = |peers: &Peers, case: &str, differing: &[&'static str]| {
        let found = peers.exchange_and_compare(case, |segments| segments);
        assert_eq!(found, (accepted_only, differing.to_vec()), "{case}");
    };
    let (a, b) = (assertion_id("a", 0, 1), assertion_id("b", 0, 1));
    let conflict = [claim("a", 0, 1, "left"), claim("b", 0, 1, "right")];
    let mut decisions = Peers::new(&conflict);
    decisions.diverge(&[decide("a", &a, &b)], &[decide("b", &b, &a)]);
    expect(&decisions, "decisions", &["value"]);

    let mut policies = Peers::new(&conflict);
    policies.diverge(
        &[policy("a", 1, SECOND_US)],
        &[policy("b", 2, 60 * MINUTE_US)],
    );
    expect(&policies, "policies", &["freshness"]);

    // Beyond the skew when its writer accepted it, and within it by the time the other side did.
    let mut early = claim("a", 0, 1, "early");
    early.structure["valid_from_us"] = (START_US + 5 * MINUTE_US).into();
    let content = early.content.clone();
    let early = Draft::new("component.set", early.record, early.structure, content).unwrap();
    let mut clamped = Peers::new(&[policy("registry", 1, MINUTE_US)]);
    clamped.diverge(&[early], &[claim("b", 1, 1, "other")]);
    expect(
        &clamped,
        "clock-skew",
        &["epistemic_kind", "freshness", "value"],
    );

    let watched = json!({
        "registered_source_id": "src:watched",
        "monitored": true,
        "heartbeat_timeout_us": 5 * MINUTE_US,
    });
    let label = json!({ "label": "Synthetic source" });
    let watched = draft("source.registered", "source/watched", 1, watched, label);
    let mut health = Peers::new(&[watched]);
    health.diverge(
        &[claim("watched", 0, 1, "on")],
        &[claim("b", 1, 1, "other")],
    );
    expect(&health, "source-health", &["source_health"]);
}
