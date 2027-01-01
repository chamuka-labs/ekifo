import { choice, h } from "./dom.js";
import { count, leftOut, words } from "./format.js";
import { graphView } from "./graph.js";
import { coordinatesLine, entityButton, pager } from "./parts.js";
import { kindMark, LENSES, resolutionView } from "./provenance.js";
import { Trail } from "./trail.js";
const SHAPES = [
    ["graph", "Graph"],
    ["list", "List"],
    ["grid", "Grid"],
];
const DEPTHS = [
    ["1", "1 step"],
    ["2", "2 steps"],
    ["3", "3 steps"],
];
export class WorldSpace {
    panel;
    inspect;
    shape = "graph";
    lens = "current";
    depth = "1";
    start = null;
    trail = new Trail();
    constructor(panel, inspect) {
        this.panel = panel;
        this.inspect = inspect;
    }
    load = async () => {
        if (this.shape === "graph" && this.start !== null)
            return this.loadGraph(this.start);
        let hub = null;
        const params = { offset: this.shape === "graph" ? 0 : this.trail.offset };
        const outcome = await this.panel.load("world", params, (answer) => {
            hub = this.shape === "graph" ? (answer.hub ?? answer.page.items[0]?.entity_id ?? null) : null;
            if (hub === null)
                this.showEntities(answer);
        }, this.shape === "graph" ? undefined : this.shape);
        if (outcome !== "shown" || hub === null)
            return outcome;
        this.start = hub;
        return this.loadGraph(hub);
    };
    exploreFrom(entityId) {
        this.shape = "graph";
        this.start = entityId;
    }
    loadGraph(entity) {
        const params = { entity, depth: this.depth, lens: this.lens };
        return this.panel.load("graph", params, (answer) => this.showGraph(answer), "graph");
    }
    change(apply) {
        apply();
        void this.load();
    }
    heading(...controls) {
        const shapes = choice("View", SHAPES, this.shape, (shape) => this.change(() => (this.shape = shape)));
        return h("header", {}, h("h2", {}, "World"), h("div", { class: "controls" }, shapes, ...controls));
    }
    showGraph(answer) {
        const { nodes, edges, truncated } = answer.neighborhood;
        const names = new Map(nodes.map((node) => [node.entity_id, node.name]));
        this.panel.render(this.heading(choice("Distance", DEPTHS, this.depth, (depth) => this.change(() => (this.depth = depth))), choice("Claims", LENSES, this.lens, (lens) => this.change(() => (this.lens = lens)))), coordinatesLine(answer.at), truncated ? h("p", { class: "cut" }, "There is more beyond what is drawn here.") : null, edges.length === 0 ? h("p", {}, `No ${this.lens} relations around this entity.`) : null, h("div", { class: "scroll", tabindex: 0, role: "region", "aria-label": "Graph, scrollable" }, graphView(answer, this.inspect)), h("details", {}, h("summary", {}, `Relations drawn (${edges.length})`), h("ul", { class: "rows" }, ...edges.map((edge) => this.edgeItem(edge, names)))));
    }
    edgeItem(edge, names) {
        const entity = (id) => entityButton(id, names.get(id) ?? null, this.inspect);
        return h("li", { class: "relation" }, entity(edge.subject_id), h("span", {}, words(edge.predicate)), entity(edge.object_id), kindMark(edge.epistemic_kind));
    }
    showEntities(answer) {
        const { page } = answer;
        const summary = `${count(page.total, "entity", "entities")}, ${count(answer.relations, "relation", "relations")}.`;
        this.panel.render(this.heading(), h("p", {}, page.total === 0 ? "This world is empty." : summary), coordinatesLine(answer.at), this.shape === "grid" ? this.grid(page.items) : this.list(page.items), pager(page, this.trail, this.load));
    }
    list(rows) {
        const head = ["Name", "Kind", "Relations", "Current values"].map((title) => h("th", { scope: "col" }, title));
        const body = rows.map((row) => h("tr", {}, h("th", { scope: "row" }, entityButton(row.entity_id, row.name, this.inspect)), h("td", {}, words(row.kind)), h("td", {}, String(row.relations)), h("td", {}, ...this.values(row))));
        return h("div", { class: "scroll" }, h("table", {}, h("thead", {}, h("tr", {}, ...head)), h("tbody", {}, ...body)));
    }
    grid(rows) {
        const cards = rows.map((row) => h("li", { class: "card" }, entityButton(row.entity_id, row.name, this.inspect), h("p", { class: "quiet" }, `${words(row.kind)}, ${count(row.relations, "relation", "relations")}`), ...this.values(row)));
        return h("ul", { class: "cards" }, ...cards);
    }
    values(row) {
        const rest = leftOut(row.values);
        const value = ({ property, resolution }) => h("div", { class: "property" }, h("span", { class: "quiet" }, words(property)), resolutionView(resolution));
        return [...row.values.items.map(value), rest ? h("p", { class: "cut" }, rest) : null];
    }
}
