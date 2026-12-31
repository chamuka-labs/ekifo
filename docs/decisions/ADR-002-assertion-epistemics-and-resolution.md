# ADR-002: Assertion epistemics and resolution

Status: Accepted

## Context

A value without its provenance cannot be trusted or disputed. "The device is
on" means something different when a sensor saw it, a person said it, a rule
derived it or a plan hopes for it.

## Decision

### Assertion record

Every claim about the world is an assertion with these fields, in addition to its
subject, property or predicate, and value:

| Field | Meaning |
| --- | --- |
| `epistemic_kind` | How the claim is known (below) |
| `unit` | Unit of the value, when the value has one |
| `quality` | The source's statement of how good the reading is |
| `valid_from_us` | Start of the period the claim is about, inclusive |
| `valid_to_us` | End of that period, exclusive; absent means open |
| `event_id` | The journal event that introduced the assertion |
| derivation inputs | For derived claims, the IDs of the assertions used and the rule or model version |

### Epistemic kinds

There are six: `observed`, `reported`, `inferred`, `predicted`, `intended`,
`simulated`.

`intended`, `predicted` and `simulated` can never win a current-state query. They
are visible through queries that ask for plans, forecasts or simulations.

### Epistemic laundering guard

Processing a claim must not make it look better known than it is.

- A derived assertion is never `observed` or `reported`.
- If any input is `simulated`, `predicted` or `intended`, the output is one of
  those kinds. It is never `inferred`.
- Importing, copying or re-ingesting an assertion keeps its kind.

### Resolution

A query answers with a `Resolution` made of four orthogonal axes. No axis is
folded into another.

| Axis | Values |
| --- | --- |
| `value` | `Known`, `Conflict`, `Unknown`, `Redacted` |
| `freshness` | `Fresh`, `Stale { since }`, `NotApplicable` |
| `source_health` | `Reachable`, `Unreachable { since }`, `NotMonitored` |
| `epistemic_kind` | `observed`, `reported`, `inferred`, `predicted`, `intended`, `simulated` |

- `value` is `Conflict` when the active policy cannot choose between
  disagreeing assertions. All candidates are returned with their provenance.
- `freshness` is computed at query time against an explicit `evaluated_at`. It is
  never stored in a projection, because a stored "fresh" goes wrong by itself.
- `source_health` describes the source, not the value. A value can be `Fresh`
  from a source that has since become `Unreachable`.
- `epistemic_kind` is that of the winning assertion. With no single winner
  (`Unknown`, `Conflict`) it is absent on the resolution, and each returned
  candidate carries its own.

### One write path per property

A property has exactly one write path. `component_set` does not mutate state
directly: it emits assertions, which the journal records and projections resolve
like any other.

### Event types added to v0

The v0 event set includes these, which an earlier draft lacked:

| Event type | Effect |
| --- | --- |
| `assertion.retracted` | Withdraws an assertion without deleting history |
| `conflict.resolved` | Records an explicit choice between conflicting assertions |
| `source.registered` | Declares a source before its assertions are accepted |
| `policy.activated` | Selects the resolution policy version in force |
| `payload.redacted` | Records removal of event content (ADR-004) |
| `entity.aliased` | Joins two entity IDs (ADR-001) |

## Consequences

- Consumers must render four axes, not one status flag (ADR-005).
- The same data can be `Fresh` in one query and `Stale` in the next with no
  write in between.
