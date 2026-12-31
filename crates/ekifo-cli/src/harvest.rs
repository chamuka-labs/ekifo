//! The drop folder in front of `ekifo ingest` (ADR-007).
//!
//! Each file is renamed into `_staging`, read once and then either ingested and removed or moved to
//! `_quarantine`. Staging holds one file at a time. Nothing here repeats file content.

use std::error::Error;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use ekifo_core::{Batch, Refusal, guard::looks_secret};
use ekifo_store::{Ingested, Store};
use serde::Serialize;
use uuid::Uuid;

use crate::{describe, read_batch};

const STAGING: &str = "_staging";
const QUARANTINE: &str = "_quarantine";
const LOCK: &str = ".lock";
const BATCH_EXTENSION: &str = "ndjson";
const MAX_SHOWN_NAME: usize = 128;
/// Shown instead of a file name that could hold a secret or drive a terminal.
pub const UNSAFE_NAME: &str = "(name withheld)";

#[derive(Default, Serialize)]
pub struct Harvested {
    pub ingested: Vec<IngestedFile>,
    pub quarantined: Vec<QuarantinedFile>,
    /// Entries that are not published batches, such as folders, links and files still being written.
    pub ignored: usize,
}

#[derive(Serialize)]
pub struct IngestedFile {
    pub file: Option<String>,
    #[serde(flatten)]
    pub outcome: Ingested,
}

/// Also the sidecar that is written next to a quarantined file.
#[derive(Serialize)]
pub struct QuarantinedFile {
    pub id: String,
    /// The original name, unless it is unsafe to repeat.
    pub file: Option<String>,
    pub bytes: u64,
    pub quarantined_us: i64,
    pub line: Option<usize>,
    pub codes: Vec<&'static str>,
}

impl QuarantinedFile {
    pub fn refusal(&self) -> Refusal {
        Refusal {
            line: self.line,
            codes: self.codes.clone(),
        }
    }
}

pub fn run(store: &mut Store, dir: &Path, now_us: i64) -> Result<Harvested, Box<dyn Error>> {
    let folder = Folder::open(dir)?;
    let _lock = folder.lock()?;
    let mut report = Harvested::default();
    // A run that was cut off can leave a file behind. Ingesting it again changes nothing.
    let (left_behind, _) = batches_in(&folder.staging)?;
    for staged in left_behind {
        folder.take_in(store, &staged, now_us, &mut report)?;
    }
    let (published, ignored) = batches_in(dir)?;
    report.ignored = ignored;
    for incoming in published {
        let staged = folder
            .staging
            .join(incoming.file_name().unwrap_or_default());
        match fs::rename(&incoming, &staged) {
            // Its producer took it back.
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            renamed => renamed.map_err(|error| describe(&error, dir))?,
        }
        folder.take_in(store, &staged, now_us, &mut report)?;
    }
    Ok(report)
}

struct Folder {
    staging: PathBuf,
    quarantine: PathBuf,
}

impl Folder {
    fn open(dir: &Path) -> Result<Self, String> {
        let folder = Self {
            staging: dir.join(STAGING),
            quarantine: dir.join(QUARANTINE),
        };
        for path in [&folder.staging, &folder.quarantine] {
            create_private_dir(path).map_err(|error| describe(&error, path))?;
        }
        Ok(folder)
    }

    /// Holds off other harvests of this folder for as long as the returned file is open.
    fn lock(&self) -> Result<File, String> {
        let path = self.staging.join(LOCK);
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|error| describe(&error, &path))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(TryLockError::WouldBlock) => {
                Err("another harvest of this folder is running".into())
            }
            Err(TryLockError::Error(error)) => Err(describe(&error, &path)),
        }
    }

    /// Ingests or quarantines one staged file. On any other failure it stays staged for the next run.
    fn take_in(
        &self,
        store: &mut Store,
        staged: &Path,
        now_us: i64,
        report: &mut Harvested,
    ) -> Result<(), Box<dyn Error>> {
        let result = read_staged(staged)
            .map_err(ekifo_store::Error::from)
            .and_then(|batch| store.ingest(&batch, now_us));
        match result {
            Ok(outcome) => {
                fs::remove_file(staged).map_err(|error| describe(&error, &self.staging))?;
                let file = shown_name(staged);
                report.ingested.push(IngestedFile { file, outcome });
            }
            Err(ekifo_store::Error::Refused(refusal)) => {
                let quarantined = self.quarantine(staged, refusal, now_us);
                let quarantined =
                    quarantined.map_err(|error| describe(&error, &self.quarantine))?;
                report.quarantined.push(quarantined);
            }
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    // The sidecar goes first, so a quarantined file never lacks its explanation.
    fn quarantine(
        &self,
        staged: &Path,
        refusal: Refusal,
        now_us: i64,
    ) -> io::Result<QuarantinedFile> {
        let id = Uuid::now_v7().to_string();
        let entry = QuarantinedFile {
            file: shown_name(staged),
            bytes: fs::symlink_metadata(staged)?.len(),
            quarantined_us: now_us,
            line: refusal.line,
            codes: refusal.codes,
            id,
        };
        let mut sidecar = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(self.quarantine.join(format!("{}.json", entry.id)))?;
        sidecar.write_all(&serde_json::to_vec_pretty(&entry)?)?;
        sidecar.sync_all()?;
        let rejected = self.quarantine.join(format!("{}.rejected", entry.id));
        fs::rename(staged, rejected)?;
        Ok(entry)
    }
}

fn read_staged(staged: &Path) -> Result<Batch, Refusal> {
    // It could have been swapped between listing and renaming. Opening a pipe would hang.
    let is_file = fs::symlink_metadata(staged).is_ok_and(|found| found.is_file());
    if !is_file {
        return Err(Refusal::whole("not_a_file"));
    }
    let bytes = File::open(staged).and_then(read_batch);
    Batch::read(&bytes.map_err(|_| Refusal::whole("unreadable"))?)
}

/// Published batch files in name order, and how many other entries there are.
fn batches_in(dir: &Path) -> Result<(Vec<PathBuf>, usize), String> {
    let list = || -> io::Result<_> {
        let mut found = Vec::new();
        let mut ignored = 0;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if [STAGING, QUARANTINE, LOCK].iter().any(|own| name == *own) {
                continue;
            }
            if entry.file_type()?.is_file() && is_published(&name) {
                found.push(entry.path());
            } else {
                ignored += 1;
            }
        }
        found.sort();
        Ok((found, ignored))
    };
    list().map_err(|error| describe(&error, dir))
}

fn is_published(name: &OsStr) -> bool {
    let is_hidden = name.as_encoded_bytes().starts_with(b".");
    !is_hidden && Path::new(name).extension() == Some(OsStr::new(BATCH_EXTENSION))
}

fn shown_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    let is_safe = name.len() <= MAX_SHOWN_NAME && name.chars().all(is_plain) && !looks_secret(name);
    is_safe.then(|| name.to_owned())
}

/// Quarantined files can hold secrets, so only their owner may look inside.
fn create_private_dir(path: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(path) {
        Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    // A link could send staged files to another disk or out of the drop folder.
    if fs::symlink_metadata(path)?.is_dir() {
        return Ok(());
    }
    Err(io::Error::new(ErrorKind::NotADirectory, "not a folder"))
}
