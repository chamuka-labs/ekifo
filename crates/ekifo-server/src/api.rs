//! Questions the web UI asks about the world. Every list is bounded and says what it leaves out.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use ekifo_core::{
    Asked, AskedRange, At, Evidence, InspectedProperty, Lens, Limits, View, World,
    current_properties, diff, inspect, radar,
};
use ekifo_store::Store;
use serde::Serialize;
use serde_json::{Value, json};

use crate::http::{MAX_BODY_BYTES, Query, Refusal, Response};

const PAGE_ITEMS: usize = 200;
const PAGE_BYTES: usize = 256 * 1024;
/// A comparison holds five lists and an inspection nests them, so each part gets a smaller share.
const PART_BYTES: usize = 128 * 1024;
const NESTED_ITEMS: usize = 50;
const NESTED_BYTES: usize = 32 * 1024;
const MAX_HOPS: i64 = 3;

/// Part of a list. `total` counts all of it.
#[derive(Serialize)]
struct Page {
    items: Vec<Value>,
    offset: usize,
    total: usize,
    truncated: bool,
}

pub fn answer(store: &Mutex<Store>, endpoint: &str, query: &Query) -> Result<Response, Refusal> {
    let params = Params::new(query)?;
    // A panic while reading new events can leave the world half updated, so it is not served after one.
    let mut store = store.lock().map_err(|_| world_unavailable())?;
    // Without this, content that another process has redacted would still be served.
    store.refresh().map_err(|_| world_unavailable())?;
    let body = match endpoint {
        "status" => status(&store, params)?,
        "radar" => radar_page(&store, params)?,
        "world" => world_page(&store, params)?,
        "graph" => graph(&store, params)?,
        "entity" => entity(&store, params)?,
        "diff" => comparison(&store, params)?,
        _ => return Err(Refusal::not_found()),
    };
    drop(store);
    let body = body.to_string().into_bytes();
    if body.len() > MAX_BODY_BYTES {
        return Err(Refusal::new(
            422,
            "answer_too_large",
            "the answer is too large to send. Ask for less, or use the command line",
        ));
    }
    Ok(Response::ok("application/json", body))
}

fn status(store: &Store, params: Params) -> Result<Value, Refusal> {
    params.finish()?;
    Ok(json!({ "world": store.name(), "head": store.world().head() }))
}

fn radar_page(store: &Store, mut params: Params) -> Result<Value, Refusal> {
    let at = params.coordinates(store.world())?;
    let offset = params.offset()?;
    params.finish()?;
    let items = radar(&store.world().view(at));
    Ok(described(
        store,
        at,
        json!({ "page": page(&items, offset, PAGE_ITEMS, PAGE_BYTES) }),
    ))
}

fn world_page(store: &Store, mut params: Params) -> Result<Value, Refusal> {
    let at = params.coordinates(store.world())?;
    let offset = params.offset()?;
    params.finish()?;
    let view = store.world().view(at);
    let properties = current_properties(&view);
    let edges = view.edges(Lens::Current);
    let mut degrees: BTreeMap<&str, usize> = BTreeMap::new();
    for (subject, _, object) in edges.keys() {
        *degrees.entry(subject).or_default() += 1;
        if object != subject {
            *degrees.entry(object).or_default() += 1;
        }
    }
    let hub = degrees.iter().max_by_key(|(_, degree)| **degree);
    let entities: Vec<_> = view.entities().collect();
    let rows = entities.iter().map(|&(id, kind)| {
        let own = properties.get(id).into_iter().flatten();
        let values: Vec<_> = own
            .map(|property| {
                let resolution = view.resolve(id, property, Lens::Current).resolution;
                json!({ "property": property, "resolution": resolution })
            })
            .collect();
        json!({
            "entity_id": id,
            "kind": kind,
            "name": view.name(id),
            "relations": degrees.get(id).copied().unwrap_or(0),
            "values": page(&values, 0, NESTED_ITEMS, NESTED_BYTES),
        })
    });
    Ok(described(
        store,
        at,
        json!({
            "relations": edges.len(),
            "hub": hub.map(|(id, _)| id),
            "page": page_of(rows, entities.len(), offset, PAGE_ITEMS, PAGE_BYTES),
        }),
    ))
}

fn graph(store: &Store, mut params: Params) -> Result<Value, Refusal> {
    let at = params.coordinates(store.world())?;
    let id = params.required("entity")?;
    let lens = params.lens()?;
    let depth = params.number("depth")?.unwrap_or(1);
    params.finish()?;
    let hops = u32::try_from(depth)
        .ok()
        .filter(|_| (1..=MAX_HOPS).contains(&depth));
    let hops = hops
        .ok_or_else(|| Refusal::bad_request(format!("depth must be between 1 and {MAX_HOPS}")))?;
    let view = store.world().view(at);
    let found = view
        .neighborhood(&id, lens, Limits::hops(hops))
        .ok_or_else(unknown_entity)?;
    Ok(described(
        store,
        at,
        json!({ "lens": lens, "depth": hops, "neighborhood": found }),
    ))
}

fn entity(store: &Store, mut params: Params) -> Result<Value, Refusal> {
    let at = params.coordinates(store.world())?;
    let id = params.required("entity")?;
    params.finish()?;
    let view = store.world().view(at);
    let found = inspect(&view, &id).ok_or_else(unknown_entity)?;
    let properties = found.properties.iter().map(inspected_property);
    let total = found.properties.len();
    Ok(described(
        store,
        at,
        json!({
            "entity_id": found.entity_id,
            "kind": found.kind,
            "name": found.name,
            "also_known_as": page(&found.also_known_as, 0, NESTED_ITEMS, NESTED_BYTES),
            "created": found.created,
            "properties": page_of(properties, total, 0, PAGE_ITEMS, PAGE_BYTES),
            "relations": page(&found.relations, 0, PAGE_ITEMS, PART_BYTES),
        }),
    ))
}

fn inspected_property(property: &InspectedProperty) -> Value {
    json!({
        "property": property.property,
        "lens": property.lens,
        "resolution": property.resolution,
        "decided_by": property.decided_by,
        "assertions": page(&property.assertions, 0, NESTED_ITEMS, NESTED_BYTES),
    })
}

fn comparison(store: &Store, mut params: Params) -> Result<Value, Refusal> {
    let asked = AskedRange {
        from_seq: params.number("from")?,
        to_seq: params.number("to")?,
        valid_at_us: params.number("valid_at")?,
        evaluated_at_us: params.number("evaluated_at")?,
    };
    params.finish()?;
    let world = store.world();
    let located = world.locate_range(asked, clock_us()?);
    let (from, to) = located.map_err(Refusal::bad_request)?;
    let (before, after) = (world.view(from), world.view(to));
    let changes = diff(&before, &after);
    Ok(described(
        store,
        to,
        json!({
            "from": position(&before),
            "to": position(&after),
            "entities_added": part(&changes.entities_added),
            "values_changed": part(&changes.values_changed),
            "relations_added": part(&changes.relations_added),
            "relations_removed": part(&changes.relations_removed),
            "decisions": part(&changes.decisions),
        }),
    ))
}

/// A journal position, with when its event was recorded. Position 0 has none, nor does one a scoped copy lacks.
fn position(view: &View) -> Value {
    let seq = view.at().known_at_seq;
    let events = view.world().events();
    let event = events.binary_search_by_key(&seq, |event| event.seq).ok();
    let event = event.map(|index| &events[index]);
    json!({
        "seq": seq,
        "recorded_us": event.map(|event| event.ingested_us),
        "event": event.map(Evidence::of),
    })
}

fn described(store: &Store, at: At, mut answer: Value) -> Value {
    answer["world"] = store.name().into();
    answer["head"] = store.world().head().into();
    answer["at"] = json!(at);
    answer
}

fn part(items: &[impl Serialize]) -> Page {
    page(items, 0, PAGE_ITEMS, PART_BYTES)
}

fn page(items: &[impl Serialize], offset: usize, max_items: usize, max_bytes: usize) -> Page {
    page_of(items.iter(), items.len(), offset, max_items, max_bytes)
}

/// Takes items until a limit. The first one always fits, so paging makes progress.
fn page_of(
    items: impl Iterator<Item = impl Serialize>,
    total: usize,
    offset: usize,
    max_items: usize,
    max_bytes: usize,
) -> Page {
    let mut taken = Vec::new();
    let mut bytes = 0;
    for item in items.skip(offset).take(max_items) {
        let item = json!(item);
        bytes += item.to_string().len();
        if bytes > max_bytes && !taken.is_empty() {
            break;
        }
        taken.push(item);
    }
    Page {
        truncated: offset.saturating_add(taken.len()) < total,
        items: taken,
        offset,
        total,
    }
}

fn world_unavailable() -> Refusal {
    Refusal::new(
        503,
        "world_unavailable",
        "the world database could not be read",
    )
}

fn unknown_entity() -> Refusal {
    Refusal::new(
        404,
        "unknown_entity",
        "the entity is not known at these coordinates",
    )
}

fn clock_us() -> Result<i64, Refusal> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok();
    now.and_then(|now| i64::try_from(now.as_micros()).ok())
        .ok_or_else(|| Refusal::new(500, "clock_unusable", "the system clock is not usable"))
}

/// Query parameters. Each is taken once, and one that nobody took is a mistake worth reporting.
struct Params(BTreeMap<String, String>);

impl Params {
    fn new(query: &Query) -> Result<Self, Refusal> {
        let mut params = BTreeMap::new();
        for (key, value) in query {
            if params.insert(key.clone(), value.clone()).is_some() {
                return Err(Refusal::bad_request("a parameter is repeated"));
            }
        }
        Ok(Self(params))
    }

    fn finish(self) -> Result<(), Refusal> {
        if self.0.is_empty() {
            return Ok(());
        }
        Err(Refusal::bad_request("a parameter is not known here"))
    }

    fn required(&mut self, name: &str) -> Result<String, Refusal> {
        let value = self.0.remove(name);
        value.ok_or_else(|| Refusal::bad_request(format!("{name} is required")))
    }

    fn number(&mut self, name: &str) -> Result<Option<i64>, Refusal> {
        let value = self.0.remove(name).map(|value| value.parse());
        value
            .transpose()
            .map_err(|_| Refusal::bad_request(format!("{name} must be a whole number")))
    }

    fn offset(&mut self) -> Result<usize, Refusal> {
        let offset = self.number("offset")?.unwrap_or(0);
        usize::try_from(offset).map_err(|_| Refusal::bad_request("offset cannot be negative"))
    }

    fn lens(&mut self) -> Result<Lens, Refusal> {
        let Some(name) = self.0.remove("lens") else {
            return Ok(Lens::Current);
        };
        serde_json::from_value(name.into()).map_err(|_| Refusal::bad_request("the lens is unknown"))
    }

    fn coordinates(&mut self, world: &World) -> Result<At, Refusal> {
        let asked = Asked {
            valid_at_us: self.number("valid_at")?,
            known_at_seq: self.number("known_at")?,
            evaluated_at_us: self.number("evaluated_at")?,
        };
        world
            .locate(asked, clock_us()?)
            .map_err(Refusal::bad_request)
    }
}
