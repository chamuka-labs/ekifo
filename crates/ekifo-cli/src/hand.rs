//! What a person records by hand. It enters the journal as one more source, `src:hand`, under the
//! same rules as every other (ADR-002, ADR-004).

use ekifo_core::guard::{holds_secret, looks_secret};
use ekifo_core::{Asked, Draft, RecordId, Refusal, World};
use ekifo_store::Store;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::args::Args;
use crate::{Outcome, clock_us, render, show};

const SOURCE: &str = "src:hand";
const SOURCE_KEY: &str = "source";

/// What was asked to be written down.
pub enum Entry<'a> {
    Add {
        kind: &'a str,
        name: &'a str,
        description: Option<&'a str>,
    },
    Set {
        thing: &'a str,
        property: &'a str,
        value: &'a str,
        unit: Option<&'a str>,
        epistemic_kind: &'a str,
    },
    Link {
        subject: &'a str,
        predicate: &'a str,
        object: &'a str,
        epistemic_kind: &'a str,
    },
    Retract {
        assertion: &'a str,
        reason: &'a str,
    },
}

impl Entry<'_> {
    fn words(&self) -> Vec<&str> {
        match *self {
            Entry::Add {
                name, description, ..
            } => [Some(name), description].into_iter().flatten().collect(),
            Entry::Set {
                thing,
                property,
                value,
                unit,
                ..
            } => [Some(thing), Some(property), Some(value), unit]
                .into_iter()
                .flatten()
                .collect(),
            Entry::Link {
                subject, object, ..
            } => vec![subject, object],
            Entry::Retract { assertion, reason } => vec![assertion, reason],
        }
    }
}

pub fn run(args: &Args, entry: &Entry) -> Outcome {
    // Before anything can quote them back.
    if entry.words().into_iter().any(looks_secret) {
        return Err(secret());
    }
    let mut store = Store::open(&args.db)?;
    let now_us = store.world().present_us(clock_us()?);
    let written = write(store.world(), entry, now_us)?;
    let mut drafts = Vec::new();
    if store.world().find_record(&record(SOURCE_KEY, 1)).is_none() {
        drafts.push(registration()?);
    }
    drafts.push(written.draft);
    // The store does not look for credentials, so this source does before it writes.
    let is_secret = |draft: &Draft| {
        holds_secret(&json!({ "structure": draft.structure, "content": draft.content }))
    };
    if drafts.iter().any(is_secret) {
        return Err(secret());
    }
    store.append(&drafts, now_us)?;

    let mut answer = json!({ "seq": store.world().head() });
    answer[written.id_name] = written.id.clone().into();
    show(args, &answer, || {
        format!("{}\n{}\n", render::clean(&written.said), written.id)
    })
}

struct Written {
    draft: Draft,
    /// The ID that later commands take, and the field that holds it in JSON.
    id: String,
    id_name: &'static str,
    said: String,
}

fn write(world: &World, entry: &Entry, now_us: i64) -> Result<Written, Box<dyn std::error::Error>> {
    Ok(match *entry {
        Entry::Add {
            kind,
            name,
            description,
        } => {
            let id = Uuid::now_v7().to_string();
            let mut content = json!({ "name": name });
            if let Some(description) = description {
                content["description"] = description.into();
            }
            let structure = json!({ "entity_id": id, "kind": kind });
            let key = format!("entity/{id}");
            Written {
                draft: draft(world, "entity.created", &key, now_us, structure, content)?,
                said: format!("Added {kind} {name}"),
                id,
                id_name: "entity_id",
            }
        }
        Entry::Set {
            thing,
            property,
            value,
            unit,
            epistemic_kind,
        } => {
            let entity = find(world, thing, now_us)?;
            let (id, mut structure) = assertion(epistemic_kind, now_us);
            structure["entity_id"] = entity.clone().into();
            structure["property"] = property.into();
            structure["unit"] = unit.into();
            // Text that reads as JSON is that value, so 21.5 is a number and offline is text.
            let value = serde_json::from_str(value).unwrap_or_else(|_| Value::from(value));
            let content = json!({ "value": value });
            // One record for each kind of claim, so that a plan does not end what is so.
            let key = format!("value/{entity}/{property}/{epistemic_kind}");
            Written {
                draft: draft(world, "component.set", &key, now_us, structure, content)?,
                said: format!("Set {property} of {thing}"),
                id,
                id_name: "assertion_id",
            }
        }
        Entry::Link {
            subject,
            predicate,
            object,
            epistemic_kind,
        } => {
            let from = find(world, subject, now_us)?;
            let to = find(world, object, now_us)?;
            let (id, mut structure) = assertion(epistemic_kind, now_us);
            structure["subject_id"] = from.clone().into();
            structure["predicate"] = predicate.into();
            structure["object_id"] = to.clone().into();
            let key = format!("relation/{from}/{predicate}/{to}/{epistemic_kind}");
            Written {
                draft: draft(world, "relation.added", &key, now_us, structure, json!({}))?,
                said: format!("Linked {subject} {predicate} {object}"),
                id,
                id_name: "assertion_id",
            }
        }
        Entry::Retract { assertion, reason } => {
            if world.is_retracted(assertion) {
                return Err("that claim was already withdrawn".into());
            }
            let structure = json!({ "target_assertion_id": assertion });
            let content = json!({ "reason": reason });
            let key = format!("retract/{assertion}");
            Written {
                draft: draft(
                    world,
                    "assertion.retracted",
                    &key,
                    now_us,
                    structure,
                    content,
                )?,
                said: "Withdrew".into(),
                id: assertion.into(),
                id_name: "assertion_id",
            }
        }
    })
}

/// An entity by its ID, or by its name when only one has it.
fn find(world: &World, given: &str, now_us: i64) -> Result<String, String> {
    let view = world.view(world.locate(Asked::default(), now_us)?);
    if view.knows(given) {
        return Ok(view.canonical(given).to_owned());
    }
    let named: Vec<_> = view
        .entities()
        .filter(|(id, _)| view.name(id) == Some(given))
        .map(|(id, _)| id)
        .collect();
    match named[..] {
        [id] => Ok(id.to_owned()),
        [] => Err(format!("nothing is known by the name or ID {given}")),
        _ => Err(format!(
            "several things are named {given}. Give one of these IDs: {}",
            named.join(", ")
        )),
    }
}

/// The fields every claim has.
fn assertion(epistemic_kind: &str, now_us: i64) -> (String, Value) {
    let id = format!("as:hand-{}", Uuid::now_v7().simple());
    let structure = json!({
        "assertion_id": id,
        "epistemic_kind": epistemic_kind,
        "quality": "unrated",
        "valid_from_us": now_us,
        "derivation_inputs": [],
    });
    (id, structure)
}

fn record(key: &str, rev: i64) -> RecordId {
    RecordId {
        source_id: SOURCE.into(),
        record_key: key.into(),
        record_rev: rev,
        record_part: 0,
    }
}

/// The next revision of the record under `key`.
fn draft(
    world: &World,
    event_type: &str,
    key: &str,
    now_us: i64,
    structure: Value,
    content: Value,
) -> Result<Draft, ekifo_store::Error> {
    let rev = world
        .latest_revision(&record(key, 1))
        .map_or(1, |rev| rev + 1);
    let mut draft = Draft::new(event_type, record(key, rev), structure, content)?;
    draft.record_order = now_us;
    Ok(draft)
}

fn registration() -> Result<Draft, ekifo_store::Error> {
    let structure = json!({
        "registered_source_id": SOURCE,
        "monitored": false,
        "heartbeat_timeout_us": null,
    });
    let content = json!({ "label": "Written by hand" });
    let record = record(SOURCE_KEY, 1);
    Ok(Draft::new("source.registered", record, structure, content)?)
}

fn secret() -> Box<dyn std::error::Error> {
    ekifo_store::Error::from(Refusal::whole("secret_pattern")).into()
}
