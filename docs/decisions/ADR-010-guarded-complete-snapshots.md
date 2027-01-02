# ADR-010: Late and shrunken snapshots are not taken on their word

Status: Accepted

## Context

A complete batch retracts what it does not list
([ADR-007](ADR-007-adapter-ndjson-and-harvester-contract.md)). Carried between
devices, batches can arrive late or be exported from a half empty tool. An older
snapshot that arrived late brought back what a newer one had dropped, and a
snapshot with most of its records missing retracted them with no one looking.
[ADR-009](ADR-009-one-writer-per-world.md) left the order of complete batches to
whatever carries them. A carrier cannot know what reached the writer first, so
the guard belongs at the writer.

## Decision

The writer refuses a complete batch, as a whole, in two cases.

| Code | When | Way through |
| --- | --- | --- |
| `stale_snapshot` | Its newest revision of some record is older than the one held | None. Export again |
| `smaller_snapshot_needs_review` | Applying it would leave its source with fewer standing records | A person looks, then `ekifo ingest --allow-smaller` |

- The drop folder quarantines both, with the code, and keeps the file.
- A complete batch applied before is still recognised first and changes nothing.
- Partial batches are not affected. They never retract by absence.
- A snapshot that moves records, dropping as many as it adds, is applied.

This replaces the earlier behaviour for an outdated complete batch, which added
its records and retracted nothing. It also replaces the first point under "What
delivery order still changes" in ADR-009.

## What still gets through

A late snapshot that lists no older revision and is no smaller than what is held
looks current. Closing that needs the batch to say when it was exported, which is
a change to the ingest contract. Carriers keep the order of one source's
complete batches where they can.

## Consequences

- A producer that deletes something in a complete export waits for a person.
- Nothing stored changes, and neither does the ingest contract.

## Verification

`crates/ekifo-cli/tests/snapshots.rs` runs shared sample snapshots through the
command and the drop folder. `crates/ekifo-store/tests/one_writer.rs` shows what
still gets through.
