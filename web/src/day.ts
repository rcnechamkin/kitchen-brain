// The weather at home and what's on this person's calendars, from Gemmy's server (GET {origin}/api/v1/today). Kept on the
// phone so Home opens with it. No drawing here (day-view.ts) and no wording (daywords.ts).
import type { Happening, Weather } from "./daywords";
import { kern, turnedDown } from "./kern";
import { state } from "./state";

export interface Calendar {
  id: string;
  name: string;
  /** Whether it could be read the last time. */
  ok: boolean;
}
interface Kept {
  /** Whose day this is. Nobody else on this phone is shown it. */
  member: string;
  weather: Weather | null;
  weatherAt: number;
  calendars: Calendar[];
  events: Happening[];
  eventsAt: number;
}

const KEY = "k2:kernDay";
const NONE: Kept = { member: "", weather: null, weatherAt: 0, calendars: [], events: [], eventsAt: 0 };
const EVERY = 5 * 60_000;
/** A forecast older than this isn't shown. */
const HOLDS = 6 * 3_600_000;

function saved(): Kept {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? "null") as Kept | null;
    return raw && raw.member && raw.member === kern.member && Array.isArray(raw.events) && Array.isArray(raw.calendars) ? { ...NONE, ...raw } : { ...NONE };
  } catch {
    return { ...NONE };
  }
}

/** `has`: this Gemmy can read calendars. */
export const day = { ...saved(), has: false, rev: 0 };
day.has = day.calendars.length > 0;

const mine = (): boolean => !!kern.token && !kern.refused && day.member === kern.member;
export const weatherNow = (now = Date.now()): Weather | null => (mine() && now - day.weatherAt < HOLDS ? day.weather : null);
export const calendars = (): Calendar[] => (mine() ? day.calendars : []);
export const events = (): Happening[] => (mine() ? day.events : []);
/** What's shown may be missing something, or be old. */
export const unread = (): string[] => calendars().filter((c) => !c.ok).map((c) => c.name);
export const isOld = (now = Date.now()): boolean => calendars().length > 0 && now - day.eventsAt > 3 * 3_600_000;

let redraw: () => void = () => {};
export function onDay(fn: () => void): void {
  redraw = fn;
}

function put(next: Partial<Kept & { has: boolean }>): void {
  Object.assign(day, next);
  day.rev++;
  redraw();
}

/** Goes up when what's being asked for changed: an answer from before that isn't used. */
let epoch = 0;
let tried = 0;

export function forgetDay(): void {
  epoch++;
  tried = 0;
  localStorage.removeItem(KEY);
  if (day.member || day.weatherAt || day.has) put({ ...NONE, has: false });
}

/** Every five minutes at most, or now when a calendar was just added or taken away. */
export async function refreshDay(now = false): Promise<void> {
  if (!kern.origin || !kern.token || kern.refused || !state.online) return;
  if (day.member && day.member !== kern.member) forgetDay();
  if (!now && Date.now() - tried < EVERY) return;
  tried = Date.now();
  const [token, asOf] = [kern.token, ++epoch];
  try {
    const res = await fetch(kern.origin + "/api/v1/today", { headers: { Authorization: "Bearer " + token, "X-Kern-Channel": "app" }, cache: "no-store", signal: AbortSignal.timeout(12_000) });
    if (token !== kern.token || asOf !== epoch) return;
    if (res.status === 401) {
      tried = 0;
      return turnedDown(token);
    }
    if (!res.ok) return; // an older Gemmy, or a bad moment: keep what's shown
    const { weather, calendar: c } = (await res.json()) as { weather: Weather | null; calendar: { failed?: boolean; calendars?: Calendar[]; events?: Happening[] } | null };
    if (token !== kern.token || asOf !== epoch) return;
    // One that couldn't be read keeps what was last known of it.
    const missed = new Set(c?.calendars?.filter((x) => !x.ok).map((x) => x.id));
    const known = c?.calendars && c.events;
    put({
      member: kern.member,
      ...(weather ? { weather, weatherAt: Date.now() - (weather.age ?? 0) * 1000 } : {}),
      ...(known ? { calendars: c.calendars!, events: [...known, ...day.events.filter((e) => missed.has(e.from))] } : c ? {} : { calendars: [], events: [] }),
      ...(known && (!missed.size || missed.size < c.calendars!.length) ? { eventsAt: Date.now() } : {}),
      has: !!c,
    });
    const { member, weather: w, weatherAt, calendars: all, events: list, eventsAt } = day;
    localStorage.setItem(KEY, JSON.stringify({ member, weather: w, weatherAt, calendars: all, events: list, eventsAt }));
  } catch {
    tried = Date.now() - EVERY + 30_000; // sooner than usual
  }
}
