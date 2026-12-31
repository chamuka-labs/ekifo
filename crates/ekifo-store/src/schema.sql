-- The journal. Rows are only ever added.
CREATE TABLE world (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    name TEXT NOT NULL,
    origin_id TEXT NOT NULL,
    vocabulary_version TEXT NOT NULL,
    -- What a scoped copy lacks, as JSON. All zero for a complete journal.
    omitted TEXT NOT NULL
) STRICT;

CREATE TABLE events (
    seq INTEGER PRIMARY KEY CHECK (seq > 0),
    event_id TEXT NOT NULL UNIQUE,
    event_type TEXT NOT NULL,
    ingested_us INTEGER NOT NULL,
    origin_id TEXT NOT NULL,
    origin_seq INTEGER NOT NULL,
    source_id TEXT NOT NULL,
    record_key TEXT NOT NULL,
    record_rev INTEGER NOT NULL,
    record_part INTEGER NOT NULL,
    record_order INTEGER NOT NULL,
    content_hash TEXT NOT NULL,
    UNIQUE (origin_id, origin_seq),
    UNIQUE (source_id, record_key, record_rev, record_part)
) STRICT;

CREATE TABLE event_payloads (
    seq INTEGER PRIMARY KEY REFERENCES events (seq),
    structure TEXT NOT NULL,
    content TEXT
) STRICT;

CREATE TRIGGER events_no_update BEFORE UPDATE ON events
BEGIN SELECT RAISE(ABORT, 'journal is append-only'); END;

CREATE TRIGGER events_no_delete BEFORE DELETE ON events
BEGIN SELECT RAISE(ABORT, 'journal is append-only'); END;

-- REPLACE skips delete triggers unless recursive_triggers is on, which another connection may not set.
CREATE TRIGGER events_no_replace BEFORE INSERT ON events
WHEN EXISTS (SELECT 1 FROM events WHERE seq = NEW.seq)
    OR EXISTS (SELECT 1 FROM events WHERE event_id = NEW.event_id)
    OR EXISTS (SELECT 1 FROM events WHERE origin_id = NEW.origin_id AND origin_seq = NEW.origin_seq)
    OR EXISTS (
        SELECT 1 FROM events
        WHERE source_id = NEW.source_id AND record_key = NEW.record_key
            AND record_rev = NEW.record_rev AND record_part = NEW.record_part
    )
BEGIN SELECT RAISE(ABORT, 'journal is append-only'); END;

CREATE TRIGGER payloads_no_delete BEFORE DELETE ON event_payloads
BEGIN SELECT RAISE(ABORT, 'journal is append-only'); END;

CREATE TRIGGER payloads_no_replace BEFORE INSERT ON event_payloads
WHEN EXISTS (SELECT 1 FROM event_payloads WHERE seq = NEW.seq)
BEGIN SELECT RAISE(ABORT, 'journal is append-only'); END;

-- The one permitted change: removing content that a payload.redacted event already names (ADR-004).
CREATE TRIGGER payloads_only_redact BEFORE UPDATE ON event_payloads
WHEN NEW.content IS NOT NULL
    OR NEW.seq IS NOT OLD.seq
    OR NEW.structure IS NOT OLD.structure
    OR NOT EXISTS (
        SELECT 1 FROM events AS redaction
        JOIN event_payloads AS payload ON payload.seq = redaction.seq
        WHERE redaction.event_type = 'payload.redacted'
            AND json_extract(payload.structure, '$.target_event_id')
                = (SELECT event_id FROM events WHERE seq = OLD.seq)
    )
BEGIN SELECT RAISE(ABORT, 'journal is append-only'); END;

-- Projections. Everything below can be rebuilt from the journal.
CREATE TABLE entities (
    entity_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    name TEXT,
    canonical_id TEXT NOT NULL,
    known_from INTEGER NOT NULL
) STRICT;

CREATE INDEX entities_by_canonical ON entities (canonical_id);

CREATE TABLE assertion_versions (
    version_id INTEGER PRIMARY KEY,
    seq INTEGER NOT NULL,
    assertion_id TEXT NOT NULL,
    source_id TEXT NOT NULL,
    epistemic_kind TEXT NOT NULL,
    lens TEXT NOT NULL,
    subject_id TEXT NOT NULL,
    predicate TEXT,
    object_id TEXT,
    property TEXT,
    value TEXT,
    unit TEXT,
    valid_from_us INTEGER NOT NULL,
    valid_to_us INTEGER,
    clamped INTEGER NOT NULL,
    known_from INTEGER NOT NULL,
    known_to INTEGER
) STRICT;

CREATE INDEX versions_by_subject ON assertion_versions (subject_id, predicate);
CREATE INDEX versions_by_object ON assertion_versions (object_id) WHERE object_id IS NOT NULL;
CREATE INDEX versions_by_assertion ON assertion_versions (assertion_id);
