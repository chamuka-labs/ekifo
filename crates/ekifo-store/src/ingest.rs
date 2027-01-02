//! Appends a whole batch and, when it is complete, retracts what it no longer lists (ADR-007). A late
//! or shrunken complete batch is not taken on its word (ADR-010).

use std::collections::{BTreeSet, HashMap, HashSet};

use ekifo_core::{Batch, Draft, RESERVED_KEY_PREFIX, RecordId, Refusal, World, canonical::sha256};
use rusqlite::{OptionalExtension, Transaction};
use serde::Serialize;
use serde_json::json;

use crate::error::{Error, Result};
use crate::{Store, append_draft};

// A world from before this table gets it on its first complete batch.
const CREATE_LEDGER: &str = "
    CREATE TABLE IF NOT EXISTS complete_batches (
        source_id TEXT NOT NULL,
        batch_id TEXT NOT NULL,
        digest TEXT NOT NULL,
        PRIMARY KEY (source_id, batch_id)
    ) STRICT";

/// What a batch meant for the records it does not list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Absence {
    /// The batch is partial, so a missing record means nothing.
    Ignored,
    /// The batch is complete, so missing records were retracted.
    Applied,
    /// This complete batch was applied before. The world may have moved on since.
    AlreadyApplied,
}

/// What ingesting one batch did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ingested {
    pub appended: usize,
    pub already_recorded: usize,
    /// Assertions retracted because a complete batch no longer lists their records.
    pub retracted: usize,
    /// Records in the batch whose assertion stays retracted until a new revision arrives.
    pub still_retracted: usize,
    pub absence: Absence,
}

impl Store {
    /// Appends a batch in one transaction. Either all of it is accepted or nothing is written.
    ///
    /// A complete batch is refused when it is older than the world (`stale_snapshot`) or would leave
    /// its source with fewer records (`smaller_snapshot_needs_review`).
    pub fn ingest(&mut self, batch: &Batch, now_us: i64) -> Result<Ingested> {
        self.ingest_with(batch, now_us, false)
    }

    /// [`Store::ingest`] for a batch a person has looked at and found rightly smaller. A stale batch is
    /// refused all the same.
    pub fn ingest_smaller(&mut self, batch: &Batch, now_us: i64) -> Result<Ingested> {
        self.ingest_with(batch, now_us, true)
    }

    fn ingest_with(&mut self, batch: &Batch, now_us: i64, may_shrink: bool) -> Result<Ingested> {
        let origin_id = self.origin_id.clone();
        self.write(|tx, world| {
            let writer = Writer {
                tx,
                origin_id: &origin_id,
                now_us,
                may_shrink,
            };
            writer.ingest(world, batch)
        })
    }
}

struct Writer<'a> {
    tx: &'a Transaction<'a>,
    origin_id: &'a str,
    now_us: i64,
    may_shrink: bool,
}

impl Writer<'_> {
    fn ingest(&self, world: &mut World, batch: &Batch) -> Result<Ingested> {
        // Judged against the world as it was before this batch.
        let absence = self.absence(world, batch)?;
        if absence == Absence::Applied && !self.may_shrink && shrinks(world, batch) {
            return Err(Refusal::whole("smaller_snapshot_needs_review").into());
        }
        // Retracted first, because a relation that is gone can exclude the one that replaces it.
        let missing = match absence {
            Absence::Applied => missing_assertions(world, batch),
            _ => Vec::new(),
        };
        for assertion_id in &missing {
            let draft = retraction(batch, assertion_id)?;
            self.append(world, &draft, None)?;
        }
        let mut appended = 0;
        for (index, draft) in batch.drafts.iter().enumerate() {
            appended += usize::from(self.append(world, draft, Some(index + 1))?);
        }
        let claims = batch.drafts.iter();
        let claims = claims.filter_map(|draft| draft.structure.get("assertion_id")?.as_str());
        Ok(Ingested {
            appended,
            already_recorded: batch.drafts.len() - appended,
            retracted: missing.len(),
            still_retracted: claims.filter(|id| world.is_retracted(id)).count(),
            absence,
        })
    }

    /// Whether the draft was new.
    fn append(&self, world: &mut World, draft: &Draft, line: Option<usize>) -> Result<bool> {
        let receipt = append_draft(self.tx, world, draft, self.origin_id, self.now_us);
        match receipt {
            Ok(receipt) => Ok(!receipt.already_recorded),
            Err(Error::Rejected(rejection)) => Err(Refusal::of(line, &rejection).into()),
            Err(other) => Err(other),
        }
    }

    /// Decides what missing records mean, and remembers a complete batch so that a replay is recognized.
    fn absence(&self, world: &World, batch: &Batch) -> Result<Absence> {
        let Some(batch_id) = &batch.complete_id else {
            return Ok(Absence::Ignored);
        };
        self.tx.execute_batch(CREATE_LEDGER)?;
        let key = [batch.source_id.as_str(), batch_id.as_str()];
        let earlier: Option<String> = self
            .tx
            .query_row(
                "SELECT digest FROM complete_batches WHERE source_id = ?1 AND batch_id = ?2",
                key,
                |row| row.get(0),
            )
            .optional()?;
        let digest = digest(batch);
        match earlier {
            Some(earlier) if earlier == digest => return Ok(Absence::AlreadyApplied),
            Some(_) => return Err(Refusal::whole("batch_conflict").into()),
            None => {}
        }
        self.tx.execute(
            "INSERT INTO complete_batches (source_id, batch_id, digest) VALUES (?1, ?2, ?3)",
            [key[0], key[1], &digest],
        )?;
        if is_outdated(world, batch) {
            return Err(Refusal::whole("stale_snapshot").into());
        }
        Ok(Absence::Applied)
    }
}

/// Covers which records the batch lists and what they say, but not their order.
fn digest(batch: &Batch) -> String {
    let records: BTreeSet<String> = batch
        .drafts
        .iter()
        .map(|draft| {
            let RecordId {
                record_key,
                record_rev,
                record_part,
                ..
            } = &draft.record;
            json!([record_key, record_rev, record_part, draft.content_hash]).to_string()
        })
        .collect();
    sha256(json!(records).to_string().as_bytes())
}

/// Whether the newest revision the batch lists of some record is older than the recorded one.
fn is_outdated(world: &World, batch: &Batch) -> bool {
    let mut newest: HashMap<(&str, i64), &RecordId> = HashMap::new();
    for record in batch.drafts.iter().map(|draft| &draft.record) {
        let key = (record.record_key.as_str(), record.record_part);
        let held = newest.entry(key).or_insert(record);
        if record.record_rev > held.record_rev {
            *held = record;
        }
    }
    newest.values().any(|record| {
        let recorded = world.latest_revision(record);
        recorded.is_some_and(|latest| latest > record.record_rev)
    })
}

/// Whether applying a complete batch would leave its source with fewer records than it has now.
fn shrinks(world: &World, batch: &Batch) -> bool {
    let standing: HashSet<(&str, i64)> = world
        .standing_assertions(&batch.source_id)
        .map(|(record, _)| (record.record_key.as_str(), record.record_part))
        .collect();
    // What stands afterwards: the claims listed, less those that stay retracted.
    let listed: HashSet<(&str, i64)> = batch
        .drafts
        .iter()
        .filter(|draft| {
            let id = draft
                .structure
                .get("assertion_id")
                .and_then(|id| id.as_str());
            id.is_some_and(|id| !world.is_retracted(id))
        })
        .map(|draft| (draft.record.record_key.as_str(), draft.record.record_part))
        .collect();
    listed.len() < standing.len()
}

/// Every standing revision of the records that `batch` lacks, oldest first.
///
/// Retracting only the latest one would bring the one before it back. Going from the oldest keeps an
/// earlier value from showing up between two of these events.
fn missing_assertions(world: &World, batch: &Batch) -> Vec<String> {
    let listed: HashSet<(&str, i64)> = batch
        .drafts
        .iter()
        .map(|draft| (draft.record.record_key.as_str(), draft.record.record_part))
        .collect();
    let mut missing: Vec<_> = world
        .standing_assertions(&batch.source_id)
        .filter(|(record, _)| !listed.contains(&(record.record_key.as_str(), record.record_part)))
        .collect();
    missing.sort_by_key(|(record, _)| record.record_rev);
    missing.into_iter().map(|(_, id)| id.to_owned()).collect()
}

fn retraction(batch: &Batch, assertion_id: &str) -> Result<Draft> {
    let record = RecordId {
        source_id: batch.source_id.clone(),
        record_key: format!("{RESERVED_KEY_PREFIX}absence/{assertion_id}"),
        record_rev: 1,
        record_part: 0,
    };
    let batch_id = batch.complete_id.as_deref().unwrap_or_default();
    let reason = format!("Not listed in complete batch {batch_id}");
    let structure = json!({ "target_assertion_id": assertion_id });
    let content = json!({ "reason": reason });
    Ok(Draft::new(
        "assertion.retracted",
        record,
        structure,
        content,
    )?)
}
