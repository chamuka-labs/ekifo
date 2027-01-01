//! The Inspector's answer must agree with the resolver it explains.

use ekifo_core::{At, Event, Lens, World, inspect};

const GOLDEN: &str = include_str!("../../../fixtures/golden-replay/events.ndjson");

fn golden() -> World {
    let events = GOLDEN.lines().map(|line| {
        let event = serde_json::from_str(line).unwrap();
        Event::from_json(event).unwrap()
    });
    World::replay(events.collect()).unwrap()
}

#[test]
fn it_explains_every_resolution_at_every_position() {
    let world = golden();
    let now_us = world.last_ingested_us();
    let (mut decided, mut aliased, mut redacted, mut unused) = (0, 0, 0, 0);
    for known_at_seq in 1..=world.head() {
        let view = world.view(At {
            valid_at_us: now_us,
            known_at_seq,
            evaluated_at_us: now_us,
        });
        for id in world.entities().keys() {
            let Some(found) = inspect(&view, id) else {
                assert!(!view.knows(id));
                continue;
            };
            assert_eq!(found.entity_id, view.canonical(id));
            aliased += usize::from(found.also_known_as.contains(id));
            for property in &found.properties {
                let answer = view.resolve(id, &property.property, property.lens);
                assert_eq!(property.resolution, answer.resolution);
                let mut used: Vec<_> = property.assertions.iter().filter(|a| a.is_used).collect();
                used.sort_by(|a, b| a.evidence.assertion_id.cmp(&b.evidence.assertion_id));
                let used: Vec<_> = used.iter().map(|a| a.evidence.seq).collect();
                let evidence: Vec<_> = answer.evidence.iter().map(|event| event.seq).collect();
                assert_eq!(
                    used, evidence,
                    "{id} {} at {known_at_seq}",
                    property.property
                );
                decided += usize::from(property.decided_by.is_some());
                redacted += property.assertions.iter().filter(|a| a.is_redacted).count();
                unused += property.assertions.len() - used.len();
            }
            for relation in &found.relations {
                assert!([&relation.subject_id, &relation.object_id].contains(&&found.entity_id));
            }
        }
    }
    // The fixture has to exercise each of these for the checks above to mean anything.
    assert!(decided > 0 && aliased > 0 && redacted > 0 && unused > 0);
}

#[test]
fn it_keeps_plans_apart_from_the_current_state() {
    let world = golden();
    let now_us = world.last_ingested_us();
    let view = world.view(At {
        valid_at_us: now_us,
        known_at_seq: world.head(),
        evaluated_at_us: now_us,
    });
    let inspections = world.entities().keys().filter_map(|id| inspect(&view, id));
    for property in inspections.flat_map(|found| found.properties) {
        for assertion in &property.assertions {
            let kind = assertion.evidence.epistemic_kind.unwrap();
            assert_eq!(Lens::of(kind), property.lens);
        }
    }
}
