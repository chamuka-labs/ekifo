# Technical debt

| Item | Reason skipped | Date | File:line |
| --- | --- | --- | --- |
| Opening a world replays the whole journal into memory | Simple and strict. Add a snapshot and a tail once worlds outgrow RAM | 2026-12-31 | crates/ekifo-core/src/world.rs (`World`) |
| A scoped copy judges source health, and the expected properties of entities that are only referred to, by its own events. Radar can report silent sources and gaps that the original does not have | Radar would have to know the scope | 2026-12-31 | crates/ekifo-core/src/report.rs (`radar`) |
| A scoped copy cannot be scoped again | Its manifest would have to combine two scopes and their counts | 2026-12-31 | crates/ekifo-store/src/lib.rs (`export_scoped`) |
| macOS `fsync` does not flush the drive cache, `PRAGMA fullfsync` would | ADR-004 fixes the settings. Needs a new record | 2026-12-31 | crates/ekifo-store/src/lib.rs (`configure`) |
