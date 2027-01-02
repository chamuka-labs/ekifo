# Technical debt

| Item | Reason skipped | Date | File:line |
| --- | --- | --- | --- |
| Opening a world replays the whole journal into memory | Simple and strict. Add a snapshot and a tail once worlds outgrow RAM | 2026-12-31 | crates/ekifo-core/src/world.rs (`World`) |
| A scoped copy judges source health, and the expected properties of entities that are only referred to, by its own events. Radar can report silent sources and gaps that the original does not have | Radar would have to know the scope | 2026-12-31 | crates/ekifo-core/src/report.rs (`radar`) |
| A scoped copy cannot be scoped again | Its manifest would have to combine two scopes and their counts | 2026-12-31 | crates/ekifo-store/src/lib.rs (`export_scoped`) |
| macOS `fsync` does not flush the drive cache, `PRAGMA fullfsync` would | ADR-004 fixes the settings. Needs a new record | 2026-12-31 | crates/ekifo-store/src/lib.rs (`configure`) |
| Which complete batches were applied is kept beside the journal, not in it. A restored bundle forgets it, so sending an old complete batch to the copy again can retract newer records if it is no smaller and lists no older revision | The v0 journal has no event type for a batch. Needs a new record | 2026-12-31 | crates/ekifo-store/src/ingest.rs (`CREATE_LEDGER`) |
| The server answers from one store behind a lock, and Radar and World are computed for the whole world before a page is cut | One person uses it at a time. Cache by journal position once worlds are large | 2027-01-01 | crates/ekifo-server/src/api.rs (`answer`) |
| The web UI cannot search or filter entities | Not asked for. Needs a query parameter on the world endpoint | 2027-01-01 | crates/ekifo-server/src/api.rs (`world_page`) |
| A scenario can assume property values, not relations | The graph rules are checked in SQL against the live projections, which a scenario must not touch | 2027-01-01 | crates/ekifo-core/src/scenario.rs (`ScenarioSpec`) |
| A bundle does not carry scenarios | The bundle format is frozen at v0 and covers the journal only | 2027-01-01 | crates/ekifo-store/src/scenario.rs |
| A scenario replays its baseline on every run | Same cost as opening a world. Share the snapshot once opening has one | 2027-01-01 | crates/ekifo-core/src/scenario.rs (`Scratch::new`) |
| A late complete batch that is no smaller and lists no older revision still retracts what it does not list | A batch does not say when it was exported. Needs a contract change | 2027-01-02 | crates/ekifo-store/src/ingest.rs (`shrinks`) |
| No command records a conflict decision or a policy | They are made through the store library | 2027-01-02 | crates/ekifo-cli/src/args.rs (`Command`) |
