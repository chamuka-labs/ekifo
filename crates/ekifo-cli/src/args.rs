use std::path::PathBuf;

use clap::{Parser, Subcommand};
use ekifo_core::Lens;

const DEFAULT_DB: &str = ".ekifo/world.db";
const MAX_HOPS: i64 = 6;

/// A local-first world engine that remembers what was known, when, and from whom.
#[derive(Parser)]
#[command(name = "ekifo", version)]
pub struct Args {
    /// World database file.
    #[arg(long, global = true, default_value = DEFAULT_DB)]
    pub db: PathBuf,
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Create a new world.
    Init {
        /// Fill it with the synthetic mini lab.
        #[arg(long)]
        demo: bool,
        #[arg(long)]
        name: Option<String>,
    },
    /// Write down a new thing.
    Add {
        /// Kind, such as intent.item, physical.space or artifact.record.
        kind: String,
        name: String,
        #[arg(long)]
        description: Option<String>,
    },
    /// Write down what a property of a thing is.
    Set {
        /// Entity ID, or its name when only one thing has it.
        thing: String,
        /// Property, such as intent.status.
        property: String,
        /// Text, or JSON such as 21.5 or true.
        value: String,
        #[arg(long)]
        unit: Option<String>,
        #[command(flatten)]
        how: How,
    },
    /// Write down how two things are related.
    Link {
        /// Entity ID or name.
        subject: String,
        /// Relation, such as part_of, depends_on or contains.
        predicate: String,
        /// Entity ID or name.
        object: String,
        #[command(flatten)]
        how: How,
    },
    /// Withdraw one claim, such as a mistake. The one before it holds again.
    Retract {
        /// Assertion ID, as `set`, `link` and `evidence` print it.
        assertion: String,
        #[arg(long)]
        reason: String,
    },
    /// List what the world holds, or explore around one entity.
    World {
        /// Entity ID to explore from.
        #[arg(long)]
        entity: Option<String>,
        /// How many relations to follow from the entity.
        #[arg(long, default_value_t = 1, requires = "entity",
            value_parser = clap::value_parser!(u32).range(1..=MAX_HOPS))]
        depth: u32,
        #[command(flatten)]
        at: Coordinates,
    },
    /// List gaps, conflicts, stale values and unreachable sources.
    Radar {
        #[command(flatten)]
        at: Coordinates,
    },
    /// Open the world in a browser on this machine. Nothing can be changed through it.
    Serve,
    /// Show what changed between two journal positions. By default, everything since the start.
    Diff {
        #[command(flatten)]
        range: DiffRange,
    },
    /// Show what one answer rests on, back to the claims that were not derived.
    Evidence {
        /// Entity ID.
        entity: String,
        /// Property, such as room.temperature.
        property: String,
        /// Kind of claim to ask for: current, intended, predicted or simulated.
        #[arg(long, default_value = "current", value_parser = lens)]
        lens: Lens,
        #[command(flatten)]
        at: Coordinates,
    },
    /// Compare plans, forecasts or simulations with the present, and list the gaps.
    Compare {
        /// Kind of claim to compare: intended, predicted or simulated.
        #[arg(long, default_value = "intended", value_parser = forward_lens)]
        lens: Lens,
        #[command(flatten)]
        at: Coordinates,
    },
    /// Ask what would follow from assumed values. The journal never changes.
    Scenario {
        #[command(subcommand)]
        action: ScenarioAction,
    },
    /// Replay the journal, check every digest and repair the projections if they differ.
    Replay,
    /// Write the journal, or the part about some entities, to a portable bundle.
    Export {
        /// A new file, or - for standard output.
        file: PathBuf,
        /// Only export what is known about this entity. Repeat it for more, or combine it with --kind.
        #[arg(long, value_name = "ID")]
        entity: Vec<String>,
        /// Only export what is known about entities of this kind. Can be repeated.
        #[arg(long)]
        kind: Vec<String>,
    },
    /// Create a new world from a bundle.
    #[command(visible_alias = "restore")]
    Import {
        /// A bundle file, or - for standard input.
        file: PathBuf,
        /// A copy you already hold. Refuse a bundle that lacks any of its events.
        #[arg(long, value_name = "DB")]
        continues: Option<PathBuf>,
    },
    /// Append a batch of NDJSON candidates. The whole batch is accepted or refused.
    Ingest {
        /// The source the batch must come from, such as src:probe.
        #[arg(long, value_name = "ID")]
        source: String,
        /// Take a complete batch that has fewer records than before. Look at it first: what it does
        /// not list is retracted.
        #[arg(long)]
        allow_smaller: bool,
        /// A batch file, or - for standard input.
        file: PathBuf,
    },
    /// Ingest every *.ndjson file in a drop folder, in name order.
    ///
    /// Accepted files are removed once their records are in the journal. Refused files move to _quarantine.
    Harvest { dir: PathBuf },
}

#[derive(Subcommand)]
pub enum ScenarioAction {
    /// Pin a scenario file to the baseline, run it and record it.
    Create {
        /// A JSON scenario file, or - for standard input.
        file: PathBuf,
        #[command(flatten)]
        at: Coordinates,
    },
    /// List recorded scenarios.
    List,
    /// Run a recorded scenario again on its own baseline and show the result.
    Show {
        /// Scenario ID.
        id: String,
    },
}

/// How a claim written by hand is known.
#[derive(clap::Args)]
pub struct How {
    /// How it is known. A plan or a forecast never counts as how things are.
    #[arg(long = "as", value_name = "KIND", default_value = "reported",
        value_parser = ["reported", "observed", "intended", "predicted"])]
    pub known: String,
}

fn lens(name: &str) -> Result<Lens, String> {
    serde_json::from_value(name.into()).map_err(|_| format!("there is no lens {name}"))
}

fn forward_lens(name: &str) -> Result<Lens, String> {
    match lens(name)? {
        Lens::Current => Err("current cannot be compared with itself".into()),
        forward => Ok(forward),
    }
}

/// Coordinates of a historical query. Give all three or none.
#[derive(clap::Args)]
pub struct Coordinates {
    /// World instant asked about, in UTC microseconds.
    #[arg(long, value_name = "US", requires_all = ["known_at", "evaluated_at"],
        value_parser = clap::value_parser!(i64).range(0..))]
    pub valid_at: Option<i64>,
    /// Journal position whose knowledge is used.
    #[arg(long, value_name = "SEQ", requires_all = ["valid_at", "evaluated_at"],
        value_parser = clap::value_parser!(i64).range(0..))]
    pub known_at: Option<i64>,
    /// Instant used to judge freshness, in UTC microseconds.
    #[arg(long, value_name = "US", requires_all = ["valid_at", "known_at"],
        value_parser = clap::value_parser!(i64).range(0..))]
    pub evaluated_at: Option<i64>,
}

/// Naming a position makes the query historical, so it needs both instants too.
#[derive(clap::Args)]
pub struct DiffRange {
    /// Journal position to compare from, not included.
    #[arg(long, value_name = "SEQ", requires_all = ["valid_at", "evaluated_at"],
        value_parser = clap::value_parser!(i64).range(0..))]
    pub from: Option<i64>,
    /// Journal position to compare to, included. The end of the journal by default.
    #[arg(long, value_name = "SEQ", requires_all = ["valid_at", "evaluated_at"],
        value_parser = clap::value_parser!(i64).range(0..))]
    pub to: Option<i64>,
    /// World instant asked about, in UTC microseconds.
    #[arg(long, value_name = "US", requires = "evaluated_at",
        value_parser = clap::value_parser!(i64).range(0..))]
    pub valid_at: Option<i64>,
    /// Instant used to judge freshness, in UTC microseconds.
    #[arg(long, value_name = "US", requires = "valid_at",
        value_parser = clap::value_parser!(i64).range(0..))]
    pub evaluated_at: Option<i64>,
}
