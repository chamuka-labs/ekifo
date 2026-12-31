# Technical debt

| Item | Reason skipped | Date | File:line |
| --- | --- | --- | --- |
| Opening a world replays the whole journal into memory | Simple and strict. Add a snapshot and a tail once worlds outgrow RAM | 2026-12-31 | crates/ekifo-core/src/world.rs (`World`) |
| macOS `fsync` does not flush the drive cache, `PRAGMA fullfsync` would | ADR-004 fixes the settings. Needs a new record | 2026-12-31 | crates/ekifo-store/src/lib.rs (`configure`) |
