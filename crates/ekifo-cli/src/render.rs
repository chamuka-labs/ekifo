//! Plain text output. Text from a journal is cleaned, because a bundle can come from anyone.

use std::path::Path;

use ekifo_core::{
    At, Cause, Comparison, ComparisonRow, Diff, EpistemicKind, Evidence, Finding, Freshness, Lens,
    Link, Neighborhood, Outcome, RadarItem, RelationChange, Resolution, Signal, SourceHealth,
    Spine, ValueAxis, View, canonical::to_canonical,
};
use ekifo_store::{Absence, Ingested, Manifest, Replayed, SavedScenario, Store};
use serde_json::{Value, json};

use crate::harvest::{Harvested, UNSAFE_NAME};

const MICROS_PER_SECOND: i64 = 1_000_000;
const SECONDS_PER_DAY: i64 = 86_400;
const HASH_PREFIX: usize = "sha256:".len() + 12;

/// Replaces control characters, which could otherwise drive the reader's terminal.
pub fn clean(text: &str) -> String {
    let shown = |c: char| if c.is_control() { '\u{fffd}' } else { c };
    text.chars().map(shown).collect()
}

pub fn created(db: &Path, store: &Store, manifest: Option<&Manifest>) -> String {
    let world = store.world();
    format!(
        "Created world \"{}\" at {}\n{} events, {} entities\n{}",
        clean(store.name()),
        db.display(),
        world.events().len(),
        world.entities().len(),
        manifest.map(left_out).unwrap_or_default(),
    )
}

pub fn serving(name: &str, url: &str) -> String {
    format!(
        "Serving world \"{}\", read only, to browsers on this machine\n\n  {url}\n\n\
         Anyone with this address can read the world until you stop it with Ctrl+C.\n",
        clean(name)
    )
}

pub fn exported(file: &Path, manifest: &Manifest) -> String {
    format!(
        "Exported {} events to {}\n{}",
        manifest.event_count,
        file.display(),
        left_out(manifest)
    )
}

/// What a bundle does not carry. Empty when nothing is missing.
pub fn ingested(ingested: &Ingested) -> String {
    let mut out = format!(
        "Appended {} records, {} were already recorded\n",
        ingested.appended, ingested.already_recorded
    );
    out += match ingested.absence {
        Absence::Ignored | Absence::Applied => "",
        Absence::AlreadyApplied => {
            "This complete batch was applied before, so missing records were kept\n"
        }
    };
    if ingested.retracted > 0 {
        out += &format!(
            "Retracted {} assertions that the complete batch no longer lists\n",
            ingested.retracted
        );
    }
    if ingested.still_retracted > 0 {
        out += &format!(
            "{} listed assertions stay retracted. Send a new revision to bring them back\n",
            ingested.still_retracted
        );
    }
    out
}

pub fn harvested(report: &Harvested) -> String {
    let mut out = String::new();
    for file in &report.ingested {
        let name = file.file.as_deref().unwrap_or(UNSAFE_NAME);
        out += &format!("{name}: {}", ingested(&file.outcome));
    }
    for file in &report.quarantined {
        let name = file.file.as_deref().unwrap_or(UNSAFE_NAME);
        out += &format!("{name}: quarantined as {} ({})\n", file.id, file.refusal());
    }
    out + &format!(
        "{} files ingested, {} quarantined, {} ignored\n",
        report.ingested.len(),
        report.quarantined.len(),
        report.ignored
    )
}

fn left_out(manifest: &Manifest) -> String {
    let omitted = &manifest.omitted;
    let mut text = String::new();
    if omitted.scope.is_some() {
        text += &format!(
            "Scoped copy. Left out: {} events, of which {} create artifacts and {} were redacted\n",
            omitted.excluded_events, omitted.excluded_artifacts, omitted.excluded_secrets
        );
    }
    if manifest.redacted_secrets > 0 {
        text += &format!(
            "Events included without their redacted content: {}\n",
            manifest.redacted_secrets
        );
    }
    text
}

pub fn replayed(replayed: &Replayed) -> String {
    let projections = if replayed.repaired {
        "differed from the journal and were rebuilt"
    } else {
        "match the journal"
    };
    format!(
        "Replayed {} events up to seq {}\nDigests hold. {} assertion versions. Projections {projections}.\nJournal {}\n",
        replayed.events, replayed.head, replayed.versions, replayed.journal_hash
    )
}

pub fn overview_json(store: &Store, view: &View) -> Value {
    let entities: Vec<_> = view
        .entities()
        .map(|(id, kind)| json!({ "entity_id": id, "kind": kind, "name": view.name(id) }))
        .collect();
    json!({
        "at": view.at(),
        "name": store.name(),
        "entities": entities,
        "relations": view.edges(Lens::Current).len(),
    })
}

pub fn overview(store: &Store, view: &View) -> String {
    let entities: Vec<_> = view.entities().collect();
    let mut out = format!(
        "World \"{}\"\n{}\n{} entities, {} relations\n\n",
        clean(store.name()),
        coordinates(view.at()),
        entities.len(),
        view.edges(Lens::Current).len(),
    );
    for (id, kind) in entities {
        out += &format!("{id}  {kind:<20}  {}\n", label(view.name(id)));
    }
    out
}

pub fn neighborhood(at: At, found: &Neighborhood) -> String {
    let mut out = coordinates(at) + "\n\n";
    for node in &found.nodes {
        out += &format!(
            "depth {}  {}  {:<20}  {}\n",
            node.depth,
            node.entity_id,
            node.kind,
            label(node.name.as_deref())
        );
    }
    out += "\n";
    let name = |id: &str| {
        let node = found.nodes.iter().find(|node| node.entity_id == id);
        label(node.and_then(|node| node.name.as_deref()))
    };
    for edge in &found.edges {
        out += &format!(
            "{} {} {}  [{}]\n",
            name(&edge.subject_id),
            edge.predicate,
            name(&edge.object_id),
            edge.assertion_ids.join(", ")
        );
    }
    if found.truncated {
        out += "\nTruncated: there is more beyond these limits.\n";
    }
    out
}

pub fn radar(at: At, items: &[RadarItem]) -> String {
    let mut out = format!(
        "{}\n{} items need attention\n",
        coordinates(at),
        items.len()
    );
    for item in items {
        let signals: Vec<_> = item.signals.iter().map(|s| signal(*s)).collect();
        out += &format!(
            "\n{}  {} {}\n    entity {}\n{}{}",
            signals.join(" + "),
            label(item.entity_name.as_deref()),
            item.property,
            item.entity_id,
            axes(&item.resolution),
            evidence(&item.evidence)
        );
    }
    out
}

fn signal(signal: Signal) -> &'static str {
    match signal {
        Signal::Gap => "GAP",
        Signal::Conflict => "CONFLICT",
        Signal::Stale => "STALE",
        Signal::Unreachable => "UNREACHABLE",
        Signal::InputChanged => "INPUT CHANGED",
    }
}

pub fn diff(before: At, after: At, changes: &Diff) -> String {
    let mut out = format!(
        "Changes after seq {} up to seq {}\nvalid at {}, evaluated at {}\n",
        before.known_at_seq,
        after.known_at_seq,
        time(after.valid_at_us),
        time(after.evaluated_at_us)
    );
    if changes.is_empty() {
        return out + "\nNothing changed.\n";
    }
    for added in &changes.entities_added {
        out += &format!(
            "\n+ entity {}  {}\n{}",
            added.entity_id,
            label(added.name.as_deref()),
            evidence(std::slice::from_ref(&added.evidence))
        );
    }
    for change in &changes.relations_added {
        out += &relation('+', change);
    }
    for change in &changes.relations_removed {
        out += &relation('-', change);
    }
    for change in &changes.values_changed {
        out += &format!(
            "\n~ {} {}{}: {} to {}\n{}",
            label(change.entity_name.as_deref()),
            change.property,
            lens(change.lens),
            value(&change.before.resolution.value),
            value(&change.after.resolution.value),
            evidence(if change.after.evidence.is_empty() {
                &change.before.evidence
            } else {
                &change.after.evidence
            })
        );
    }
    if !changes.decisions.is_empty() {
        out += "\nRecorded decisions\n";
        out += &evidence(&changes.decisions);
    }
    out
}

pub fn spine(at: At, spine: &Spine) -> String {
    let mut out = format!(
        "{}\n\n{} {}{}\n    entity {}\n{}",
        coordinates(at),
        label(spine.entity_name.as_deref()),
        spine.property,
        lens(spine.lens),
        spine.entity_id,
        axes(&spine.resolution),
    );
    out += &claims(&spine.claims);
    if !spine.withdrawn.is_empty() {
        out += "    withdrawn, so not counted\n";
        out += &claims(&spine.withdrawn);
    }
    if let Some(decision) = &spine.decided_by {
        out += "    decided by\n";
        out += &evidence(std::slice::from_ref(decision));
    }
    if spine.truncated {
        out += "    Truncated: there are more claims behind this.\n";
    }
    out
}

/// Claims indented by how many derivations lie between them and the answer.
fn claims(links: &[Link]) -> String {
    links.iter().map(claim).collect()
}

fn claim(link: &Link) -> String {
    let indent = "  ".repeat(link.depth as usize);
    let claimed = match (&link.relation, &link.value) {
        (Some(r), _) => format!("{} {} {}", r.subject_id, r.predicate, r.object_id),
        (None, Some(value)) => measured(value, link.unit.as_deref()),
        (None, None) => String::new(),
    };
    let redacted = if link.redacted { "redacted" } else { "" };
    let rule = link.derivation_rule.as_deref().map(clean);
    let rule = rule.map(|rule| format!(" by {rule}")).unwrap_or_default();
    let retracted = if link.retracted { ", retracted" } else { "" };
    let kind = link.evidence.epistemic_kind;
    let kind = kind.map_or("", EpistemicKind::as_str);
    let parts = [kind, &claimed, redacted].into_iter();
    let parts: Vec<&str> = parts.filter(|part| !part.is_empty()).collect();
    let dated = link.evidence.valid_from_us;
    let dated = dated
        .map(|us| format!(", dated {}", time(us)))
        .unwrap_or_default();
    let changed = if link.input_changed {
        ", an input has changed"
    } else {
        ""
    };
    format!(
        "{indent}    {}{rule}{dated}{retracted}{changed}\n{indent}{}",
        parts.join(" "),
        evidence(std::slice::from_ref(&link.evidence))
    )
}

pub fn comparison(at: At, found: &Comparison) -> String {
    format!("{}\n{}", coordinates(at), findings(found))
}

fn findings(found: &Comparison) -> String {
    let proposed = found.lens.as_str();
    let mut out = format!(
        "{} {proposed} or expected values compared with the present\n",
        found.values.len()
    );
    for row in &found.values {
        out += &format!(
            "\n{}  {} {}: now {}, {proposed} {}\n{}",
            finding(row.finding),
            label(row.current.entity_name.as_deref()),
            row.current.property,
            value(&row.current.resolution.value),
            value(&row.proposed.resolution.value),
            grounds(row),
        );
    }
    for change in &found.relations_missing {
        out += &relation('?', change);
    }
    out
}

/// The claims on both sides. When there are none, the policy that expects the value.
fn grounds(row: &ComparisonRow) -> String {
    let claims = claims(&row.current.claims) + &claims(&row.proposed.claims);
    match &row.current.policy {
        Some(policy) if claims.is_empty() => evidence(std::slice::from_ref(policy)),
        _ => claims,
    }
}

fn finding(finding: Finding) -> &'static str {
    match finding {
        Finding::Agrees => "AGREES",
        Finding::Differs => "DIFFERS",
        Finding::Missing => "MISSING",
        Finding::Undecided => "UNDECIDED",
    }
}

pub fn scenarios(saved: &[SavedScenario]) -> String {
    let mut out = format!("{} scenarios\n", saved.len());
    for saved in saved {
        let scenario = &saved.scenario;
        out += &format!(
            "{}  seq {}  {}\n",
            scenario.scenario_id,
            scenario.anchors.known_at_seq,
            clean(&scenario.spec.name)
        );
    }
    out
}

pub fn scenario(saved: &SavedScenario, outcome: &Outcome) -> String {
    let scenario = &saved.scenario;
    let energy = &outcome.energy;
    let reproduced = if saved.is_reproduced_by(outcome) {
        "The result is the same as when it was recorded."
    } else {
        "The result differs from when it was recorded. An input may have been redacted since."
    };
    let mut out = format!(
        "Scenario \"{}\" {}\nBaseline {}\n{reproduced}\n",
        clean(&scenario.spec.name),
        scenario.scenario_id,
        coordinates(scenario.anchors.at()),
    );
    if !scenario.spec.energy.is_empty() {
        let extent = if energy.complete {
            "all loads"
        } else {
            "only the loads with a known power"
        };
        out += &format!("Energy {} mJ, {extent}\n", energy.known_mj);
    }
    for gap in &energy.gaps {
        out += &format!(
            "\nGAP  {} of {}: {} {}\n{}",
            clean(&gap.energy_property),
            clean(&gap.entity_id),
            clean(&gap.power_property),
            cause(gap.cause),
            evidence(&gap.evidence)
        );
    }
    out + "\n" + &findings(&outcome.comparison)
}

fn cause(cause: Cause) -> &'static str {
    match cause {
        Cause::Unknown => "is unknown",
        Cause::Conflict => "is disputed",
        Cause::Redacted => "is redacted",
        Cause::WrongUnit => "is not in mW",
        Cause::NotInteger => "is not a whole number of mW",
    }
}

fn relation(sign: char, change: &RelationChange) -> String {
    format!(
        "\n{sign} {} {} {}{}\n{}",
        label(change.subject_name.as_deref()),
        change.predicate,
        label(change.object_name.as_deref()),
        lens(change.lens),
        evidence(&change.evidence)
    )
}

fn lens(lens: Lens) -> String {
    match lens {
        Lens::Current => String::new(),
        other => format!(" ({})", other.as_str()),
    }
}

fn axes(resolution: &Resolution) -> String {
    let freshness = match resolution.freshness {
        Freshness::Fresh => "fresh".to_owned(),
        Freshness::Stale { since_us } => format!("stale since {}", time(since_us)),
        Freshness::NotApplicable => "not applicable".to_owned(),
    };
    let health = match resolution.source_health {
        SourceHealth::Reachable => "reachable".to_owned(),
        SourceHealth::Unreachable { since_us } => format!("unreachable since {}", time(since_us)),
        SourceHealth::NotMonitored => "not monitored".to_owned(),
    };
    let kind = resolution
        .epistemic_kind
        .map_or("none", EpistemicKind::as_str);
    format!(
        "    value {}\n    freshness {freshness}\n    source {health}\n    epistemic kind {kind}\n",
        value(&resolution.value)
    )
}

fn value(axis: &ValueAxis) -> String {
    match axis {
        ValueAxis::Known { value, unit } => measured(value, unit.as_deref()),
        ValueAxis::Unknown => "unknown".into(),
        ValueAxis::Redacted => "redacted".into(),
        ValueAxis::Conflict { candidates } => {
            let claims: Vec<_> = candidates
                .iter()
                .map(|c| {
                    let claim = measured(&c.value, c.unit.as_deref());
                    format!("{claim} ({} by {})", c.epistemic_kind.as_str(), c.source_id)
                })
                .collect();
            format!("disputed: {}", claims.join(" or "))
        }
    }
}

fn measured(value: &Value, unit: Option<&str>) -> String {
    let unit = unit.map(|unit| format!(" {unit}")).unwrap_or_default();
    clean(&(to_canonical(value) + &unit))
}

fn evidence(evidence: &[Evidence]) -> String {
    let line = |e: &Evidence| {
        let subject = e.assertion_id.as_ref().unwrap_or(&e.event_type);
        let hash = &e.content_hash[..HASH_PREFIX];
        format!(
            "    from {subject}  {}  seq {}  event {}  {hash}\n",
            e.source_id, e.seq, e.event_id
        )
    };
    evidence.iter().map(line).collect()
}

fn label(name: Option<&str>) -> String {
    name.map_or_else(|| "(redacted name)".into(), clean)
}

fn coordinates(at: At) -> String {
    format!(
        "valid at {}, known at seq {}, evaluated at {}",
        time(at.valid_at_us),
        at.known_at_seq,
        time(at.evaluated_at_us)
    )
}

/// UTC in RFC 3339 form. Uses the usual days-to-civil conversion over 400-year eras.
fn time(micros: i64) -> String {
    let seconds = micros.div_euclid(MICROS_PER_SECOND);
    let fraction = micros.rem_euclid(MICROS_PER_SECOND);
    let (days, second) = (
        seconds.div_euclid(SECONDS_PER_DAY),
        seconds.rem_euclid(SECONDS_PER_DAY),
    );
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = (shifted_month + 2) % 12 + 1;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let fraction = match fraction {
        0 => String::new(),
        micros => format!(".{micros:06}"),
    };
    let (hour, minute, second) = (second / 3_600, second / 60 % 60, second % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}{fraction}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ekifo_core::Relation;

    #[test]
    fn time_is_rfc_3339() {
        let day = SECONDS_PER_DAY * MICROS_PER_SECOND;
        assert_eq!(time(0), "1970-01-01T00:00:00Z");
        assert_eq!(time(951_782_400_000_000), "2000-02-29T00:00:00Z");
        assert_eq!(time(951_782_400_000_000 + day), "2000-03-01T00:00:00Z");
        assert_eq!(time(1_900_000_000_000_001), "2030-03-17T17:46:40.000001Z");
        assert_eq!(time(1_798_761_599_000_000), "2026-12-31T23:59:59Z");
    }

    #[test]
    fn control_characters_never_reach_the_terminal() {
        assert_eq!(clean("a\u{1b}[31mb\n"), "a\u{fffd}[31mb\u{fffd}");
    }

    #[test]
    fn a_relation_is_shown_and_not_taken_for_redacted_content() {
        let evidence = Evidence {
            seq: 1,
            event_id: "event".into(),
            event_type: "relation.added".into(),
            source_id: "src:registry".into(),
            content_hash: ekifo_core::canonical::sha256(b""),
            assertion_id: Some("as:relation".into()),
            epistemic_kind: Some(EpistemicKind::Reported),
            valid_from_us: Some(0),
        };
        let mut link = Link {
            depth: 1,
            evidence,
            record_key: "relation".into(),
            record_rev: 1,
            relation: Some(Relation {
                subject_id: "room".into(),
                predicate: "contains".into(),
                object_id: "probe".into(),
            }),
            value: None,
            unit: None,
            redacted: false,
            retracted: false,
            input_changed: false,
            derivation_rule: None,
            derivation_inputs: Vec::new(),
            source: None,
        };
        assert!(
            claim(&link).contains("reported room contains probe, dated 1970-01-01T00:00:00Z\n")
        );
        link.redacted = true;
        assert!(
            claim(&link)
                .contains("reported room contains probe redacted, dated 1970-01-01T00:00:00Z\n")
        );
        link.relation = None;
        assert!(claim(&link).contains("reported redacted, dated 1970-01-01T00:00:00Z\n"));
    }
}
