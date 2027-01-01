-- The scenario stream (ADR-006). It is not part of the journal, its digest or its bundles.
CREATE TABLE IF NOT EXISTS scenario_events (
    position INTEGER PRIMARY KEY CHECK (position > 0),
    scenario_id TEXT NOT NULL UNIQUE,
    event_type TEXT NOT NULL CHECK (event_type = 'scenario.created'),
    recorded_us INTEGER NOT NULL,
    content_hash TEXT NOT NULL,
    payload TEXT NOT NULL
) STRICT;

CREATE TRIGGER IF NOT EXISTS scenario_events_no_update BEFORE UPDATE ON scenario_events
BEGIN SELECT RAISE(ABORT, 'scenario stream is append-only'); END;

CREATE TRIGGER IF NOT EXISTS scenario_events_no_delete BEFORE DELETE ON scenario_events
BEGIN SELECT RAISE(ABORT, 'scenario stream is append-only'); END;

-- REPLACE skips delete triggers unless recursive_triggers is on, which another connection may not set.
CREATE TRIGGER IF NOT EXISTS scenario_events_no_replace BEFORE INSERT ON scenario_events
WHEN EXISTS (
    SELECT 1 FROM scenario_events
    WHERE position = NEW.position OR scenario_id = NEW.scenario_id
)
BEGIN SELECT RAISE(ABORT, 'scenario stream is append-only'); END;
