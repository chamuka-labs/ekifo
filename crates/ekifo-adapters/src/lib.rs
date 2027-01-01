#![forbid(unsafe_code)]
//! Maps snapshots of other tools to `ekifo.ingest.v0` lines.
//!
//! The mappers are pure: text in, NDJSON out. The engine knows nothing about them (ADR-007).

mod candidates;
mod hq_snapshot;
mod run_manifest;
mod time;

pub use hq_snapshot::{SnapshotOptions, map_hq_snapshot};
pub use run_manifest::{ManifestOptions, map_run_manifest};

/// Why an input could not be mapped. It names fields and positions, never values.
pub type MapError = String;
