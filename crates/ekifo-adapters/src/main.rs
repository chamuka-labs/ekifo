#![forbid(unsafe_code)]
//! The `ekifo-map` command: reads one snapshot, writes one NDJSON batch.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{error::Error, fs};

use clap::{Parser, Subcommand};
use ekifo_adapters::{ManifestOptions, SnapshotOptions, map_hq_snapshot, map_run_manifest};

const STANDARD_STREAM: &str = "-";

/// Map a snapshot from another tool to a batch for `ekifo ingest`. The input is only read.
#[derive(Parser)]
#[command(name = "ekifo-map", version)]
struct Args {
    /// The source to report as, such as src:tasks.
    #[arg(long, global = true, value_name = "ID", default_value = "src:mapped")]
    source: String,
    #[command(subcommand)]
    input: Input,
}

#[derive(Subcommand)]
enum Input {
    /// A JSON list of tasks from HQ.
    HqSnapshot {
        /// When the snapshot was taken, such as 2030-01-31T08:00:00Z. Use a new time for each snapshot.
        #[arg(long, value_name = "UTC")]
        exported_at: String,
        /// The snapshot holds every task, so claims about missing ones are retracted.
        #[arg(long)]
        complete: bool,
        /// A JSON file, or - for standard input.
        file: PathBuf,
    },
    /// An ekifo.run_manifest.v0 file.
    RunManifest {
        /// Raise it to send a corrected manifest of the same run.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(i64).range(1..))]
        revision: i64,
        /// An entity that another source has already declared. Can be repeated.
        #[arg(long, value_name = "ID")]
        known: Vec<String>,
        /// A JSON file, or - for standard input.
        file: PathBuf,
    },
}

fn main() -> ExitCode {
    match run(&Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> Result<(), Box<dyn Error>> {
    let source_id = args.source.as_str();
    let batch = match &args.input {
        Input::HqSnapshot {
            exported_at,
            complete,
            file,
        } => {
            let options = SnapshotOptions {
                source_id,
                exported_at,
                complete: *complete,
            };
            map_hq_snapshot(&read(file)?, &options)?
        }
        Input::RunManifest {
            revision,
            known,
            file,
        } => {
            let options = ManifestOptions {
                source_id,
                revision: *revision,
                known,
            };
            map_run_manifest(&read(file)?, &options)?
        }
    };
    // Written only once it is whole, so a failed mapping cannot pass for a short batch.
    io::stdout().lock().write_all(batch.as_bytes())?;
    Ok(())
}

fn read(file: &Path) -> io::Result<String> {
    if file == Path::new(STANDARD_STREAM) {
        return io::read_to_string(io::stdin().lock().by_ref());
    }
    fs::read_to_string(file)
}
