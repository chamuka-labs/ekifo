//! Reading and writing journal rows.

use ekifo_core::{Event, Rejection, World, canonical::to_canonical};
use rusqlite::{Connection, Row, params};
use serde_json::{Value, json};

use crate::error::{Error, Result};

const SELECT_AFTER: &str = "
    SELECT e.seq, e.event_id, e.event_type, e.ingested_us, e.origin_id, e.origin_seq,
        e.source_id, e.record_key, e.record_rev, e.record_part, e.record_order, e.content_hash,
        p.structure, p.content
    FROM events AS e LEFT JOIN event_payloads AS p USING (seq)
    WHERE e.seq > ?1 ORDER BY e.seq";

/// Journal events after `seq`, in order.
pub fn read_after(conn: &Connection, seq: i64) -> Result<Vec<Event>> {
    let mut statement = conn.prepare_cached(SELECT_AFTER)?;
    let mut rows = statement.query([seq])?;
    let mut events = Vec::new();
    while let Some(row) = rows.next()? {
        let json = row_to_json(row)?;
        events.push(Event::from_json(json).map_err(damaged)?);
    }
    Ok(events)
}

/// Replays the whole journal into `empty`. Damage is reported, never skipped.
pub fn load(conn: &Connection, empty: World) -> Result<World> {
    empty.replay_all(read_after(conn, 0)?).map_err(damaged)
}

pub fn damaged(rejection: Rejection) -> Error {
    Error::Unusable(format!("the journal is damaged: {rejection}"))
}

fn row_to_json(row: &Row) -> Result<Value> {
    let parse = |column: &str| -> Result<Value> {
        let text: Option<String> = row.get(column)?;
        let parsed = text.map_or(Ok(Value::Null), |text| serde_json::from_str(&text));
        parsed.map_err(|error| Error::Unusable(format!("the journal is damaged: {error}")))
    };
    Ok(json!({
        "seq": row.get::<_, i64>("seq")?,
        "event_id": row.get::<_, String>("event_id")?,
        "event_type": row.get::<_, String>("event_type")?,
        "ingested_us": row.get::<_, i64>("ingested_us")?,
        "origin_id": row.get::<_, String>("origin_id")?,
        "origin_seq": row.get::<_, i64>("origin_seq")?,
        "source_id": row.get::<_, String>("source_id")?,
        "record_key": row.get::<_, String>("record_key")?,
        "record_rev": row.get::<_, i64>("record_rev")?,
        "record_part": row.get::<_, i64>("record_part")?,
        "record_order": row.get::<_, i64>("record_order")?,
        "content_hash": row.get::<_, String>("content_hash")?,
        "payload": { "structure": parse("structure")?, "content": parse("content")? },
    }))
}

pub fn insert(conn: &Connection, event: &Event) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO events (seq, event_id, event_type, ingested_us, origin_id, origin_seq,
            source_id, record_key, record_rev, record_part, record_order, content_hash)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?
    .execute(params![
        event.seq,
        event.event_id,
        event.event_type,
        event.ingested_us,
        event.origin_id,
        event.origin_seq,
        event.record.source_id,
        event.record.record_key,
        event.record.record_rev,
        event.record.record_part,
        event.record_order,
        event.content_hash,
    ])?;
    conn.prepare_cached(
        "INSERT INTO event_payloads (seq, structure, content) VALUES (?1, ?2, ?3)",
    )?
    .execute(params![
        event.seq,
        to_canonical(&event.structure),
        event.content.as_ref().map(to_canonical),
    ])?;
    Ok(())
}

/// Removes the content of one event. A trigger refuses this unless a redaction event names it.
pub fn erase_content(conn: &Connection, seq: i64) -> Result<()> {
    conn.execute(
        "UPDATE event_payloads SET content = NULL WHERE seq = ?1 AND content IS NOT NULL",
        [seq],
    )?;
    Ok(())
}
