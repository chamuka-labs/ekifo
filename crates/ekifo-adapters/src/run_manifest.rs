//! `ekifo.run_manifest.v0` records of compute and benchmark runs.

use std::collections::{BTreeMap, BTreeSet};

use ekifo_core::{Contract, canonical};
use serde::Deserialize;
use serde_json::{Number, Value, json};

use crate::MapError;
use crate::candidates::{Candidates, Revision};

const MICROS_PER_SECOND: i64 = 1_000_000;
const SHORT_ID: usize = 8;

pub struct ManifestOptions<'a> {
    pub source_id: &'a str,
    /// Raise it to send a corrected manifest of the same run.
    pub revision: i64,
    /// Entities that another source has already declared. All others are declared here.
    pub known: &'a [String],
}

#[derive(Deserialize)]
struct Manifest {
    run_ref: String,
    experiment_ref: String,
    node_ref: String,
    device_refs: Vec<String>,
    started_us: i64,
    ended_us: i64,
    duration_s: i64,
    status: String,
    metrics: Vec<Metric>,
    power: Option<Power>,
    artifacts: Vec<Artifact>,
}

#[derive(Deserialize)]
struct Metric {
    name: String,
    value: Number,
    unit: Option<String>,
}

#[derive(Deserialize)]
struct Power {
    mean_mw: i64,
    peak_mw: i64,
}

#[derive(Deserialize)]
struct Artifact {
    artifact_ref: String,
    path: String,
    sha256: String,
    bytes: i64,
}

/// Maps one manifest to a partial batch: a manifest says nothing about other runs.
pub fn map_run_manifest(text: &str, options: &ManifestOptions) -> Result<String, MapError> {
    let manifest = read_manifest(text)?;
    let batch = json!({
        "batch_id": format!("run-{}-{}", manifest.run_ref, options.revision),
        "completeness": "partial",
    });
    let mut out = Candidates::new(options.source_id, "Run manifests", batch)?;
    declare_entities(&mut out, &manifest, options.known)?;
    let run = &manifest.run_ref;
    let at_end = |key| Revision {
        key,
        rev: options.revision,
        from_us: manifest.ended_us,
    };
    // Structure holds from the start of the run, results from its end.
    let at_start = |key| Revision {
        from_us: manifest.started_us,
        ..at_end(key)
    };

    let devices = manifest.device_refs.iter().map(|id| ("references", id));
    let artifacts = manifest.artifacts.iter();
    let produced = artifacts.map(|artifact| ("produced", &artifact.artifact_ref));
    let placed = [
        ("part_of", &manifest.experiment_ref),
        ("runs_on", &manifest.node_ref),
    ];
    for (predicate, object) in placed.into_iter().chain(devices) {
        let key = format!("run/{run}/{predicate}/{object}");
        out.relation(at_start(key), [run, predicate, object])?;
    }
    for (predicate, object) in produced {
        let key = format!("run/{run}/{predicate}/{object}");
        out.relation(at_end(key), [run, predicate, object])?;
    }
    map_results(&mut out, &manifest, at_end)?;
    Ok(out.finish())
}

fn map_results(
    out: &mut Candidates,
    manifest: &Manifest,
    at_end: impl Fn(String) -> Revision,
) -> Result<(), MapError> {
    let run = &manifest.run_ref;
    for (property, value, unit) in [
        ("run.status", json!(manifest.status), None),
        ("run.duration", json!(manifest.duration_s), Some("s")),
    ] {
        let key = format!("run/{run}/{property}");
        out.component(at_end(key), run, property, value, unit)?;
    }
    for metric in measurements(manifest)? {
        let key = format!("run/{run}/{}", metric.name);
        let value = Value::Number(metric.value);
        out.observation(
            at_end(key),
            run,
            &metric.name,
            value,
            metric.unit.as_deref(),
        )?;
    }
    for artifact in &manifest.artifacts {
        let id = &artifact.artifact_ref;
        for (property, value, unit) in [
            ("artifact.path", json!(artifact.path), None),
            ("artifact.sha256", json!(artifact.sha256), None),
            ("artifact.bytes", json!(artifact.bytes), Some("By")),
        ] {
            // Keyed by run, because two runs can each report on one artifact.
            let key = format!("run/{run}/artifact/{id}/{property}");
            out.component(at_end(key), id, property, value, unit)?;
        }
    }
    Ok(())
}

fn read_manifest(text: &str) -> Result<Manifest, MapError> {
    let json = serde_json::from_str(text).map_err(|_| "the manifest is not JSON".to_owned())?;
    let invalid = "the manifest does not match ekifo.run_manifest.v0";
    let json = canonical::normalize(json).map_err(|_| invalid.to_owned())?;
    Contract::v0()
        .check_run_manifest(&json)
        .map_err(|_| invalid.to_owned())?;
    let manifest: Manifest = serde_json::from_value(json).map_err(|_| invalid.to_owned())?;
    let elapsed_us = manifest.ended_us - manifest.started_us;
    if elapsed_us < 0 || elapsed_us / MICROS_PER_SECOND != manifest.duration_s {
        return Err("duration_s disagrees with started_us and ended_us".into());
    }
    if manifest
        .power
        .as_ref()
        .is_some_and(|p| p.mean_mw > p.peak_mw)
    {
        return Err("power.mean_mw exceeds power.peak_mw".into());
    }
    let artifacts: BTreeSet<_> = manifest.artifacts.iter().map(|a| &a.artifact_ref).collect();
    if artifacts.len() != manifest.artifacts.len() {
        return Err("artifacts repeats an artifact_ref".into());
    }
    Ok(manifest)
}

fn declare_entities(
    out: &mut Candidates,
    manifest: &Manifest,
    known: &[String],
) -> Result<(), MapError> {
    let devices = manifest.device_refs.iter();
    let artifacts = manifest.artifacts.iter();
    let entities: BTreeMap<&String, (&str, &str)> = [
        (
            &manifest.experiment_ref,
            ("research.experiment", "Experiment"),
        ),
        (&manifest.run_ref, ("research.run", "Run")),
        (&manifest.node_ref, ("compute.node", "Node")),
    ]
    .into_iter()
    .chain(devices.map(|id| (id, ("physical.device", "Device"))))
    .chain(artifacts.map(|a| (&a.artifact_ref, ("artifact.record", "Artifact"))))
    .collect();
    for (id, (kind, label)) in entities {
        if known.contains(id) {
            continue;
        }
        // The end of a UUIDv7 is random. Its start is a time that neighbours share.
        let name = format!("{label} {}", &id[id.len() - SHORT_ID..]);
        out.entity(id, kind, &name)?;
    }
    Ok(())
}

/// Metrics and power under one set of names, none of which may repeat or replace a run's own fields.
fn measurements(manifest: &Manifest) -> Result<Vec<Metric>, MapError> {
    let power = manifest.power.iter().flat_map(|power| {
        [
            ("run.mean_power", power.mean_mw),
            ("run.peak_power", power.peak_mw),
        ]
    });
    let power = power.map(|(name, milliwatts)| Metric {
        name: name.into(),
        value: milliwatts.into(),
        unit: Some("mW".into()),
    });
    let metrics = manifest.metrics.iter().map(|metric| Metric {
        name: metric.name.clone(),
        value: metric.value.clone(),
        unit: metric.unit.clone(),
    });
    let all: Vec<Metric> = power.chain(metrics).collect();
    let mut names = BTreeSet::from(["run.status", "run.duration"]);
    if all.iter().all(|metric| names.insert(&metric.name)) {
        return Ok(all);
    }
    Err("metrics repeats a name or uses one that the mapper sets itself".into())
}
