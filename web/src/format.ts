import type { Json, Page } from "./api.js";

const MICROS_PER_MILLI = 1000;
const MAX_DATE_MS = 8_640_000_000_000_000;
const SHORT_ID = 8;

/** An instant in UTC, to the second. Fractions are shown when there are any. */
export function instant(us: number): string {
  const ms = us / MICROS_PER_MILLI;
  if (Math.abs(ms) > MAX_DATE_MS) return `${us} us`;
  const [date, time = ""] = new Date(Math.floor(ms)).toISOString().split("T");
  const seconds = time.slice(0, "00:00:00".length);
  const fraction = ((us % 1_000_000) + 1_000_000) % 1_000_000;
  const shown = fraction === 0 ? "" : `.${String(fraction).padStart(6, "0").replace(/0+$/, "")}`;
  return `${date} ${seconds}${shown} UTC`;
}

export function valueText(value: Json, unit: string | null): string {
  const text = typeof value === "string" ? value : JSON.stringify(value);
  return unit === null ? text : `${text} ${unit}`;
}

export function entityLabel(name: string | null, id: string): string {
  return name ?? `Unnamed (${id.slice(0, SHORT_ID)})`;
}

/** Turns an identifier such as `depends_on` or `physical.space` into words. */
export function words(identifier: string): string {
  return identifier.replaceAll(/[._]/g, " ");
}

export function count(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

/** Says what a shortened list leaves out. `null` when it is whole. */
export function leftOut(page: Page<unknown>): string | null {
  if (!page.truncated) return null;
  const end = page.offset + page.items.length;
  return `Showing ${page.offset + 1} to ${end} of ${page.total}. The rest is not shown here.`;
}
