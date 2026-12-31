#!/usr/bin/env node
// Offline, dependency-free check of schemas/v0 and fixtures/. Node 20 or newer.
import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { isDeepStrictEqual } from 'node:util';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const SCHEMA_DIR = 'schemas/v0';
const WORLDS = ['mini-lab', 'small-farm', 'golden-replay'];
const SKIPPED_DIRS = new Set(['.git', '.ekifo', 'node_modules', '.hq-tmp', 'target']);
const CURRENT_LENS = 'current';
const DIRECT_KINDS = ['observed', 'reported'];
const FORWARD_KINDS = ['predicted', 'intended', 'simulated'];

const failures = [];
const fail = (where, message) => failures.push(`${where}: ${message}`);
const check = (ok, where, message) => { if (!ok) fail(where, message); };

const read = (path) => readFileSync(join(ROOT, path), 'utf8');
const parse = (text, where) => {
  try { return JSON.parse(text); } catch (error) { throw new Error(`${where}: ${error.message}`); }
};
const readJson = (path) => parse(read(path), path);
const readNdjson = (path) => read(path).split('\n').filter(Boolean).map((line, i) => parse(line, `${path}:${i + 1}`));

const jcs = (value) => {
  if (Array.isArray(value)) return `[${value.map(jcs).join(',')}]`;
  if (value === null || typeof value !== 'object') return JSON.stringify(value);
  return `{${Object.keys(value).sort().map((k) => `${JSON.stringify(k)}:${jcs(value[k])}`).join(',')}}`;
};
const sha256 = (data) => createHash('sha256').update(data).digest('hex');
const digest = ({ structure, content }) => `sha256:${sha256(jcs({ structure, content }))}`;

/* JSON Schema: only the keywords these schemas use. An unknown keyword is an error, never ignored. */

const ANNOTATIONS = ['$schema', '$id', 'title', 'description', '$defs', 'then'];
const schemas = new Map();

const typeOf = (value) => {
  if (value === null) return 'null';
  if (Array.isArray(value)) return 'array';
  return Number.isInteger(value) ? 'integer' : typeof value;
};
const matchesType = (value, type) => typeOf(value) === type || (type === 'number' && typeOf(value) === 'integer');

function deref(ref, file) {
  const [target, pointer = ''] = ref.split('#');
  const name = target || file;
  let node = schemas.get(name);
  for (const part of pointer.split('/').filter(Boolean)) node = node?.[part];
  if (!node) throw new Error(`${file}: unresolved $ref ${ref}`);
  return [node, name];
}

const passes = (value, schema, file) => validate(value, schema, file, '$').length === 0;

const KEYWORDS = {
  $ref: (v, ref, { file, at }) => { const [node, name] = deref(ref, file); return validate(v, node, name, at); },
  type: (v, type, { at }) => [type].flat().some((t) => matchesType(v, t)) ? [] : [`${at} is not of type ${type}`],
  enum: (v, list, { at }) => list.some((x) => isDeepStrictEqual(x, v)) ? [] : [`${at} is not one of ${list.join(', ')}`],
  const: (v, x, { at }) => isDeepStrictEqual(x, v) ? [] : [`${at} must equal ${x}`],
  pattern: (v, p, { at }) => typeof v !== 'string' || new RegExp(p, 'u').test(v) ? [] : [`${at} does not match ${p}`],
  minLength: (v, n, { at }) => typeof v !== 'string' || v.length >= n ? [] : [`${at} is too short`],
  minimum: (v, n, { at }) => typeof v !== 'number' || v >= n ? [] : [`${at} is below ${n}`],
  maximum: (v, n, { at }) => typeof v !== 'number' || v <= n ? [] : [`${at} is above ${n}`],
  minItems: (v, n, { at }) => !Array.isArray(v) || v.length >= n ? [] : [`${at} has too few items`],
  maxItems: (v, n, { at }) => !Array.isArray(v) || v.length <= n ? [] : [`${at} has too many items`],
  uniqueItems: (v, on, { at }) => !on || !Array.isArray(v) || new Set(v.map(jcs)).size === v.length ? [] : [`${at} has duplicates`],
  items: (v, s, { file, at }) => Array.isArray(v) ? v.flatMap((x, i) => validate(x, s, file, `${at}[${i}]`)) : [],
  required: (v, keys, { at }) => typeOf(v) !== 'object' ? [] : keys.filter((k) => !Object.hasOwn(v, k)).map((k) => `${at}.${k} is missing`),
  properties: (v, props, { file, at }) => typeOf(v) !== 'object' ? [] :
    Object.entries(props).filter(([k]) => Object.hasOwn(v, k)).flatMap(([k, s]) => validate(v[k], s, file, `${at}.${k}`)),
  additionalProperties: (v, allowed, { at, schema }) => allowed || typeOf(v) !== 'object' ? [] :
    Object.keys(v).filter((k) => !Object.hasOwn(schema.properties ?? {}, k)).map((k) => `${at}.${k} is not allowed`),
  allOf: (v, list, { file, at }) => list.flatMap((s) => validate(v, s, file, at)),
  anyOf: (v, list, { file, at }) => list.some((s) => passes(v, s, file)) ? [] : [`${at} matches no allowed form`],
  oneOf: (v, list, { file, at }) => list.filter((s) => passes(v, s, file)).length === 1 ? [] : [`${at} must match exactly one form`],
  if: (v, cond, { file, at, schema }) => passes(v, cond, file) ? validate(v, schema.then, file, at) : [],
};

function validate(value, schema, file, at) {
  return Object.entries(schema).flatMap(([key, arg]) => {
    if (ANNOTATIONS.includes(key)) return [];
    if (!Object.hasOwn(KEYWORDS, key)) throw new Error(`${file}: unsupported schema keyword ${key}`);
    return KEYWORDS[key](value, arg, { file, at, schema });
  });
}

function lintSchema(node, file) {
  for (const [key, arg] of Object.entries(node)) {
    check(ANNOTATIONS.includes(key) || Object.hasOwn(KEYWORDS, key), file, `unsupported schema keyword ${key}`);
    if (key === '$ref') deref(arg, file);
    const children = ['properties', '$defs'].includes(key) ? Object.values(arg)
      : ['allOf', 'anyOf', 'oneOf'].includes(key) ? arg
      : ['items', 'if', 'then'].includes(key) ? [arg] : [];
    for (const child of children) lintSchema(child, file);
  }
}

const conforms = (value, file, where) => {
  for (const error of validate(value, schemas.get(file), file, '$')) fail(where, error);
};

function loadSchemas() {
  for (const name of readdirSync(join(ROOT, SCHEMA_DIR)).filter((n) => n.endsWith('.schema.json'))) {
    schemas.set(name, readJson(`${SCHEMA_DIR}/${name}`));
  }
  for (const [name, schema] of schemas) lintSchema(schema, name);
  const vocabulary = readJson(`${SCHEMA_DIR}/vocabulary.v0.json`);
  conforms(vocabulary, 'vocabulary.schema.json', 'vocabulary.v0.json');
  const defs = schemas.get('journal-event.schema.json').$defs;
  const pairs = [
    ['kinds', vocabulary.kinds.map((k) => k.id), defs.kind.enum],
    ['predicates', vocabulary.predicates.map((p) => p.id), defs.predicate.enum],
    ['epistemic kinds', vocabulary.epistemic_kinds, defs.epistemic_kind.enum],
    ['event types', vocabulary.event_types, defs.event_type.enum],
  ];
  for (const [label, a, b] of pairs) check(isDeepStrictEqual(a, b), 'vocabulary.v0.json', `${label} differ from the journal schema`);
  return vocabulary;
}

/* Journal semantics. Each problem is { code, message } so negative cases can assert the exact code. */

const problem = (code, message) => ({ code, message });
const isAssertion = (e) => Object.hasOwn(e.payload.structure, 'assertion_id');
const idempotencyKey = (e) => jcs([e.source_id, e.record_key, e.record_rev, e.record_part]);
const interval = (s) => [s.valid_from_us, s.valid_to_us ?? Infinity];
const isRecordConflict = (a, b) => idempotencyKey(a) === idempotencyKey(b) && a.content_hash !== b.content_hash;

function vocabularyProblems(events, vocabulary) {
  const known = {
    epistemic_kind: [vocabulary.epistemic_kinds, 'invalid_epistemic_kind'],
    predicate: [vocabulary.predicates.map((p) => p.id), 'unknown_predicate'],
    kind: [vocabulary.kinds.map((k) => k.id), 'unknown_kind'],
  };
  return events.flatMap((e) => Object.entries(known)
    .filter(([field, [list]]) => Object.hasOwn(e.payload?.structure ?? {}, field) && !list.includes(e.payload.structure[field]))
    .map(([field, [, code]]) => problem(code, `seq ${e.origin_seq}: ${field} ${e.payload.structure[field]}`)));
}

function envelopeProblems(events) {
  const out = [];
  const seen = { ids: new Set(), keys: new Map(), sources: new Set(), lastOriginSeq: new Map(), lastSeq: 0, lastIngest: 0 };
  const redacted = new Set(events.filter((e) => e.event_type === 'payload.redacted').map((e) => e.payload.structure.target_event_id));
  for (const e of events) {
    const at = `seq ${e.origin_seq}`;
    if (e.seq <= seen.lastSeq) out.push(problem('seq_order', at));
    if (e.origin_seq !== (seen.lastOriginSeq.get(e.origin_id) ?? 0) + 1) out.push(problem('origin_seq_order', at));
    if (e.ingested_us < seen.lastIngest) out.push(problem('ingest_time_order', at));
    if (seen.ids.has(e.event_id)) out.push(problem('duplicate_event_id', at));
    const earlier = seen.keys.get(idempotencyKey(e));
    if (earlier) out.push(problem(isRecordConflict(earlier, e) ? 'record_conflict' : 'duplicate_record', at));
    if (e.event_type === 'source.registered') seen.sources.add(e.payload.structure.registered_source_id);
    if (!seen.sources.has(e.source_id)) out.push(problem('unknown_source', `${at}: ${e.source_id}`));
    if (e.payload.content === null && !redacted.has(e.event_id)) out.push(problem('unexplained_redaction', at));
    if (e.payload.content !== null && redacted.has(e.event_id)) out.push(problem('redaction_not_applied', at));
    if (e.payload.content !== null && digest(e.payload) !== e.content_hash) {
      out.push(problem('content_hash_mismatch', `${at}: expected ${digest(e.payload)}`));
    }
    seen.lastOriginSeq.set(e.origin_id, e.origin_seq);
    seen.lastSeq = e.seq;
    seen.lastIngest = e.ingested_us;
    seen.ids.add(e.event_id);
    seen.keys.set(idempotencyKey(e), e);
  }
  for (const target of redacted) if (!seen.ids.has(target)) out.push(problem('unknown_event', target));
  return out;
}

function relationProblems(s, entities, vocabulary) {
  const missing = [s.subject_id, s.object_id].filter((id) => !entities.has(id));
  if (missing.length) return [problem('unknown_entity', missing.join(', '))];
  const rule = vocabulary.predicates.find((p) => p.id === s.predicate);
  const fits = rule.subject_kinds.includes(entities.get(s.subject_id)) && rule.object_kinds.includes(entities.get(s.object_id));
  return fits ? [] : [problem('predicate_kind_mismatch', `${s.subject_id} ${s.predicate} ${s.object_id}`)];
}

// A derived claim must not look better known than its inputs (ADR-002).
function laundered(s, assertions) {
  if (!s.derivation_inputs.length) return false;
  const forward = s.derivation_inputs.some((id) => FORWARD_KINDS.includes(assertions.get(id)?.epistemic_kind));
  return DIRECT_KINDS.includes(s.epistemic_kind) || (forward && !FORWARD_KINDS.includes(s.epistemic_kind));
}

function assertionProblems(s, entities, assertions) {
  const out = [];
  if (assertions.has(s.assertion_id)) out.push(problem('duplicate_assertion_id', s.assertion_id));
  if (s.valid_to_us != null && s.valid_to_us <= s.valid_from_us) out.push(problem('invalid_interval', s.assertion_id));
  if (s.epistemic_kind === 'inferred' && !s.derivation_inputs.length) out.push(problem('missing_derivation_inputs', s.assertion_id));
  if (laundered(s, assertions)) out.push(problem('epistemic_laundering', s.assertion_id));
  for (const input of s.derivation_inputs) if (!assertions.has(input)) out.push(problem('unknown_assertion', input));
  if (s.entity_id && !entities.has(s.entity_id)) out.push(problem('unknown_entity', s.entity_id));
  return out;
}

function followAliases(aliases, id) {
  const visited = new Set();
  let current = id;
  while (aliases.has(current) && !visited.has(current)) {
    visited.add(current);
    current = aliases.get(current);
  }
  return current;
}

function aliasProblems(s, entities, aliases) {
  const [a, b] = [entities.get(s.entity_id), entities.get(s.canonical_entity_id)];
  const loops = followAliases(aliases, s.canonical_entity_id) === s.entity_id;
  if (!a || a !== b || aliases.has(s.entity_id) || loops) return [problem('invalid_alias', s.entity_id)];
  aliases.set(s.entity_id, s.canonical_entity_id);
  return [];
}

function resolutionProblems(s, assertions, aliases) {
  const ids = [s.chosen_assertion_id, ...s.superseded_assertion_ids];
  const entity = followAliases(aliases, s.entity_id);
  const wrong = ids.filter((id) => !assertions.get(id)?.entity_id || followAliases(aliases, assertions.get(id).entity_id) !== entity
    || assertions.get(id).property !== s.property);
  if (s.superseded_assertion_ids.includes(s.chosen_assertion_id)) wrong.push(s.chosen_assertion_id);
  return wrong.map((id) => problem('invalid_resolution', id));
}

function referenceProblems(events, vocabulary) {
  const entities = new Map();
  const assertions = new Map();
  const aliases = new Map();
  return events.flatMap((e) => {
    const s = e.payload.structure;
    if (e.event_type === 'entity.created') {
      const duplicate = entities.has(s.entity_id);
      entities.set(s.entity_id, s.kind);
      return duplicate ? [problem('duplicate_entity', s.entity_id)] : [];
    }
    if (e.event_type === 'entity.aliased') return aliasProblems(s, entities, aliases);
    if (e.event_type === 'assertion.retracted') {
      return assertions.has(s.target_assertion_id) ? [] : [problem('unknown_assertion', s.target_assertion_id)];
    }
    if (e.event_type === 'conflict.resolved') return resolutionProblems(s, assertions, aliases);
    if (!isAssertion(e)) return [];
    const out = assertionProblems(s, entities, assertions);
    if (e.event_type === 'relation.added') out.push(...relationProblems(s, entities, vocabulary));
    assertions.set(s.assertion_id, s);
    return out;
  });
}

const sameRecord = (a, b) => jcs([a.source_id, a.record_key, a.record_part]) === jcs([b.source_id, b.record_key, b.record_part]);
const overlap = ([a, b], [c, d]) => [Math.max(a, c), Math.min(b, d)];

// A later revision of a record ends the earlier one where the later one begins (ADR-003).
function effectiveInterval(event, events) {
  const [from, to] = interval(event.payload.structure);
  const starts = events.filter((x) => isAssertion(x) && sameRecord(x, event) && x.record_rev > event.record_rev)
    .map((x) => x.payload.structure.valid_from_us);
  return [from, Math.min(to, ...starts)];
}

// Looks for a path back to `target` whose edges are all valid at one common instant.
function reaches(edges, from, target, window, visited) {
  if (from === target) return true;
  return edges.filter((e) => e.from === from && !visited.has(e.to)).some((e) => {
    const [start, end] = overlap(window, e.window);
    return start < end && reaches(edges, e.to, target, [start, end], new Set([...visited, e.to]));
  });
}

function edgeProblems(edge, others) {
  const peers = others.filter((e) => e.graph === edge.graph);
  const [start, end] = edge.window;
  if (start >= end) return [];
  const out = [];
  const code = edge.predicate === 'contains' ? 'containment_cycle' : 'relation_cycle';
  if (reaches(peers, edge.to, edge.from, edge.window, new Set([edge.to]))) out.push(problem(code, edge.id));
  const otherParent = (e) => e.to === edge.to && e.from !== edge.from && Math.max(start, e.window[0]) < Math.min(end, e.window[1]);
  if (edge.predicate === 'contains' && peers.some(otherParent)) out.push(problem('multiple_spatial_parents', edge.id));
  return out;
}

// The relations in force once `history` has been journaled, with aliases followed.
function edgesAfter(history, vocabulary) {
  const acyclic = new Set(vocabulary.predicates.filter((p) => p.acyclic).map((p) => p.id));
  const retracted = new Set(history.filter((e) => e.event_type === 'assertion.retracted').map((e) => e.payload.structure.target_assertion_id));
  const canonical = canonicalIds(history);
  const live = history.filter((e) => !retracted.has(e.payload.structure.assertion_id));
  return live.filter((e) => e.event_type === 'relation.added' && acyclic.has(e.payload.structure.predicate)).map((e) => {
    const s = e.payload.structure;
    const lens = vocabulary.current_state_epistemic_kinds.includes(s.epistemic_kind) ? CURRENT_LENS : s.epistemic_kind;
    return { id: s.assertion_id, predicate: s.predicate, graph: `${s.predicate}/${lens}`,
      from: canonical(s.subject_id), to: canonical(s.object_id), window: effectiveInterval(e, live) };
  });
}

// Checked event by event, as the write path sees them. A new alias rechecks every edge.
function relationGraphProblems(events, vocabulary) {
  return events.flatMap((e, i) => {
    if (!['relation.added', 'entity.aliased'].includes(e.event_type)) return [];
    const edges = edgesAfter(events.slice(0, i + 1), vocabulary);
    const changed = e.event_type === 'entity.aliased' ? edges : edges.filter((x) => x.id === e.payload.structure.assertion_id);
    return changed.flatMap((edge) => edgeProblems(edge, edges.filter((x) => x !== edge)));
  });
}

function journalProblems(events, vocabulary) {
  const unknown = vocabularyProblems(events, vocabulary);
  if (unknown.length) return unknown;
  const malformed = events.flatMap((e) => validate(e, schemas.get('journal-event.schema.json'), 'journal-event.schema.json', '$')
    .map((m) => problem('schema_violation', `seq ${e.origin_seq}: ${m}`)));
  if (malformed.length) return malformed;
  const envelope = envelopeProblems(events);
  // A conflicting record is rejected at intake, before its claims are looked at.
  if (envelope.some((p) => p.code === 'record_conflict')) return envelope;
  return [...envelope, ...referenceProblems(events, vocabulary), ...relationGraphProblems(events, vocabulary)];
}

/* Reference resolver. The rules are written out in fixtures/golden-replay/README.md. */

function knownEvents(events, knownAtSeq) {
  const unique = new Map();
  for (const e of events) if (e.seq <= knownAtSeq) unique.set(idempotencyKey(e), e);
  return [...unique.values()].sort((a, b) => a.seq - b.seq);
}

// Peer-independent order within one source: valid time, record_order, then origin (ADR-004).
function isNewer(a, b) {
  const byTime = a.payload.structure.valid_from_us - b.payload.structure.valid_from_us;
  const byOrder = byTime || a.record_order - b.record_order;
  return (byOrder || a.origin_id.localeCompare(b.origin_id) || a.origin_seq - b.origin_seq) > 0;
}

function canonicalIds(events) {
  const aliases = new Map(events.filter((e) => e.event_type === 'entity.aliased')
    .map((e) => [e.payload.structure.entity_id, e.payload.structure.canonical_entity_id]));
  return (id) => followAliases(aliases, id);
}

function fromTheFuture(events, e) {
  const skew = events.findLast((x) => x.event_type === 'policy.activated')?.payload.structure.clock_skew_us;
  const s = e.payload.structure;
  return skew !== undefined && DIRECT_KINDS.includes(s.epistemic_kind) && s.valid_from_us > e.ingested_us + skew;
}

// Assertions about the queried property that hold at valid_at_us, before any choice between them.
function liveAssertions(events, query, vocabulary) {
  const lens = query.lens ?? CURRENT_LENS;
  const admitted = lens === CURRENT_LENS ? vocabulary.current_state_epistemic_kinds : [lens];
  const retracted = new Set(events.filter((e) => e.event_type === 'assertion.retracted').map((e) => e.payload.structure.target_assertion_id));
  const canonical = canonicalIds(events);
  const usable = events.filter((e) => isAssertion(e) && !retracted.has(e.payload.structure.assertion_id) && !fromTheFuture(events, e));
  return usable.filter((e) => {
    const s = e.payload.structure;
    if (!s.property || s.property !== query.property || canonical(s.entity_id) !== canonical(query.entity_id)) return false;
    const [from, to] = effectiveInterval(e, usable);
    return admitted.includes(s.epistemic_kind) && query.valid_at_us >= from && query.valid_at_us < to;
  });
}

function candidatesFor(events, query, vocabulary) {
  const live = liveAssertions(events, query, vocabulary);
  const latest = new Map();
  for (const e of live) if (!latest.has(e.source_id) || isNewer(e, latest.get(e.source_id))) latest.set(e.source_id, e);
  let found = [...latest.values()];
  const canonical = canonicalIds(events);
  const entity = canonical(query.entity_id);
  // The journal is ordered by seq. An ineligible choice leaves no active resolution.
  const resolution = events.findLast((e) => {
    const s = e.payload.structure;
    return e.event_type === 'conflict.resolved' && s.property === query.property && canonical(s.entity_id) === entity;
  })?.payload.structure;
  const chosen = live.find((e) => e.payload.structure.assertion_id === resolution?.chosen_assertion_id);
  if (chosen) {
    const superseded = new Set(resolution.superseded_assertion_ids);
    found = found.filter((e) => !superseded.has(e.payload.structure.assertion_id));
  }
  const isDirect = (e) => DIRECT_KINDS.includes(e.payload.structure.epistemic_kind);
  if ((query.lens ?? CURRENT_LENS) === CURRENT_LENS && found.some(isDirect)) {
    found = found.filter((e) => e === chosen || isDirect(e));
  }
  return found;
}

function valueAxis(found) {
  if (!found.length) return { status: 'Unknown' };
  if (found.some((e) => e.payload.content === null)) return { status: 'Redacted' };
  const rows = found.map((e) => ({ assertion_id: e.payload.structure.assertion_id, source_id: e.source_id,
    value: e.payload.content.value, unit: e.payload.structure.unit, epistemic_kind: e.payload.structure.epistemic_kind }));
  if (new Set(rows.map((r) => jcs([r.value, r.unit]))).size === 1) return { status: 'Known', value: rows[0].value, unit: rows[0].unit };
  return { status: 'Conflict', candidates: rows.sort((a, b) => a.assertion_id.localeCompare(b.assertion_id)) };
}

function freshnessAxis(events, found, query) {
  const policy = events.findLast((e) => e.event_type === 'policy.activated');
  const rule = policy?.payload.structure.freshness_ttl.find((r) => r.property === query.property);
  if (!rule || !found.length || (query.lens ?? CURRENT_LENS) !== CURRENT_LENS) return { status: 'NotApplicable' };
  const since = Math.max(...found.map((e) => e.payload.structure.valid_from_us)) + rule.ttl_us;
  return query.evaluated_at_us > since ? { status: 'Stale', since_us: since } : { status: 'Fresh' };
}

function healthAxis(events, found, query) {
  const deadlines = found.flatMap((candidate) => {
    const registration = events.findLast((e) => e.event_type === 'source.registered'
      && e.payload.structure.registered_source_id === candidate.source_id)?.payload.structure;
    if (!registration?.monitored) return [];
    const heard = events.findLast((e) => e.source_id === candidate.source_id).ingested_us;
    return [heard + registration.heartbeat_timeout_us];
  });
  if (!deadlines.length) return { status: 'NotMonitored' };
  const since = Math.min(...deadlines);
  return query.evaluated_at_us > since ? { status: 'Unreachable', since_us: since } : { status: 'Reachable' };
}

function resolve(events, query, vocabulary) {
  const known = knownEvents(events, query.known_at_seq);
  // Redaction removes content physically, so it also applies to queries as of an earlier sequence.
  const found = candidatesFor(known, query, vocabulary);
  const value = valueAxis(found);
  const kinds = found.map((e) => e.payload.structure.epistemic_kind);
  const winner = vocabulary.epistemic_kinds.find((k) => kinds.includes(k));
  const hasWinner = value.status === 'Known' || value.status === 'Redacted';
  return { value, freshness: freshnessAxis(known, found, query), source_health: healthAxis(known, found, query),
    ...(hasWinner ? { epistemic_kind: winner } : {}) };
}

/* Fixtures */

function checkSnapshots(dir, events, vocabulary) {
  const path = `${dir}/snapshots.json`;
  const doc = readJson(path);
  conforms(doc, 'resolution-snapshot.schema.json', path);
  check(doc.journal === 'events.ndjson', path, 'journal must be events.ndjson');
  const redelivered = doc.redelivered_origin_seqs.map((seq) => events.find((e) => e.origin_seq === seq));
  check(redelivered.every(Boolean), path, 'redelivered sequence does not exist');
  const variants = { 'in order': events, reversed: [...events].reverse(), redelivered: [...events, ...redelivered.filter(Boolean)] };
  check(new Set(doc.snapshots.map((s) => s.id)).size === doc.snapshots.length, path, 'snapshot ids repeat');
  for (const snapshot of doc.snapshots) {
    for (const [label, journal] of Object.entries(variants)) {
      const actual = resolve(journal, snapshot.query, vocabulary);
      check(isDeepStrictEqual(actual, snapshot.expect), `${path} ${snapshot.id} (${label})`, `got ${JSON.stringify(actual)}`);
    }
  }
  return doc.snapshots;
}

const COVERAGE = {
  stale: (s) => s.expect.freshness.status === 'Stale',
  conflict: (s) => s.expect.value.status === 'Conflict',
  gap: (s) => s.expect.value.status === 'Unknown',
  redaction: (s) => s.expect.value.status === 'Redacted',
};
const REQUIRED_COVERS = {
  'mini-lab': ['stale', 'conflict', 'gap', 'status-revert'],
  'small-farm': ['stale', 'conflict', 'gap', 'epistemic-separation'],
  'golden-replay': ['GEN-01', 'GEN-02', 'GEN-03', 'GEN-04', 'status-revert', 'epistemic-separation',
    'conflict', 'conflict-resolved', 'conflict-reopened', 'redaction', 'alias', 'clock-skew', 'correction', 'resolution-lifted',
    'resolution-superseded', 'resolution-selects-inferred'],
};

function checkCoverage(world, events, snapshots, vocabulary) {
  for (const name of REQUIRED_COVERS[world]) {
    const tagged = snapshots.filter((s) => s.covers.includes(name));
    check(tagged.length && (!COVERAGE[name] || tagged.some(COVERAGE[name])), world, `no snapshot demonstrates ${name}`);
  }
  const people = events.filter((e) => e.payload.structure.kind === 'person.actor');
  check(people.every((e) => !e.payload.content || e.payload.content.name.startsWith('Synthetic ')), world, 'person names must start with "Synthetic "');
  const history = new Map();
  for (const e of events.filter((x) => x.event_type === 'component.set' && x.payload.content)) {
    const key = `${e.payload.structure.entity_id} ${e.payload.structure.property}`;
    history.set(key, `${history.get(key) ?? ''},${e.payload.content.value}`);
  }
  if (REQUIRED_COVERS[world].includes('status-revert')) {
    check([...history.values()].some((h) => h.includes(',todo,doing,todo')), world, 'no todo -> doing -> todo history');
  }
  if (world !== 'mini-lab') return;
  const used = (field) => new Set(events.map((e) => e.payload.structure[field]));
  for (const { id } of vocabulary.kinds) check(used('kind').has(id), world, `kind ${id} is not exercised`);
  for (const { id } of vocabulary.predicates) check(used('predicate').has(id), world, `predicate ${id} is not exercised`);
}

const kindsById = (events) => new Map(events.filter((e) => e.event_type === 'entity.created')
  .map((e) => [e.payload.structure.entity_id, e.payload.structure.kind]));

function normalizeAlias(structure, vocabulary) {
  for (const predicate of vocabulary.predicates) {
    const alias = predicate.input_aliases.find((a) => a.alias === structure.predicate);
    if (!alias) continue;
    const ends = alias.swaps_subject_and_object ? { subject_id: structure.object_id, object_id: structure.subject_id } : {};
    return { ...structure, ...ends, predicate: predicate.id };
  }
  return structure;
}

function checkCandidates(path, events, vocabulary) {
  for (const [i, record] of readNdjson(path).entries()) {
    const where = `${path}:${i + 1}`;
    conforms(record, 'ndjson-ingest.schema.json', where);
    const structure = normalizeAlias(record.payload.structure, vocabulary);
    check(record.content_hash === digest({ structure, content: record.payload.content }), where, 'content_hash is not the canonical digest');
    const match = events.find((e) => idempotencyKey(e) === idempotencyKey(record));
    check(match && isDeepStrictEqual(match.payload, { structure, content: record.payload.content }), where, 'does not match its journal event');
  }
}

function checkManifest(dir, events) {
  const path = `${dir}/run-manifest.json`;
  const m = readJson(path);
  conforms(m, 'run-manifest.schema.json', path);
  const kinds = kindsById(events);
  const refs = [[m.run_ref, 'research.run'], [m.experiment_ref, 'research.experiment'], [m.node_ref, 'compute.node'],
    ...m.device_refs.map((r) => [r, 'physical.device']), ...m.artifacts.map((a) => [a.artifact_ref, 'artifact.record'])];
  for (const [ref, kind] of refs) check(kinds.get(ref) === kind, path, `${ref} is not a known ${kind}`);
  check(m.duration_s === Math.floor((m.ended_us - m.started_us) / 1e6), path, 'duration_s disagrees with timestamps');
  check(!m.power || m.power.mean_mw <= m.power.peak_mw, path, 'mean power exceeds peak');
  for (const a of m.artifacts) {
    const artifact = `${dir}/${a.path}`;
    if (!fixtureExists(artifact, true)) continue;
    const bytes = readFileSync(join(ROOT, artifact));
    check(sha256(bytes) === a.sha256 && bytes.length === a.bytes, path, `${a.path} hash or size mismatch`);
  }
}

function caseEvents(testCase, events, vocabulary) {
  if (testCase.mutate) {
    const { origin_seq: seq, path, value, remove } = testCase.mutate;
    const copy = structuredClone(events);
    const event = copy.find((e) => e.origin_seq === seq);
    const keys = path.split('.');
    const parent = keys.slice(0, -1).reduce((node, key) => node[key], event);
    if (remove) delete parent[keys.at(-1)];
    else parent[keys.at(-1)] = value;
    if (path.startsWith('payload.structure.')) event.content_hash = digest(event.payload);
    return copy;
  }
  const last = events.at(-1);
  const appended = testCase.records.map((r, i) => {
    const payload = { structure: normalizeAlias(r.payload.structure, vocabulary), content: r.payload.content };
    const { schema, batch, ...envelope } = r;
    return { ...envelope, seq: last.seq + i + 1, origin_id: last.origin_id, origin_seq: last.origin_seq + i + 1,
      ingested_us: last.ingested_us, event_id: last.event_id.slice(0, -12) + String(i).padStart(12, '0'), payload };
  });
  return [...events, ...appended];
}

function checkInvalidCases(dir, events, vocabulary) {
  const path = `${dir}/invalid-cases.json`;
  const { cases } = readJson(path);
  for (const testCase of cases) {
    // Records with a deliberately bad vocabulary term are expected to fail the ingest schema.
    const badTerm = ['invalid_epistemic_kind', 'unknown_predicate'].includes(testCase.expect_error);
    if (!badTerm) for (const r of testCase.records ?? []) conforms(r, 'ndjson-ingest.schema.json', `${path} ${testCase.id}`);
    const codes = [...new Set(journalProblems(caseEvents(testCase, events, vocabulary), vocabulary).map((p) => p.code))];
    check(isDeepStrictEqual(codes, [testCase.expect_error]), `${path} ${testCase.id}`, `expected ${testCase.expect_error}, got [${codes}]`);
  }
  for (const code of ['containment_cycle', 'invalid_epistemic_kind']) {
    check(cases.some((c) => c.expect_error === code), path, `no case for ${code}`);
  }
  return cases.length;
}

function fixtureExists(path, required) {
  const exists = existsSync(join(ROOT, path));
  check(exists || !required, path, 'required fixture file is missing');
  return exists;
}

function checkWorld(world, vocabulary) {
  const dir = `fixtures/${world}`;
  const events = readNdjson(`${dir}/events.ndjson`);
  const problems = journalProblems(events, vocabulary);
  for (const p of problems) fail(`${dir}/events.ndjson`, `${p.code} ${p.message}`);
  if (problems.length) return { events: events.length, snapshots: 0, cases: 0 };
  const snapshots = checkSnapshots(dir, events, vocabulary);
  checkCoverage(world, events, snapshots, vocabulary);
  const requiresRunFiles = world === 'mini-lab';
  const candidates = `${dir}/candidates.ndjson`;
  if (fixtureExists(candidates, requiresRunFiles)) checkCandidates(candidates, events, vocabulary);
  if (fixtureExists(`${dir}/run-manifest.json`, requiresRunFiles)) checkManifest(dir, events);
  const cases = world === 'golden-replay' ? checkInvalidCases(dir, events, vocabulary) : 0;
  return { events: events.length, snapshots: snapshots.length, cases };
}

/* Repository hygiene */

const HYGIENE = {
  'vault wikilink': /\[\[[^[\]"\n]+\]\]/,
  'email address': /[\w.+-]+@(?!([\w-]+\.)*(example\.(com|org|net)|example|invalid|test)\b)[\w-]+(\.[\w-]+)*\.[a-z]{2,}/i,
  'em dash': /\u2014/,
  'access token': /\b(gh[pousr]_[A-Za-z0-9]{20,}|github_pat_\w{20,}|sk-[A-Za-z0-9_-]{20,}|AKIA[0-9A-Z]{16}|AIza[\w-]{30,}|xox[abprs]-[\w-]{10,}|eyJ[\w-]{10,}\.eyJ[\w-]{10,})/,
  'private key': /-----BEGIN [A-Z ]*PRIVATE KEY-----/,
  'private network address': /\b(10\.\d{1,3}|192\.168|172\.(1[6-9]|2\d|3[01]))\.\d{1,3}\.\d{1,3}\b/,
  'local hostname': /(?<![.\w-])[a-z0-9-]+\.(local|lan|internal|home\.arpa)(?!\.?[\w-])/i,
  'home directory path': /(\/Users\/|\/home\/|[A-Z]:\\Users\\)[a-z]/i,
};
// TOML, Rust and shell use double brackets legitimately, as in the hygiene workflow.
const PROSE_ONLY = new Set(['vault wikilink']);
const PROSE_FILES = /(\.(md|txt)|(^|\/)(NOTICE|LICENSE))$/;
const FIXTURE_FILES = /^fixtures\/(LICENSE-CC0|(mini-lab|small-farm|golden-replay)\/(events\.ndjson|snapshots\.json|candidates\.ndjson|run-manifest\.json|README\.md|artifacts\/[\w.-]+)|golden-replay\/invalid-cases\.json)$/;

const walk = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
  if (SKIPPED_DIRS.has(entry.name)) return [];
  const path = join(dir, entry.name);
  return entry.isDirectory() ? walk(path) : [relative(ROOT, path).replaceAll('\\', '/')];
});

function checkHygiene() {
  const files = walk(ROOT).filter((f) => f !== '.git');
  for (const file of files) {
    const text = read(file);
    for (const [label, pattern] of Object.entries(HYGIENE)) {
      if (PROSE_ONLY.has(label) && !PROSE_FILES.test(file)) continue;
      check(!pattern.test(text), file, `contains a ${label}`);
    }
    if (file.startsWith('fixtures/')) check(FIXTURE_FILES.test(file), file, 'fixture file is not covered by any check');
  }
  return files.length;
}

try {
  const vocabulary = loadSchemas();
  check(existsSync(join(ROOT, 'fixtures/LICENSE-CC0')), 'fixtures', 'LICENSE-CC0 is missing');
  for (const world of WORLDS) {
    const n = checkWorld(world, vocabulary);
    console.log(`${world}: ${n.events} events, ${n.snapshots} snapshots, ${n.cases} negative cases`);
  }
  console.log(`hygiene: ${checkHygiene()} files scanned, schemas: ${schemas.size}`);
} catch (error) {
  fail('fatal', error.message);
}
for (const line of failures) console.error(`FAIL ${line}`);
console.log(failures.length ? `${failures.length} failure(s)` : 'OK');
process.exitCode = failures.length ? 1 : 0;
