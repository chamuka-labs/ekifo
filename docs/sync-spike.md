# Sync spike report

The report-only gate of [ADR-008](decisions/ADR-008-oss-boundary-licensing-and-fixtures.md). It asks whether
two worlds could exchange journals. **No sync feature ships with it**, and no network or external
transport was used: segments pass between two databases in one process.

Run it with:

```
cargo test -p ekifo-store --test sync_spike -- --nocapture
```

Each of two worlds writes its own stream without hearing from the other. Each stream is packed into
bundles of at most 512 KiB, cut into segments of at most 64 KiB and accepted into a new database.

## Results

| Case | `bytes_arrived` | `events_accepted` | `state_converged` | What differs |
| --- | --- | --- | --- | --- |
| Independent claims, several bundles, segments reversed and repeated | yes | yes | yes | |
| One segment lost | no | no | no | |
| One byte changed | no | no | no | |
| Sender skips one `origin_seq` | yes | no | no | |
| Both sides resolve the same conflict, differently | yes | yes | **no** | `value` |
| Both sides activate a policy | yes | yes | **no** | `freshness` |
| A claim is ahead of its writer's clock, but not of the receiver's | yes | yes | **no** | `value`, `freshness`, `epistemic_kind` |
| A monitored source is heard of later by the receiver | yes | yes | **no** | `source_health` |

## Findings

1. The size limits and the single writer rule work. A gapless `origin_seq` catches an event that was left
   out even though every byte arrived.
2. Claims converge, because their order never uses the local `seq`
   ([ADR-004](decisions/ADR-004-journal-envelope-idempotency-and-redaction.md)).
3. Conflict decisions and policies do not. The one with the highest local `seq` is in force, and each side
   gives its own events a lower `seq` than those it receives. The code follows
   [ADR-002](decisions/ADR-002-assertion-epistemics-and-resolution.md), which picks the latest decision at or
   before `known_at_seq`. That rule and the one in ADR-004, that two databases with the same events resolve
   them the same way, cannot both hold between peers.
4. The clock skew clamp and source health use `ingested_us`, which is the time of local acceptance. Two
   databases accept the same event at different times, so they can judge it differently.

## What was decided

[ADR-009](decisions/ADR-009-one-writer-per-world.md): journals are not merged. One database writes a world, so
its positions and acceptance times settle findings 3 and 4. Other devices send it claims as ingest batches and
hold copies of its journal. A bundle is a copy of one world, not a way to merge two.

Not examined: partial journals, redactions that travel, aliases or graph rules broken by concurrent writes,
authentication and real transports.
