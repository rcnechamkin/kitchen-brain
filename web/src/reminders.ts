// Reminders, as Gemmy's server keeps them ("remind me to call the vet tomorrow at 9"). It tells this person's phones when
// one is due; here they stay on Home until ticked off. No drawing here (board.ts).
import { kern, turnedDown } from "./kern";
import { state } from "./state";
import { sameDay } from "./words";

export interface Reminder {
  id: string;
  text: string;
  at: string;
}

export const reminders = { items: [] as Reminder[] };

/** What a redraw would show: which there are, and which of them have come due. */
export const remindersLook = (now = Date.now()): string => reminders.items.map((r) => `${r.id}${isDue(r, now) ? "!" : ""}`).join();

let redraw: () => void = () => {};
export function onReminders(fn: () => void): void {
  redraw = fn;
}

function put(items: Reminder[]): void {
  reminders.items = items;
  redraw(); // also when they're the same: one may have come due since. Drawing checks what changed (render.ts).
}

export const forgetReminders = (): void => put([]);

const ask = (method: string, path = "", body?: unknown): Promise<Response> =>
  fetch(kern.origin + "/api/v1/reminders" + path, {
    method,
    headers: { Authorization: "Bearer " + kern.token, "X-Kern-Channel": "app", ...(body ? { "Content-Type": "application/json" } : {}) },
    ...(body ? { body: JSON.stringify(body) } : {}),
    cache: "no-store",
    signal: AbortSignal.timeout(10_000),
  });

/** Goes up with every change made here: what was read before the change is old news. */
let epoch = 0;

export async function refreshReminders(): Promise<void> {
  if (!kern.origin || !kern.token || kern.refused || !state.online) return;
  const [token, asOf] = [kern.token, epoch];
  try {
    const res = await ask("GET");
    if (res.status === 401) return turnedDown(token);
    if (!res.ok) return; // an older Gemmy, or a bad moment: keep what's shown
    const { items } = (await res.json()) as { items?: Reminder[] };
    if (token === kern.token && asOf === epoch) put(items ?? []);
  } catch {
    // keep what's shown
  }
}

/** Tick one off. Resolves to whether it took. */
export async function finishReminder(r: Reminder): Promise<boolean> {
  epoch++;
  put(reminders.items.filter((x) => x.id !== r.id));
  const ok = await ask("DELETE", "/" + encodeURIComponent(r.id)).then((res) => res.ok, () => false);
  if (!ok) await refreshReminders();
  return ok;
}

export async function restoreReminder(r: Reminder): Promise<boolean> {
  epoch++;
  const ok = await ask("POST", "", { text: r.text, at: r.at }).then((res) => res.ok, () => false);
  await refreshReminders();
  return ok;
}

export const isDue = (r: Reminder, now = Date.now()): boolean => Date.parse(r.at) <= now;

/** "Today, 5 PM", "Tomorrow, 9 AM", "Monday, 9 AM", "Jan 14, 9 AM". */
export function dueWords(at: string, now = Date.now()): string {
  const d = new Date(at);
  const time = d.toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" }).replace(":00", "").replace(/\s/g, " ");
  const days = (n: number): number => new Date(now).setDate(new Date(now).getDate() + n);
  const day = sameDay(+d, now) ? "Today" : sameDay(+d, days(1)) ? "Tomorrow" : sameDay(+d, days(-1)) ? "Yesterday"
    : +d > now && +d < days(6) ? d.toLocaleDateString("en", { weekday: "long" }) : d.toLocaleDateString("en", { month: "short", day: "numeric" });
  return `${day}, ${time}`;
}
