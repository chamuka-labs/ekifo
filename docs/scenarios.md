# Scenarios, evidence and gaps

How the scenario rules of [ADR-006](decisions/ADR-006-scenarios-and-baseline-isolation.md) work in practice.

## Write a scenario

A scenario is a JSON file. `assume` states values. `energy` lists loads whose energy should be worked out.

```json
{
  "name": "Run 001 for one hour, with the node switched off",
  "assume": [
    {
      "entity_id": "01ba60d3-3800-7179-8324-169b915b3f38",
      "property": "node.state",
      "value": "offline",
      "unit": null
    }
  ],
  "energy": [
    {
      "entity_id": "01ba60d3-3800-787c-8cd8-70993fe353eb",
      "power_property": "run.mean_power",
      "energy_property": "run.energy",
      "duration_s": 3600
    }
  ]
}
```

```
ekifo scenario create scenario.json
ekifo scenario list
ekifo scenario show <scenario id>
```

`create` is about the present unless you give `--valid-at`, `--known-at` and `--evaluated-at` together. The
coordinates are then fixed. `show` runs the scenario again on that same baseline, whatever the journal
has gained since.

## What a scenario cannot do

- **Change the journal.** The baseline is read through a connection with `query_only = 1`. The scenario is
  recorded through a second connection, on which SQLite refuses everything except adding a row to
  `scenario_events`.
- **Win a current-state query.** Every claim it makes is `simulated`, and those claims exist only in memory
  while it runs. Simulations that the journal already holds are left out of the scenario.
- **Hide a gap.** Power that is unknown, disputed, redacted, not in `mW` or not a whole number gives a gap with
  its evidence. The total then says that it does not cover every load.
- **Round.** Energy is integer milliwatts times integer seconds, in millijoules. A result that a JSON reader
  could not hold exactly is refused.

A power reading that is stale, or whose source has gone silent, is still used. The result does not say so. Check
the reading with `ekifo evidence` or `ekifo radar` when that matters.

## What is recorded

One `scenario.created` row: the file's content, the anchors of ADR-006 and a digest of the results. The
results themselves are not recorded. They are worked out again each time, so redacting an input leaves no
copy of it in the scenario. The rerun then reports the gap and says that the result differs. As with a
`content_hash` in the journal, the digest that remains can confirm a guess at a simple value.

Values you write under `assume` are recorded and cannot be redacted. A scenario that looks like it
holds a credential is refused, but the check knows common shapes only. Do not put secrets there.

Scenarios stay in the world database. `export` does not include them.

## Evidence

`ekifo evidence <entity> <property>` shows an answer with every claim behind it. It follows
`derivation_inputs` back to claims that were not derived, and marks those that were redacted or retracted.
Each claim shows the date it is about. A list that was cut off says so.

When the value is `unknown` because claims were withdrawn, they are listed under `withdrawn`. A value that
was never given has no such list.

## Estimates and their inputs

Ekifo does not work out an area or a quantity from measurements. A producer sends it as an `inferred` claim
that names its inputs in `derivation_inputs`. When an input no longer stands, the claim is marked
`an input has changed` and `radar` lists the value as `INPUT CHANGED`. The number is left as it was sent.

An input stands while it is not retracted and its property still answers with it or with the same value,
without a dispute. This follows the inputs of the inputs. The mark goes away when the producer sends the
estimate again with inputs that stand.

## Findings

`ekifo compare --lens intended` sets plans next to the present. Use `predicted` or `simulated` for forecasts and
recorded simulations. A scenario's result has the same form.

| Finding | Meaning |
| --- | --- |
| `agrees` | Both sides are known and equal |
| `differs` | Both sides are known and not equal |
| `missing` | The present value is unknown. This includes values the policy expects and nobody has given |
| `undecided` | One side is disputed or redacted. Neither claim is picked for you |

Relations that the plan holds and the present does not are listed after the values.
