# Bringing in data

Ekifo takes in candidates as NDJSON, one `ekifo.ingest.v0` record per line
([schema](../schemas/v0/ndjson-ingest.schema.json)). The decisions behind this
page are [ADR-004](decisions/ADR-004-journal-envelope-idempotency-and-redaction.md)
and [ADR-007](decisions/ADR-007-adapter-ndjson-and-harvester-contract.md).

## Batches

`ekifo ingest --source <id> <file>` reads one batch. Use `-` for standard input.

- A batch is accepted or refused as a whole. It holds at most 8 MiB, comes from
  one source, and its records all carry the same `batch` value or none.
- A refusal names a line and a code, never the input itself.
- The first record of a new source is its own `source.registered`.
- Record keys that start with `ekifo.` are reserved.

A record is identified by its source, key, revision and part. Sending it again
changes nothing. Sending other content under the same identity is a
`record_conflict`. Send a new revision for every change, including a change
back to an earlier value.

### Missing records

| Batch | A record it does not list |
| --- | --- |
| No `batch` value, or `partial` | Means nothing |
| `complete` | Every assertion of that record is retracted |

Complete means complete for the whole source. A tool that exports several kinds
of record separately needs one source for each. Entities are never removed, only
the assertions about them.

Every snapshot needs its own `batch_id`. One that was applied before adds and retracts nothing.
Reusing the ID of a complete batch for other content is a `batch_conflict`.

A complete batch is refused as a whole in two cases
([ADR-010](decisions/ADR-010-guarded-complete-snapshots.md)):

| Code | When | What to do |
| --- | --- | --- |
| `stale_snapshot` | Its newest revision of some record is older than the one held | Export again |
| `smaller_snapshot_needs_review` | The source would be left with fewer records | Check that they are really gone, then `ekifo ingest --allow-smaller` |

Send complete batches in order all the same. An old one that is no smaller and lists no older revision
looks current.

A batch is applied line by line, after the retractions that a complete batch causes. So a batch that
moves or reverses relations under unchanged keys can be refused as `relation_cycle`, because an old
edge still stands when a new one is checked. Put the target in a relation's `record_key`. A moved edge
is then a missing record, which is retracted first.

A retracted record stays retracted when the same revision is listed again. The
result counts these as `still_retracted`. A new revision brings the record back.

## From another device

A device that is not the writer of a world sends it batches, never journal events
([ADR-009](decisions/ADR-009-one-writer-per-world.md)). Sending a batch again is safe. Whatever
carries the batches should send the complete batches of one source in the order they were made. A
late one is usually refused, as above. Where the order cannot be kept, send partial batches.

## Drop folder

`ekifo harvest <dir>` ingests every `*.ndjson` file in a folder, in name order.
Write a file under another name, such as `batch.ndjson.tmp`, and rename it when
it is whole. Hidden files, links, folders and other names are left alone.

Each file moves to `_staging/` and is then either

- ingested and **removed**, because its records are now in the journal, or
- moved to `_quarantine/` as `<id>.rejected`, with the reason in `<id>.json`.

One bad file does not stop the others, and the command still succeeds. Check
`quarantined` in the `--json` output. If the database cannot be written, the
file stays in `_staging/` and the next harvest picks it up.

**A quarantined file keeps its original content, including any secret in it.**
The folder is readable by its owner only. The reason file and all output leave
out the content, and also the file name when it looks unsafe. Removing
quarantined files is up to you.

| Code | Reason |
| --- | --- |
| `oversized` | Larger than 8 MiB |
| `secret_pattern` | Something looks like a credential, in the text or behind JSON escapes |
| `invalid_utf8`, `malformed_json`, `empty_batch` | Not NDJSON |
| `unreadable`, `not_a_file` | The file could not be read |
| `batch_mismatch`, `source_mismatch` | Records disagree about their batch or source |
| `stale_snapshot`, `smaller_snapshot_needs_review` | A complete batch that is late or shrunken |
| Others | The record breaks the contract, for example `schema_violation`, `content_hash_mismatch` or `unknown_entity` |

The secret check also covers `ekifo ingest`, `ekifo import`, the name given to
`ekifo init` and `ekifo scenario create`. It knows common shapes only, so do not
rely on it.

## Mappers

`ekifo-map` turns a snapshot of another tool into a batch on standard output. It
only reads its input, and the engine knows nothing about it.

```
ekifo-map hq-snapshot --source src:tasks --exported-at 2030-01-31T08:00:00Z --complete tasks.json
ekifo-map run-manifest --source src:runs run-manifest.json
```

- `hq-snapshot` reads a JSON list of tasks, or an object with a `tasks` list. It
  uses `id`, `title`, `status`, `version`, `updated_at`, `depends_on` and
  `initiative_id`, and ignores everything else. Titles are copied as they are.
  Pass `--complete` only when the file holds every task of the source. An empty
  complete snapshot is refused.
- `run-manifest` reads an
  [`ekifo.run_manifest.v0`](../schemas/v0/run-manifest.schema.json) file. It
  declares the entities that the manifest names. Pass `--known <id>` for each
  one that another source has declared already, and `--revision <n>` to correct
  a manifest you sent before.

Both register their source as unmonitored.

## Seed a local world

Real data stays on your machine. Keep it under `.ekifo/`, which Git ignores:

```
mkdir -p .ekifo/drop
ekifo init --name genesis
ekifo-map hq-snapshot --source src:tasks --exported-at "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --complete .ekifo/tasks.json > .ekifo/drop/tasks.tmp &&
  mv .ekifo/drop/tasks.tmp .ekifo/drop/tasks.ndjson
ekifo harvest .ekifo/drop
ekifo radar
```
