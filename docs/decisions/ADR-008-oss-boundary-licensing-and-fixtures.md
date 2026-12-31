# ADR-008: OSS boundary, licensing and fixtures

Status: Accepted

## Context

The repository is public from its first commit. Anything committed must be safe
to publish permanently, and anyone must be able to build and test it alone.

## Decision

### Licensing

- Code, documentation and schemas: MIT.
- Synthetic fixtures: CC0-1.0.

### Boundary

- Clean git history: private material is never committed and then removed.
- No dependency on sibling repositories.
- Checks in CI make no network calls beyond fetching this repository, its
  declared toolchain actions and, once code exists, its declared dependencies.
  Tests run without network access.
- No personal names, real hostnames, tokens or private wiki-style links in tracked files.
  Fixtures are invented and use reserved example names and addresses.

The hygiene workflow enforces the mechanical part. Review covers the rest, since
a script cannot recognize a name.

### Sync spike

The sync spike is a report-only gate, time-boxed to one day.
It does not block other work and ships no sync feature.

| Constraint | Value |
| --- | --- |
| Writers per stream | one |
| `origin_seq` | gapless |
| Segment size | 64 KiB |
| Bundle size | 512 KiB |

It reports three results separately, because the first does not imply the others:

- `bytes_arrived`: the data reached the other side
- `events_accepted`: the receiver validated and journaled the events
- `state_converged`: both sides resolve the same state (ADR-004 ordering)

## Consequences

- Anyone can clone, check and reuse the project.
- Real world data can never be used as a test fixture.
