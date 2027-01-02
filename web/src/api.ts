// Talks to the server that sent this page. Shapes follow `crates/ekifo-server/src/api.rs`.

export type Kind = "observed" | "reported" | "inferred" | "predicted" | "intended" | "simulated";
export type Lens = "current" | "intended" | "predicted" | "simulated";
export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

export interface At {
  valid_at_us: number;
  known_at_seq: number;
  evaluated_at_us: number;
}

export interface Candidate {
  assertion_id: string;
  source_id: string;
  value: Json;
  unit: string | null;
  epistemic_kind: Kind;
}

export type ValueAxis =
  | { status: "Known"; value: Json; unit: string | null }
  | { status: "Conflict"; candidates: Candidate[] }
  | { status: "Unknown" }
  | { status: "Redacted" };

export type Freshness =
  | { status: "Fresh" }
  | { status: "Stale"; since_us: number }
  | { status: "NotApplicable" };

export type SourceHealth =
  | { status: "Reachable" }
  | { status: "Unreachable"; since_us: number }
  | { status: "NotMonitored" };

export interface Resolution {
  value: ValueAxis;
  freshness: Freshness;
  source_health: SourceHealth;
  epistemic_kind?: Kind;
}

export interface Evidence {
  seq: number;
  event_id: string;
  event_type: string;
  source_id: string;
  content_hash: string;
  assertion_id?: string;
  epistemic_kind?: Kind;
  valid_from_us?: number;
}

export interface Page<T> {
  items: T[];
  offset: number;
  total: number;
  truncated: boolean;
}

export interface Answer {
  world: string;
  head: number;
  at: At;
}

export type Signal = "gap" | "conflict" | "stale" | "unreachable" | "input_changed";

export interface RadarItem {
  entity_id: string;
  entity_name: string | null;
  property: string;
  signals: Signal[];
  resolution: Resolution;
  evidence: Evidence[];
}

export interface RadarAnswer extends Answer {
  page: Page<RadarItem>;
}

export interface PropertyValue {
  property: string;
  resolution: Resolution;
}

export interface EntityRow {
  entity_id: string;
  kind: string;
  name: string | null;
  relations: number;
  values: Page<PropertyValue>;
}

export interface WorldAnswer extends Answer {
  relations: number;
  hub: string | null;
  page: Page<EntityRow>;
}

export interface GraphNode {
  entity_id: string;
  kind: string;
  name: string | null;
  depth: number;
}

export interface GraphEdge {
  subject_id: string;
  predicate: string;
  object_id: string;
  epistemic_kind: Kind;
  assertion_ids: string[];
}

export interface GraphAnswer extends Answer {
  lens: Lens;
  depth: number;
  neighborhood: { nodes: GraphNode[]; edges: GraphEdge[]; truncated: boolean };
}

export interface Assertion extends Evidence {
  value: Json;
  is_redacted: boolean;
  unit: string | null;
  quality: string;
  valid_to_us: number | null;
  derivation_inputs: string[];
  derivation_rule: string | null;
  is_clamped: boolean;
  is_used: boolean;
}

export interface InspectedProperty extends PropertyValue {
  lens: Lens;
  decided_by: Evidence | null;
  assertions: Page<Assertion>;
}

export interface Relation {
  subject_id: string;
  subject_name: string | null;
  predicate: string;
  object_id: string;
  object_name: string | null;
  lens: Lens;
  evidence: Evidence[];
}

export interface EntityAnswer extends Answer {
  entity_id: string;
  kind: string;
  name: string | null;
  also_known_as: Page<string>;
  created: Evidence;
  properties: Page<InspectedProperty>;
  relations: Page<Relation>;
}

export interface Position {
  seq: number;
  /** `null` at position 0, and where a scoped copy lacks the event. */
  recorded_us: number | null;
  event: Evidence | null;
}

export interface Side {
  resolution: Resolution;
  evidence: Evidence[];
}

export interface ValueChange {
  entity_id: string;
  entity_name: string | null;
  property: string;
  lens: Lens;
  before: Side;
  after: Side;
}

export interface EntityChange {
  entity_id: string;
  name: string | null;
  evidence: Evidence;
}

export interface DiffAnswer extends Answer {
  from: Position;
  to: Position;
  entities_added: Page<EntityChange>;
  values_changed: Page<ValueChange>;
  relations_added: Page<Relation>;
  relations_removed: Page<Relation>;
  decisions: Page<Evidence>;
}

export interface Status {
  world: string;
  head: number;
}

type Param = string | number | undefined;

const TOKEN_KEY = "ekifo.token";
const TOKEN_FRAGMENT = "#token=";
const REQUEST_TIMEOUT = 408;
const SERVER_ERROR = 500;
const TIMEOUT_MS = 15_000;

/** The server could not be reached, cannot read its world or does not accept this page's token. */
export class Disconnected extends Error {
  constructor(readonly reason: "unreachable" | "unavailable" | "token") {
    super(reason);
  }
}

/** The server answered, but not with what was asked for. */
export class Refused extends Error {}

/** Takes the token out of the address, so that it is not left in the history or a shared link. */
export function takeToken(): void {
  if (location.hash.startsWith(TOKEN_FRAGMENT)) {
    sessionStorage.setItem(TOKEN_KEY, location.hash.slice(TOKEN_FRAGMENT.length));
  }
  if (location.hash !== "") {
    history.replaceState(null, "", location.pathname);
  }
}

export function atParams(at: At): Record<string, number> {
  return { valid_at: at.valid_at_us, known_at: at.known_at_seq, evaluated_at: at.evaluated_at_us };
}

export async function ask<T>(
  endpoint: string,
  params: Record<string, Param> = {},
  signal?: AbortSignal,
): Promise<T> {
  const query = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined) query.set(key, String(value));
  }
  const timeout = AbortSignal.timeout(TIMEOUT_MS);
  let response: Response;
  let body: unknown;
  try {
    response = await fetch(`/api/${endpoint}?${query}`, {
      headers: { Authorization: `Bearer ${sessionStorage.getItem(TOKEN_KEY) ?? ""}` },
      signal: signal ? AbortSignal.any([signal, timeout]) : timeout,
    });
    body = await response.json();
  } catch (error) {
    if (signal?.aborted) throw error;
    throw new Disconnected("unreachable");
  }
  if (response.status === 401) throw new Disconnected("token");
  if (response.status >= SERVER_ERROR || response.status === REQUEST_TIMEOUT) {
    throw new Disconnected("unavailable");
  }
  if (!response.ok) {
    const refusal = body as { error?: { message?: string } };
    throw new Refused(refusal.error?.message ?? `status ${response.status}`);
  }
  return body as T;
}
