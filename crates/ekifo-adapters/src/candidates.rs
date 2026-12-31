//! Builds ingest lines with IDs that come out the same on every run.

use ekifo_core::{Draft, RecordId, canonical};
use serde_json::{Value, json};

use crate::MapError;

const ASSERTION_DIGITS: usize = 32;

/// One revision of one record.
pub struct Revision {
    pub key: String,
    pub rev: i64,
    /// When the claim starts to hold. Also orders the source's revisions.
    pub from_us: i64,
}

pub struct Candidates {
    source_id: String,
    batch: Value,
    lines: String,
}

impl Candidates {
    /// Starts with the source's own registration, which a new world needs before anything else.
    pub fn new(source_id: &str, label: &str, batch: Value) -> Result<Self, MapError> {
        let mut candidates = Self {
            source_id: source_id.to_owned(),
            batch,
            lines: String::new(),
        };
        let registration = json!({
            "registered_source_id": source_id,
            "monitored": false,
            "heartbeat_timeout_us": null,
        });
        let first = Revision {
            key: "source".to_owned(),
            rev: 1,
            from_us: 0,
        };
        let content = json!({ "label": label });
        candidates.push("source.registered", first, registration, content)?;
        Ok(candidates)
    }

    /// The name must never change, because an entity has only one revision.
    pub fn entity(&mut self, entity_id: &str, kind: &str, name: &str) -> Result<(), MapError> {
        let created = Revision {
            key: format!("entity/{entity_id}"),
            rev: 1,
            from_us: 0,
        };
        let structure = json!({ "entity_id": entity_id, "kind": kind });
        self.push(
            "entity.created",
            created,
            structure,
            json!({ "name": name }),
        )
    }

    pub fn relation(
        &mut self,
        revision: Revision,
        [subject, predicate, object]: [&str; 3],
    ) -> Result<(), MapError> {
        let mut structure = self.assertion(&revision, "reported");
        structure["subject_id"] = subject.into();
        structure["predicate"] = predicate.into();
        structure["object_id"] = object.into();
        self.push("relation.added", revision, structure, json!({}))
    }

    /// Something the source says about an entity.
    pub fn component(
        &mut self,
        revision: Revision,
        entity_id: &str,
        property: &str,
        value: Value,
        unit: Option<&str>,
    ) -> Result<(), MapError> {
        let mut structure = self.assertion(&revision, "reported");
        structure["entity_id"] = entity_id.into();
        structure["property"] = property.into();
        structure["unit"] = unit.into();
        self.push(
            "component.set",
            revision,
            structure,
            json!({ "value": value }),
        )
    }

    /// Something the source measured.
    pub fn observation(
        &mut self,
        revision: Revision,
        entity_id: &str,
        property: &str,
        value: Value,
        unit: Option<&str>,
    ) -> Result<(), MapError> {
        let mut structure = self.assertion(&revision, "observed");
        structure["entity_id"] = entity_id.into();
        structure["property"] = property.into();
        structure["unit"] = unit.into();
        let content = json!({ "value": value });
        self.push("observation.recorded", revision, structure, content)
    }

    fn assertion(&self, revision: &Revision, epistemic_kind: &str) -> Value {
        let digest = digest(&[&self.source_id, &revision.key, &revision.rev.to_string()]);
        json!({
            "assertion_id": format!("as:{}", &digest[..ASSERTION_DIGITS]),
            "epistemic_kind": epistemic_kind,
            "quality": "unrated",
            "valid_from_us": revision.from_us,
            "derivation_inputs": [],
        })
    }

    fn push(
        &mut self,
        event_type: &str,
        revision: Revision,
        structure: Value,
        content: Value,
    ) -> Result<(), MapError> {
        let record = RecordId {
            source_id: self.source_id.clone(),
            record_key: revision.key.clone(),
            record_rev: revision.rev,
            record_part: 0,
        };
        let refused = |why: ekifo_core::Rejection| {
            let codes: Vec<_> = why.0.iter().map(|problem| problem.code).collect();
            format!("a mapped record breaks the contract: {}", codes.join(", "))
        };
        let draft = Draft::new(event_type, record, structure, content).map_err(refused)?;
        let mut line = json!({
            "schema": "ekifo.ingest.v0",
            "event_type": draft.event_type,
            "source_id": self.source_id,
            "record_key": revision.key,
            "record_rev": revision.rev,
            "record_part": 0,
            "record_order": revision.from_us,
            "content_hash": draft.content_hash,
            "batch": self.batch,
        });
        line["payload"] = json!({ "structure": draft.structure, "content": draft.content });
        Draft::from_ingest(line.clone()).map_err(refused)?;
        self.lines += &canonical::to_canonical(&line);
        self.lines.push('\n');
        Ok(())
    }

    pub fn finish(self) -> String {
        self.lines
    }
}

/// An entity ID in UUIDv7 form for something another tool names.
///
/// It is a digest, so that mapping again finds the same entity. Its embedded time means nothing (ADR-001).
pub fn entity_id(source_id: &str, kind: &str, external_id: &str) -> String {
    let hex = digest(&[source_id, kind, external_id]);
    let variant = match hex.as_bytes()[16] % 4 {
        0 => '8',
        1 => '9',
        2 => 'a',
        _ => 'b',
    };
    format!(
        "{}-{}-7{}-{variant}{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..32]
    )
}

fn digest(parts: &[&str]) -> String {
    let hash = canonical::sha256(json!(parts).to_string().as_bytes());
    hash.trim_start_matches("sha256:").to_owned()
}
