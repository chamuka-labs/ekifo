# Exports from Ekigere

[Ekigere](https://github.com/chamuka-labs/ekigere) records a real place on a phone or tablet. Each export
holds `ekifo.ndjson`, one `complete` batch of everything the device has. This page says how those records
appear in Ekifo, for programs that read them. `crates/ekifo-cli/tests/ekigere.rs` checks it against
made-up exports.

## IDs

An entity ID is a UUIDv7 that Ekigere works out from the time it first wrote of the thing, the source ID
and its own ID for the thing. Read it; do not rebuild it.

- The same thing keeps its ID in every export, whether it is moved, renamed, planned or built.
- A device restored from an export takes the old source ID, so the IDs stay.
- A new install has a new source ID. Its things are new entities, even if they are the same place.
- Entities are never removed. A thing removed on the device stays as an entity that holds no current facts.

The entity name (`Area 12ab34cd`) is fixed and only a label. The title a person typed is `place.name`,
which can change.

## What arrives

| Ekigere | Entity kind | Facts |
| --- | --- | --- |
| Area | `physical.space` | `place.name`, `place.status`, `place.project`, `place.note`, `geo.outline`, `geo.outline_method`, `geo.area` (m2), `geo.accuracy` (m) |
| Marker | `physical.space` | `geo.position`, `geo.heading`, `place.marker`, `place.name`, `note.*` |
| Photo, voice note | `artifact.record` | `geo.position`, `geo.heading`, `artifact.path`, `artifact.sha256`, `note.*` |
| Photo set | `artifact.record` | `photo_set.subject` |
| Measurement | on its area or photo set | `measurement.m<hash>`, a value of `what`, `metres` and `method` |
| The export itself | `artifact.record` | `records.events`, which makes an older export count as stale |

Find a measurement by the `what` in its value; the property name says nothing. A tape or laser reading has
quality `good`, a paced or estimated one `suspect`. `geo.outline` is a GeoJSON polygon, for which Ekifo has
no agreed form yet.

An area `contains` its markers. Photos and voice notes `references` their area, and `part_of` their set.

## Plans

An area marked **Planned** does not exist yet. Its `geo.outline`, `geo.area` and the relations to it are
`intended`, so they never answer what is there now. `ekifo compare` lists them next to the present. Marking
the area built moves them to the present, under the same ID.

An area left as **Idea**, which every new area starts as, is not treated as a plan: a walked field that was
never described is still a field. Its `place.status` says `idea`.

## Taking an export

```sh
ekifo ingest --source <source ID from the export> ekifo.ndjson
```

The two refusals for a late or shrunken export are in [ingest.md](ingest.md#missing-records). Removing a
photo, clearing a note or taking a marker out of its area all make an export smaller.
