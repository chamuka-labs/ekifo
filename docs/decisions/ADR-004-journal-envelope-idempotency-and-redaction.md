# ADR-004: Journal envelope, idempotency and redaction

Status: Accepted

## Context

The journal is the source of truth. It has to survive crashes, accept the same
input twice without duplicating it, stay verifiable and still allow sensitive
content to be removed.

## Decision

### Storage

Each world is one SQLite database file, opened with:

| Setting | Value |
| --- | --- |
| `journal_mode` | `WAL` |
| `synchronous` | `FULL` |
| `foreign_keys` | `ON` |
| `recursive_triggers` | `ON` |
| `secure_delete` | `ON` |

Write transactions start with `BEGIN IMMEDIATE`. Backups use the SQLite backup
API or `VACUUM INTO`. Copying a live database file is not a backup.

The read-only scenario connection adds `query_only = 1` (ADR-006).

### Payloads

Event payloads are stored in `event_payloads` as canonical JSON (RFC 8785).
Each payload is separable into:

- `structure`: identifiers, types, predicates and times needed to replay
- `content`: values and free text that may be redacted

JSONB is used only in projections, never in the journal.

### Envelope

| Field | Meaning |
| --- | --- |
| `seq` | Local append position in this database |
| `event_id` | Identity of the event |
| `event_type` | What happened |
| `ingested_us` | When this database accepted it |
| `origin_id`, `origin_seq` | The writer that first recorded it, and its position in that writer's stream |
| `source_id` | The registered source |
| `record_key` | The source's identifier for the record |
| `record_rev` | The source's revision of that record |
| `record_part` | Which part of the revision this event carries |
| `record_order` | The source's ordering of revisions and parts |
| `content_hash` | Digest of the canonical payload |

### Idempotency

Input is identified by `(source_id, record_key, record_rev, record_part)`.

- Same identity and same `content_hash`: already accepted, nothing is appended.
- Same identity and different `content_hash`: an error, reported and not applied.
- New identity: appended, even if the content equals an earlier state.

The last rule keeps status reverts. `todo -> doing -> todo` is three events,
because the third is a new revision. A content hash alone never deduplicates.

### Ordering between peers

`seq` is local. It is never used to break ties between data from different
peers. Cross-peer ordering uses `record_order` within a source and
`(origin_id, origin_seq)` within an origin, so two databases holding the same
events resolve them the same way.

### Redaction

Redaction removes `content` and appends a `payload.redacted` event. `structure`
and the envelope, including the original `content_hash`, remain so the history
stays replayable. Affected values resolve as `Redacted` (ADR-002), and
projections are rebuilt so that no copy survives in them.

`secure_delete` covers freed pages in the database. It does not reach WAL files
that are not yet checkpointed, backups, exports or filesystem snapshots.
Redaction must checkpoint the WAL, and the operator is responsible for old
copies. A retained `content_hash` can confirm a guess at low-entropy content.

## Consequences

- `synchronous = FULL` trades write speed for durability.
- Sources must supply stable keys and revisions (ADR-007).
