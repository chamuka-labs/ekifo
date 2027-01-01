// Chronicle: what the journal changed between two positions.
//
// The instants stay fixed while the positions move, so a difference comes from new knowledge only.

import type { At, DiffAnswer, Position, ValueChange } from "./api.js";
import { button, h } from "./dom.js";
import { instant, words } from "./format.js";
import type { Outcome, Panel } from "./panel.js";
import { coordinatesLine, entityButton, evidenceItem, evidenceList, relationItem, section, type Inspect } from "./parts.js";
import { resolutionView } from "./provenance.js";

type End = "from" | "to";

const TITLES: Record<End, string> = { from: "After", to: "Up to" };

interface Scrubber {
  input: HTMLInputElement;
  position: HTMLOutputElement;
}

export class Chronicle {
  private shown: DiffAnswer | null = null;
  private readonly scrubbers: Record<End, Scrubber> = { from: scrubber("from"), to: scrubber("to") };
  private readonly results = h("div");

  constructor(
    private readonly panel: Panel,
    private readonly inspect: Inspect,
  ) {
    for (const end of ["from", "to"] as const) {
      this.scrubbers[end].input.addEventListener("input", () => this.moved(end));
    }
  }

  /** Compares at the present on first use, and at the same instants from then on. */
  load = async (): Promise<Outcome> => {
    if (this.shown === null) return this.compare({});
    const { from, to, at } = this.shown;
    return this.compare(query(from.seq, to.seq, at));
  };

  private async compare(params: Record<string, number>): Promise<Outcome> {
    const outcome = await this.panel.load<DiffAnswer>("diff", params, (answer) => this.show(answer));
    // The scrubbers may not point at positions that are not the ones on screen.
    if (outcome === "failed") this.place();
    return outcome;
  }

  private moved(end: End): void {
    if (this.shown === null) return;
    const { from, to } = this.scrubbers;
    const other = end === "from" ? to : from;
    const isCrossed = Number(from.input.value) > Number(to.input.value);
    if (isCrossed) other.input.value = this.scrubbers[end].input.value;
    for (const { input, position } of [from, to]) position.textContent = `seq ${input.value}`;
    void this.compare(query(Number(from.input.value), Number(to.input.value), this.shown.at));
  }

  private step(end: End, by: number): void {
    const { input } = this.scrubbers[end];
    input.value = String(Number(input.value) + by);
    this.moved(end);
  }

  private place(): void {
    if (this.shown === null) return;
    for (const end of ["from", "to"] as const) {
      const { input, position } = this.scrubbers[end];
      input.max = String(this.shown.head);
      input.value = String(this.shown[end].seq);
      position.textContent = `seq ${this.shown[end].seq}`;
    }
  }

  private show(answer: DiffAnswer): void {
    const isFirst = this.shown === null;
    this.shown = answer;
    this.place();
    this.showResults(answer);
    if (!isFirst) return;
    this.panel.render(
      h("h2", {}, "Chronicle"),
      this.controls("from"),
      this.controls("to"),
      button("Everything up to now", () => void this.compare({}), { "data-key": "chronicle:now" }),
      this.results,
    );
  }

  private controls(end: End): HTMLElement {
    const { input, position } = this.scrubbers[end];
    const title = TITLES[end];
    return h(
      "div",
      { class: "scrubber" },
      h("label", { for: input.id }, title),
      button("\u2212", () => this.step(end, -1), { "aria-label": `${title}: one event back` }),
      input,
      button("+", () => this.step(end, 1), { "aria-label": `${title}: one event on` }),
      position,
    );
  }

  private showResults(answer: DiffAnswer): void {
    const { at, from, to } = answer;
    const lists = [
      section("Entities added", answer.entities_added, (change) =>
        h("li", {}, entityButton(change.entity_id, change.name, this.inspect, at), evidenceList([change.evidence])),
      ),
      section("Values changed", answer.values_changed, (change) => this.valueChange(change, at)),
      section("Relations added", answer.relations_added, (relation) => relationItem(relation, this.inspect, at)),
      section("Relations removed", answer.relations_removed, (relation) => relationItem(relation, this.inspect, at)),
      section("Decisions, retractions and policies", answer.decisions, evidenceItem),
    ].filter((list) => list !== null);
    this.results.replaceChildren(
      h("p", { class: "range" }, `After ${positionText(from)}, up to ${positionText(to)}.`),
      coordinatesLine(at),
      ...(lists.length === 0 ? [h("p", {}, "Nothing changed between these positions.")] : lists),
    );
  }

  private valueChange(change: ValueChange, at: At): HTMLElement {
    const side = (title: string, { resolution, evidence }: ValueChange["before"]) =>
      h("div", {}, h("h4", {}, title), resolutionView(resolution), evidenceList(evidence));
    return h(
      "li",
      { class: "change", "data-property": change.property },
      entityButton(change.entity_id, change.entity_name, this.inspect, at),
      h("span", {}, words(change.property)),
      change.lens === "current" ? null : h("span", { class: "tag" }, change.lens),
      h("div", { class: "sides" }, side("Before", change.before), side("After", change.after)),
    );
  }
}

function scrubber(end: End): Scrubber {
  const id = `scrub-${end}`;
  return {
    input: h("input", { id, type: "range", min: 0, max: 0, step: 1 }),
    position: h("output", { for: id }),
  };
}

function query(from: number, to: number, at: At): Record<string, number> {
  return { from, to, valid_at: at.valid_at_us, evaluated_at: at.evaluated_at_us };
}

function positionText(position: Position): string {
  const { seq, recorded_us: recorded } = position;
  if (recorded !== null) return `seq ${seq} (recorded ${instant(recorded)})`;
  return seq === 0 ? `seq ${seq} (the start)` : `seq ${seq} (its event is not in this copy)`;
}
