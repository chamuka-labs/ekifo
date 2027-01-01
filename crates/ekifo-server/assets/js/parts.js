import { button, data, h } from "./dom.js";
import { entityLabel, instant, leftOut, words } from "./format.js";
import { kindMark } from "./provenance.js";
export function entityButton(id, name, inspect, at) {
    return button(data(entityLabel(name, id)), () => inspect(id, at), {
        class: "entity",
        "data-entity": id,
        "data-key": `inspect:${id}`,
    });
}
export function evidenceItem(evidence) {
    const { assertion_id: assertionId, epistemic_kind: kind, valid_from_us: from } = evidence;
    return h("li", {}, `seq ${evidence.seq}, ${words(evidence.event_type)} from `, data(evidence.source_id), " ", kind ? kindMark(kind) : null, from === undefined ? null : ` valid from ${instant(from)}`, assertionId ? h("code", {}, data(assertionId)) : null, h("code", { class: "quiet" }, evidence.content_hash));
}
export function evidenceList(evidence) {
    if (evidence.length === 0)
        return null;
    return h("details", {}, h("summary", {}, `Evidence (${evidence.length})`), h("ul", { class: "evidence" }, ...evidence.map(evidenceItem)));
}
export function relationItem(relation, inspect, at) {
    return h("li", { class: "relation" }, entityButton(relation.subject_id, relation.subject_name, inspect, at), h("span", {}, words(relation.predicate)), entityButton(relation.object_id, relation.object_name, inspect, at), relation.lens === "current" ? null : h("span", { class: "tag" }, relation.lens), evidenceList(relation.evidence));
}
export function section(title, page, item) {
    if (page.total === 0)
        return null;
    const rest = leftOut(page);
    return h("section", {}, h("h3", {}, `${title} (${page.total})`), rest ? h("p", { class: "cut" }, rest) : null, h("ul", { class: "rows" }, ...page.items.map(item)));
}
export function pager(page, trail, reload) {
    if (page.offset === 0 && !page.truncated)
        return null;
    const end = page.offset + page.items.length;
    const shown = page.items.length === 0 ? "Nothing here" : `${page.offset + 1} to ${end}`;
    const back = () => {
        trail.back();
        reload();
    };
    const next = () => {
        trail.next(end);
        reload();
    };
    return h("nav", { class: "pager", "aria-label": "Pages" }, button("Previous", back, { disabled: page.offset === 0, "data-key": "page:previous" }), h("span", {}, `${shown} of ${page.total}`), button("Next", next, { disabled: !page.truncated, "data-key": "page:next" }));
}
export const COORDINATES = "[data-coordinates]";
export function coordinatesLine(at) {
    return h("p", { class: "quiet", "data-coordinates": true }, `True at ${instant(at.valid_at_us)}, as known at seq ${at.known_at_seq}. Age judged at ${instant(at.evaluated_at_us)}.`);
}
