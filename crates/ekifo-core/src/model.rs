//! Journal events and ingest records (ADR-004).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::canonical::{content_hash, normalize, to_canonical};
use crate::contract::Contract;
use crate::problem::Rejection;

/// How a claim is known, strongest first (ADR-002).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpistemicKind {
    Observed,
    Reported,
    Inferred,
    Predicted,
    Intended,
    Simulated,
}

impl EpistemicKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Reported => "reported",
            Self::Inferred => "inferred",
            Self::Predicted => "predicted",
            Self::Intended => "intended",
            Self::Simulated => "simulated",
        }
    }

    /// Seen or said, rather than worked out.
    pub fn is_direct(self) -> bool {
        matches!(self, Self::Observed | Self::Reported)
    }

    /// Never evidence about the current state.
    pub fn is_forward(self) -> bool {
        matches!(self, Self::Predicted | Self::Intended | Self::Simulated)
    }
}

/// Which kinds of claim a query admits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lens {
    #[default]
    Current,
    Intended,
    Predicted,
    Simulated,
}

impl Lens {
    pub fn of(kind: EpistemicKind) -> Self {
        match kind {
            EpistemicKind::Intended => Self::Intended,
            EpistemicKind::Predicted => Self::Predicted,
            EpistemicKind::Simulated => Self::Simulated,
            _ => Self::Current,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Intended => "intended",
            Self::Predicted => "predicted",
            Self::Simulated => "simulated",
        }
    }
}

/// What a source calls this record. The key for idempotency.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RecordId {
    pub source_id: String,
    pub record_key: String,
    pub record_rev: i64,
    pub record_part: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Assertion {
    pub assertion_id: String,
    pub epistemic_kind: EpistemicKind,
    pub quality: String,
    pub valid_from_us: i64,
    pub valid_to_us: Option<i64>,
    pub derivation_inputs: Vec<String>,
    pub derivation_rule: Option<String>,
    #[serde(flatten)]
    pub claim: Claim,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Claim {
    Relation {
        subject_id: String,
        predicate: String,
        object_id: String,
    },
    Property {
        entity_id: String,
        property: String,
        unit: Option<String>,
    },
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConflictResolution {
    pub entity_id: String,
    pub property: String,
    pub chosen_assertion_id: String,
    pub superseded_assertion_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SourceRegistration {
    pub registered_source_id: String,
    pub monitored: bool,
    pub heartbeat_timeout_us: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Policy {
    pub policy_id: String,
    pub policy_version: i64,
    pub clock_skew_us: i64,
    pub freshness_ttl: Vec<FreshnessRule>,
    pub expected: Vec<ExpectedProperty>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FreshnessRule {
    pub property: String,
    pub ttl_us: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ExpectedProperty {
    pub entity_id: String,
    pub property: String,
}

/// The typed view of an event's `structure`.
#[derive(Debug, Clone)]
pub enum Body {
    EntityCreated {
        entity_id: String,
        kind: String,
    },
    EntityAliased {
        entity_id: String,
        canonical_entity_id: String,
    },
    Assertion(Assertion),
    AssertionRetracted {
        target_assertion_id: String,
    },
    ConflictResolved(ConflictResolution),
    SourceRegistered(SourceRegistration),
    PolicyActivated(Policy),
    PayloadRedacted {
        target_event_id: String,
    },
}

/// One journal event. `structure` and `content` keep the recorded JSON, which is what the digest covers.
#[derive(Debug, Clone)]
pub struct Event {
    pub seq: i64,
    pub origin_id: String,
    pub origin_seq: i64,
    pub event_id: String,
    pub ingested_us: i64,
    pub event_type: String,
    pub record: RecordId,
    pub record_order: i64,
    pub content_hash: String,
    pub structure: Value,
    /// `None` once redacted.
    pub content: Option<Value>,
    pub body: Body,
}

impl Event {
    /// Checks a journal event against the v0 contract and reads it.
    pub fn from_json(value: Value) -> Result<Self, Rejection> {
        let mut value = normalize(value).map_err(schema_violation)?;
        Contract::v0().check_journal_event(&value)?;
        let structure = value["payload"]["structure"].take();
        let content = value["payload"]["content"].take();
        let envelope: Envelope = read(value)?;
        let body = read_body(&envelope.event_type, &structure)?;
        Ok(Self {
            seq: envelope.seq,
            origin_id: envelope.origin_id,
            origin_seq: envelope.origin_seq,
            event_id: envelope.event_id,
            ingested_us: envelope.ingested_us,
            event_type: envelope.event_type,
            record: RecordId {
                source_id: envelope.source_id,
                record_key: envelope.record_key,
                record_rev: envelope.record_rev,
                record_part: envelope.record_part,
            },
            record_order: envelope.record_order,
            content_hash: envelope.content_hash,
            structure,
            content: (!content.is_null()).then_some(content),
            body,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "seq": self.seq,
            "origin_id": self.origin_id,
            "origin_seq": self.origin_seq,
            "event_id": self.event_id,
            "ingested_us": self.ingested_us,
            "event_type": self.event_type,
            "source_id": self.record.source_id,
            "record_key": self.record.record_key,
            "record_rev": self.record.record_rev,
            "record_part": self.record.record_part,
            "record_order": self.record_order,
            "content_hash": self.content_hash,
            "payload": { "structure": self.structure, "content": self.content },
        })
    }

    /// The event as one canonical JSON line, without the newline.
    pub fn to_line(&self) -> String {
        to_canonical(&self.to_json())
    }

    pub fn assertion(&self) -> Option<&Assertion> {
        match &self.body {
            Body::Assertion(assertion) => Some(assertion),
            _ => None,
        }
    }
}

/// An event that has not been given a place in a journal yet.
#[derive(Debug, Clone)]
pub struct Draft {
    pub event_type: String,
    pub record: RecordId,
    pub record_order: i64,
    pub content_hash: String,
    pub structure: Value,
    pub content: Value,
}

/// The place and identity a journal gives a draft.
#[derive(Debug, Clone)]
pub struct Placement {
    pub seq: i64,
    pub origin_id: String,
    pub origin_seq: i64,
    pub event_id: String,
    pub ingested_us: i64,
}

impl Draft {
    /// Builds a draft inside the engine. The journal contract is checked when it is placed.
    pub fn new(
        event_type: &str,
        record: RecordId,
        structure: Value,
        content: Value,
    ) -> Result<Self, Rejection> {
        let structure = normalize(structure).map_err(schema_violation)?;
        let content = normalize(content).map_err(schema_violation)?;
        Ok(Self {
            event_type: event_type.to_owned(),
            record,
            record_order: 0,
            content_hash: content_hash(&structure, &content),
            structure,
            content,
        })
    }

    /// Reads one `ekifo.ingest.v0` record. Input aliases are rewritten before the digest is checked.
    pub fn from_ingest(record: Value) -> Result<Self, Rejection> {
        let mut record = normalize(record).map_err(schema_violation)?;
        let contract = Contract::v0();
        contract.check_ingest_record(&record)?;
        let mut structure = record["payload"]["structure"].take();
        let content = record["payload"]["content"].take();
        if let Some(fields) = structure.as_object_mut() {
            contract.vocabulary.rewrite_alias(fields);
        }
        let header: IngestHeader = read(record)?;
        let expected = content_hash(&structure, &content);
        if header.content_hash != expected {
            return Err(Rejection::one(
                "content_hash_mismatch",
                format!("expected {expected}"),
            ));
        }
        Ok(Self {
            event_type: header.event_type,
            record: RecordId {
                source_id: header.source_id,
                record_key: header.record_key,
                record_rev: header.record_rev,
                record_part: header.record_part,
            },
            record_order: header.record_order,
            content_hash: expected,
            structure,
            content,
        })
    }

    pub fn place(&self, placement: Placement) -> Result<Event, Rejection> {
        Event::from_json(json!({
            "seq": placement.seq,
            "origin_id": placement.origin_id,
            "origin_seq": placement.origin_seq,
            "event_id": placement.event_id,
            "ingested_us": placement.ingested_us,
            "event_type": self.event_type,
            "source_id": self.record.source_id,
            "record_key": self.record.record_key,
            "record_rev": self.record.record_rev,
            "record_part": self.record.record_part,
            "record_order": self.record_order,
            "content_hash": self.content_hash,
            "payload": { "structure": self.structure, "content": self.content },
        }))
    }
}

#[derive(Deserialize)]
struct Envelope {
    seq: i64,
    origin_id: String,
    origin_seq: i64,
    event_id: String,
    ingested_us: i64,
    event_type: String,
    source_id: String,
    record_key: String,
    record_rev: i64,
    record_part: i64,
    record_order: i64,
    content_hash: String,
}

#[derive(Deserialize)]
struct IngestHeader {
    event_type: String,
    source_id: String,
    record_key: String,
    record_rev: i64,
    record_part: i64,
    record_order: i64,
    content_hash: String,
}

fn read_body(event_type: &str, structure: &Value) -> Result<Body, Rejection> {
    let text = |field: &str| {
        let value = structure.get(field).and_then(Value::as_str);
        value.unwrap_or_default().to_owned()
    };
    Ok(match event_type {
        "entity.created" => Body::EntityCreated {
            entity_id: text("entity_id"),
            kind: text("kind"),
        },
        "entity.aliased" => Body::EntityAliased {
            entity_id: text("entity_id"),
            canonical_entity_id: text("canonical_entity_id"),
        },
        "assertion.retracted" => Body::AssertionRetracted {
            target_assertion_id: text("target_assertion_id"),
        },
        "payload.redacted" => Body::PayloadRedacted {
            target_event_id: text("target_event_id"),
        },
        "conflict.resolved" => Body::ConflictResolved(read(structure.clone())?),
        "source.registered" => Body::SourceRegistered(read(structure.clone())?),
        "policy.activated" => Body::PolicyActivated(read(structure.clone())?),
        "relation.added" | "observation.recorded" | "component.set" => {
            Body::Assertion(read(structure.clone())?)
        }
        other => return Err(schema_violation(format!("unknown event type {other}"))),
    })
}

fn read<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, Rejection> {
    serde_json::from_value(value).map_err(|error| schema_violation(error.to_string()))
}

fn schema_violation(message: String) -> Rejection {
    Rejection::one("schema_violation", message)
}

/// The string field `name` of an event's content, when it has not been redacted.
pub fn content_text<'a>(event: &'a Event, name: &str) -> Option<&'a str> {
    let fields: &Map<String, Value> = event.content.as_ref()?.as_object()?;
    fields.get(name)?.as_str()
}
