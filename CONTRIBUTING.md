# Contributing to Ekifo

Ekifo is a local-first, bitemporal world engine written in Rust with a
TypeScript web UI. It is an MIT licensed project from Chamuka Labs.

## Before you start

Read the decision records in [docs/decisions](docs/decisions/README.md). A
change that contradicts an accepted record needs a new record that supersedes
it, in the same pull request or before it.

## Flow

1. Branch from `main`. In a fresh clone, run `./scripts/install-hooks.sh` once. The
   hooks check commits, messages and pushes for personal data and keys.
2. Make one focused change. Add or update tests with it.
3. Run the checks that apply locally:
   - `cargo fmt --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
   - `node scripts/validate-fixtures.mjs`
   - the hygiene check in
     [.github/workflows/hygiene.yml](.github/workflows/hygiene.yml): copy the
     body of its `run` block into a shell at the repository root.

   If you change `web/`, also run these there, with Node 22 or newer:
   - `npm ci`
   - `npm run build`, which checks the types and writes
     `crates/ekifo-server/assets/js`. Commit the result, because the Rust build
     does not run Node.
   - `npm test`, after `cargo build -p ekifo-cli`. It drives Google Chrome, or the
     Chromium build that `EKIFO_BROWSER` names.
4. Open a pull request that says what changed, why, and how you verified it.

Everything must build and test on your own machine. Tests must not need network
access, a hosted service or another repository.

## Public repository rules

Everything you commit is public and stays in history. Never include:

- names of real people, or personal email addresses
- real hostnames, LAN or VPN IP addresses, or home directory paths
- tokens, passwords, keys or other credentials
- private data, including real world databases, journals or logs
- links or references into private notes, workspaces or repositories

Use generic placeholders such as `actor-a`, `host.example`, `192.0.2.10` (a
documentation address) and synthetic fixtures.

The hygiene check and `scripts/personal-data-scan.sh` catch common patterns only.
They cannot recognize a person's name on their own. Put your own names, companies
and places in `~/.config/ekifo/denylist` (one extended regex per line, outside the
repository), and read your own diff before you push. No check knows a real amount
of money from a made-up one, so make up every figure and name in test data.

## Licensing

Contributions of code, documentation and schemas are accepted under the MIT
License. Synthetic fixtures are contributed under CC0-1.0. See
[NOTICE](NOTICE).
