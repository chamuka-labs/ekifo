//! The command as a user runs it.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{demo, json, refusal, text};
use serde_json::Value;

const DEMO_BUDGET: Duration = Duration::from_secs(5);
const ROOM: &str = "01ba60d3-3800-7cb5-891f-1dd0404877d1";

#[test]
fn the_demo_is_ready_within_its_budget() {
    let dir = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let created = json(dir.path(), &["init", "--demo"]);
    assert!(started.elapsed() < DEMO_BUDGET);
    assert_eq!(created["events"], 45);
    assert!(refusal(dir.path(), &["init", "--demo"]).contains("already exists"));
}

#[test]
fn radar_finds_the_demo_problems_and_cites_them() {
    let dir = demo();
    let radar = json(dir.path(), &["radar"]);
    let items = radar["items"].as_array().unwrap();
    let mut signals: Vec<_> = items
        .iter()
        .flat_map(|item| item["signals"].as_array().unwrap())
        .map(|signal| signal.as_str().unwrap())
        .collect();
    signals.sort_unstable();
    signals.dedup();
    assert_eq!(signals, ["conflict", "gap", "stale", "unreachable"]);
    for item in items {
        let evidence = item["evidence"].as_array().unwrap();
        assert!(!evidence.is_empty(), "{item}");
        assert!(evidence.iter().all(|e| e["event_id"].is_string()));
    }
    let shown = text(dir.path(), &["radar"]);
    for expected in [
        "GAP",
        "CONFLICT",
        "as:node-state-monitor",
        "src:operator-log",
    ] {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
}

#[test]
fn diff_covers_everything_by_default_and_a_range_on_request() {
    let dir = demo();
    let all = json(dir.path(), &["diff"]);
    assert_eq!(
        all["changes"]["entities_added"].as_array().unwrap().len(),
        14
    );
    assert_eq!(
        all["changes"]["relations_added"].as_array().unwrap().len(),
        16
    );
    assert!(text(dir.path(), &["diff"]).contains("as:status-3"));

    let instants = [
        "--valid-at",
        "1900000500000000",
        "--evaluated-at",
        "1900000500000000",
    ];
    let range = [&["diff", "--from", "39", "--to", "41"][..], &instants].concat();
    let revert = json(dir.path(), &range);
    let changed = revert["changes"]["values_changed"].as_array().unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(
        changed[0]["after"]["evidence"][0]["assertion_id"],
        "as:status-3"
    );
}

#[test]
fn history_needs_all_three_coordinates() {
    let dir = demo();
    assert!(refusal(dir.path(), &["radar", "--known-at", "38"]).contains("--valid-at"));
    assert!(refusal(dir.path(), &["diff", "--from", "38"]).contains("--evaluated-at"));
    let past = [
        "radar",
        "--known-at",
        "38",
        "--valid-at",
        "1900000190000000",
        "--evaluated-at",
        "1900000190000000",
    ];
    let items = json(dir.path(), &past)["items"].clone();
    // Only the expected power reading is missing. The probe has just reported.
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["signals"][0], "gap");
}

#[test]
fn world_lists_entities_and_explores_around_one() {
    let dir = demo();
    let world = json(dir.path(), &["world"]);
    assert_eq!(world["entities"].as_array().unwrap().len(), 14);
    let near = json(dir.path(), &["world", "--entity", ROOM]);
    let far = json(dir.path(), &["world", "--entity", ROOM, "--depth", "2"]);
    let count = |found: &Value| found["neighborhood"]["nodes"].as_array().unwrap().len();
    assert!(count(&near) > 1 && count(&far) > count(&near));
    assert!(refusal(dir.path(), &["world", "--entity", "nobody"]).contains("not known"));
}

#[test]
fn a_world_moves_through_a_bundle_unchanged() {
    let dir = demo();
    let here = dir.path();
    text(here, &["export", "lab.ndjson"]);
    assert!(refusal(here, &["export", "lab.ndjson"]).contains("lab.ndjson"));
    text(here, &["--db", "copy.db", "import", "lab.ndjson"]);
    assert_eq!(
        text(here, &["export", "-"]),
        text(here, &["--db", "copy.db", "export", "-"])
    );
    assert_eq!(
        json(here, &["replay"]),
        json(here, &["--db", "copy.db", "replay"])
    );
    assert_eq!(json(here, &["replay"])["projections_repaired"], false);
}

#[test]
fn a_held_copy_is_only_replaced_by_a_journal_that_continues_it() {
    let dir = demo();
    let here = dir.path();
    text(here, &["export", "older.ndjson"]);
    text(here, &["--db", "held.db", "import", "older.ndjson"]);
    text(here, &["add", "physical.space", "Store room"]);
    text(here, &["export", "newer.ndjson"]);

    let take = ["--db", "next.db", "import", "newer.ndjson", "--continues"];
    text(here, &[&take[..], &["held.db"]].concat());

    // The held copy is written to, so the writer's next journal no longer continues it.
    text(here, &["--db", "held.db", "add", "physical.space", "Shed"]);
    let refuse = ["--db", "no.db", "import", "newer.ndjson", "--continues"];
    let refused = refusal(here, &[&refuse[..], &["held.db"]].concat());
    assert!(refused.contains("does not continue"), "{refused}");
    assert!(!here.join("no.db").exists());
}

#[test]
fn a_scoped_export_says_what_it_leaves_out() {
    let dir = demo();
    let here = dir.path();
    let both = ["--entity", ROOM, "--kind", "intent.item"];
    let repeated = ["--kind", "intent.item", "--entity", ROOM, "--entity", ROOM];
    let bundle = text(here, &[&["export", "-"][..], &both].concat());
    assert_eq!(
        bundle,
        text(here, &[&["export", "-"][..], &repeated].concat())
    );

    let exported = json(here, &[&["export", "part.ndjson"][..], &both].concat());
    let manifest = &exported["manifest"];
    assert_eq!(manifest["scope"]["entities"][0], ROOM);
    assert_eq!(manifest["scope"]["kinds"][0], "intent.item");
    assert_eq!(manifest["excluded_artifacts"], 1);
    let excluded = manifest["excluded_events"].as_u64().unwrap();
    assert_eq!(exported["events"].as_u64().unwrap() + excluded, 45);

    let restored = text(here, &["--db", "part.db", "restore", "part.ndjson"]);
    assert!(
        restored.contains(&format!("Left out: {excluded} events")),
        "{restored}"
    );
    assert_eq!(text(here, &["--db", "part.db", "export", "-"]), bundle);
    let replayed = json(here, &["--db", "part.db", "replay"]);
    assert_eq!(replayed["projections_repaired"], false);
    let radar = json(here, &["--db", "part.db", "radar"]);
    for item in radar["items"].as_array().unwrap() {
        assert!(item["entity_name"].is_string(), "not in the copy: {item}");
    }
    let near = ["--db", "part.db", "world", "--entity", ROOM];
    let nodes = |found: Value| found["neighborhood"]["nodes"].clone();
    assert_eq!(
        nodes(json(here, &near)),
        nodes(json(here, &["world", "--entity", ROOM]))
    );
}

#[test]
fn an_export_reports_redacted_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let here = dir.path();
    let events = include_str!("../../../fixtures/golden-replay/events.ndjson");
    let events = ekifo_store::parse_events(events).unwrap();
    ekifo_store::Store::create_with(&here.join("golden.db"), "golden", events).unwrap();
    let export = |file, kind| {
        let args = ["--db", "golden.db", "export", file, "--kind", kind];
        json(here, &args)["manifest"].clone()
    };
    let tasks = export("tasks.ndjson", "intent.item");
    assert_eq!(tasks["excluded_secrets"], 1);
    assert_eq!(tasks["redacted_secrets"], 0);
    let spaces = export("spaces.ndjson", "physical.space");
    assert_eq!(spaces["excluded_secrets"], 0);
    assert_eq!(spaces["redacted_secrets"], 1);
}

#[test]
fn a_scope_that_matches_nothing_known_writes_no_file() {
    let dir = demo();
    let here = dir.path();
    let refused = refusal(here, &["export", "none.ndjson", "--entity", "nobody"]);
    assert!(refused.contains("unknown_entity"), "{refused}");
    let refused = refusal(here, &["export", "none.ndjson", "--kind", "rooms"]);
    assert!(refused.contains("unknown_kind"), "{refused}");
    assert!(!here.join("none.ndjson").exists());
}

#[test]
fn a_missing_world_is_not_created_by_reading() {
    let dir = tempfile::tempdir().unwrap();
    assert!(refusal(dir.path(), &["radar"]).contains("no world"));
    assert!(!dir.path().join(".ekifo").exists());
}

#[test]
fn serve_prints_a_working_address_and_answers_until_stopped() {
    let dir = demo();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ekifo"))
        .current_dir(dir.path())
        .arg("serve")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let url = lines
        .by_ref()
        .map(|line| line.unwrap().trim().to_owned())
        .find(|line| line.starts_with("http://127.0.0.1:"))
        .unwrap();
    let (origin, token) = url.split_once("/#token=").unwrap();
    let host = origin.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(host).unwrap();
    let request = format!(
        "GET /api/status HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert!(
        reply.ends_with(r#"{"head":45,"world":"mini-lab"}"#),
        "{reply}"
    );
}

#[test]
fn serve_takes_no_address_and_needs_a_world() {
    let dir = tempfile::tempdir().unwrap();
    assert!(refusal(dir.path(), &["serve"]).contains("no world"));
    for option in ["--host", "--port", "--bind"] {
        assert!(refusal(dir.path(), &["serve", option, "1"]).contains("unexpected argument"));
    }
}

const SCENARIO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/scenario.json");
const NODE: &str = "01ba60d3-3800-7179-8324-169b915b3f38";

#[test]
fn a_scenario_can_be_recorded_listed_and_run_again() {
    let dir = demo();
    let dir = dir.path();
    let journal = text(dir, &["export", "-"]);
    let created = json(dir, &["scenario", "create", SCENARIO]);
    assert_eq!(created["reproduced"], true);
    assert_eq!(created["outcome"]["energy"]["known_mj"], 149_400_000);
    assert_eq!(created["outcome"]["energy"]["complete"], false);
    let id = created["scenario"]["scenario_id"].as_str().unwrap();
    let listed = json(dir, &["scenario", "list"]);
    assert_eq!(listed["scenarios"][0], created["scenario"]);
    assert_eq!(json(dir, &["scenario", "show", id]), created);
    assert_eq!(text(dir, &["export", "-"]), journal);

    let shown = text(dir, &["scenario", "show", id]);
    for expected in [
        "149400000 mJ, only the loads with a known power",
        "run.mean_power is unknown",
        "as:run1-power",
        "MISSING",
    ] {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
    assert!(refusal(dir, &["scenario", "show", ROOM]).contains("there is no scenario"));
}

#[test]
fn a_gap_cannot_drive_the_terminal_with_names_from_the_scenario_file() {
    let dir = demo();
    let dir = dir.path();
    // A load without a known power is never simulated, so the schema does not check these names.
    let spec = serde_json::json!({
        "name": "Hostile names",
        "energy": [{
            "entity_id": NODE,
            "power_property": "power\u{1b}[31m",
            "energy_property": "energy\u{1b}[2J",
            "duration_s": 1,
        }],
    });
    let file = dir.join("hostile.json");
    std::fs::write(&file, spec.to_string()).unwrap();
    let shown = text(dir, &["scenario", "create", file.to_str().unwrap()]);
    assert!(shown.contains("GAP  energy\u{fffd}[2J"), "{shown}");
    assert!(shown.contains("power\u{fffd}[31m is unknown"), "{shown}");
    assert!(!shown.contains('\u{1b}'), "{shown}");
}

#[test]
fn evidence_and_compare_cite_both_sides_of_a_dispute() {
    let dir = demo();
    let dir = dir.path();
    let spine = &json(dir, &["evidence", NODE, "node.state"])["spine"];
    assert_eq!(spine["resolution"]["value"]["status"], "Conflict");
    assert_eq!(spine["claims"].as_array().unwrap().len(), 2);
    let compared = text(dir, &["compare"]);
    for expected in ["UNDECIDED", "as:node-state-plan", "as:node-state-operator"] {
        assert!(compared.contains(expected), "{expected} in {compared}");
    }
    assert!(refusal(dir, &["compare", "--lens", "current"]).contains("with itself"));
    assert!(refusal(dir, &["evidence", "nobody", "node.state"]).contains("not known"));
}

// Assembled at run time, so that no file in the repository looks like it holds a credential.
fn fake_credential() -> String {
    format!("DB_PASSWORD={}", "correct-horse")
}

#[test]
fn a_credential_is_not_taken_in_as_a_world_name() {
    let dir = tempfile::tempdir().unwrap();
    let secret = fake_credential();
    let said = refusal(dir.path(), &["init", "--name", &secret]);
    assert!(said.contains("secret_pattern"), "{said}");
    assert!(!said.contains("correct-horse"), "{said}");
    assert!(!dir.path().join(".ekifo/world.db").exists());
}

#[test]
fn a_bundle_with_a_credential_is_refused_without_repeating_it() {
    let dir = demo();
    let dir = dir.path();
    let bundle = text(dir, &["export", "-"]);
    let (manifest, events) = bundle.split_once('\n').unwrap();
    // The digests no longer fit either, but the credential has to be what is reported.
    let tainted = format!("{manifest}\n{}\n{events}", fake_credential());
    std::fs::write(dir.join("tainted.ndjson"), tainted).unwrap();
    let args = ["--db", "restored.db", "import", "tainted.ndjson"];
    let said = refusal(dir, &args);
    assert!(said.contains("line 2: secret_pattern"), "{said}");
    assert!(!said.contains("correct-horse"), "{said}");
    assert!(!dir.join("restored.db").exists());
}

#[test]
fn a_scenario_that_assumes_a_credential_is_not_recorded() {
    let dir = demo();
    let dir = dir.path();
    let named_by_property = serde_json::json!({
        "name": "what if",
        "assume": [{ "entity_id": NODE, "property": "node.password", "value": "x1", "unit": null }],
    });
    let named_by_text = serde_json::json!({ "name": fake_credential() });
    for spec in [named_by_property, named_by_text] {
        std::fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
        let said = refusal(dir, &["scenario", "create", "spec.json"]);
        assert!(said.contains("secret_pattern"), "{said}");
        assert!(!said.contains("correct-horse"), "{said}");
    }
    let listed = json(dir, &["scenario", "list"]);
    assert_eq!(listed["scenarios"].as_array().unwrap().len(), 0);
}
