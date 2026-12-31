# ADR-003: Bitemporal time and known-at

Status: Accepted

## Context

Ekifo must answer both "what was true at this time" and "what did we know about
it at that point". Source clocks are wrong in ordinary ways, and time text is
often less precise than an instant.

## Decision

### Representation

Stored instants are integer UTC microseconds since the Unix epoch, in fields
named `*_us`. The original time text and its precision are kept beside the
normalized value, so "a day" is not silently turned into an exact midnight.

### Clock skew clamp

`observed` and `reported` assertions describe what has already happened. One
whose time is later than `ingested_us + skew` is excluded from resolution. It
stays in the journal and remains inspectable. `skew` is a named value in the
active policy (ADR-002, `policy.activated`), not a constant scattered in code.
`predicted`, `intended` and `simulated` assertions may refer to the future.

### Two axes on projections

| Axis | Fields | Question |
| --- | --- | --- |
| Valid time | `valid_from_us`, `valid_to_us` | When was this true in the world? |
| Knowledge time | `known_from`, `known_to` | Over which journal positions did this database hold it? |

Intervals are half-open. `known_from` and `known_to` are local journal `seq`
values, not wall clock times. A correction closes the old row on the knowledge
axis and adds a new one. Nothing is overwritten.

### Historical queries are explicit

A historical query states `(valid_at, known_at_seq, evaluated_at)`:

- `valid_at`: the world instant asked about, in microseconds
- `known_at_seq`: the local journal position whose knowledge is used
- `evaluated_at`: the instant used to compute freshness, in microseconds

No historical query reads the wall clock implicitly. `known_at_seq` is meaningful
only inside one world database. To carry it elsewhere, export the event ID or
`(origin_id, origin_seq)` at that position (ADR-004, ADR-006).

### Containment invariants

Over every overlapping valid-time interval:

- an entity has at most one spatial parent
- the `contains` graph has no cycle

The write path checks both with an interval-aware recursive common table
expression: a path counts as a cycle only if all of its edges hold at a common
instant.

### Bounded traversal

Graph traversal for queries is a breadth-first search in Rust with a visited set
and caps on depth, node count and edge count. When a cap cuts the result off, the
response says so with `truncated`. A partial graph is never presented as whole.

## Consequences

- Late and corrected data is normal and does not rewrite what was known before.
- Callers of history must supply three parameters.
- Containment writes cost more than plain inserts.
