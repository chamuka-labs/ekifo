//! What survives when the writer is killed.
//!
//! This covers process death. Power loss also depends on the disk honouring `fsync`.

mod common;

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use common::{START_US, Scratch, note};
use ekifo_store::Store;
use rusqlite::Connection;

const WRITER_PATH: &str = "EKIFO_TEST_WRITER_PATH";
const BATCH: i64 = 3;
const ROUNDS: u64 = 12;
/// Ends the writer by itself if the test that should kill it dies first.
const MAX_BATCHES: i64 = 5_000;

fn append_batch(store: &mut Store, batch: i64) {
    let revisions = batch * BATCH + 1..=(batch + 1) * BATCH;
    let drafts: Vec<_> = revisions.map(|rev| note(0, rev, "written")).collect();
    store.append(&drafts, START_US).unwrap();
}

/// Not a test by itself: the kill test runs this in a child process.
#[test]
fn writer_child() {
    let Some(path) = env::var_os(WRITER_PATH) else {
        return;
    };
    let mut store = Store::open(Path::new(&path)).unwrap();
    let first = store
        .world()
        .events()
        .iter()
        .filter(|e| e.assertion().is_some())
        .count() as i64;
    for batch in first / BATCH..MAX_BATCHES {
        append_batch(&mut store, batch);
        // Stdout itself, because the test harness captures `println!`.
        writeln!(
            std::io::stdout().lock(),
            "\nacknowledged {}",
            store.world().head()
        )
        .unwrap();
    }
}

/// Runs a writer, kills it after `delay` and returns the last head it acknowledged.
fn kill_a_writer(path: &Path, delay: Duration) -> i64 {
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "writer_child", "--nocapture"])
        .env(WRITER_PATH, path)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let acknowledged = |line: String| line.strip_prefix("acknowledged ")?.parse::<i64>().ok();
    let first = lines.by_ref().map_while(Result::ok).find_map(acknowledged);
    thread::sleep(delay);
    child.kill().unwrap();
    child.wait().unwrap();
    let rest = lines.map_while(Result::ok).filter_map(acknowledged);
    rest.last()
        .or(first)
        .expect("the writer acknowledged something")
}

fn assert_whole_batches(store: &mut Store, base: i64) {
    let written = store.world().head() - base;
    assert_eq!(written % BATCH, 0, "a batch was torn");
    assert!(
        !store.replay().unwrap().repaired,
        "projections lag the journal"
    );
}

#[test]
fn a_killed_writer_loses_nothing_it_acknowledged() {
    let scratch = Scratch::new();
    let path = scratch.path("spaces.db");
    let base = scratch.with_spaces(1).world().head();
    for round in 0..ROUNDS {
        // Uneven delays spread the kills over the phases of a commit.
        let acknowledged = kill_a_writer(&path, Duration::from_micros(round * 1_700));
        let mut store = Store::open(&path).unwrap();
        assert!(store.world().head() >= acknowledged, "round {round}");
        assert_whole_batches(&mut store, base);
    }
}

/// Cuts the log at every kind of offset, which is what a commit interrupted half way leaves behind.
#[test]
fn a_commit_cut_short_disappears_as_a_whole() {
    let scratch = Scratch::new();
    let path = scratch.path("spaces.db");
    let mut store = scratch.with_spaces(1);
    let base = store.world().head();
    // Move the setup into the main file, so the log holds only the batches below.
    let raw = Connection::open(&path).unwrap();
    let checkpoint = "PRAGMA wal_checkpoint(TRUNCATE)";
    raw.query_row(checkpoint, [], |_| Ok(())).unwrap();
    for batch in 0..4 {
        append_batch(&mut store, batch);
    }
    let full = store.world().head();
    let log = fs::read(wal(&path)).unwrap();
    let copy = scratch.path("copy.db");
    let mut heads = Vec::new();
    for cut in (0..=log.len()).step_by(1_357).chain([log.len()]) {
        fs::copy(&path, &copy).unwrap();
        fs::write(wal(&copy), &log[..cut]).unwrap();
        let mut survivor = Store::open(&copy).unwrap();
        assert_whole_batches(&mut survivor, base);
        heads.push(survivor.world().head());
    }
    assert!(heads.is_sorted(), "a longer log never holds less");
    assert_eq!((heads[0], heads[heads.len() - 1]), (base, full));
}

fn wal(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}-wal", path.display()))
}

#[test]
fn an_uncommitted_transaction_leaves_no_trace() {
    let scratch = Scratch::new();
    let path = scratch.path("spaces.db");
    let mut store = scratch.with_spaces(1);
    let before = store.export().unwrap();
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch(
        "BEGIN IMMEDIATE;
        INSERT INTO events SELECT 99, 'x', event_type, ingested_us, origin_id, 99, source_id, 'x',
            record_rev, record_part, record_order, content_hash FROM events WHERE seq = 1;",
    )
    .unwrap();
    drop(raw);
    assert_eq!(Store::open(&path).unwrap().export().unwrap(), before);
}
