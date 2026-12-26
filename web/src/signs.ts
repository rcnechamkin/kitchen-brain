// What Home, the list and Dinner work out before they draw: which words, how long, what goes with what. No DOM here, so
// all of it is tested (test/signs.test.ts).
import type { Entry, Recipe } from "./types";
import { sameDay } from "./words";

const hour = (at: number): string => new Date(at).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" }).replace(/\s/g, " ");
/** "6:07": the half of the day is plain from when it's read. */
export const bare = (at: number): string => hour(at).replace(/ [AP]M$/, "");
/** "11 AM", "5:30 PM". */
export const clockWords = (at: number): string => hour(at).replace(":00", "");

const day = (now: number, n: number): number => new Date(now).setDate(new Date(now).getDate() + n);

/** "today at 5 PM", "tomorrow at 11 AM", "Monday at 9 AM", "January 14". */
export function whenWords(iso: string, now = Date.now()): string {
  const at = Date.parse(iso);
  if (sameDay(at, now)) return `today at ${clockWords(at)}`;
  if (sameDay(at, day(now, 1))) return `tomorrow at ${clockWords(at)}`;
  if (at > now && at < day(now, 6)) return `${new Date(at).toLocaleDateString("en", { weekday: "long" })} at ${clockWords(at)}`;
  return new Date(at).toLocaleDateString("en", { month: "long", day: "numeric" });
}

const span = (mins: number): string => {
  const h = Math.floor(mins / 60);
  const m = mins % 60;
  return h ? `${h} hr${m ? ` ${m} min` : ""}` : `${m} min`;
};

/** "was due 5:30, 12 min ago", "was due yesterday at 5 PM". */
export function lateWords(iso: string, now = Date.now()): string {
  const at = Date.parse(iso);
  const mins = Math.floor((now - at) / 60_000);
  if (mins < 1) return "due now";
  if (sameDay(at, now)) return `was due ${bare(at)}, ${span(mins)} ago`;
  return `was due ${sameDay(at, day(now, -1)) ? `yesterday at ${clockWords(at)}` : whenWords(iso, now)}`;
}

/** "in 40 min", "in about 4 hours". */
export function awayWords(iso: string, now = Date.now()): string {
  const mins = Math.max(1, Math.round((Date.parse(iso) - now) / 60_000));
  const hours = Math.round(mins / 60);
  return mins < 60 ? `in ${mins} min` : `in about ${hours} ${hours === 1 ? "hour" : "hours"}`;
}

/** Names that keep their capital in the middle of a sentence: places, people and the brands people write down. */
const PROPER = new Set("advil asian caesar cajun cheerios chinese clorox coke dawn dijon doritos dove french german greek indian irish italian italy japanese kleenex korean mexican nutella oreos pepsi spam spanish swiss tabasco thai tide tylenol vietnamese windex worcestershire ziploc".split(" "));
/** "Oat milk" in a sentence is "oat milk"; "Dr. Pepper", "TP" and "Greek yogurt" stay as they are. */
export const lowered = (n: string): string =>
  /^[A-Z][a-z]/.test(n) && !/[A-Z.]/.test(n.slice(1)) && !PROPER.has(n.split(/[\s']/)[0]!.toLowerCase()) ? n.charAt(0).toLowerCase() + n.slice(1) : n;
/** "Eggs, oat milk, carrots and bread", or the first few "and 12 more". */
export function named(names: string[], most = 8, last = "and"): string {
  const words = names.map((n, i) => (i ? lowered(n) : n));
  if (words.length > most + 1) return `${words.slice(0, most).join(", ")} and ${words.length - most} more`;
  return words.length < 2 ? words.join("") : `${words.slice(0, -1).join(", ")} ${last} ${words.at(-1)}`;
}

/** How big words can be set: they're the sign, so short ones fill it. */
export const size = (words: string): "s1" | "s2" | "s3" => {
  const longest = Math.max(...words.split(/\s+/).map((w) => w.length));
  return words.length <= 20 && longest <= 9 ? "s1" : words.length <= 42 && longest <= 14 ? "s2" : "s3";
};

/** "Cook the pasta for 10 minutes" -> 600. The first length it names, the short end of a range; null when there's none. */
export function stepSeconds(step: string): number | null {
  const m = /(\d+(?:\.\d+)?)\s*(?:(?:-|–|to)\s*\d+(?:\.\d+)?\s*)?(hours?|hrs?|minutes?|mins?)\b/i.exec(step);
  if (!m) return null;
  const secs = Math.round(Number(m[1]) * (/^h/i.test(m[2]!) ? 3600 : 60));
  return secs >= 30 && secs <= 12 * 3600 ? secs : null;
}

/** Bars on one scale: the longest or an hour, whichever is more, is the full width. 0 to 100. */
export const lengths = (mins: number[]): number[] => {
  const full = Math.max(60, ...mins);
  return mins.map((m) => Math.round((m / full) * 1000) / 10);
};

/** Recipes that what's in the cart completes: nothing missing any more, and something in the cart was needed. */
export function worksNow(recipes: Recipe[], cart: Entry[]): string[] {
  const got = new Set(cart.flatMap((e) => (e.itemId ? [e.itemId] : [])));
  if (!got.size) return [];
  return recipes
    .filter((r) => r.lines.some((l) => l.item && !l.optional && got.has(l.item.id)) && r.lines.every((l) => !l.item || l.need === "have" || l.need === "low" || l.need === "untracked" || got.has(l.item.id)))
    .map((r) => r.name);
}

/** Things the same person added together, in a row: where a run starts and ends, so it's said once beside them. */
export function runs(entries: Entry[], who: (e: Entry) => string): { who: string; at: number; first: boolean; last: boolean }[] {
  const HOUR = 3_600_000;
  const when = (e: Entry): number => Date.parse(e.addedAt ?? "") || 0;
  const joined = (a?: Entry, b?: Entry): boolean => !!a && !!b && who(a) === who(b) && Math.abs(when(a) - when(b)) < HOUR;
  return entries.map((e, i) => ({ who: who(e), at: when(e), first: !joined(entries[i - 1], e), last: !joined(e, entries[i + 1]) }));
}

/** The year in "Dune (1984)" or "Film, 1984", when there is one, and the rest of the words without it. */
export function yearOf(label: string, detail = ""): { year: string; label: string; detail: string } | null {
  const YEAR = /\s*\(?\b((?:19|20)\d\d)\b\)?/;
  const inDetail = YEAR.exec(detail);
  const inLabel = /\s\(((?:19|20)\d\d)\)$/.exec(label);
  const year = inDetail?.[1] ?? inLabel?.[1];
  if (!year) return null;
  const rest = (inDetail ? detail.replace(inDetail[0], "") : detail).replace(/^[\s,.·]+|[\s,·]+$/g, "").replace(/,\s*,/g, ",").replace(/\s+([,.])/g, "$1");
  return { year, label: inLabel ? label.slice(0, inLabel.index) : label, detail: rest };
}
