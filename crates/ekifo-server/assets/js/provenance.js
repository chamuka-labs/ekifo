import { data, h, s } from "./dom.js";
import { instant, valueText } from "./format.js";
export const KINDS = [
    "observed",
    "reported",
    "inferred",
    "predicted",
    "intended",
    "simulated",
];
const KIND_WORDS = {
    observed: "Observed",
    reported: "Reported",
    inferred: "Inferred",
    predicted: "Predicted",
    intended: "Intended",
    simulated: "Simulated",
};
const KIND_SHAPES = {
    observed: "M8 2a6 6 0 1 0 0 12a6 6 0 1 0 0-12z",
    reported: "M2 2h12v9H8l-4 4v-4H2z",
    inferred: "M8 2l6.5 12h-13z",
    predicted: "M8 1l7 7l-7 7l-7-7z",
    intended: "M3 1v14M3 2h11l-3 3.5l3 3.5H3",
    simulated: "M4.5 2h7l3.5 6l-3.5 6h-7L1 8z",
};
export const LENSES = [
    ["current", "Current"],
    ["intended", "Intended"],
    ["predicted", "Predicted"],
    ["simulated", "Simulated"],
];
const FRESHNESS_WORDS = { Fresh: "Fresh", Stale: "Stale", NotApplicable: "No age limit" };
const HEALTH_WORDS = {
    Reachable: "Source reachable",
    Unreachable: "Source unreachable",
    NotMonitored: "Source not monitored",
};
function icon(name, ...shapes) {
    return s("svg", { class: `icon ${name}`, viewBox: "0 0 16 16", "aria-hidden": "true" }, ...shapes);
}
function mark(axis, status, glyph, words) {
    return h("span", { class: `mark ${axis}`, "data-axis": axis, "data-status": status }, glyph, words);
}
export function kindMark(kind) {
    const shape = s("path", { d: KIND_SHAPES[kind] });
    return mark("kind", kind, icon(`kind-${kind}`, shape), KIND_WORDS[kind]);
}
function freshnessMark(freshness) {
    const face = s("circle", { cx: 8, cy: 8, r: 6.5 });
    const shapes = [face];
    if (freshness.status === "Fresh")
        shapes.push(s("path", { d: "M8 4v4h3" }));
    if (freshness.status === "Stale")
        shapes.push(s("path", { class: "solid", d: "M8 8V1.5a6.5 6.5 0 1 1-6.5 6.5z" }));
    if (freshness.status === "NotApplicable")
        shapes.push(s("path", { d: "M5 8h6" }));
    const words = FRESHNESS_WORDS[freshness.status];
    const since = "since_us" in freshness ? ` since ${instant(freshness.since_us)}` : "";
    return mark("freshness", freshness.status, icon("clock", ...shapes), words + since);
}
function healthMark(health) {
    const ends = [s("circle", { cx: 2.5, cy: 8, r: 2 }), s("circle", { cx: 13.5, cy: 8, r: 2 })];
    const links = { Reachable: "M4.5 8h7", Unreachable: "M4.5 8h2M9.5 8h2M6.5 4l3 8", NotMonitored: "" };
    const link = s("path", { d: links[health.status] });
    const since = "since_us" in health ? ` since ${instant(health.since_us)}` : "";
    return mark("health", health.status, icon("link", ...ends, link), HEALTH_WORDS[health.status] + since);
}
function candidate(item) {
    return h("li", {}, h("strong", {}, data(valueText(item.value, item.unit))), " ", kindMark(item.epistemic_kind), h("span", { class: "quiet" }, " from ", data(item.source_id)));
}
function valueMark(value) {
    const attributes = { class: `value value-${value.status}`, "data-axis": "value", "data-status": value.status };
    switch (value.status) {
        case "Known":
            return h("div", attributes, data(valueText(value.value, value.unit)));
        case "Conflict":
            return h("div", attributes, "Conflict: sources disagree", h("ul", {}, ...value.candidates.map(candidate)));
        case "Unknown":
            return h("div", attributes, "Unknown");
        case "Redacted":
            return h("div", attributes, "Redacted");
    }
}
export function resolutionView(resolution) {
    const kind = resolution.epistemic_kind;
    return h("div", { class: `resolution ${kind ? `line-${kind}` : ""}` }, valueMark(resolution.value), h("div", { class: "marks" }, kind ? kindMark(kind) : null, freshnessMark(resolution.freshness), healthMark(resolution.source_health)));
}
function lineSample(kind) {
    const line = s("g", { class: `edge line-${kind}` }, s("path", { d: "M0 8h48" }));
    const sample = s("svg", { class: "sample", viewBox: "0 0 48 16", "aria-hidden": "true" }, line);
    return mark("line", kind, sample, `${KIND_WORDS[kind]} relation`);
}
export function legend() {
    const since_us = 0;
    const plain = (element) => {
        const words = element.lastChild;
        if (words)
            words.textContent = (words.textContent ?? "").split(" since ")[0] ?? "";
        return h("li", {}, element);
    };
    const row = (title, items) => h("div", {}, h("h3", {}, title), h("ul", { class: "marks" }, ...items.map(plain)));
    return h("details", { class: "legend" }, h("summary", {}, "What the marks mean"), row("How it is known", KINDS.map(kindMark)), row("Lines in the graph", KINDS.map(lineSample)), row("Age of the value", [
        freshnessMark({ status: "Fresh" }),
        freshnessMark({ status: "Stale", since_us }),
        freshnessMark({ status: "NotApplicable" }),
    ]), row("State of its source", [
        healthMark({ status: "Reachable" }),
        healthMark({ status: "Unreachable", since_us }),
        healthMark({ status: "NotMonitored" }),
    ]));
}
