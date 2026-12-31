# ADR-001: Identity and vocabulary

Status: Accepted

## Context

A world engine needs stable identifiers and a small shared vocabulary.
Vocabulary grows over time, so compiling every term into the engine would turn
each addition into a code change and make old journals harder to read.

## Decision

### Vocabulary is versioned schema data

Entity kinds and predicates are defined in versioned schema data that ships with
the repository. The engine validates against the loaded vocabulary version. They
are not Rust or TypeScript enums. In v0 the vocabulary marks `contains`,
`part_of` and `depends_on` as acyclic. The engine rejects cycles in each
predicate's graph when all edges in a cycle are valid at a common instant.
Each predicate has a graph for current-state relations and a separate graph for
each forward epistemic kind. Only `contains` also enforces at most one spatial
parent at a time (ADR-003).

### Entity kinds

The v0 vocabulary has nine kinds:

| Kind | Meaning |
| --- | --- |
| `person.actor` | A person or other accountable actor |
| `physical.space` | A site, building, room, rack position or other place |
| `physical.device` | A piece of hardware that exists in the world |
| `compute.node` | A logical execution environment, such as an operating system instance |
| `software.service` | A running program or service |
| `research.experiment` | A designed investigation |
| `research.run` | One execution of an experiment |
| `intent.item` | A goal, task or plan |
| `artifact.record` | A produced or referenced record, such as a file or report |

### Predicates

The v0 vocabulary has nine canonical predicates. Each reads as
`subject predicate object`.

| Predicate | Reading |
| --- | --- |
| `contains` | the subject spatially contains the object |
| `part_of` | the subject is a non-spatial part of the object |
| `runs_on` | the subject executes on the object |
| `measures` | the subject measures the object |
| `depends_on` | the subject needs the object |
| `contributes_to` | the subject advances the object |
| `produced` | the subject produced the object |
| `tests` | the subject tests the object |
| `references` | the subject refers to the object |

`located_in` is accepted as an input alias only. `a located_in b` is rewritten to
`b contains a` before it is validated and journaled. It is never stored,
projected or returned.

### Devices and nodes are separate

`physical.device` is hardware. `compute.node` is what runs on it. They are linked
by `runs_on` (`compute.node runs_on physical.device`, and
`software.service runs_on compute.node`). Reinstalling a system creates or ends a
node without changing the device, and moving a virtual node changes its
`runs_on` assertion without changing its identity.

### Identity

Entity IDs are UUIDv7 values minted when the entity is first recorded. They are
opaque: no meaning is read from them beyond identity, and their embedded time is
not used as a fact.

When two IDs turn out to name the same thing, an `entity.aliased` event records
it. Journaled events are never rewritten. Projections resolve the alias to one
canonical entity, and the alias history stays queryable.

## Consequences

- Adding a kind or predicate is a vocabulary version change, not an engine
  release, unless it needs new invariants.
- Readers must keep enough old vocabulary to replay old journals.
- Consumers must follow aliases instead of assuming one ID per real thing.
