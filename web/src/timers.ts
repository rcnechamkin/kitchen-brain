// The timers on the speaker, as Gemmy's server reports them with the house. Started by voice or here, they're the same
// ones: the speaker keeps them and rings them. This only counts along. No drawing here (board.ts).
import { kern, turnedDown } from "./kern";
import { state } from "./state";

export interface Timer {
  id: string;
  name: string | null;
  status: "active" | "paused" | "finished";
  /** Seconds it was set for. */
  setFor: number;
  total: number;
  left: number;
  endedAt: string | null;
}
/** What the server sends: null when no speaker keeps timers. */
export type OnBoard = { ready: boolean; items: Timer[] } | null;

export const timers = {
  /** A speaker here keeps timers. */
  has: false,
  /** ...and it's connected, so it would ring. */
  ready: false,
  items: [] as (Timer & { /** By this phone's clock. */ ends: number })[],
  rev: 0,
};

let redraw: () => void = () => {};
export function onTimers(fn: () => void): void {
  redraw = fn;
}
function changed(): void {
  timers.rev++;
  redraw();
}

/** A finished one is shown this long, or until it's put away. */
export const DONE_MS = 3 * 60_000;
const putAway = new Set<string>();

/** Goes up with every change made here: what was read before the change is old news. */
let epoch = 0;
export const timerEpoch = (): number => epoch;

export function takeTimers(seen: OnBoard | undefined, asOf = epoch, now = Date.now()): void {
  if (seen === undefined || asOf !== epoch) return;
  const was = JSON.stringify([timers.has, timers.ready, timers.items]);
  timers.has = seen !== null;
  timers.ready = seen?.ready === true;
  timers.items = (seen?.items ?? []).map((t) => {
    const ends = now + t.left * 1000;
    const had = timers.items.find((x) => x.id === t.id);
    // The trip here takes a moment: don't let the count jump back and forth over it.
    return { ...t, ends: had && had.status === t.status && Math.abs(had.ends - ends) < 2_000 ? had.ends : ends, left: t.status === "active" ? 0 : t.left };
  });
  if (was !== JSON.stringify([timers.has, timers.ready, timers.items])) changed();
}

export function forgetTimers(): void {
  epoch++;
  if (!timers.has && !timers.items.length) return;
  Object.assign(timers, { has: false, ready: false, items: [] });
  changed();
}

export type Counting = (typeof timers.items)[number];

export const leftOf = (t: Counting, now = Date.now()): number =>
  t.status === "active" ? Math.max(0, Math.ceil((t.ends - now) / 1000)) : t.status === "paused" ? t.left : 0;

/** Running out here counts as done, a moment before the server says so. */
export const isDone = (t: Counting, now = Date.now()): boolean => t.status === "finished" || (t.status === "active" && t.ends <= now);

/** What to show, soonest first: the ones that just went off, then the running ones, then the paused. */
export function shownTimers(now = Date.now()): Counting[] {
  const rank = (t: Counting): number => (isDone(t, now) ? 0 : t.status === "active" ? 1 : 2);
  return timers.items
    .filter((t) => !putAway.has(t.id) && (t.status !== "finished" || now - Date.parse(t.endedAt ?? "") < DONE_MS))
    .sort((a, b) => rank(a) - rank(b) || leftOf(a, now) - leftOf(b, now) || a.id.localeCompare(b.id));
}

export function dismiss(id: string): void {
  putAway.add(id);
  changed();
}

/** 65 -> "1:05", 3900 -> "1:05:00". */
export function clockface(secs: number): string {
  const two = (n: number): string => String(n).padStart(2, "0");
  const [h, m, s] = [Math.floor(secs / 3600), Math.floor((secs % 3600) / 60), secs % 60];
  return h ? `${h}:${two(m)}:${two(s)}` : `${m}:${two(s)}`;
}

/** "Pasta", or what it was set for: "10 min". */
export function nameOf(t: Pick<Timer, "name" | "setFor">): string {
  if (t.name) return t.name.charAt(0).toUpperCase() + t.name.slice(1);
  const [h, m, s] = [Math.floor(t.setFor / 3600), Math.floor((t.setFor % 3600) / 60), t.setFor % 60];
  return [h && `${h} hr`, m && `${m} min`, s && `${s} sec`].filter(Boolean).join(" ");
}

/** What a person types for a length: "12" (minutes), "1.5", "1:30". Seconds, or null. */
export function typedLength(text: string): number | null {
  const t = text.trim().replace(/\s*(m|min|mins|minutes?)$/i, "");
  const clock = /^(\d{1,4}):([0-5]\d)$/.exec(t);
  const secs = clock ? Number(clock[1]) * 60 + Number(clock[2]) : /^\d{1,4}([.,]\d+)?$/.test(t) ? Math.round(Number(t.replace(",", ".")) * 60) : 0;
  return secs >= 1 && secs <= 24 * 3600 ? secs : null;
}

export type TimerChange = { action: "start"; seconds: number; name?: string } | { action: "add"; id: string; seconds: number } | { action: "pause" | "resume" | "cancel"; id: string };

/** Send one change. Resolves to null when it took, else what to say. */
export async function changeTimer(c: TimerChange): Promise<string | null> {
  if (!kern.origin || !kern.token || kern.refused) return "Sign in to Gemmy first.";
  if (!state.online) return "You're offline, so the speaker can't hear about it.";
  const token = kern.token;
  epoch++;
  try {
    const res = await fetch(kern.origin + "/api/v1/timers", {
      method: "POST",
      headers: { Authorization: "Bearer " + token, "X-Kern-Channel": "app", "Content-Type": "application/json" },
      body: JSON.stringify(c),
      cache: "no-store",
      signal: AbortSignal.timeout(12_000),
    });
    const body = (await res.json().catch(() => ({}))) as { timers?: OnBoard; code?: string };
    if (token !== kern.token) return null;
    epoch++;
    if (res.ok) {
      takeTimers(body.timers ?? undefined);
      return null;
    }
    if (res.status === 401) turnedDown(token);
    if (body.code === "speaker_away") return "The speaker isn't connected, so it couldn't ring.";
    if (body.code === "home_down") return "Can't reach home right now.";
    if (body.code === "kill_switch" || body.code === "control_off") return "Gemmy is switched off right now.";
    if (body.code === "unsure") return "No answer. Check your timers before trying again.";
    return "That didn't work. Try again.";
  } catch {
    epoch++;
    return "No answer. Check your timers before trying again.";
  }
}
