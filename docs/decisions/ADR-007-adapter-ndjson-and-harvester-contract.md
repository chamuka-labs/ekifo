# ADR-007: Adapter NDJSON and harvester contract

Status: Accepted

## Context

Data arrives from many tools. Linking their libraries into the core would tie
the engine to particular products.

## Decision

### Process boundary

Adapters are separate processes that write versioned NDJSON candidates, one JSON
object per line, to:

```
ekifo ingest --source <id> -
```

A line is a candidate, not a fact. The core validates it against the registered
source (`source.registered`), the vocabulary (ADR-001) and the assertion rules
(ADR-002) before it becomes an event.

Each candidate carries the contract version and is keyed by
`(source_id, record_key, record_rev, record_part)`, with `record_order` and the
`content_hash`, the digest of its RFC 8785 canonical payload. Idempotency follows
ADR-004.

### Harvester

`ekifo harvest <dir>` is a thin wrapper that feeds files from a drop folder to
the same ingest path.

- Producers write under a temporary name and publish with an atomic rename, so a
  half-written file is never read.
- Size limits and secret pattern checks run before parsing into the world.
- Rejected files move to `_quarantine/` with a sanitized error code. Raw payload
  is never written to logs.
- A batch declares itself complete or partial. In a complete batch, a
  previously seen record that is missing may be treated as gone, and that is
  recorded as `assertion.retracted`. In a partial batch, absence means nothing.

A complete batch that fails validation is not treated as complete.

Quarantined files still hold their original content. The operator owns their
retention and removal.

### Product neutrality

The core knows the contract and nothing about any particular product.
Integrations live behind the public contract, inside or outside this repository.

## Consequences

- Any language can write an adapter.
- Adapters must produce stable record keys and revisions.
- The secret check is a safety net, not a guarantee.
