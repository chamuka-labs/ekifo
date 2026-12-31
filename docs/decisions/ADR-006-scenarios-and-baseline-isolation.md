# ADR-006: Scenarios and baseline isolation

Status: Accepted

## Context

People need to ask "what if" without any chance of the answer leaking into the
record of what is true.

## Decision

### Separate stream

Scenario changes go to a separate append-only `scenario_events` stream. Running a
scenario does not append to the live journal and does not change its head or
hash. Claims produced by a scenario have `epistemic_kind` `simulated`
(ADR-002), so they cannot win a current-state query.

### Mechanical read-only baseline

Isolation is enforced by construction, not by care:

- the baseline is read through a SQLite connection with `query_only = 1`
- the Rust code holds it as a read-only view type that exposes no write methods

The scenario writer is a different connection that writes only to the scenario
stream.

### Baseline anchors

A scenario records the baseline it was built on:

| Anchor | Meaning |
| --- | --- |
| `known_at_seq` | Knowledge position of the baseline |
| `valid_at` | World instant, in microseconds |
| `evaluated_at` | Instant used for freshness, in microseconds |
| `policy_version` | Resolution policy used |
| `model_version` | Scenario model used |

`seq` is local, so an exported scenario states the `known_at_seq` position by its
event ID and `(origin_id, origin_seq)`.

### Deterministic energy math

Power is integer milliwatts and duration is integer seconds. Energy is their
product in integer millijoules, computed with checked arithmetic. No floating
point is used in scenario energy math, so x86-64 and arm64 give identical
results. Any division states its rounding rule.

## Consequences

- A scenario can be rerun and compared because its inputs are pinned.
- Promoting a scenario result to reality requires new assertions entered as
  intent or observation through the normal write path. There is no merge.
