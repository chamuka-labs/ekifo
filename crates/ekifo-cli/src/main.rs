#![forbid(unsafe_code)]
//! The `ekifo` command.

mod args;
mod hand;
mod harvest;
mod render;
mod scenario;

use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use args::{Args, Command, Coordinates, DiffRange};
use clap::Parser;
use ekifo_core::{
    Asked, AskedRange, At, Batch, Lens, Limits, MAX_BATCH_BYTES, Refusal, World, compare, diff,
    radar, spine,
};
use ekifo_server::Server;
use ekifo_store::{Manifest, Scope, Store, parse_events};
use hand::Entry;
use serde::Serialize;
use serde_json::json;

const DEMO_NAME: &str = "mini-lab";
const DEMO_EVENTS: &str = include_str!("../../../fixtures/mini-lab/events.ndjson");
const STANDARD_STREAM: &str = "-";

type Outcome = Result<String, Box<dyn Error>>;

fn main() -> ExitCode {
    let args = Args::parse();
    let result = run(&args).and_then(|output| Ok(print(&output)?));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {}", render::clean(&error.to_string()));
            ExitCode::FAILURE
        }
    }
}

fn print(output: &str) -> io::Result<()> {
    match io::stdout().lock().write_all(output.as_bytes()) {
        // The reader has seen enough, as in `ekifo radar | head`.
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

fn run(args: &Args) -> Outcome {
    let db = &args.db;
    match &args.command {
        Command::Init { demo, name } => init(args, *demo, name.as_deref()),
        Command::Add {
            kind,
            name,
            description,
        } => hand::run(
            args,
            &Entry::Add {
                kind,
                name,
                description: description.as_deref(),
            },
        ),
        Command::Set {
            thing,
            property,
            value,
            unit,
            how,
        } => hand::run(
            args,
            &Entry::Set {
                thing,
                property,
                value,
                unit: unit.as_deref(),
                epistemic_kind: &how.known,
            },
        ),
        Command::Link {
            subject,
            predicate,
            object,
            how,
        } => hand::run(
            args,
            &Entry::Link {
                subject,
                predicate,
                object,
                epistemic_kind: &how.known,
            },
        ),
        Command::Retract { assertion, reason } => {
            hand::run(args, &Entry::Retract { assertion, reason })
        }
        Command::World { entity, depth, at } => {
            let store = Store::open(db)?;
            let at = coordinates(store.world(), at)?;
            match entity {
                Some(entity) => neighborhood(args, &store, at, entity, *depth),
                None => overview(args, &store, at),
            }
        }
        Command::Radar { at } => {
            let store = Store::open(db)?;
            let at = coordinates(store.world(), at)?;
            let items = radar(&store.world().view(at));
            let json = json!({ "at": at, "items": items });
            show(args, &json, || render::radar(at, &items))
        }
        Command::Serve => serve(args),
        Command::Diff { range } => {
            let store = Store::open(db)?;
            let (before, after) = positions(store.world(), range)?;
            let world = store.world();
            let changes = diff(&world.view(before), &world.view(after));
            let json = json!({ "from": before, "to": after, "changes": changes });
            show(args, &json, || render::diff(before, after, &changes))
        }
        Command::Evidence {
            entity,
            property,
            lens,
            at,
        } => {
            let store = Store::open(db)?;
            let at = coordinates(store.world(), at)?;
            let view = store.world().view(at);
            if !view.knows(entity) {
                return Err(unknown_entity(entity, at));
            }
            let spine = spine(&view, entity, property, *lens);
            let json = json!({ "at": at, "spine": spine });
            show(args, &json, || render::spine(at, &spine))
        }
        Command::Compare { lens, at } => {
            let store = Store::open(db)?;
            let at = coordinates(store.world(), at)?;
            let found = compare(&store.world().view(at), *lens);
            let json = json!({ "at": at, "comparison": found });
            show(args, &json, || render::comparison(at, &found))
        }
        Command::Scenario { action } => scenario::run(args, action),
        Command::Replay => {
            let replayed = Store::open(db)?.replay()?;
            let json = json!({
                "events": replayed.events,
                "assertion_versions": replayed.versions,
                "head": replayed.head,
                "journal_hash": replayed.journal_hash,
                "projections_repaired": replayed.repaired,
            });
            show(args, &json, || render::replayed(&replayed))
        }
        Command::Export { file, entity, kind } => {
            let scope = Scope {
                entities: entity.iter().cloned().collect(),
                kinds: kind.iter().cloned().collect(),
            };
            export(args, file, &scope)
        }
        Command::Import { file, continues } => import(args, file, continues.as_deref()),
        Command::Ingest {
            source,
            allow_smaller,
            file,
        } => ingest(args, source, *allow_smaller, file),
        Command::Harvest { dir } => {
            let mut store = Store::open(db)?;
            let report = harvest::run(&mut store, dir, clock_us()?)?;
            show(args, &report, || render::harvested(&report))
        }
    }
}

fn show(args: &Args, json: &impl Serialize, text: impl FnOnce() -> String) -> Outcome {
    if args.json {
        return Ok(serde_json::to_string_pretty(json)? + "\n");
    }
    Ok(text())
}

/// Runs until the process is stopped, so the address is printed here.
fn serve(args: &Args) -> Outcome {
    let store = Store::open_read_only(&args.db)?;
    let name = store.name().to_owned();
    let server = Server::bind(store)?;
    let url = server.url();
    let json = json!({ "name": name, "url": url });
    print(&show(args, &json, || render::serving(&name, &url))?)?;
    io::stdout().flush()?;
    server.run()
}

fn init(args: &Args, demo: bool, name: Option<&str>) -> Outcome {
    create_parent(&args.db)?;
    let store = if demo {
        let events = parse_events(DEMO_EVENTS)?;
        Store::create_with(&args.db, name.unwrap_or(DEMO_NAME), events)
    } else {
        Store::create(&args.db, name.unwrap_or("world"))
    };
    created(
        args,
        &store.map_err(|error| describe_taken(error, &args.db))?,
        None,
    )
}

fn import(args: &Args, file: &Path, continues: Option<&Path>) -> Outcome {
    let bundle = read_input(file)?;
    if let Some(held) = continues {
        Store::open_read_only(held)?.continued_by(&bundle)?;
    }
    create_parent(&args.db)?;
    let store = Store::import(&args.db, &bundle);
    created(
        args,
        &store.map_err(|error| describe_taken(error, &args.db))?,
        Some(&Manifest::of(&bundle)?),
    )
}

fn ingest(args: &Args, source: &str, allow_smaller: bool, file: &Path) -> Outcome {
    let mut store = Store::open(&args.db)?;
    let read = if file == Path::new(STANDARD_STREAM) {
        read_batch(io::stdin().lock())
    } else {
        File::open(file).and_then(read_batch)
    };
    let batch = Batch::read(&read.map_err(|error| describe(&error, file))?)
        .map_err(ekifo_store::Error::from)?;
    if batch.source_id != source {
        return Err(ekifo_store::Error::from(Refusal::whole("source_mismatch")).into());
    }
    let ingested = match allow_smaller {
        true => store.ingest_smaller(&batch, clock_us()?)?,
        false => store.ingest(&batch, clock_us()?)?,
    };
    show(args, &ingested, || render::ingested(&ingested))
}

/// Stops one byte past the limit, which is enough for [`Batch::read`] to refuse the input.
fn read_batch(input: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input
        .take(MAX_BATCH_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn created(args: &Args, store: &Store, manifest: Option<&Manifest>) -> Outcome {
    let world = store.world();
    let json = json!({
        "db": args.db,
        "name": store.name(),
        "events": world.events().len(),
        "entities": world.entities().len(),
        "manifest": manifest,
    });
    show(args, &json, || render::created(&args.db, store, manifest))
}

fn export(args: &Args, file: &Path, scope: &Scope) -> Outcome {
    let bundle = Store::open(&args.db)?.export_scoped(scope)?;
    if file == Path::new(STANDARD_STREAM) {
        return Ok(bundle);
    }
    let created = OpenOptions::new().write(true).create_new(true).open(file);
    let mut output = created.map_err(|error| describe(&error, file))?;
    let written = output
        .write_all(bundle.as_bytes())
        .and_then(|()| output.sync_all());
    if let Err(error) = written {
        // A cut off bundle would only be refused later, when it is needed.
        let _ = fs::remove_file(file);
        return Err(describe(&error, file).into());
    }
    let manifest = Manifest::of(&bundle)?;
    let json = json!({ "file": file, "events": manifest.event_count, "manifest": manifest });
    show(args, &json, || render::exported(file, &manifest))
}

fn overview(args: &Args, store: &Store, at: At) -> Outcome {
    let view = store.world().view(at);
    let json = render::overview_json(store, &view);
    show(args, &json, || render::overview(store, &view))
}

fn neighborhood(args: &Args, store: &Store, at: At, entity: &str, depth: u32) -> Outcome {
    let view = store.world().view(at);
    let found = view
        .neighborhood(entity, Lens::Current, Limits::hops(depth))
        .ok_or_else(|| unknown_entity(entity, at))?;
    let json = json!({ "at": at, "neighborhood": found });
    show(args, &json, || render::neighborhood(at, &found))
}

fn unknown_entity(entity: &str, at: At) -> Box<dyn Error> {
    format!("entity {entity} is not known at seq {}", at.known_at_seq).into()
}

/// Without explicit coordinates a query is about now, with everything known.
fn coordinates(world: &World, given: &Coordinates) -> Result<At, Box<dyn Error>> {
    let asked = Asked {
        valid_at_us: given.valid_at,
        known_at_seq: given.known_at,
        evaluated_at_us: given.evaluated_at,
    };
    Ok(world.locate(asked, clock_us()?)?)
}

fn positions(world: &World, range: &DiffRange) -> Result<(At, At), Box<dyn Error>> {
    let asked = AskedRange {
        from_seq: range.from,
        to_seq: range.to,
        valid_at_us: range.valid_at,
        evaluated_at_us: range.evaluated_at,
    };
    Ok(world.locate_range(asked, clock_us()?)?)
}

fn clock_us() -> Result<i64, Box<dyn Error>> {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH)?;
    Ok(i64::try_from(since_epoch.as_micros())?)
}

fn read_input(file: &Path) -> Result<String, String> {
    let mut text = String::new();
    let read = if file == Path::new(STANDARD_STREAM) {
        io::stdin().lock().read_to_string(&mut text).map(|_| text)
    } else {
        fs::read_to_string(file)
    };
    read.map_err(|error| describe(&error, file))
}

fn create_parent(db: &Path) -> Result<(), String> {
    let parent = db.parent().map(PathBuf::from).unwrap_or_default();
    if parent.as_os_str().is_empty() {
        return Ok(());
    }
    fs::create_dir_all(&parent).map_err(|error| describe(&error, &parent))
}

fn describe(error: &io::Error, path: &Path) -> String {
    format!("{}: {error}", path.display())
}

fn describe_taken(error: ekifo_store::Error, db: &Path) -> Box<dyn Error> {
    match error {
        ekifo_store::Error::Io(error) if error.kind() == ErrorKind::AlreadyExists => format!(
            "{} already exists. Choose another path with --db",
            db.display()
        )
        .into(),
        ekifo_store::Error::Io(error) => describe(&error, db).into(),
        other => other.into(),
    }
}
