import { atParams } from "./api.js";
import { button, data, h } from "./dom.js";
import { entityLabel, instant, leftOut, valueText, words } from "./format.js";
import { focusKey } from "./panel.js";
import { coordinatesLine, evidenceItem, evidenceList, relationItem, section } from "./parts.js";
import { kindMark, resolutionView } from "./provenance.js";
export class Inspector {
    drawer;
    panel;
    explore;
    subject = null;
    openedFrom = null;
    constructor(drawer, panel, explore) {
        this.drawer = drawer;
        this.panel = panel;
        this.explore = explore;
        drawer.addEventListener("keydown", (event) => {
            if (event.key === "Escape")
                this.close();
        });
    }
    open = (entityId, at) => {
        if (this.drawer.hidden) {
            this.openedFrom = document.activeElement?.getAttribute("data-key") ?? null;
        }
        if (this.subject?.entityId !== entityId)
            this.panel.clear();
        this.subject = { entityId, at };
        this.drawer.hidden = false;
        this.drawer.focus();
        void this.load();
    };
    isAboutNow() {
        return this.subject !== null && this.subject.at === undefined;
    }
    load = async () => {
        if (this.subject === null)
            return "shown";
        const { entityId, at } = this.subject;
        const params = { entity: entityId, ...(at ? atParams(at) : {}) };
        return this.panel.load("entity", params, (answer) => this.show(answer), "inspector");
    };
    close = () => {
        this.subject = null;
        this.drawer.hidden = true;
        this.panel.clear();
        const key = this.openedFrom;
        if (key === null || !focusKey(document, key))
            document.querySelector("main")?.focus();
    };
    show(answer) {
        const { entity_id: id } = answer;
        const aliases = answer.also_known_as;
        this.panel.render(h("h2", {}, data(entityLabel(answer.name, id))), h("p", { class: "quiet" }, words(answer.kind)), h("code", {}, data(id)), coordinatesLine(answer.at), answer.at.known_at_seq < answer.head ? h("p", { class: "tag" }, "Seen from a past position in the journal") : null, button("Show in graph", () => this.explore(id), { "data-key": "explore" }), answer.properties.total === 0 ? h("p", {}, "No property of this entity has been asserted.") : null, section("Properties", answer.properties, propertyItem), section("Relations", answer.relations, (relation) => relationItem(relation, this.open, this.subject?.at)), section("Also known as", aliases, (alias) => h("li", {}, h("code", {}, data(alias)))), h("h3", {}, "Created by"), h("ul", { class: "evidence" }, evidenceItem(answer.created)));
    }
}
function propertyItem(item) {
    const rest = leftOut(item.assertions);
    return h("li", { class: "property", "data-property": item.property, "data-lens": item.lens }, h("h4", {}, words(item.property), " ", item.lens === "current" ? null : h("span", { class: "tag" }, item.lens)), resolutionView(item.resolution), item.decided_by ? h("div", {}, "Settled by an explicit decision. ", evidenceList([item.decided_by])) : null, item.assertions.total === 0
        ? h("p", {}, "The policy expects this value, and nothing has asserted it.")
        : h("h5", {}, `Assertions (${item.assertions.total})`), rest ? h("p", { class: "cut" }, rest) : null, h("ul", { class: "rows" }, ...item.assertions.items.map(assertionItem)));
}
function standing(assertion) {
    if (assertion.is_used)
        return "Counts here";
    if (assertion.is_clamped)
        return "Set aside: dated after it was recorded";
    return "Does not count here";
}
function assertionItem(assertion) {
    const { valid_from_us: from, valid_to_us: to } = assertion;
    const validity = from === undefined ? "" : `Valid from ${instant(from)}${to === null ? "" : ` to ${instant(to)}`}.`;
    const inputs = assertion.derivation_inputs;
    return h("li", {
        class: `assertion line-${assertion.epistemic_kind ?? "reported"}`,
        "data-assertion": assertion.assertion_id,
        "data-used": String(assertion.is_used),
    }, h("strong", {}, assertion.is_redacted ? "Redacted" : data(valueText(assertion.value, assertion.unit))), " ", assertion.epistemic_kind ? kindMark(assertion.epistemic_kind) : null, " ", h("span", { class: "tag" }, standing(assertion)), h("p", {}, validity, " Quality: ", data(assertion.quality), ". Source: ", data(assertion.source_id), "."), assertion.derivation_rule
        ? h("p", {}, "Derived by ", data(assertion.derivation_rule), " from ", data(inputs.join(", ") || "no inputs"), ".")
        : null, evidenceList([assertion]));
}
