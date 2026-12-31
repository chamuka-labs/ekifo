//! Portable copies of a journal: a header line, then one canonical JSON event per line.
//!
//! The same journal always gives the same bytes. The database's own writer identity stays out of the
//! bundle, because a restored copy is a new writer and must not continue the old one's sequence.

use ekifo_core::{Event, VOCABULARY_VERSION, World, canonical};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};

const BUNDLE_SCHEMA: &str = "ekifo.bundle.v0";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    schema: String,
    vocabulary_version: String,
    world_name: String,
    event_count: usize,
    journal_hash: String,
}

pub struct Bundle {
    pub world_name: String,
    pub events: Vec<Event>,
}

fn journal_lines(world: &World) -> String {
    let lines = world.events().iter();
    lines.map(|event| event.to_line() + "\n").collect()
}

/// Digest of the whole journal, equal for equal journals.
pub fn journal_hash(world: &World) -> String {
    canonical::sha256(journal_lines(world).as_bytes())
}

pub fn write(world_name: &str, world: &World) -> String {
    let lines = journal_lines(world);
    let header = Header {
        schema: BUNDLE_SCHEMA.into(),
        vocabulary_version: VOCABULARY_VERSION.into(),
        world_name: world_name.into(),
        event_count: world.events().len(),
        journal_hash: canonical::sha256(lines.as_bytes()),
    };
    let header = serde_json::to_value(header).expect("a header is plain JSON");
    canonical::to_canonical(&header) + "\n" + &lines
}

pub fn read(text: &str) -> Result<Bundle> {
    let (first, lines) = text.split_once('\n').unwrap_or((text, ""));
    let header: Header = serde_json::from_str(first)
        .map_err(|error| unusable(format!("its header cannot be read ({error})")))?;
    if header.schema != BUNDLE_SCHEMA || header.vocabulary_version != VOCABULARY_VERSION {
        return Err(unusable(format!(
            "it uses {} with vocabulary {}",
            header.schema, header.vocabulary_version
        )));
    }
    if canonical::sha256(lines.as_bytes()) != header.journal_hash {
        return Err(unusable("its events do not match its digest".into()));
    }
    let events = parse_events(lines)?;
    if events.len() != header.event_count {
        return Err(unusable("its event count is wrong".into()));
    }
    Ok(Bundle {
        world_name: header.world_name,
        events,
    })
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
