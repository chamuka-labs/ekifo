import { ask, Disconnected, Refused, takeToken } from "./api.js";
import { Chronicle } from "./chronicle.js";
import { byId, button, h } from "./dom.js";
import { Inspector } from "./inspector.js";
import { Panel } from "./panel.js";
import { legend } from "./provenance.js";
import { Radar } from "./radar.js";
import { WorldSpace } from "./world.js";
const POLL_MS = 3000;
const POLLS_PER_AGE_CHECK = 5;
const LOST = {
    unreachable: "Cannot reach Ekifo. What you see may be out of date. Is ekifo serve still running?",
    unavailable: "Ekifo is running but cannot read its world. What you see may be out of date.",
    token: "This page has no valid access. Open the address that ekifo serve printed.",
};
const banner = byId("connection");
const message = h("span", {});
banner.append(message, button("Try again", () => void check()));
let needsRefresh = false;
let head = null;
let polls = 0;
let active = "radar";
const panels = {
    radar: new Panel(byId("radar"), setConnection),
    world: new Panel(byId("world"), setConnection),
    chronicle: new Panel(byId("chronicle"), setConnection),
    inspector: new Panel(byId("inspector-content"), setConnection),
};
const inspector = new Inspector(byId("inspector"), panels.inspector, (entityId) => {
    workspaces.world.exploreFrom(entityId);
    inspector.close();
    open("world");
});
const workspaces = {
    radar: new Radar(panels.radar, inspector.open),
    world: new WorldSpace(panels.world, inspector.open),
    chronicle: new Chronicle(panels.chronicle, inspector.open),
};
function setConnection(lost) {
    banner.hidden = lost === null;
    if (lost === null)
        return;
    needsRefresh = true;
    message.textContent = LOST[lost.reason];
    for (const panel of Object.values(panels))
        panel.setOutdated("Possibly out of date. Ekifo is not answering.");
}
function open(name) {
    active = name;
    for (const tab of document.querySelectorAll("[data-workspace]")) {
        const isActive = tab.dataset["workspace"] === name;
        if (isActive)
            tab.setAttribute("aria-current", "page");
        else
            tab.removeAttribute("aria-current");
        byId(tab.dataset["workspace"] ?? "").hidden = !isActive;
    }
    void workspaces[name].load();
}
async function check() {
    let status;
    try {
        status = await ask("status");
    }
    catch (error) {
        if (error instanceof Disconnected)
            setConnection(error);
        else if (error instanceof Refused)
            setConnection(new Disconnected("unavailable"));
        else
            throw error;
        return;
    }
    byId("world-name").textContent = status.world;
    const isCurrent = !needsRefresh && status.head === head;
    head = status.head;
    if (isCurrent) {
        polls += 1;
        if (polls % POLLS_PER_AGE_CHECK === 0)
            await refreshPresent();
        return;
    }
    needsRefresh = false;
    await Promise.all([workspaces[active].load(), inspector.load()]);
}
async function refreshPresent() {
    const views = [];
    if (active !== "chronicle")
        views.push(workspaces[active].load());
    if (inspector.isAboutNow())
        views.push(inspector.load());
    await Promise.all(views);
}
async function watch() {
    try {
        if (!document.hidden)
            await check();
    }
    finally {
        setTimeout(() => void watch(), POLL_MS);
    }
}
takeToken();
for (const tab of document.querySelectorAll("[data-workspace]")) {
    tab.addEventListener("click", () => open(tab.dataset["workspace"]));
}
byId("inspector-close").addEventListener("click", inspector.close);
byId("legend").append(legend());
void watch();
