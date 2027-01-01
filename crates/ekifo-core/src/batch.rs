//! Reads one NDJSON batch of ingest candidates (ADR-007). A batch is accepted or refused as a whole.

use std::fmt;

use serde_json::Value;

use crate::guard;
use crate::model::Draft;
use crate::problem::Rejection;

/// The largest batch that is read.
pub const MAX_BATCH_BYTES: usize = 8 * 1024 * 1024;
/// Record keys that start with this are written by Ekifo itself.
pub const RESERVED_KEY_PREFIX: &str = "ekifo.";

/// Why a batch was refused. It never repeats the input, which may hold a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The first line at fault, counted from 1. `None` when it is the batch as a whole.
    pub line: Option<usize>,
    pub codes: Vec<&'static str>,
}

impl Refusal {
    pub fn whole(code: &'static str) -> Self {
        Self {
            line: None,
            codes: vec![code],
        }
    }

    fn at(line: usize, code: &'static str) -> Self {
        Self {
            line: Some(line),
            codes: vec![code],
        }
    }

    /// Keeps the codes of a rejection and drops its messages, which quote the input.
    pub fn of(line: Option<usize>, rejection: &Rejection) -> Self {
        let mut codes: Vec<_> = rejection.0.iter().map(|problem| problem.code).collect();
        codes.sort_unstable();
        codes.dedup();
        Self { line, codes }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(line) = self.line {
            write!(f, "line {line}: ")?;
        }
        f.write_str(&self.codes.join(", "))
    }
}

impl std::error::Error for Refusal {}

/// Checked candidates from one source, in input order. Draft `n` came from line `n + 1`.
#[derive(Debug, Clone)]
pub struct Batch {
    pub source_id: String,
    /// The batch ID, when the batch lists everything its source has.
    pub complete_id: Option<String>,
    pub drafts: Vec<Draft>,
}

impl Batch {
    pub fn read(bytes: &[u8]) -> Result<Self, Refusal> {
        if bytes.len() > MAX_BATCH_BYTES {
            return Err(Refusal::whole("oversized"));
        }
        if guard::looks_secret(&String::from_utf8_lossy(bytes)) {
            return Err(Refusal::whole("secret_pattern"));
        }
        let text = std::str::from_utf8(bytes).map_err(|_| Refusal::whole("invalid_utf8"))?;
        let records = parse_lines(text)?;
        let first = records.first().ok_or(Refusal::whole("empty_batch"))?;
        let declared = first.get("batch").cloned();
        let source = first.get("source_id").cloned();
        let mut drafts = Vec::with_capacity(records.len());
        for (index, record) in records.into_iter().enumerate() {
            let line = index + 1;
            let same_batch = record.get("batch") == declared.as_ref();
            let same_source = record.get("source_id") == source.as_ref();
            let draft = Draft::from_ingest(record).map_err(|why| Refusal::of(Some(line), &why))?;
            if !same_batch {
                return Err(Refusal::at(line, "batch_mismatch"));
            }
            if !same_source {
                return Err(Refusal::at(line, "source_mismatch"));
            }
            if draft.record.record_key.starts_with(RESERVED_KEY_PREFIX) {
                return Err(Refusal::at(line, "reserved_record_key"));
            }
            drafts.push(draft);
        }
        Ok(Self {
            source_id: drafts[0].record.source_id.clone(),
            complete_id: declared.as_ref().and_then(complete_id),
            drafts,
        })
    }
}

// Every line is scanned before any is validated, so a secret is reported even behind a bad line.
fn parse_lines(text: &str) -> Result<Vec<Value>, Refusal> {
    let parsed: Vec<Option<Value>> = text
        .lines()
        .map(|line| serde_json::from_str(line).ok())
        .collect();
    let is_secret = |record: &Option<Value>| record.as_ref().is_some_and(guard::holds_secret);
    if let Some(index) = parsed.iter().position(is_secret) {
        return Err(Refusal::at(index + 1, "secret_pattern"));
    }
    parsed
        .into_iter()
        .enumerate()
        .map(|(index, record)| record.ok_or(Refusal::at(index + 1, "malformed_json")))
        .collect()
}

fn complete_id(batch: &Value) -> Option<String> {
    let is_complete = batch["completeness"] == "complete";
    let id = batch["batch_id"].as_str().filter(|_| is_complete)?;
    Some(id.to_owned())
}
