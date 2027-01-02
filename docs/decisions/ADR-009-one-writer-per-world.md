# ADR-009: One writer per world, and what peers exchange

Status: Proposed

## Context

[ADR-004](ADR-004-journal-envelope-idempotency-and-redaction.md) says that two
databases holding the same events resolve them the same way.
[ADR-002](ADR-002-assertion-epistemics-and-resolution.md) puts the latest
conflict decision in force by journal position, which is local to one database,
and [ADR-003](ADR-003-bitemporal-time-and-known-at.md) judges the clock skew
clamp by the time this database accepted the event. Both cannot be true when two
databases write apart and then merge.

The [sync spike](../sync-spike.md) merged two journals by hand. Every event was
accepted and the two still answered differently after concurrent decisions,
concurrent policies, a claim dated ahead of one clock, and a monitored source.
Claims alone converged.

Ekifo has no merge command. This record settles what peers may exchange before
anything carries Ekifo data between devices.

## Decision

### One writer

A world has one writer at a time: the one database that appends to its journal
on behalf of everyone. Its journal positions and its acceptance times are the
order and the clock for every rule that depends on either: conflict decisions,
policies, source registrations, the clock skew clamp, source health and
known-at. ADR-002 and ADR-003 stand as written.

### What travels

| Direction | What | How |
| --- | --- | --- |
| Device to writer | New claims | `ekifo.ingest.v0` batches, never journal events |
| Writer to device | A copy of the journal | A bundle from `ekifo export` |

A **batch** is accepted at the writer's own position and time, under the rules of
[ADR-007](ADR-007-adapter-ndjson-and-harvester-contract.md). Sending it again
adds nothing. The ingest contract has no `conflict.resolved`, `policy.activated`
or `payload.redacted`, so only the writer decides, sets policy and redacts.

A **copy** holds the same events at the same positions and times, so it answers
as the writer did at every position it holds. A held copy is replaced only by a
bundle that continues it: every event it holds is there, at the same position,
with the same event ID, digest and acceptance time. `ekifo import --continues`
checks this. An older bundle is refused, and so is a copy that was written to
apart from the writer.

### Changing the writer

Naming a new writer is a person's decision, never an automatic step when a
device cannot be reached. The new writer starts from the latest verified copy,
and gets a new writer identity as every restored database does. The old writer
is retired. Claims it holds beyond that copy are sent again as batches, and
decisions made there are made again.

The check above cannot tell which of two writers that share a past is the
current one. That is the person's call.

### What the peer promise now means

The sentence in ADR-004 "so two databases holding the same events resolve them
the same way" is superseded by: two databases holding the same journal resolve
it the same way. The rest of that section still orders claims. Merging two
journals is not supported.

## What delivery order still changes

Anything that carries batches has to know these.

- **Complete batches of one source go in the order they were made.** An older
  one that arrives late for the first time, and lists no outdated revision, is
  taken as current and retracts what it does not list. A carrier that cannot
  keep the order sends partial batches.
- A batch that depends on an earlier one, for example on its source being
  registered, is refused until that one has arrived. Send it again.
- When two devices add relations that cannot both hold (a cycle, a second
  spatial parent), the first to arrive is accepted and the later batch is
  refused whole.
- Between two records of one source with the same `valid_from_us` and
  `record_order`, the one accepted later wins.
- The clamp and source health judge from when the writer accepted a claim. A
  claim that waited in transit counts as heard on arrival, so a source that has
  since gone quiet can look reachable for one more timeout.

## Consequences

- No journal contract change and no merge code.
- A device that is apart from the writer does not see other devices' claims and
  cannot settle a conflict until it reaches the writer. It can keep its own
  batches to show as pending.
- Decisions and policies have no command yet. They are made through the store
  library.
- Revisit this when two devices really have to decide while apart. That design
  needs decisions and policies that name what they replace, concurrent ones
  shown as conflicts instead of one silently winning, and an acceptance time
  that travels with the event.

## Verification

`crates/ekifo-store/tests/one_writer.rs` covers a copy against its writer,
batches that arrive late, twice and out of order, the refusal of decisions and
policies at ingest, a copy that does not continue, and the two order effects on
retraction and relations. `crates/ekifo-store/tests/sync_spike.rs` keeps showing
why journals are not merged.
