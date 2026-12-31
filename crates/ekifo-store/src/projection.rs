//! SQL projections of the reducer's state. They can always be rebuilt from the journal.

use ekifo_core::{Body, Claim, Delta, Event, Lens, World, canonical::to_canonical, content_text};
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, params, params_from_iter};

use crate::error::Result;

const PROJECTIONS: [(&str, &str); 2] = [
    ("entities", "entity_id"),
    ("assertion_versions", "version_id"),
];

/// Applies what the last event of `world` changed.
pub fn update(conn: &Connection, world: &World, event: &Event, delta: &Delta) -> Result<()> {
    if delta.redacted.is_some() {
        // A full rebuild is the simplest proof that no copy of the content survives.
        return rebuild(conn, world);
    }
    match &event.body {
        Body::EntityCreated { entity_id, .. } => insert_entity(conn, world, entity_id)?,
        Body::EntityAliased { .. } => update_canonical_ids(conn, world)?,
        _ => {}
    }
    for &index in &delta.closed {
        conn.prepare_cached("UPDATE assertion_versions SET known_to = ?2 WHERE version_id = ?1")?
            .execute(params![row_id(index), world.versions()[index].known_to])?;
    }
    for &index in &delta.opened {
        insert_version(conn, world, index)?;
    }
    Ok(())
}

pub fn rebuild(conn: &Connection, world: &World) -> Result<()> {
    for (table, _) in PROJECTIONS {
        conn.execute(&format!("DELETE FROM {table}"), [])?;
    }
    for entity_id in world.entities().keys() {
        insert_entity(conn, world, entity_id)?;
    }
    for index in 0..world.versions().len() {
        insert_version(conn, world, index)?;
    }
    Ok(())
}

/// Every projection row in a fixed order, for comparing two states.
pub fn dump(conn: &Connection) -> Result<Vec<Vec<Sql>>> {
    let mut dump = Vec::new();
    for (table, key) in PROJECTIONS {
        let mut statement = conn.prepare(&format!("SELECT * FROM {table} ORDER BY {key}"))?;
        let columns = statement.column_count();
        let rows = statement.query_map([], |row| (0..columns).map(|i| row.get(i)).collect())?;
        dump.extend(rows.collect::<rusqlite::Result<Vec<Vec<Sql>>>>()?);
    }
    Ok(dump)
}

fn insert_entity(conn: &Connection, world: &World, entity_id: &str) -> Result<()> {
    let entity = &world.entities()[entity_id];
    let event = &world.events()[entity.event];
    conn.prepare_cached(
        "INSERT INTO entities (entity_id, kind, name, canonical_id, known_from)
        VALUES (?1, ?2, ?3, ?4, ?5)",
    )?
    .execute(params![
        entity_id,
        entity.kind,
        content_text(event, "name"),
        world.canonical_id(entity_id),
        event.seq,
    ])?;
    Ok(())
}

fn update_canonical_ids(conn: &Connection, world: &World) -> Result<()> {
    let mut statement = conn.prepare_cached(
        "UPDATE entities SET canonical_id = ?2 WHERE entity_id = ?1 AND canonical_id <> ?2",
    )?;
    for entity_id in world.entities().keys() {
        statement.execute([entity_id.as_str(), world.canonical_id(entity_id)])?;
    }
    Ok(())
}

fn insert_version(conn: &Connection, world: &World, index: usize) -> Result<()> {
    let version = &world.versions()[index];
    let event = &world.events()[version.event];
    let assertion = event
        .assertion()
        .expect("a version belongs to an assertion");
    let value = event.content.as_ref().and_then(|c| c.get("value"));
    let text = |text: &String| Sql::from(text.clone());
    let [subject, predicate, object, property, unit] = match &assertion.claim {
        Claim::Relation {
            subject_id,
            predicate,
            object_id,
        } => [
            text(subject_id),
            text(predicate),
            text(object_id),
            Sql::Null,
            Sql::Null,
        ],
        Claim::Property {
            entity_id,
            property,
            unit,
        } => [
            text(entity_id),
            Sql::Null,
            Sql::Null,
            text(property),
            Sql::from(unit.clone()),
        ],
    };
    let row = [
        Sql::from(row_id(index)),
        Sql::from(event.seq),
        text(&assertion.assertion_id),
        text(&event.record.source_id),
        Sql::from(assertion.epistemic_kind.as_str().to_owned()),
        Sql::from(Lens::of(assertion.epistemic_kind).as_str().to_owned()),
        subject,
        predicate,
        object,
        property,
        Sql::from(value.map(to_canonical)),
        unit,
        Sql::from(version.valid_from_us),
        Sql::from(version.valid_to_us),
        Sql::from(version.clamped),
        Sql::from(version.known_from),
        Sql::from(version.known_to),
    ];
    conn.prepare_cached(
        "INSERT INTO assertion_versions (version_id, seq, assertion_id, source_id, epistemic_kind,
            lens, subject_id, predicate, object_id, property, value, unit,
            valid_from_us, valid_to_us, clamped, known_from, known_to)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
    )?
    .execute(params_from_iter(row))?;
    Ok(())
}

fn row_id(index: usize) -> i64 {
    i64::try_from(index).expect("version count fits in i64")
}
