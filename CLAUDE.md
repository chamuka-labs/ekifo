# Ekifo repository conventions

Local-first, bitemporal world engine with epistemic provenance and isolated
scenario branching. Rust core and CLI, TypeScript web UI.

## Hard rules

- `#![forbid(unsafe_code)]` in the core, store, CLI and server crates.
- No dependency on sibling repositories: no path, git or submodule dependency
  that leaves this repository.
- MIT license for code, docs and schemas. CC0-1.0 for synthetic fixtures.
- Public repository hygiene: no personal names, real hostnames, LAN addresses,
  credentials, private data or references to private workspaces. Use generic
  placeholders only.
- No em dashes in visible prose (docs, UI strings, CLI output).
- The core is product-neutral. Integrations use the public NDJSON contract.

## Decisions

[docs/decisions](docs/decisions/README.md) is authoritative. Read the matching
record before changing vocabulary, assertions, time, the journal, the server,
scenarios, ingestion or licensing. Supersede a record with a new one; do not
rewrite an accepted record's meaning.

## Invariants worth remembering

- The journal is append-only. Projections are rebuildable from it.
- Stored timestamps are integer UTC microseconds in `*_us` fields.
- Freshness is computed at query time and never stored.
- `intended`, `predicted` and `simulated` assertions never win current-state
  queries.
- The local journal `seq` never breaks ties between peers.

## Verify

Run the `run` block of the `hygiene` job in `.github/workflows/hygiene.yml` from the
repository root, then `bash scripts/personal-data-scan.sh`. In a fresh clone run
`scripts/install-hooks.sh`, and never use `--no-verify`. Make up every figure and
name in test data.
