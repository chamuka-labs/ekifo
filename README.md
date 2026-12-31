# ekifo
Local-first, bitemporal world engine with epistemic provenance and isolated scenario branching.

## Try it

You need a Rust toolchain, 1.89 or newer. SQLite is built in.

```
cargo run -p ekifo-cli -- init --demo   # a synthetic lab in .ekifo/world.db
cargo run -p ekifo-cli -- radar         # gaps, conflicts, stale values, unreachable sources
cargo run -p ekifo-cli -- diff          # what the journal changed, with its evidence
```

| Command | What it does |
| --- | --- |
| `init` | Creates a world. `--demo` fills it with synthetic data |
| `world` | Lists entities. `--entity <id> --depth <n>` explores around one |
| `radar` | Lists what needs attention |
| `diff` | Compares two journal positions |
| `replay` | Replays the journal, checks every digest and repairs projections that differ |
| `export`, `import` | Moves a journal in a bundle that is byte-for-byte repeatable |

Every command takes `--db <file>` and `--json`. Queries are about the present unless you give
`--valid-at`, `--known-at` and `--evaluated-at` together
([ADR-003](docs/decisions/ADR-003-bitemporal-time-and-known-at.md)). The present is never earlier than
the last event, because the demo journal is dated in 2030.

## Crates

| Crate | Role |
| --- | --- |
| `ekifo-core` | Vocabulary, events, reducer, resolver and traversal. No database, clock or I/O |
| `ekifo-store` | The append-only SQLite journal, projections, graph rules, redaction and bundles |
| `ekifo-cli` | The `ekifo` command |

See [CONTRIBUTING.md](CONTRIBUTING.md) for the checks to run.
