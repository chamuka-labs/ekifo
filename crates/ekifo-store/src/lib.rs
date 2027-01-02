#![forbid(unsafe_code)]
//! One SQLite database per world: an append-only journal and the projections built from it (ADR-004).

mod bundle;
mod error;
mod graph;
mod ingest;
mod journal;
mod projection;
mod scenario;
mod scope;

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ekifo_core::guard::looks_secret;
use ekifo_core::{
    Draft, Event, Placement, RecordId, Refusal, VOCABULARY_VERSION, World, record_conflict,
};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use serde_json::json;
use uuid::Uuid;

use bundle::Bundle;
pub use bundle::{Manifest, parse_events};
pub use error::{Error, Result};
pub use ingest::{Absence, Ingested};
pub use scenario::{Baseline, SavedScenario, ScenarioWriter};
pub use scope::{Omitted, Scope};

/// `EKIF` in ASCII, so other tools can tell what the file is.
const APPLICATION_ID: i64 = 0x454B_4946;
const SCHEMA_VERSION: i64 = 2;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// SQLite waits this long for each lock a checkpoint needs. A blocked redaction is reported instead.
const FLUSH_TIMEOUT: Duration = Duration::from_millis(500);
const REDACTION_EVENT: &str = "payload.redacted";

/// An open world database and its replayed state.
pub struct Store {
    conn: Connection,
    world: World,
    name: String,
    origin_id: String,
    omitted: Omitted,
}

/// Where a draft ended up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub seq: i64,
    pub event_id: String,
    /// The same record was already in the journal, so nothing was appended.
    pub already_recorded: bool,
}

/// The outcome of checking a database against its own journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replayed {
    pub events: usize,
    pub versions: usize,
    pub head: i64,
    pub journal_hash: String,
    /// The projections differed from the journal and were replaced.
    pub repaired: bool,
}

impl Store {
    /// Creates an empty world. Refuses a path that already exists.
    pub fn create(path: &Path, name: &str) -> Result<Self> {
        Self::create_with(path, name, Vec::new())
    }

    /// Creates a world from a complete journal, or leaves nothing behind.
    pub fn create_with(path: &Path, name: &str, events: Vec<Event>) -> Result<Self> {
        Self::create_from(
            path,
            Bundle {
                world_name: name.to_owned(),
                events,
                omitted: Omitted::default(),
            },
        )
    }

    /// Restores a bundle written by [`Store::export`] or [`Store::export_scoped`] into a new database.
    pub fn import(path: &Path, bundle: &str) -> Result<Self> {
        Self::create_from(path, bundle::read(bundle)?)
    }

    fn create_from(path: &Path, bundle: Bundle) -> Result<Self> {
        if looks_secret(&bundle.world_name) {
            return Err(Error::Refused(Refusal::whole("secret_pattern")));
        }
        World::check_redactions(&bundle.events)?;
        OpenOptions::new().write(true).create_new(true).open(path)?;
        Self::fill(path, bundle).inspect_err(|_| remove_database(path))
    }

    // One transaction holds the schema and every event, so a crash cannot leave a partial world.
    fn fill(path: &Path, bundle: Bundle) -> Result<Self> {
        let mut conn = connect(path)?;
        configure(&conn)?;
        let origin_id = format!("origin:{}", Uuid::now_v7());
        let Bundle {
            world_name: name,
            events,
            omitted,
        } = bundle;
        let mut world = empty_world(&omitted);
        let omitted_json = serde_json::to_string(&omitted).expect("counts are plain JSON");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(include_str!("schema.sql"))?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.execute(
            "INSERT INTO world (id, name, origin_id, vocabulary_version, omitted)
            VALUES (1, ?1, ?2, ?3, ?4)",
            [&name, &origin_id, VOCABULARY_VERSION, &omitted_json],
        )?;
        for event in events {
            write_event(&tx, &mut world, event)?;
        }
        world.check_complete()?;
        if let Some(scope) = &omitted.scope {
            scope.check(&world)?;
        }
        tx.commit()?;
        Ok(Self {
            conn,
            world,
            name,
            origin_id,
            omitted,
        })
    }

    /// Opens an existing world and replays its journal, checking every digest on the way.
    pub fn open(path: &Path) -> Result<Self> {
        let conn = connect_existing(path)?;
        let about = "SELECT name, origin_id FROM world";
        let (name, origin_id) = conn.query_row(about, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let (world, omitted) = load_world(&conn)?;
        Ok(Self {
            conn,
            world,
            name,
            origin_id,
            omitted,
        })
    }

    /// Opens a world on a connection that SQLite itself keeps from writing.
    pub fn open_read_only(path: &Path) -> Result<Self> {
        let store = Self::open(path)?;
        store.conn.pragma_update(None, "query_only", true)?;
        Ok(store)
    }

    /// The state as of the last write or [`Store::refresh`].
    pub fn world(&self) -> &World {
        &self.world
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Picks up events that other connections have committed.
    pub fn refresh(&mut self) -> Result<()> {
        catch_up(&self.conn, &mut self.world)
    }

    /// Appends drafts in one transaction. Either all of them are accepted or nothing is written.
    ///
    /// `now_us` never moves the journal backwards: an earlier clock reading is raised to the last one.
    pub fn append(&mut self, drafts: &[Draft], now_us: i64) -> Result<Vec<Receipt>> {
        let origin_id = self.origin_id.clone();
        let receipts = self.write(|tx, world| {
            drafts
                .iter()
                .map(|draft| append_draft(tx, world, draft, &origin_id, now_us))
                .collect()
        })?;
        if drafts.iter().any(|d| d.event_type == REDACTION_EVENT) {
            self.flush_redaction()?;
        }
        Ok(receipts)
    }

    /// Removes an event's content for good and records that it happened.
    ///
    /// Copies outside this database (exports, backups, snapshots) are the operator's to remove.
    pub fn redact(
        &mut self,
        event_id: &str,
        source_id: &str,
        reason: &str,
        now_us: i64,
    ) -> Result<()> {
        self.refresh()?;
        let target = self.world.find_event(event_id);
        if target.is_some_and(|event| event.content.is_none()) {
            return self.flush_redaction();
        }
        let record = RecordId {
            source_id: source_id.to_owned(),
            record_key: format!("redaction/{event_id}"),
            record_rev: 1,
            record_part: 0,
        };
        let structure = json!({ "target_event_id": event_id });
        let draft = Draft::new(
            REDACTION_EVENT,
            record,
            structure,
            json!({ "reason": reason }),
        )?;
        self.append(&[draft], now_us)?;
        Ok(())
    }

    // Until the log is truncated it can still hold pages with the removed content (ADR-004).
    fn flush_redaction(&self) -> Result<()> {
        self.conn.busy_timeout(FLUSH_TIMEOUT)?;
        let checkpoint = "PRAGMA wal_checkpoint(TRUNCATE)";
        let busy = self.conn.query_row(checkpoint, [], |row| row.get(0));
        self.conn.busy_timeout(BUSY_TIMEOUT)?;
        if busy? {
            return Err(Error::RedactionNotFlushed);
        }
        Ok(())
    }

    /// The whole journal as a deterministic bundle.
    ///
    /// A scoped copy still says what it lacks, so it cannot pass for the original.
    pub fn export(&mut self) -> Result<String> {
        self.refresh()?;
        let events: Vec<&Event> = self.world.events().iter().collect();
        Ok(bundle::write(&self.name, &events, self.omitted.clone()))
    }

    /// Refuses a bundle that does not continue this world: one that lacks an event held here, or has
    /// another in its place. A held copy is only replaced by a journal that passes (ADR-009).
    pub fn continued_by(&mut self, bundle: &str) -> Result<()> {
        self.refresh()?;
        let newer = bundle::read(bundle)?.events;
        let holds = |held: &Event| {
            let at = newer.binary_search_by_key(&held.seq, |event| event.seq);
            at.is_ok_and(|at| same_event(held, &newer[at]))
        };
        match self.world.events().iter().find(|held| !holds(held)) {
            None => Ok(()),
            Some(held) => Err(Error::Unusable(format!(
                "the bundle does not continue this world, which differs from seq {}. \
                 It is older, or the two were written to apart",
                held.seq
            ))),
        }
    }

    /// The part of the journal that `scope` needs, as a deterministic bundle that can be restored.
    ///
    /// Events keep their IDs, positions and digests. An empty scope exports everything.
    pub fn export_scoped(&mut self, scope: &Scope) -> Result<String> {
        if scope.is_empty() {
            return self.export();
        }
        if self.omitted.scope.is_some() {
            return Err(Error::Unusable(
                "this world is already a scoped copy. Export all of it, or scope the original"
                    .into(),
            ));
        }
        self.refresh()?;
        let (events, omitted) = scope::select(&self.world, scope)?;
        Ok(bundle::write(&self.name, &events, omitted))
    }

    /// Replays the journal from disk and replaces projections that differ from it.
    pub fn replay(&mut self) -> Result<Replayed> {
        let health: String = self
            .conn
            .query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?;
        if health != "ok" {
            return Err(Error::Unusable(format!(
                "the database is damaged: {health}"
            )));
        }
        let repaired = self.write(|tx, world| {
            *world = journal::load(tx, world.emptied())?;
            let found = projection::dump(tx)?;
            projection::rebuild(tx, world)?;
            Ok(projection::dump(tx)? != found)
        })?;
        Ok(Replayed {
            events: self.world.events().len(),
            versions: self.world.versions().len(),
            head: self.world.head(),
            journal_hash: bundle::journal_hash(&self.world),
            repaired,
        })
    }

    fn write<T>(&mut self, work: impl FnOnce(&Transaction, &mut World) -> Result<T>) -> Result<T> {
        let result = write_transaction(&mut self.conn, &mut self.world, work);
        if result.is_err() {
            // The database rolled back, so the state in memory has to as well.
            self.world = self.world.emptied();
            self.refresh()?;
        }
        result
    }
}

/// Whether two events are the same entry of one journal. Content may differ only by a redaction, which
/// keeps the digest.
fn same_event(a: &Event, b: &Event) -> bool {
    (&a.event_id, &a.content_hash, a.ingested_us) == (&b.event_id, &b.content_hash, b.ingested_us)
}

/// Replays the journal, together with what a scoped copy says it lacks.
fn load_world(conn: &Connection) -> Result<(World, Omitted)> {
    let omitted = "SELECT omitted FROM world";
    let omitted: String = conn.query_row(omitted, [], |row| row.get(0))?;
    let omitted: Omitted = serde_json::from_str(&omitted)
        .map_err(|error| Error::Unusable(format!("the world is damaged: {error}")))?;
    let world = journal::load(conn, empty_world(&omitted))?;
    Ok((world, omitted))
}

fn empty_world(omitted: &Omitted) -> World {
    if omitted.excluded_events > 0 {
        World::partial()
    } else {
        World::default()
    }
}

fn write_transaction<T>(
    conn: &mut Connection,
    world: &mut World,
    work: impl FnOnce(&Transaction, &mut World) -> Result<T>,
) -> Result<T> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    catch_up(&tx, world)?;
    let done = work(&tx, world)?;
    // An event without content or a redaction would make every later open fail.
    world.check_complete()?;
    tx.commit()?;
    Ok(done)
}

fn catch_up(conn: &Connection, world: &mut World) -> Result<()> {
    for event in journal::read_after(conn, world.head())? {
        world.apply(event).map_err(journal::damaged)?;
    }
    Ok(())
}

fn append_draft(
    tx: &Transaction,
    world: &mut World,
    draft: &Draft,
    origin_id: &str,
    now_us: i64,
) -> Result<Receipt> {
    let seq = world.head() + 1;
    if let Some(earlier) = world.find_record(&draft.record) {
        if earlier.content_hash != draft.content_hash {
            return Err(record_conflict(seq, earlier).into());
        }
        return Ok(Receipt {
            seq: earlier.seq,
            event_id: earlier.event_id.clone(),
            already_recorded: true,
        });
    }
    let event_id = Uuid::now_v7().to_string();
    let event = draft.place(Placement {
        seq,
        origin_id: origin_id.to_owned(),
        origin_seq: world.origin_head(origin_id) + 1,
        event_id: event_id.clone(),
        ingested_us: now_us.max(world.last_ingested_us()),
    })?;
    write_event(tx, world, event)?;
    Ok(Receipt {
        seq,
        event_id,
        already_recorded: false,
    })
}

/// The only path into the journal. The caller's transaction rolls back if any step refuses.
fn write_event(tx: &Transaction, world: &mut World, event: Event) -> Result<()> {
    let delta = world.apply(event)?;
    let event = world.events().last().expect("the event was just applied");
    journal::insert(tx, event)?;
    if let Some(target) = delta.redacted {
        journal::erase_content(tx, world.events()[target].seq)?;
    }
    projection::update(tx, world, event, &delta)?;
    graph::check(tx, world, event, &delta)
}

/// Connects to a file that is an Ekifo world of this schema.
fn connect_existing(path: &Path) -> Result<Connection> {
    if !path.is_file() {
        return Err(Error::Unusable(format!(
            "there is no world at {}",
            path.display()
        )));
    }
    let conn = connect(path)?;
    let pragma = |name| conn.pragma_query_value(None, name, |row| row.get::<_, i64>(0));
    if pragma("application_id")? != APPLICATION_ID {
        return Err(Error::Unusable("the file is not an Ekifo world".into()));
    }
    let version = pragma("user_version")?;
    if version != SCHEMA_VERSION {
        return Err(Error::Unusable(format!(
            "the world uses schema {version}, this build reads {SCHEMA_VERSION}"
        )));
    }
    configure(&conn)?;
    Ok(conn)
}

fn connect(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

fn configure(conn: &Connection) -> Result<()> {
    let mode: String =
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
    if mode != "wal" {
        return Err(Error::Unusable(format!(
            "the file system does not support write-ahead logging (got {mode})"
        )));
    }
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "recursive_triggers", true)?;
    // This pragma answers with a row, which `pragma_update` would treat as an error.
    conn.pragma_update_and_check(None, "secure_delete", true, |_| Ok(()))?;
    Ok(())
}

// Best effort: the caller already has the error that matters.
fn remove_database(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(with_suffix(path, suffix));
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connections_use_the_settings_of_adr_004() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("world.db");
        let created = Store::create(&path, "settings").unwrap();
        let opened = Store::open(&path).unwrap();
        for store in [created, opened] {
            let pragma = |name| {
                let read = |row: &rusqlite::Row| row.get::<_, rusqlite::types::Value>(0);
                store.conn.pragma_query_value(None, name, read).unwrap()
            };
            assert_eq!(pragma("journal_mode"), "wal".to_owned().into());
            // 2 is FULL.
            assert_eq!(pragma("synchronous"), 2.into());
            for name in ["foreign_keys", "recursive_triggers", "secure_delete"] {
                assert_eq!(pragma(name), 1.into(), "{name}");
            }
        }
    }
}
