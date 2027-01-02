// Bridge Radar: what needs attention now.

import type { RadarAnswer, RadarItem, Signal } from "./api.js";
import { h } from "./dom.js";
import { count, words } from "./format.js";
import type { Outcome, Panel } from "./panel.js";
import { coordinatesLine, entityButton, evidenceList, pager, type Inspect } from "./parts.js";
import { resolutionView } from "./provenance.js";
import { Trail } from "./trail.js";

const SIGNAL_WORDS: Record<Signal, string> = {
  gap: "Gap: a value is expected and there is none",
  conflict: "Conflict: sources disagree",
  stale: "Stale: the value is older than its limit",
  unreachable: "Unreachable: the source has gone quiet",
  input_changed: "Input changed: something this was worked out from no longer stands",
};

export class Radar {
  private readonly trail = new Trail();

  constructor(
    private readonly panel: Panel,
    private readonly inspect: Inspect,
  ) {}

  load = (): Promise<Outcome> =>
    this.panel.load<RadarAnswer>("radar", { offset: this.trail.offset }, (answer) => this.show(answer), "radar");

  private show(answer: RadarAnswer): void {
    const { page } = answer;
    this.panel.render(
      h("h2", {}, "Bridge Radar"),
      h(
        "p",
        {},
        page.total === 0
          ? "Nothing needs attention. Every expected value is present, agreed and recent."
          : `${count(page.total, "value needs", "values need")} attention.`,
      ),
      coordinatesLine(answer.at),
      h("ul", { class: "cards" }, ...page.items.map((item) => this.card(item))),
      pager(page, this.trail, this.load),
    );
  }

  private card(item: RadarItem): HTMLElement {
    return h(
      "li",
      { class: "card", "data-signals": item.signals.join(" ") },
      entityButton(item.entity_id, item.entity_name, this.inspect),
      h("h3", {}, words(item.property)),
      resolutionView(item.resolution),
      h("ul", { class: "signals" }, ...item.signals.map((signal) => h("li", {}, SIGNAL_WORDS[signal]))),
      evidenceList(item.evidence),
    );
  }
}
