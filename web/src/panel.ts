// A part of the page that shows one answer and says when that answer may be out of date.

import { ask, Disconnected, Refused, type Answer } from "./api.js";
import { h, type Child } from "./dom.js";
import { coordinatesLine, COORDINATES } from "./parts.js";

/** `superseded` means that a newer request of the same panel took over. */
export type Outcome = "shown" | "failed" | "superseded";

export class Panel {
  private request: AbortController | null = null;
  /** What the content was made from, when it can be made again from the same answer. */
  private source: string | null = null;
  private readonly note = h("p", { class: "outdated", hidden: true }, "");
  private readonly problem = h("p", { class: "problem", role: "alert", hidden: true });
  private readonly content = h("div", {});

  constructor(
    readonly root: HTMLElement,
    private readonly onConnection: (lost: Disconnected | null) => void,
  ) {
    root.append(this.note, this.problem, this.content);
  }

  /**
   * Asks the server and hands the answer to `show`. Only the latest request of a panel counts.
   *
   * With a `variant`, which names how the answer is laid out, an answer that differs from the last one
   * only in its coordinates leaves the content alone. Refreshing then does not close what is open.
   */
  async load<T extends Answer>(
    endpoint: string,
    params: Record<string, string | number | undefined>,
    show: (answer: T) => void,
    variant?: string,
  ): Promise<Outcome> {
    this.request?.abort();
    const request = new AbortController();
    this.request = request;
    try {
      const answer = await ask<T>(endpoint, params, request.signal);
      if (request.signal.aborted) return "superseded";
      this.problem.hidden = true;
      this.setOutdated(null);
      const source =
        variant === undefined ? null : JSON.stringify([variant, endpoint, params, { ...answer, at: null }]);
      if (source !== null && source === this.source) {
        this.content.querySelector(COORDINATES)?.replaceWith(coordinatesLine(answer.at));
      } else {
        show(answer);
        this.source = source;
      }
      this.onConnection(null);
      return "shown";
    } catch (error) {
      if (request.signal.aborted) return "superseded";
      if (error instanceof Disconnected) {
        this.onConnection(error);
      } else if (error instanceof Refused) {
        this.problem.textContent = `The server refused: ${error.message}.`;
        this.problem.hidden = false;
        this.setOutdated("Possibly out of date.");
      } else {
        throw error;
      }
      return "failed";
    }
  }

  /** Marks the content with a reason to doubt it, or clears the mark. */
  setOutdated(reason: string | null): void {
    this.note.textContent = reason;
    this.note.hidden = reason === null || !this.content.hasChildNodes();
    this.root.toggleAttribute("data-outdated", reason !== null);
  }

  /** Replaces the content and keeps the keyboard focus on the control that had it. */
  render(...children: Child[]): void {
    const focused = document.activeElement;
    const key = this.content.contains(focused) ? focused?.getAttribute("data-key") : null;
    this.content.replaceChildren(...children.filter((child) => child !== null));
    if (key) focusKey(this.content, key);
  }

  clear(): void {
    this.request?.abort();
    this.content.replaceChildren();
    this.source = null;
    this.problem.hidden = true;
    this.setOutdated(null);
  }
}

export function focusKey(root: ParentNode, key: string): boolean {
  const target = root.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`);
  target?.focus();
  return target !== null;
}
