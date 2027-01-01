// World: the same entities as a graph, a list or a grid.

import type { EntityRow, GraphAnswer, GraphEdge, Lens, PropertyValue, WorldAnswer } from "./api.js";
import { choice, h, type Child } from "./dom.js";
import { count, leftOut, words } from "./format.js";
import { graphView } from "./graph.js";
import type { Outcome, Panel } from "./panel.js";
import { coordinatesLine, entityButton, pager, type Inspect } from "./parts.js";
import { kindMark, LENSES, resolutionView } from "./provenance.js";
import { Trail } from "./trail.js";

type Shape = "graph" | "list" | "grid";
type Depth = "1" | "2" | "3";

const SHAPES = [
  ["graph", "Graph"],
  ["list", "List"],
  ["grid", "Grid"],
] as const;
const DEPTHS = [
  ["1", "1 step"],
  ["2", "2 steps"],
  ["3", "3 steps"],
] as const;

export class WorldSpace {
  private shape: Shape = "graph";
  private lens: Lens = "current";
  private depth: Depth = "1";
  private start: string | null = null;
  private readonly trail = new Trail();

  constructor(
    private readonly panel: Panel,
    private readonly inspect: Inspect,
  ) {}

  load = async (): Promise<Outcome> => {
    if (this.shape === "graph" && this.start !== null) return this.loadGraph(this.start);
    let hub: string | null = null;
    const params = { offset: this.shape === "graph" ? 0 : this.trail.offset };
    const outcome = await this.panel.load<WorldAnswer>("world", params, (answer) => {
      hub = this.shape === "graph" ? (answer.hub ?? answer.page.items[0]?.entity_id ?? null) : null;
      if (hub === null) this.showEntities(answer);
    }, this.shape === "graph" ? undefined : this.shape);
    if (outcome !== "shown" || hub === null) return outcome;
    this.start = hub;
    return this.loadGraph(hub);
  };

  exploreFrom(entityId: string): void {
    this.shape = "graph";
    this.start = entityId;
  }

  private loadGraph(entity: string): Promise<Outcome> {
    const params = { entity, depth: this.depth, lens: this.lens };
    return this.panel.load<GraphAnswer>("graph", params, (answer) => this.showGraph(answer), "graph");
  }

  private change(apply: () => void): void {
    apply();
    void this.load();
  }

  private heading(...controls: Child[]): HTMLElement {
    const shapes = choice("View", SHAPES, this.shape, (shape) => this.change(() => (this.shape = shape)));
    return h("header", {}, h("h2", {}, "World"), h("div", { class: "controls" }, shapes, ...controls));
  }

  private showGraph(answer: GraphAnswer): void {
    const { nodes, edges, truncated } = answer.neighborhood;
    const names = new Map(nodes.map((node) => [node.entity_id, node.name]));
    this.panel.render(
      this.heading(
        choice("Distance", DEPTHS, this.depth, (depth) => this.change(() => (this.depth = depth))),
        choice("Claims", LENSES, this.lens, (lens) => this.change(() => (this.lens = lens))),
      ),
      coordinatesLine(answer.at),
      truncated ? h("p", { class: "cut" }, "There is more beyond what is drawn here.") : null,
      edges.length === 0 ? h("p", {}, `No ${this.lens} relations around this entity.`) : null,
      h("div", { class: "scroll", tabindex: 0, role: "region", "aria-label": "Graph, scrollable" },
        graphView(answer, this.inspect)),
      h(
        "details",
        {},
        h("summary", {}, `Relations drawn (${edges.length})`),
        h("ul", { class: "rows" }, ...edges.map((edge) => this.edgeItem(edge, names))),
      ),
    );
  }

  private edgeItem(edge: GraphEdge, names: Map<string, string | null>): HTMLElement {
    const entity = (id: string) => entityButton(id, names.get(id) ?? null, this.inspect);
    return h(
      "li",
      { class: "relation" },
      entity(edge.subject_id),
      h("span", {}, words(edge.predicate)),
      entity(edge.object_id),
      kindMark(edge.epistemic_kind),
    );
  }

  private showEntities(answer: WorldAnswer): void {
    const { page } = answer;
    const summary = `${count(page.total, "entity", "entities")}, ${count(answer.relations, "relation", "relations")}.`;
    this.panel.render(
      this.heading(),
      h("p", {}, page.total === 0 ? "This world is empty." : summary),
      coordinatesLine(answer.at),
      this.shape === "grid" ? this.grid(page.items) : this.list(page.items),
      pager(page, this.trail, this.load),
    );
  }

  private list(rows: EntityRow[]): HTMLElement {
    const head = ["Name", "Kind", "Relations", "Current values"].map((title) => h("th", { scope: "col" }, title));
    const body = rows.map((row) =>
      h(
        "tr",
        {},
        h("th", { scope: "row" }, entityButton(row.entity_id, row.name, this.inspect)),
        h("td", {}, words(row.kind)),
        h("td", {}, String(row.relations)),
        h("td", {}, ...this.values(row)),
      ),
    );
    return h(
      "div",
      { class: "scroll" },
      h("table", {}, h("thead", {}, h("tr", {}, ...head)), h("tbody", {}, ...body)),
    );
  }

  private grid(rows: EntityRow[]): HTMLElement {
    const cards = rows.map((row) =>
      h(
        "li",
        { class: "card" },
        entityButton(row.entity_id, row.name, this.inspect),
        h("p", { class: "quiet" }, `${words(row.kind)}, ${count(row.relations, "relation", "relations")}`),
        ...this.values(row),
      ),
    );
    return h("ul", { class: "cards" }, ...cards);
  }

  private values(row: EntityRow): Child[] {
    const rest = leftOut(row.values);
    const value = ({ property, resolution }: PropertyValue) =>
      h("div", { class: "property" }, h("span", { class: "quiet" }, words(property)), resolutionView(resolution));
    return [...row.values.items.map(value), rest ? h("p", { class: "cut" }, rest) : null];
  }
}
