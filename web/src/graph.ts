// Draws a neighborhood in columns, one per step away from where it starts.

import type { GraphAnswer, GraphEdge, GraphNode } from "./api.js";
import { s } from "./dom.js";
import { entityLabel, words } from "./format.js";

const NODE_WIDTH = 190;
const NODE_HEIGHT = 52;
const COLUMN_GAP = 170;
const ROW_GAP = 28;
const MARGIN = 16;
const BEND_PER_ROW = 16;
const MAX_BEND = 90;
const LABEL_ROOM = 90;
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

function edgePath(from: Box, to: Box): Line {
  const middle = (box: Box) => box.y + NODE_HEIGHT / 2;
  const [y1, y2] = [middle(from), middle(to)];
  if (from.x === to.x) {
    const x = from.x + NODE_WIDTH;
    const rows = Math.abs(y2 - y1) / (NODE_HEIGHT + ROW_GAP);
    const bend = x + Math.min(MAX_BEND, (rows + 1) * BEND_PER_ROW);
    // The label starts inside the curve's reach, clear of the boxes to its left.
    return { d: `M${x} ${y1}C${bend} ${y1} ${bend} ${y2} ${x} ${y2}`, x: x + 6, y: (y1 + y2) / 2, anchor: "start" };
  }
  const isForward = from.x < to.x;
  const x1 = isForward ? from.x + NODE_WIDTH : from.x;
  const x2 = isForward ? to.x : to.x + NODE_WIDTH;
  return { d: `M${x1} ${y1}L${x2} ${y2}`, x: (x1 + x2) / 2, y: (y1 + y2) / 2, anchor: "middle" };
}

/** Relations of the same pair share one line, so their names are stacked beside it. */
function edgeView(edge: GraphEdge, from: Box, to: Box, stacked: number): SVGElement {
  const { d, x, y, anchor } = edgePath(from, to);
  const label = y - 5 - stacked * 14;
  return s(
    "g",
    { class: `edge line-${edge.epistemic_kind}`, "data-kind": edge.epistemic_kind },
    s("path", { d, "marker-end": "url(#arrow)" }),
    s("text", { x, y: label, "text-anchor": anchor }, words(edge.predicate)),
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
  const pairs = new Map<string, number>();
  const lines = edges.flatMap((edge) => {
    const from = boxes.get(edge.subject_id);
    const to = boxes.get(edge.object_id);
    if (!from || !to) return [];
    const pair = [edge.subject_id, edge.object_id].sort().join(" ");
    const stacked = pairs.get(pair) ?? 0;
    pairs.set(pair, stacked + 1);
    return [edgeView(edge, from, to, stacked)];
  });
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
