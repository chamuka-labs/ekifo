# ekifo
Local-first, bitemporal world engine with epistemic provenance and isolated scenario branching.

## Try it

You need a Rust toolchain, 1.89 or newer. SQLite is built in.

```
cargo run -p ekifo-cli -- init --demo   # a synthetic lab in .ekifo/world.db
cargo run -p ekifo-cli -- radar         # gaps, conflicts, stale values, unreachable sources, changed inputs
cargo run -p ekifo-cli -- diff          # what the journal changed, with its evidence
cargo run -p ekifo-cli -- serve         # the same in a browser, read only
```

| Command | What it does |
| --- | --- |
| `init` | Creates a world. `--demo` fills it with synthetic data |
| `add`, `set`, `link`, `retract` | Writes things down by hand, and withdraws mistakes |
| `world` | Lists entities. `--entity <id> --depth <n>` explores around one |
| `radar` | Lists what needs attention |
| `serve` | Opens the world in a browser on this machine |
| `diff` | Compares two journal positions |
| `evidence <id> <property>` | Shows what one answer rests on, back to the claims that were not derived |
| `compare` | Sets plans, forecasts or simulations next to the present and lists the gaps |
| `scenario create`, `list`, `show` | Asks "what if" without touching the journal ([guide](docs/scenarios.md)) |
| `replay` | Replays the journal, checks every digest and repairs projections that differ |
| `export`, `import` | Moves a journal in a bundle that is byte-for-byte repeatable. `import` is also called `restore` |
| `ingest` | Appends a batch of NDJSON candidates from one source |
| `harvest` | Ingests the batches in a drop folder and quarantines the bad ones |

Every command takes `--db <file>` and `--json`. Queries are about the present unless you give
`--valid-at`, `--known-at` and `--evaluated-at` together
([ADR-003](docs/decisions/ADR-003-bitemporal-time-and-known-at.md)). The present is never earlier than
the last event, because the demo journal is dated in 2030.

### Write things down

```
ekifo init --name home
ekifo add physical.space "Store room"
ekifo add physical.device "Pump"
ekifo link "Store room" contains "Pump"
ekifo set "Pump" device.state broken --as observed
ekifo set "Pump" device.state working --as intended
ekifo compare
```

Each thing can be named by its ID, or by its name when only one thing has it. A claim is `reported`
unless `--as` says otherwise, and a plan never counts as how things are. `set` and `link` print an
assertion ID, which `retract` takes to withdraw a mistake. What you write enters the journal as the
source `src:hand`, and nothing is overwritten.

### In the browser

`serve` prints an address to open. It listens on `127.0.0.1` only, on a port that changes every time, and
the address carries a token that changes too. Nothing can be written through it. See
[SECURITY.md](SECURITY.md) for what that does and does not protect.

- **Bridge Radar** lists what needs attention now.
- **World** shows entities as a graph, a list or a grid.
- **Chronicle** compares two journal positions. The instants stay fixed while you move the positions.

Press any entity to open the Inspector Drawer, which shows its assertions and their provenance.

### Scoped export

`export` writes the whole journal unless you give it a scope:

```
ekifo export room.ndjson --entity <id> --entity <id>
ekifo export devices.ndjson --kind physical.device --kind compute.node
```

A scoped bundle holds the claims about every entity you name or whose kind you name. It also holds
what those claims need to keep their meaning: sources, policies, aliases, derivation inputs, later
revisions, retractions and redactions. **Entities they refer to come along by name and kind**, without
the other claims about them. Policies come along whole, so they can hold IDs of entities that were left
out. All events keep their IDs, positions and digests.

The first line of a bundle is its manifest. It states the `scope` and counts what is missing:

| Field | Counts |
| --- | --- |
| `excluded_events` | Events the scope left out |
| `excluded_artifacts` | `artifact.record` entities among them |
| `excluded_secrets` | Redacted events among them |
| `redacted_secrets` | Events in the bundle whose content was redacted |

Ekifo knows a secret only by its redaction, so redact before you share a bundle. `import` checks the
manifest and refuses a bundle that does not match it. The restored world remembers what it lacks and
repeats it when you export it again.

## More than one device

A world has one writer. Other devices hold copies of its journal to read, and send what they saw back
to the writer as batches. Journals are never merged
([ADR-009](docs/decisions/ADR-009-one-writer-per-world.md)).

```
ekifo export world.ndjson                                        # on the writer
ekifo --db new.db import world.ndjson --continues held.db        # on a device that holds a copy
ekifo ingest --source src:probe readings.ndjson                  # on the writer
```

## Bring in data

```
ekifo ingest --source src:probe readings.ndjson
ekifo harvest .ekifo/drop
```

[docs/ekigere.md](docs/ekigere.md) describes what arrives from the Ekigere field recorder.
[docs/ingest.md](docs/ingest.md) describes batches, what a missing record means, the drop folder and
the mappers for task snapshots and run manifests.

## Crates

| Crate | Role |
| --- | --- |
| `ekifo-core` | Vocabulary, events, reducer, resolver, traversal and scenarios. No database, clock or I/O |
| `ekifo-store` | The append-only SQLite journal, the scenario stream, projections, graph rules, redaction and bundles |
| `ekifo-server` | The read-only localhost server, with the web UI from `web/` compiled in |
| `ekifo-cli` | The `ekifo` command, including the drop folder harvester |
| `ekifo-adapters` | `ekifo-map`, which maps snapshots of other tools to ingest batches. The engine does not depend on it |

See [CONTRIBUTING.md](CONTRIBUTING.md) for the checks to run.
