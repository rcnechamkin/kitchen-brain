// The weather and the calendar in words: "rain till 2 PM", "tomorrow at 11 AM". No DOM and no fetching, so all of it is
// tested (test/daywords.test.ts). The server sends numbers and times (kern-core today.rs), the sentences are made here.
import { clockWords, whenWords } from "./signs";
import { sameDay } from "./words";

export interface Hour {
  at: string;
  temp: number;
  /** Of rain or snow, 0 to 100. */
  chance: number;
  day: boolean;
  sky: string;
}
export interface Day {
  date: string;
  high: number | null;
  low: number | null;
  sky: string;
  chance: number;
}
export interface Weather {
  hours: Hour[];
  days: Day[];
  sunset: string | null;
  /** Seconds since the server got it. */
  age?: number;
}
export interface Happening {
  title: string;
  /** Which calendar, by id: two can have the same name. */
  from: string;
  location?: string | null;
  allDay: boolean;
  /** A time, or for a whole day its date. */
  start: string;
  /** The same. For whole days it's the last one. */
  end: string;
}

// ---- weather -----------------------------------------------------------------------------------

const HOUR = 3_600_000;
const wet = (h: { chance: number }): boolean => h.chance >= 50;
const falls = (sky: string): string => (/snow|sleet/.test(sky) ? "snow" : /thunder/.test(sky) ? "storms" : /hail/.test(sky) ? "hail" : /freezing/.test(sky) ? "freezing rain" : "rain");

/** What the sky does when nothing's coming down. */
function dry(sky: string): string {
  const first = sky.split(" then ")[0]!;
  for (const [is, say] of [[/fog/, "foggy"], [/smoke/, "smoky"], [/haze/, "hazy"], [/windy|breezy/, "windy"], [/mostly (sunny|clear)/, "mostly clear"], [/partly/, "partly cloudy"], [/cloudy|overcast/, "cloudy"], [/sunny/, "sunny"], [/clear/, "clear"]] as const) {
    if (is.test(first)) return say;
  }
  return "cloudy";
}

/** This hour and the ones after it. */
export const hoursAhead = (w: Weather, now = Date.now()): Hour[] => w.hours.filter((h) => Date.parse(h.at) + HOUR > now);

/** "rain till 2 PM", "rain from 5 PM", "maybe rain", "cloudy". A single dry hour between showers isn't the end of it. */
export function skyWords(w: Weather, now = Date.now()): string {
  const [here, ...later] = hoursAhead(w, now);
  if (!here) return "";
  if (wet(here)) {
    const what = falls(here.sky);
    const end = later.findIndex((h, i) => !wet(h) && !(later[i + 1] && wet(later[i + 1]!)));
    return end >= 0 && end < 12 ? `${what} till ${clockWords(Date.parse(later[end]!.at))}` : `${what} all ${here.day ? "day" : "night"}`;
  }
  const next = later.slice(0, 12).find(wet);
  if (next) return `${falls(next.sky)} from ${clockWords(Date.parse(next.at))}`;
  return here.chance >= 30 ? `maybe ${falls(here.sky)}` : dry(here.sky);
}

export const dayWords = (d: Day): string => (wet(d) ? falls(d.sky) : d.chance >= 30 ? `maybe ${falls(d.sky)}` : dry(d.sky));

/** From today on. After midnight a kept forecast still starts with yesterday. */
export const daysAhead = (w: Weather, now = Date.now()): Day[] => w.days.filter((d) => midnight(d.date, 1) > now);

// ---- the calendar --------------------------------------------------------------------------------

/** A date with no time is that day here, wherever "here" is. */
const midnight = (date: string, more = 0): number => {
  const d = new Date(date + "T00:00:00");
  return d.setDate(d.getDate() + more);
};
export const begins = (e: Happening): number => (e.allDay ? midnight(e.start) : Date.parse(e.start));
export const ends = (e: Happening): number => (e.allDay ? midnight(e.end, 1) : Date.parse(e.end));

/** What's still to come or going on, first things first. */
export const upcoming = (all: Happening[], now = Date.now()): Happening[] =>
  all.filter((e) => ends(e) > now || begins(e) >= now).sort((a, b) => begins(a) - begins(b) || ends(a) - ends(b) || a.title.localeCompare(b.title));

const tomorrow = (now: number): number => new Date(now).setDate(new Date(now).getDate() + 1);
/** "today", "tomorrow", "Monday". */
function dayOf(at: number, now: number): string {
  if (sameDay(at, now)) return "today";
  if (sameDay(at, tomorrow(now))) return "tomorrow";
  return new Date(at).toLocaleDateString("en", { weekday: "long" });
}

/** "today at 3 PM", "till 4:30 PM", "tomorrow", "till Sunday". */
export function happensWords(e: Happening, now = Date.now()): string {
  const [from, to] = [begins(e), ends(e)];
  const last = to - 1;
  if (e.allDay) return from > now ? dayOf(from, now) : sameDay(last, now) ? "today" : `till ${last - now > 6 * 24 * HOUR ? new Date(last).toLocaleDateString("en", { month: "long", day: "numeric" }) : dayOf(last, now)}`;
  if (from > now) return whenWords(e.start, now);
  return `till ${sameDay(last, now) ? "" : dayOf(last, now) + " at "}${clockWords(to)}`;
}

/** Worth a sign: it starts within the hour, or began a few minutes ago. */
export const isSoon = (e: Happening, now = Date.now()): boolean => !e.allDay && begins(e) - now <= HOUR && now - begins(e) < 10 * 60_000 && ends(e) >= Math.min(now, begins(e));
/** For the lines on Home: today and tomorrow. */
export const isNear = (e: Happening, now = Date.now()): boolean => begins(e) < new Date(tomorrow(now)).setHours(24, 0, 0, 0);

/** Day by day for the calendar itself. Something already going on is under today. */
export function byDay(all: Happening[], now = Date.now()): { day: string; items: Happening[] }[] {
  const out: { day: string; items: Happening[] }[] = [];
  for (const e of upcoming(all, now)) {
    const at = Math.max(begins(e), now);
    const name = dayOf(at, now);
    // A week from now has today's name.
    const day = name === "today" ? "Today" : name === "tomorrow" ? "Tomorrow" : `${name} ${new Date(at).getDate()}`;
    if (out.at(-1)?.day === day) out.at(-1)!.items.push(e);
    else out.push({ day, items: [e] });
  }
  return out;
}

/** The time beside it in the calendar: "3 PM", "all day", "till 4 PM". */
export const timeWords = (e: Happening, now = Date.now()): string => (begins(e) <= now && !(e.allDay && sameDay(ends(e) - 1, now)) ? happensWords(e, now) : e.allDay ? "all day" : clockWords(begins(e)));
