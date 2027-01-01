//! Task lists exported from an HQ task tracker.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::MapError;
use crate::candidates::{Candidates, Revision, entity_id};
use crate::time::parse_utc_us;

const INTENT: &str = "intent.item";

pub struct SnapshotOptions<'a> {
    pub source_id: &'a str,
    /// When the snapshot was taken, as RFC 3339 UTC text. It identifies the batch.
    pub exported_at: &'a str,
    /// The snapshot holds every task of this source, so a missing one is gone.
    pub complete: bool,
}

/// The only fields that are read. Everything else in a snapshot, such as paths and hosts, stays out.
#[derive(Deserialize)]
struct Task {
    id: String,
    title: String,
    status: String,
    version: i64,
    updated_at: String,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    initiative_id: Option<String>,
}

/// Maps a JSON array of tasks, or an object with a `tasks` array.
pub fn map_hq_snapshot(text: &str, options: &SnapshotOptions) -> Result<String, MapError> {
    let tasks = read_tasks(text)?;
    if options.complete && tasks.is_empty() {
        // More likely a failed export than a tracker that lost every task.
        return Err("a complete snapshot with no tasks would retract everything".into());
    }
    let exported_us = parse_utc_us(options.exported_at)
        .ok_or("the export time is not RFC 3339 UTC, such as 2030-01-31T08:00:00Z")?;
    let completeness = if options.complete {
        "complete"
    } else {
        "partial"
    };
    let batch = json!({
        "batch_id": format!("snapshot-{exported_us}"),
        "completeness": completeness,
    });
    let mut out = Candidates::new(options.source_id, "Task tracker snapshot", batch)?;
    let ids = declare_entities(&mut out, options.source_id, &tasks)?;
    for (index, task) in tasks.iter().enumerate() {
        let from_us = parse_utc_us(&task.updated_at)
            .ok_or_else(|| format!("task {}: updated_at is not RFC 3339 UTC", index + 1))?;
        map_task(&mut out, &ids, task, from_us)
            .map_err(|error| format!("task {}: {error}", index + 1))?;
    }
    Ok(out.finish())
}

fn read_tasks(text: &str) -> Result<Vec<Task>, MapError> {
    let mut json: Value =
        serde_json::from_str(text).map_err(|_| "the snapshot is not JSON".to_owned())?;
    let list = match json.get_mut("tasks") {
        Some(tasks) => tasks.take(),
        None => json,
    };
    let Value::Array(items) = list else {
        return Err("the snapshot has no list of tasks".into());
    };
    let mut tasks: Vec<Task> = Vec::with_capacity(items.len());
    let mut seen = std::collections::HashSet::new();
    for (index, item) in items.into_iter().enumerate() {
        // The parser's own message can quote a value.
        let task: Task = serde_json::from_value(item).map_err(|_| {
            let needed = "id, title, status, version and updated_at";
            format!("task {} lacks {needed} in the expected form", index + 1)
        })?;
        if !seen.insert(task.id.clone()) {
            return Err(format!("task {} repeats an earlier ID", index + 1));
        }
        tasks.push(task);
    }
    Ok(tasks)
}

/// Entity IDs by what the tracker calls the thing: its type and its ID.
type Ids<'t> = BTreeMap<(&'static str, &'t str), String>;

/// Declares tasks and everything they refer to. What a partial snapshot leaves out is known by ID only.
fn declare_entities<'t>(
    out: &mut Candidates,
    source_id: &str,
    tasks: &'t [Task],
) -> Result<Ids<'t>, MapError> {
    let mut ids = Ids::new();
    for task in tasks {
        let dependencies = task.depends_on.iter().map(|id| ("Task", id.as_str()));
        let initiative = task
            .initiative_id
            .iter()
            .map(|id| ("Initiative", id.as_str()));
        let named = std::iter::once(("Task", task.id.as_str()));
        for thing in named.chain(dependencies).chain(initiative) {
            ids.insert(thing, entity_id(source_id, thing.0, thing.1));
        }
    }
    for ((label, external_id), id) in &ids {
        out.entity(id, INTENT, &format!("{label} {external_id}"))?;
    }
    Ok(ids)
}

fn map_task(out: &mut Candidates, ids: &Ids, task: &Task, from_us: i64) -> Result<(), MapError> {
    let entity = &ids[&("Task", task.id.as_str())];
    let revision = |key| Revision {
        key,
        rev: task.version,
        from_us,
    };
    for (property, value) in [("title", &task.title), ("status", &task.status)] {
        let key = format!("task/{}/{property}", task.id);
        let property = format!("intent.{property}");
        out.component(revision(key), entity, &property, json!(value), None)?;
    }
    for dependency in &task.depends_on {
        let key = format!("task/{}/depends_on/{dependency}", task.id);
        let object = &ids[&("Task", dependency.as_str())];
        out.relation(revision(key), [entity, "depends_on", object])?;
    }
    if let Some(initiative) = &task.initiative_id {
        let key = format!("task/{}/initiative", task.id);
        let object = &ids[&("Initiative", initiative.as_str())];
        out.relation(revision(key), [entity, "part_of", object])?;
    }
    Ok(())
}
