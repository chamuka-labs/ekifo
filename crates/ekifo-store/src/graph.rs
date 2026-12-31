//! Graph rules on the write path, checked over overlapping valid-time intervals (ADR-003).

use ekifo_core::{Body, Claim, Contract, Delta, Event, Problem, Rejection, World};
use rusqlite::{Connection, params};

use crate::error::Result;

const SPATIAL_PREDICATE: &str = "contains";

/// `walk` carries the interval during which its whole path holds, so a cycle needs one common instant.
/// `UNION` drops repeated states, which ends the search even when paths meet again.
/// `CROSS JOIN` fixes the join order. Left alone, SQLite indexes every edge anew for each check.
const FINDS_CYCLE: &str = "
    WITH RECURSIVE walk (node, start_us, end_us) AS (
        SELECT object.canonical_id, edge.valid_from_us, IFNULL(edge.valid_to_us, ?4)
        FROM assertion_versions AS edge
        JOIN entities AS object ON object.entity_id = edge.object_id
        WHERE edge.version_id = ?1
        UNION
        SELECT object.canonical_id,
            MAX(walk.start_us, edge.valid_from_us),
            MIN(walk.end_us, IFNULL(edge.valid_to_us, ?4))
        FROM walk
        CROSS JOIN entities AS subject ON subject.canonical_id = walk.node
        CROSS JOIN assertion_versions AS edge ON edge.subject_id = subject.entity_id
        CROSS JOIN entities AS object ON object.entity_id = edge.object_id
        WHERE edge.known_to IS NULL AND edge.predicate = ?2 AND edge.lens = ?3
            AND MAX(walk.start_us, edge.valid_from_us) < MIN(walk.end_us, IFNULL(edge.valid_to_us, ?4))
    )
    SELECT EXISTS (
        SELECT 1 FROM walk WHERE start_us < end_us AND node = (
            SELECT subject.canonical_id FROM assertion_versions AS edge
            JOIN entities AS subject ON subject.entity_id = edge.subject_id
            WHERE edge.version_id = ?1
        )
    )";

const FINDS_OTHER_PARENT: &str = "
    SELECT EXISTS (
        SELECT 1 FROM assertion_versions AS own
        JOIN entities AS own_parent ON own_parent.entity_id = own.subject_id
        JOIN entities AS own_child ON own_child.entity_id = own.object_id
        JOIN entities AS child ON child.canonical_id = own_child.canonical_id
        JOIN assertion_versions AS other ON other.object_id = child.entity_id
        JOIN entities AS parent ON parent.entity_id = other.subject_id
        WHERE own.version_id = ?1 AND other.known_to IS NULL
            AND other.predicate = own.predicate AND other.lens = own.lens
            AND parent.canonical_id <> own_parent.canonical_id
            AND MAX(own.valid_from_us, other.valid_from_us)
                < MIN(IFNULL(own.valid_to_us, ?2), IFNULL(other.valid_to_us, ?2))
    )";

/// Refuses the event if any edge it opened breaks a graph rule.
///
/// This includes edges that a retraction makes longer again. An alias can join any two paths, so it
/// rechecks every open edge.
pub fn check(conn: &Connection, world: &World, event: &Event, delta: &Delta) -> Result<()> {
    let versions = world.versions();
    let changed: Vec<usize> = match event.body {
        Body::EntityAliased { .. } => (0..versions.len())
            .filter(|&i| versions[i].known_to.is_none())
            .collect(),
        _ => delta.opened.clone(),
    };
    let mut problems = Vec::new();
    for index in changed {
        problems.extend(edge_problems(conn, world, index)?);
    }
    Ok(Rejection::check(problems)?)
}

fn edge_problems(conn: &Connection, world: &World, index: usize) -> Result<Vec<Problem>> {
    let version = &world.versions()[index];
    let assertion = world.events()[version.event].assertion();
    let Some((assertion, Claim::Relation { predicate, .. })) = assertion.map(|a| (a, &a.claim))
    else {
        return Ok(Vec::new());
    };
    let rule = Contract::v0().vocabulary.predicate(predicate);
    let is_empty = version
        .valid_to_us
        .is_some_and(|end| end <= version.valid_from_us);
    if is_empty || !rule.is_some_and(|rule| rule.acyclic) {
        return Ok(Vec::new());
    }
    let version_id = i64::try_from(index).expect("version count fits in i64");
    let lens = ekifo_core::Lens::of(assertion.epistemic_kind).as_str();
    let is_spatial = predicate == SPATIAL_PREDICATE;
    let mut problems = Vec::new();
    let cycle: bool = conn
        .prepare_cached(FINDS_CYCLE)?
        .query_row(params![version_id, predicate, lens, i64::MAX], |row| {
            row.get(0)
        })?;
    if cycle {
        let code = if is_spatial {
            "containment_cycle"
        } else {
            "relation_cycle"
        };
        problems.push(Problem::new(code, &assertion.assertion_id));
    }
    let other_parent: bool = is_spatial
        && conn
            .prepare_cached(FINDS_OTHER_PARENT)?
            .query_row(params![version_id, i64::MAX], |row| row.get(0))?;
    if other_parent {
        problems.push(Problem::new(
            "multiple_spatial_parents",
            &assertion.assertion_id,
        ));
    }
    Ok(problems)
}
