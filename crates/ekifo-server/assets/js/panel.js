import { ask, Disconnected, Refused } from "./api.js";
import { h } from "./dom.js";
import { coordinatesLine, COORDINATES } from "./parts.js";
export class Panel {
    root;
    onConnection;
    request = null;
    source = null;
    note = h("p", { class: "outdated", hidden: true }, "");
    problem = h("p", { class: "problem", role: "alert", hidden: true });
    content = h("div", {});
    constructor(root, onConnection) {
        this.root = root;
        this.onConnection = onConnection;
        root.append(this.note, this.problem, this.content);
    }
    async load(endpoint, params, show, variant) {
        this.request?.abort();
        const request = new AbortController();
        this.request = request;
        try {
            const answer = await ask(endpoint, params, request.signal);
            if (request.signal.aborted)
                return "superseded";
            this.problem.hidden = true;
            this.setOutdated(null);
            const source = variant === undefined ? null : JSON.stringify([variant, endpoint, params, { ...answer, at: null }]);
            if (source !== null && source === this.source) {
                this.content.querySelector(COORDINATES)?.replaceWith(coordinatesLine(answer.at));
            }
            else {
                show(answer);
                this.source = source;
            }
            this.onConnection(null);
            return "shown";
        }
        catch (error) {
            if (request.signal.aborted)
                return "superseded";
            if (error instanceof Disconnected) {
                this.onConnection(error);
            }
            else if (error instanceof Refused) {
                this.problem.textContent = `The server refused: ${error.message}.`;
                this.problem.hidden = false;
                this.setOutdated("Possibly out of date.");
            }
            else {
                throw error;
            }
            return "failed";
        }
    }
    setOutdated(reason) {
        this.note.textContent = reason;
        this.note.hidden = reason === null || !this.content.hasChildNodes();
        this.root.toggleAttribute("data-outdated", reason !== null);
    }
    render(...children) {
        const focused = document.activeElement;
        const key = this.content.contains(focused) ? focused?.getAttribute("data-key") : null;
        this.content.replaceChildren(...children.filter((child) => child !== null));
        if (key)
            focusKey(this.content, key);
    }
    clear() {
        this.request?.abort();
        this.content.replaceChildren();
        this.source = null;
        this.problem.hidden = true;
        this.setOutdated(null);
    }
}
export function focusKey(root, key) {
    const target = root.querySelector(`[data-key="${CSS.escape(key)}"]`);
    target?.focus();
    return target !== null;
}
