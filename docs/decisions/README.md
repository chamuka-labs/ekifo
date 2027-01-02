# Architecture decision records

These records freeze the G0 decisions for Ekifo. An accepted record is changed
only by a later record that supersedes it. Typo and link fixes are fine.

| ADR | Subject | Status |
| --- | --- | --- |
| [001](ADR-001-identity-and-vocabulary.md) | Identity and vocabulary | Accepted |
| [002](ADR-002-assertion-epistemics-and-resolution.md) | Assertion epistemics and resolution | Accepted |
| [003](ADR-003-bitemporal-time-and-known-at.md) | Bitemporal time and known-at | Accepted |
| [004](ADR-004-journal-envelope-idempotency-and-redaction.md) | Journal envelope, idempotency and redaction | Accepted, peer promise narrowed by 009 |
| [005](ADR-005-tablet-ui-transport-and-security.md) | Tablet UI, transport and security | Accepted, packaging spike pending |
| [006](ADR-006-scenarios-and-baseline-isolation.md) | Scenarios and baseline isolation | Accepted |
| [007](ADR-007-adapter-ndjson-and-harvester-contract.md) | Adapter NDJSON and harvester contract | Accepted |
| [008](ADR-008-oss-boundary-licensing-and-fixtures.md) | OSS boundary, licensing and fixtures | Accepted |
| [009](ADR-009-one-writer-per-world.md) | One writer per world, and what peers exchange | Accepted, late batches now guarded by 010 |
| [010](ADR-010-guarded-complete-snapshots.md) | Late and shrunken snapshots | Accepted |

## Shared terms

| Term | Fixed set | Defined in |
| --- | --- | --- |
| Entity kinds (9) | `person.actor`, `physical.space`, `physical.device`, `compute.node`, `software.service`, `research.experiment`, `research.run`, `intent.item`, `artifact.record` | ADR-001 |
| Predicates (9) | `contains`, `part_of`, `runs_on`, `measures`, `depends_on`, `contributes_to`, `produced`, `tests`, `references` | ADR-001 |
| Epistemic kinds (6) | `observed`, `reported`, `inferred`, `predicted`, `intended`, `simulated` | ADR-002 |
| Resolution axes (4) | `value`, `freshness`, `source_health`, `epistemic_kind` | ADR-002 |
| Time | integer UTC microseconds, `*_us` fields | ADR-003 |
| SQLite pragmas and envelope | see the record | ADR-004 |
