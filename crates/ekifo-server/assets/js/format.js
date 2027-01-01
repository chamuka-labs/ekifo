const MICROS_PER_MILLI = 1000;
const MAX_DATE_MS = 8_640_000_000_000_000;
const SHORT_ID = 8;
export function instant(us) {
    const ms = us / MICROS_PER_MILLI;
    if (Math.abs(ms) > MAX_DATE_MS)
        return `${us} us`;
    const [date, time = ""] = new Date(Math.floor(ms)).toISOString().split("T");
    const seconds = time.slice(0, "00:00:00".length);
    const fraction = ((us % 1_000_000) + 1_000_000) % 1_000_000;
    const shown = fraction === 0 ? "" : `.${String(fraction).padStart(6, "0").replace(/0+$/, "")}`;
    return `${date} ${seconds}${shown} UTC`;
}
export function valueText(value, unit) {
    const text = typeof value === "string" ? value : JSON.stringify(value);
    return unit === null ? text : `${text} ${unit}`;
}
export function entityLabel(name, id) {
    return name ?? `Unnamed (${id.slice(0, SHORT_ID)})`;
}
export function words(identifier) {
    return identifier.replaceAll(/[._]/g, " ");
}
export function count(n, one, many) {
    return `${n} ${n === 1 ? one : many}`;
}
export function leftOut(page) {
    if (!page.truncated)
        return null;
    const end = page.offset + page.items.length;
    return `Showing ${page.offset + 1} to ${end} of ${page.total}. The rest is not shown here.`;
}
