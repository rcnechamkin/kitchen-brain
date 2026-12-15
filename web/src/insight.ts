// What the buying history says, in words: what's due, what keeps running out,
// how often things get bought. Nothing is said without enough history to say it.
import { snoozed } from "./actions";
import { state } from "./state";
import { sellsAt } from "./stores";
import type { ItemStats } from "./types";

const DAY = 86_400_000;
const DAYS = ["Sundays", "Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays"];

/** Gaps that hardly vary read as "usually"; ones that wander read as "about". */
export const steady = (s: ItemStats): boolean => (s.gapSpread ?? 1) <= 0.4;

export function ago(days: number): string {
  const whole = Math.round(days);
  return days < 1 ? "today" : whole === 1 ? "yesterday" : whole < 14 ? `${whole} days ago` : `${Math.round(days / 7)} weeks ago`;
}

/** "every few days", "about weekly", "every week or two", "about monthly". */
export function every(s: ItemStats): string {
  const gap = s.usualGap ?? s.daysBetweenBuys ?? 0;
  const loose = !steady(s);
  if (gap < 4) return "every few days";
  if (gap < 10) return loose ? "every week or so" : "about weekly";
  if (gap < 18) return loose ? "every week or two" : "about every two weeks";
  if (gap < 25) return "every few weeks";
  if (gap < 45) return "about monthly";
  return `every ${Math.round(gap / 30)} months or so`;
}

/** Item ids that are waiting on any list. */
export const listed = (): Set<string | undefined> =>
  new Set(Object.values(state.entries).flat().filter((e) => !e.checked).map((e) => e.itemId));

const atThisStore = (itemId: string, listId: string | null): boolean => {
  const staple = state.pantry.find((s) => s.id === itemId);
  return !staple || sellsAt(staple, listId);
};

/** Things we usually need by now, best guesses first; not ones on a list or put off. */
export function dueHere(listId: string | null): ItemStats[] {
  const waiting = listed();
  return state.stats
    .filter((s) => s.due && !waiting.has(s.id) && !snoozed(s.id) && atThisStore(s.id, listId))
    .sort((a, b) => overdue(b) - overdue(a))
    .slice(0, 8);
}

const overdue = (s: ItemStats): number => (s.daysSinceBought ?? 0) / (s.usualGap ?? s.runsOutEvery ?? 1);

/** Why the review thinks it's needed: two short sentences. */
export function why(s: ItemStats): [string, string] {
  const first = steady(s) ? "Usually out by now." : "Might be running low.";
  const last = s.daysSinceBought !== null && s.daysSinceBought !== undefined ? ` Last one ${ago(s.daysSinceBought)}.` : "";
  return [first, `Bought ${every(s)}.${last}`];
}

/** Ran out three or more times: worth getting more of each time. */
export const keepsRunningOut = (s: ItemStats): boolean => s.ranOut >= 3 && (s.usualQuantity ?? 1) < 2;

/** The household's shopping in one line, or nothing yet. */
export function rhythmLine(): string {
  const r = state.rhythm;
  if (!r?.lastTrip) return "";
  const last = `Last trip ${ago((Date.now() - Date.parse(r.lastTrip)) / DAY)}.`;
  const weekly = r.trips4w / 4;
  const often = r.trips4w < 2 ? "" : weekly >= 1.5 ? `About ${Math.round(weekly)} trips a week` : weekly >= 0.75 ? "About a trip a week" : "A trip every other week or so";
  const day = r.usualDay === null ? "" : (often ? ", mostly " : "Mostly ") + DAYS[r.usualDay];
  return often || day ? `${often}${day}. ${last}` : last;
}

/** The last few purchases as dots on a line, with a hollow one where the next is expected. */
export function dots(s: ItemStats): SVGSVGElement {
  const NS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(NS, "svg");
  const [w, h, r] = [96, 10, 3];
  svg.setAttribute("viewBox", `0 0 ${w} ${h}`);
  svg.setAttribute("class", "dots");
  svg.setAttribute("aria-hidden", "true");
  const times = (s.recent ?? []).map(Date.parse);
  const next = s.usualGap && times.length ? times[times.length - 1]! + s.usualGap * DAY : undefined;
  const all = [...times, next ?? Date.now()];
  const [from, to] = [Math.min(...all), Math.max(...all)];
  const x = (t: number): number => r + ((w - 2 * r) * (t - from)) / Math.max(1, to - from);
  const add = (tag: string, attrs: Record<string, string | number>): void => {
    const node = document.createElementNS(NS, tag);
    for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, String(v));
    svg.append(node);
  };
  add("line", { x1: r, x2: w - r, y1: h / 2, y2: h / 2, class: "track" });
  for (const t of times) add("circle", { cx: x(t), cy: h / 2, r, class: "buy" });
  if (next !== undefined) add("circle", { cx: x(next), cy: h / 2, r: r - 0.5, class: "next" });
  return svg;
}
