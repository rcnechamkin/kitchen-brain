// The lights, plugs and TVs, as Gemmy's server reports them (GET/POST {origin}/api/v1/home). No drawing here (board.ts).
// A tap shows at once, is sent as where the device should end up, and goes back if the house says no. What was last seen
// is kept on the phone, so Home opens with something on it, and says how old it is when it can't be checked.
import { forgetDay, refreshDay } from "./day";
import { kern, turnedDown } from "./kern";
import { forgetReminders, refreshReminders } from "./reminders";
import { state } from "./state";
import { forgetTimers, takeTimers, timerEpoch, type OnBoard } from "./timers";

export type Act = "on" | "off" | "brightness" | "play" | "pause" | "volume";

export interface Device {
  id: string;
  name: string;
  room?: string | null;
  kind: string;
  state: string;
  reachable: boolean;
  /** null = the house doesn't know. */
  on: boolean | null;
  can: Act[];
  brightness?: number;
  volume?: number;
  playing?: { title: string; position?: number | null; duration?: number | null; at?: string | null };
}

interface Seen {
  devices: Device[];
  control: boolean;
  at: number;
}

const KEY = "k2:kernHome";
const NONE: Seen = { devices: [], control: false, at: 0 };

function saved(): Seen {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? "null") as Seen | null;
    return raw && Array.isArray(raw.devices) ? raw : { ...NONE };
  } catch {
    return { ...NONE };
  }
}

export const house = {
  ...saved(),
  /** "none" = this Gemmy has no house to show; "down" = it couldn't be reached just now. */
  status: "asking" as "asking" | "ok" | "down" | "none",
  /** Taps on their way. */
  trying: new Set<string>(),
  /** The last tap on these didn't take, and what to say about it. */
  failed: new Map<string, string>(),
  rev: 0,
};

let redraw: () => void = () => {};
export function onHouse(fn: () => void): void {
  redraw = fn;
}
function changed(): void {
  house.rev++;
  redraw();
}

/** How long a tile says a tap didn't take, before it goes back to what the house reports. */
const SAY_MS = 12_000;

/** A device can report its old state for a moment after a tap that worked: until then, what was asked for stands. */
export const SETTLE_MS = 2_500;
const held = new Map<string, { until: number; patch: Partial<Device> }>();
const turn = new Map<string, number>();

function settled(d: Device): Device {
  const h = held.get(d.id);
  if (!h) return d;
  if (Date.now() < h.until && d.reachable) return { ...d, ...h.patch };
  held.delete(d.id);
  return d;
}

const headers = (json = false): Record<string, string> => ({
  Authorization: "Bearer " + kern.token,
  "X-Kern-Channel": "app",
  ...(json ? { "Content-Type": "application/json" } : {}),
});

const ready = (): boolean => !!kern.origin && !!kern.token && !kern.refused && state.online;

/** Someone else's phone now, or nobody's: nothing of the house stays on it. */
export function forgetHouse(): void {
  forgetTimers();
  forgetReminders();
  forgetDay();
  if (!house.devices.length && !house.at) return;
  Object.assign(house, { ...NONE, status: "asking" });
  house.failed.clear();
  held.clear();
  localStorage.removeItem(KEY);
  changed();
}

let asking = false;
export async function refreshHouse(): Promise<void> {
  if (!kern.token) return forgetHouse();
  if (!ready() || asking) return;
  void refreshReminders();
  void refreshDay();
  asking = true;
  const token = kern.token;
  const asOf = timerEpoch();
  const was = JSON.stringify([house.devices, house.control, house.status]);
  try {
    const res = await fetch(kern.origin + "/api/v1/home", { headers: headers(), cache: "no-store", signal: AbortSignal.timeout(10_000) });
    if (token !== kern.token) return;
    if (res.status === 401) return turnedDown(token);
    if (res.status === 404) house.status = "none";
    else if (!res.ok) house.status = "down";
    else {
      const body = (await res.json()) as { connected?: boolean; control?: boolean; devices?: Device[]; timers?: OnBoard };
      takeTimers(body.timers, asOf);
      house.status = body.connected ? "ok" : "none";
      house.control = body.control === true;
      house.at = Date.now();
      house.devices = (body.devices ?? []).map((d) => (house.trying.has(d.id) ? (house.devices.find((x) => x.id === d.id) ?? d) : settled(d)));
      localStorage.setItem(KEY, JSON.stringify({ devices: house.devices, control: house.control, at: house.at }));
    }
  } catch {
    house.status = "down";
  } finally {
    asking = false;
    if (was !== JSON.stringify([house.devices, house.control, house.status])) changed();
  }
}

/** What a tap makes of a device, before the house has answered. */
export function after(d: Device, act: Act, value = 0): Partial<Device> {
  if (act === "off") return { on: false, state: "off" };
  if (act === "brightness") return { on: true, state: "on", brightness: value };
  if (act === "volume") return { volume: value };
  if (act === "play") return { on: true, state: "playing" };
  if (act === "pause") return { on: true, state: "paused" };
  return { on: true, state: d.kind === "media_player" ? "idle" : "on" };
}

/** Change one device. Resolves to whether it took. */
export async function tap(id: string, act: Act, value = 0): Promise<boolean> {
  const d = house.devices.find((x) => x.id === id);
  if (!d || !ready() || !house.control) return false;
  const mine = (turn.get(id) ?? 0) + 1;
  turn.set(id, mine);
  const latest = (): boolean => turn.get(id) === mine;
  const put = (next: Partial<Device>): void => void (house.devices = house.devices.map((x) => (x.id === id ? { ...x, ...next } : x)));
  const before = { ...d };
  const patch = after(d, act, value);
  held.delete(id);
  house.failed.delete(id);
  house.trying.add(id);
  put(patch);
  changed();
  const token = kern.token;
  let why = "Didn't respond";
  let ok = false;
  try {
    const res = await fetch(kern.origin + "/api/v1/home", { method: "POST", headers: headers(true), body: JSON.stringify({ id, action: act, value }), cache: "no-store", signal: AbortSignal.timeout(12_000) });
    const body = (await res.json().catch(() => ({}))) as { device?: Device | null; code?: string };
    ok = res.ok;
    if (res.status === 401) turnedDown(token);
    if (body.code === "unsure") why = "No answer. It may have changed";
    if (body.code === "home_down") why = "Can't reach home";
    if (body.code === "kill_switch" || body.code === "control_off") why = "Gemmy is switched off";
    if (ok && latest()) {
      held.set(id, { until: Date.now() + SETTLE_MS, patch });
      if (body.device) put(settled(body.device));
    }
  } catch {
    why = "No answer. It may have changed";
  }
  if (latest()) {
    house.trying.delete(id);
    if (!ok) {
      put(before);
      house.failed.set(id, why);
      setTimeout(() => latest() && house.failed.delete(id) && changed(), SAY_MS);
    }
    changed();
    setTimeout(() => void refreshHouse(), ok ? SETTLE_MS + 200 : 1_000);
  }
  return ok;
}

export const isLight = (d: Device): boolean => d.kind === "light" || (d.kind !== "media_player" && /\b(light|lamp)s?\b/i.test(d.name));
export const lit = (): Device[] => house.devices.filter((d) => isLight(d) && d.on);

/** Every light that's on, off. Returns how to put them back as they were. */
export function allOff(): () => void {
  const were = lit().map((d) => ({ id: d.id, bright: d.can.includes("brightness") ? d.brightness : undefined }));
  for (const w of were) void tap(w.id, "off");
  return () => were.forEach((w) => void tap(w.id, w.bright ? "brightness" : "on", w.bright ?? 0));
}

/** Whole minutes left in what's playing, or null when nobody knows. */
export function minutesLeft(d: Device, now = Date.now()): number | null {
  const p = d.playing;
  if (!p?.duration || typeof p.position !== "number") return null;
  const since = d.state === "playing" && p.at ? Math.max(0, (now - Date.parse(p.at)) / 1000) : 0;
  return Math.max(0, Math.round((p.duration - p.position - since) / 60));
}
