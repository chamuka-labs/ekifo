# Golden replay

`events.ndjson` is a single-origin journal. `snapshots.json` states what a correct engine must answer, and `invalid-cases.json` states what it must reject. The reference resolver in `scripts/validate-fixtures.mjs` implements the rules below, which also apply to the other fixture sets.

## Resolution rules

1. Only events with `seq <= known_at_seq` count. A redelivered record with the same identity and `content_hash` changes nothing.
2. Retracted assertions are dropped. `entity.aliased` makes both IDs answer as the canonical one.
3. The `current` lens admits `observed`, `reported` and `inferred`. The `intended`, `predicted` and `simulated` lenses each admit only their own kind.
4. An assertion covers `valid_at_us` when `valid_from_us <= valid_at_us < valid_to_us` (an absent end is open). A higher `record_rev` of the same source, key and part ends the earlier revision at its own `valid_from_us`, so a correction dated at or before the original replaces it.
5. An `observed` or `reported` assertion dated after `ingested_us + clock_skew_us` is excluded.
6. Each source contributes its covering assertion with the latest `valid_from_us`, then `record_order`, then `origin_id` and `origin_seq`.
7. Use the latest known `conflict.resolved` by journal `seq` for the canonical entity and property. This replaces the earlier resolution, including when the new decision reverses the old one. Drop the named superseded assertions only while the chosen assertion remains eligible for the query. A newer assertion can reopen the conflict.
8. Under `current`, any remaining observed or reported candidate removes inferred candidates except the one chosen by the active resolution. An explicit choice of an inferred assertion over an observed one keeps the answer's `inferred` kind.
9. Any redacted candidate gives `Redacted`. No candidate gives `Unknown`. Equal value and unit give `Known`, anything else `Conflict`.
10. Freshness applies to `current` answers whose property has a TTL. It is `Stale` once `evaluated_at_us` passes `since_us`, the newest `valid_from_us` plus the TTL.
11. Source health covers the monitored sources of the candidates. A source is `Unreachable` once `evaluated_at_us` passes `since_us`, its last `ingested_us` plus its heartbeat timeout.
12. `epistemic_kind` is absent for `Unknown` and `Conflict`. Otherwise it is the strongest among the candidates (`observed`, `reported`, `inferred`).

## Journal rules

`content_hash` is SHA-256 over the RFC 8785 form of `{"structure":…,"content":…}` as first recorded. Redaction sets `content` to null, keeps the digest and appends `payload.redacted`.

The validator checks `contains`, `part_of` and `depends_on` for cycles over overlapping validity intervals. It also checks the one spatial parent rule for `contains`. For each predicate, current-state relations form one graph and each forward epistemic kind forms its own.

Inferred assertions and assertions with derivation inputs must include a non-blank rule or model version in `derivation_rule`.

An ingest candidate's `content_hash` is taken after `located_in` is rewritten to `contains`.

## Invalid cases

A case with `records` appends ingest candidates to the journal. A case with `mutate` changes one field of one event, replacing it with `value` or removing it with `remove: true`. The validator recomputes the digest when the field is inside `payload.structure`. Each case must fail with exactly its `expect_error` code.
