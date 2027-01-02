import { h } from "./dom.js";
import { count, words } from "./format.js";
import { coordinatesLine, entityButton, evidenceList, pager } from "./parts.js";
import { resolutionView } from "./provenance.js";
import { Trail } from "./trail.js";
const SIGNAL_WORDS = {
    gap: "Gap: a value is expected and there is none",
    conflict: "Conflict: sources disagree",
    stale: "Stale: the value is older than its limit",
    unreachable: "Unreachable: the source has gone quiet",
    input_changed: "Input changed: something this was worked out from no longer stands",
};
export class Radar {
    panel;
    inspect;
    trail = new Trail();
    constructor(panel, inspect) {
        this.panel = panel;
        this.inspect = inspect;
    }
    load = () => this.panel.load("radar", { offset: this.trail.offset }, (answer) => this.show(answer), "radar");
    show(answer) {
        const { page } = answer;
        this.panel.render(h("h2", {}, "Bridge Radar"), h("p", {}, page.total === 0
            ? "Nothing needs attention. Every expected value is present, agreed and recent."
            : `${count(page.total, "value needs", "values need")} attention.`), coordinatesLine(answer.at), h("ul", { class: "cards" }, ...page.items.map((item) => this.card(item))), pager(page, this.trail, this.load));
    }
    card(item) {
        return h("li", { class: "card", "data-signals": item.signals.join(" ") }, entityButton(item.entity_id, item.entity_name, this.inspect), h("h3", {}, words(item.property)), resolutionView(item.resolution), h("ul", { class: "signals" }, ...item.signals.map((signal) => h("li", {}, SIGNAL_WORDS[signal]))), evidenceList(item.evidence));
    }
}
