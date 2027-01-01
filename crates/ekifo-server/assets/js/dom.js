const SVG = "http://www.w3.org/2000/svg";
function fill(element, attributes, children) {
    for (const [name, value] of Object.entries(attributes)) {
        if (value === undefined || value === false)
            continue;
        element.setAttribute(name, value === true ? "" : String(value));
    }
    element.append(...children.filter((child) => child !== null));
    return element;
}
export function h(tag, attributes = {}, ...children) {
    return fill(document.createElement(tag), attributes, children);
}
export function s(tag, attributes = {}, ...children) {
    return fill(document.createElementNS(SVG, tag), attributes, children);
}
export function button(label, onPress, attributes = {}) {
    const element = h("button", { type: "button", ...attributes }, label);
    element.addEventListener("click", onPress);
    return element;
}
export function data(text) {
    return h("bdi", {}, text);
}
export function byId(id) {
    const element = document.getElementById(id);
    if (!element)
        throw new Error(`#${id} is missing from the page`);
    return element;
}
export function choice(label, options, chosen, onChoose) {
    const buttons = options.map(([value, text]) => button(text, () => onChoose(value), {
        "aria-pressed": String(value === chosen),
        "data-key": `${label}:${value}`,
    }));
    return h("div", { class: "choice", role: "group", "aria-label": label }, ...buttons);
}
