//! Portable copies of a journal: a manifest line, then one canonical JSON event per line.
//!
//! The same journal and scope always give the same bytes. The database's own writer identity stays out
//! of the bundle, because a restored copy is a new writer and must not continue the old one's sequence.

use ekifo_core::guard::{holds_secret, looks_secret};
use ekifo_core::{Event, Refusal, VOCABULARY_VERSION, World, canonical};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::scope::Omitted;

const BUNDLE_SCHEMA: &str = "ekifo.bundle.v0";

/// The first line of a bundle: what it holds and what was left out of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: String,
    pub vocabulary_version: String,
    pub world_name: String,
    pub event_count: usize,
    pub journal_hash: String,
    #[serde(flatten)]
    pub omitted: Omitted,
    /// Events in the bundle whose content was redacted.
    pub redacted_secrets: usize,
    /// Digest of this manifest without this field. The events are covered through `journal_hash`.
    pub manifest_hash: String,
}

impl Manifest {
    /// Reads and checks the manifest of a bundle. The events are only checked on import.
    pub fn of(bundle: &str) -> Result<Self> {
        let first = bundle.split_once('\n').map_or(bundle, |(first, _)| first);
        let manifest: Self = serde_json::from_str(first)
            .map_err(|error| unusable(format!("its header cannot be read ({error})")))?;
        if manifest.schema != BUNDLE_SCHEMA || manifest.vocabulary_version != VOCABULARY_VERSION {
            return Err(unusable(format!(
                "it uses {} with vocabulary {}",
                manifest.schema, manifest.vocabulary_version
            )));
        }
        // Comparing the text also refuses unknown and missing fields.
        if manifest.digest() != manifest.manifest_hash || manifest.to_line() != first {
            return Err(unusable("its header does not match its digest".into()));
        }
        if !manifest.omitted.is_plausible() {
            return Err(unusable("its exclusions contradict its scope".into()));
        }
        Ok(manifest)
    }

    fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("a manifest is plain JSON")
    }

    fn to_line(&self) -> String {
        canonical::to_canonical(&self.to_json())
    }

    fn digest(&self) -> String {
        let mut json = self.to_json();
        let fields = json.as_object_mut().expect("a manifest is an object");
        fields.remove("manifest_hash");
        canonical::sha256(canonical::to_canonical(&json).as_bytes())
    }
}

pub struct Bundle {
    pub world_name: String,
    pub events: Vec<Event>,
    pub omitted: Omitted,
}

fn journal_lines<'e>(events: impl IntoIterator<Item = &'e Event>) -> String {
    let lines = events.into_iter();
    lines.map(|event| event.to_line() + "\n").collect()
}

fn count_redacted<'e>(events: impl IntoIterator<Item = &'e Event>) -> usize {
    let events = events.into_iter();
    events.filter(|event| event.content.is_none()).count()
}

/// Digest of the whole journal, equal for equal journals.
pub fn journal_hash(world: &World) -> String {
    canonical::sha256(journal_lines(world.events()).as_bytes())
}

pub fn write(world_name: &str, events: &[&Event], omitted: Omitted) -> String {
    let lines = journal_lines(events.iter().copied());
    let mut manifest = Manifest {
        schema: BUNDLE_SCHEMA.into(),
        vocabulary_version: VOCABULARY_VERSION.into(),
        world_name: world_name.into(),
        event_count: events.len(),
        journal_hash: canonical::sha256(lines.as_bytes()),
        omitted,
        redacted_secrets: count_redacted(events.iter().copied()),
        manifest_hash: String::new(),
    };
    manifest.manifest_hash = manifest.digest();
    manifest.to_line() + "\n" + &lines
}

pub fn read(text: &str) -> Result<Bundle> {
    // Before anything parses a line, because a parser's message can quote it.
    refuse_secrets(text)?;
    let manifest = Manifest::of(text)?;
    let lines = text.split_once('\n').map_or("", |(_, lines)| lines);
    if canonical::sha256(lines.as_bytes()) != manifest.journal_hash {
        return Err(unusable("its events do not match its digest".into()));
    }
    let events = parse_events(lines)?;
    if events.len() != manifest.event_count {
        return Err(unusable("its event count is wrong".into()));
    }
    if count_redacted(&events) != manifest.redacted_secrets {
        return Err(unusable("its count of redacted secrets is wrong".into()));
    }
    Ok(Bundle {
        world_name: manifest.world_name,
        events,
        omitted: manifest.omitted,
    })
}

/// Refuses text with something shaped like a credential, and says only where it is (GEN-12).
fn refuse_secrets(text: &str) -> Result<()> {
    let holds = |line: &str| {
        looks_secret(line)
            || serde_json::from_str(line).is_ok_and(|json: Value| holds_secret(&json))
    };
    match text.lines().position(holds) {
        Some(index) => Err(Error::Refused(Refusal {
            line: Some(index + 1),
            codes: vec!["secret_pattern"],
        })),
        None => Ok(()),
    }
}

/// Reads journal events, one JSON object per line.
pub fn parse_events(lines: &str) -> Result<Vec<Event>> {
    lines
        .lines()
        .enumerate()
        .map(|(index, line)| {
            let json: Value = serde_json::from_str(line)
                .map_err(|error| unusable(format!("event {} is not JSON ({error})", index + 1)))?;
            Ok(Event::from_json(json)?)
        })
        .collect()
}

fn unusable(reason: String) -> Error {
    Error::Unusable(format!("the bundle cannot be used: {reason}"))
}
