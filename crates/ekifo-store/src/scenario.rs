//! The baseline a scenario reads and the stream it is recorded in (ADR-006).
//!
//! They use different connections. SQLite refuses every write on the first, and every write outside the
//! scenario stream on the second.

use std::path::Path;

use ekifo_core::{
    Anchors, At, Outcome, Refusal, Rejection, Scenario, ScenarioSpec, World,
    canonical::{normalize, sha256, to_canonical},
    guard::holds_secret,
};
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::{Connection, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::error::{Error, Result};
use crate::{connect_existing, load_world};

const STREAM: &str = "scenario_events";
const CREATED: &str = "scenario.created";

/// A world that can be read and not written.
pub struct Baseline {
    conn: Connection,
    world: World,
}

/// A recorded scenario. Results are not stored, because a copy would outlive a redaction of its inputs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedScenario {
    #[serde(flatten)]
    pub scenario: Scenario,
    /// Digest of the results when the scenario was recorded.
    pub result_hash: String,
}

impl SavedScenario {
    /// Whether running the scenario again gave what it gave when it was recorded.
    pub fn is_reproduced_by(&self, outcome: &Outcome) -> bool {
        self.result_hash == outcome.result_hash
    }
}

impl Baseline {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = connect_existing(path)?;
        conn.pragma_update(None, "query_only", true)?;
        let (world, _) = load_world(&conn)?;
        Ok(Self { conn, world })
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    /// Every recorded scenario, oldest first.
    pub fn scenarios(&self) -> Result<Vec<SavedScenario>> {
        let exists =
            "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)";
        if !self.conn.query_row(exists, [STREAM], |row| row.get(0))? {
            return Ok(Vec::new());
        }
        let select =
            "SELECT scenario_id, content_hash, payload FROM scenario_events ORDER BY position";
        let mut statement = self.conn.prepare(select)?;
        let mut rows = statement.query([])?;
        let mut scenarios = Vec::new();
        while let Some(row) = rows.next()? {
            scenarios.push(read_row(row)?);
        }
        Ok(scenarios)
    }

    pub fn scenario(&self, scenario_id: &str) -> Result<SavedScenario> {
        let mut scenarios = self.scenarios()?.into_iter();
        scenarios
            .find(|saved| saved.scenario.scenario_id == scenario_id)
            .ok_or_else(|| Error::Unusable(format!("there is no scenario {scenario_id}")))
    }
}

fn read_row(row: &Row) -> Result<SavedScenario> {
    let scenario_id: String = row.get("scenario_id")?;
    let damaged =
        |reason: &str| Error::Unusable(format!("scenario {scenario_id} is damaged: {reason}"));
    let payload: String = row.get("payload")?;
    if sha256(payload.as_bytes()) != row.get::<_, String>("content_hash")? {
        return Err(damaged("it does not match its digest"));
    }
    let saved: SavedScenario =
        serde_json::from_str(&payload).map_err(|error| damaged(&error.to_string()))?;
    if saved.scenario.scenario_id != scenario_id {
        return Err(damaged("its payload names another scenario"));
    }
    Ok(saved)
}

/// The only way to record a scenario. It cannot reach the journal.
pub struct ScenarioWriter {
    conn: Connection,
}

impl ScenarioWriter {
    /// Prepares the stream. A world made before scenarios existed gets one here.
    pub fn open(path: &Path) -> Result<Self> {
        let mut conn = connect_existing(path)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(include_str!("scenarios.sql"))?;
        tx.commit()?;
        conn.authorizer(Some(only_the_stream))?;
        Ok(Self { conn })
    }

    /// Pins `spec` to the baseline at `at`, runs it and records it. A refused scenario records nothing.
    pub fn create(
        &mut self,
        baseline: &Baseline,
        spec: ScenarioSpec,
        at: At,
        now_us: i64,
    ) -> Result<(SavedScenario, Outcome)> {
        // A scenario cannot be redacted, so a credential must not get in (GEN-12).
        if holds_credential(&spec) {
            return Err(Error::Refused(Refusal::whole("secret_pattern")));
        }
        let scenario = Scenario {
            scenario_id: Uuid::now_v7().to_string(),
            anchors: Anchors::pin(baseline.world(), at)?,
            spec,
        };
        let outcome = scenario.run(baseline.world())?;
        let saved = SavedScenario {
            scenario,
            result_hash: outcome.result_hash.clone(),
        };
        self.record(&saved, now_us)?;
        Ok((saved, outcome))
    }

    fn record(&mut self, saved: &SavedScenario, now_us: i64) -> Result<()> {
        let json: Value = serde_json::to_value(saved).expect("a scenario is plain JSON");
        let json = normalize(json).map_err(|error| Rejection::one("schema_violation", error))?;
        let payload = to_canonical(&json);
        self.conn.execute(
            "INSERT INTO scenario_events
                (position, scenario_id, event_type, recorded_us, content_hash, payload)
            VALUES ((SELECT IFNULL(MAX(position), 0) + 1 FROM scenario_events), ?1, ?2, ?3, ?4, ?5)",
            params![
                saved.scenario.scenario_id,
                CREATED,
                now_us,
                sha256(payload.as_bytes()),
                payload,
            ],
        )?;
        Ok(())
    }
}

fn holds_credential(spec: &ScenarioSpec) -> bool {
    let whole = serde_json::to_value(spec).expect("a spec is plain JSON");
    // Shaped like an ingest payload, so that a property named like a credential is caught.
    let mut claims = spec.assume.iter().map(|assumed| {
        json!({
            "structure": { "property": assumed.property },
            "content": { "value": assumed.value },
        })
    });
    holds_secret(&whole) || claims.any(|claim| holds_secret(&claim))
}

/// Reading is free. Anything else is refused unless it adds a row to the stream.
fn only_the_stream(context: AuthContext<'_>) -> Authorization {
    match context.action {
        AuthAction::Select
        | AuthAction::Read { .. }
        | AuthAction::Function { .. }
        | AuthAction::Transaction { .. } => Authorization::Allow,
        AuthAction::Insert { table_name } if table_name == STREAM => Authorization::Allow,
        _ => Authorization::Deny,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    const WRITES: [&str; 5] = [
        "INSERT INTO events SELECT * FROM events",
        "UPDATE world SET name = 'changed'",
        "DELETE FROM assertion_versions",
        "DROP TABLE entities",
        "PRAGMA query_only = 0",
    ];

    fn world(dir: &tempfile::TempDir) -> std::path::PathBuf {
        let path = dir.path().join("world.db");
        Store::create(&path, "isolated").unwrap();
        path
    }

    #[test]
    fn the_baseline_connection_cannot_write_anything() {
        let dir = tempfile::tempdir().unwrap();
        let path = world(&dir);
        drop(ScenarioWriter::open(&path).unwrap());
        let baseline = Baseline::open(&path).unwrap();
        let add_scenario =
            "INSERT INTO scenario_events VALUES (1, 'a', 'scenario.created', 0, '', '')";
        for sql in WRITES[..4].iter().chain([&add_scenario]) {
            let error = baseline.conn.execute(sql, []).unwrap_err().to_string();
            assert!(error.contains("readonly"), "{sql}: {error}");
        }
    }

    #[test]
    fn the_scenario_connection_can_only_add_to_its_stream() {
        let dir = tempfile::tempdir().unwrap();
        let path = world(&dir);
        let writer = ScenarioWriter::open(&path).unwrap();
        let on_the_stream = [
            "UPDATE scenario_events SET payload = ''",
            "DELETE FROM scenario_events",
            "DROP TABLE scenario_events",
        ];
        for sql in WRITES.iter().chain(&on_the_stream) {
            let error = writer.conn.execute_batch(sql).unwrap_err().to_string();
            assert!(error.contains("not authorized"), "{sql}: {error}");
        }
    }
}
