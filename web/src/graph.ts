// Draws a neighborhood in columns, one per step away from where it starts.

import type { GraphAnswer, GraphEdge, GraphNode } from "./api.js";
import { s } from "./dom.js";
import { entityLabel, words } from "./format.js";

const NODE_WIDTH = 190;
const NODE_HEIGHT = 52;
const COLUMN_GAP = 210;
const ROW_GAP = 28;
const MARGIN = 16;
const BEND_PER_ROW = 16;
const MAX_BEND = 90;
const LABEL_ROOM = 150;
const MAX_LABEL = 24;

export interface Box {
  node: GraphNode;
  x: number;
  y: number;
}

export interface Layout {
  boxes: Map<string, Box>;
  width: number;
  height: number;
}

export function layout(nodes: GraphNode[]): Layout {
  const columns: GraphNode[][] = [];
  for (const node of nodes) (columns[node.depth] ??= []).push(node);
  const tallest = Math.max(0, ...columns.map((column) => column.length));
  const step = NODE_HEIGHT + ROW_GAP;
  const boxes = new Map<string, Box>();
  columns.forEach((column, depth) => {
    const top = MARGIN + ((tallest - column.length) * step) / 2;
    column.forEach((node, row) => {
      const x = MARGIN + depth * (NODE_WIDTH + COLUMN_GAP);
      boxes.set(node.entity_id, { node, x, y: top + row * step });
    });
  });
  const width = columns.length * (NODE_WIDTH + COLUMN_GAP) - COLUMN_GAP + 2 * MARGIN;
  // Edges inside the last column bend outward, so they need room too.
  return { boxes, width: width + LABEL_ROOM, height: tallest * step - ROW_GAP + 2 * MARGIN };
}

function shorten(text: string): string {
  const letters = Array.from(text);
  return letters.length > MAX_LABEL ? `${letters.slice(0, MAX_LABEL - 1).join("")}\u2026` : text;
}

interface Line {
  d: string;
  x: number;
  y: number;
  anchor: "start" | "middle";
}

interface Port {
  x: number;
  y: number;
}

interface Drawn {
  edge: GraphEdge;
  from: Port;
  to: Port;
}

/** Gives every edge its own place on the side of a box, so that arrowheads do not share one. */
function connect(edges: GraphEdge[], boxes: Map<string, Box>): Drawn[] {
  const sides = new Map<string, { port: Port; towards: number }[]>();
  const attach = (box: Box, other: Box): Port => {
    const isRight = other.x >= box.x;
    const port = { x: isRight ? box.x + NODE_WIDTH : box.x, y: box.y };
    const key = `${isRight} ${box.node.entity_id}`;
    const side = sides.get(key) ?? [];
    side.push({ port, towards: other.y });
    sides.set(key, side);
    return port;
  };
  const drawn = edges.flatMap((edge) => {
    const [from, to] = [boxes.get(edge.subject_id), boxes.get(edge.object_id)];
    return from && to ? [{ edge, from: attach(from, to), to: attach(to, from) }] : [];
  });
  for (const side of sides.values()) {
    side.sort((a, b) => a.towards - b.towards);
    side.forEach(({ port }, index) => (port.y += (NODE_HEIGHT * (index + 1)) / (side.length + 1)));
  }
  return drawn;
}

function edgePath({ x: x1, y: y1 }: Port, { x: x2, y: y2 }: Port): Line {
  const y = (y1 + y2) / 2;
  if (x1 !== x2) return { d: `M${x1} ${y1}L${x2} ${y2}`, x: (x1 + x2) / 2, y, anchor: "middle" };
  const rows = Math.abs(y2 - y1) / (NODE_HEIGHT + ROW_GAP);
  const bend = x1 + Math.min(MAX_BEND, (rows + 1) * BEND_PER_ROW);
  // The label starts clear of the boxes to its left.
  return { d: `M${x1} ${y1}C${bend} ${y1} ${bend} ${y2} ${x2} ${y2}`, x: x1 + 6, y, anchor: "start" };
}

/** The line style and the word both say how the relation is known. */
function edgeView({ edge, from, to }: Drawn): SVGElement {
  const { d, x, y, anchor } = edgePath(from, to);
  const label = `${words(edge.predicate)}, ${edge.epistemic_kind}`;
  return s(
    "g",
    { class: `edge line-${edge.epistemic_kind}`, "data-kind": edge.epistemic_kind },
    s("path", { d, "marker-end": "url(#arrow)" }),
    s("text", { x, y: y - 4, "text-anchor": anchor }, label),
  );
}

function nodeView(box: Box, onPick: (id: string) => void): SVGElement {
  const { node, x, y } = box;
  const label = entityLabel(node.name, node.entity_id);
  const group = s(
    "g",
    {
      class: node.depth === 0 ? "node start" : "node",
      role: "button",
      tabindex: 0,
      "aria-label": `Inspect ${label}`,
      "data-entity": node.entity_id,
      "data-key": `inspect:${node.entity_id}`,
    },
    s("rect", { x, y, width: NODE_WIDTH, height: NODE_HEIGHT, rx: 4 }),
    s("text", { x: x + 10, y: y + 22 }, shorten(label)),
    s("text", { class: "quiet", x: x + 10, y: y + 40 }, words(node.kind)),
  );
  const pick = () => onPick(node.entity_id);
  group.addEventListener("click", pick);
  group.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    pick();
  });
  return group;
}

export function graphView(answer: GraphAnswer, onPick: (id: string) => void): SVGElement {
  const { nodes, edges } = answer.neighborhood;
  const { boxes, width, height } = layout(nodes);
  const lines = connect(edges, boxes).map(edgeView);
  const arrow = s(
    "marker",
    { id: "arrow", viewBox: "0 0 8 8", refX: 8, refY: 4, markerWidth: 8, markerHeight: 8, orient: "auto" },
    s("path", { d: "M0 0L8 4L0 8z" }),
  );
  return s(
    "svg",
    { class: "graph", width, height, viewBox: `0 0 ${width} ${height}`, role: "group", "aria-label": "Graph" },
    s("defs", {}, arrow),
    ...lines,
    ...[...boxes.values()].map((box) => nodeView(box, onPick)),
  );
}
