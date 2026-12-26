// Timer and reminder alerts on this phone, even with the app closed: the phone's own push service carries them, encrypted.
// sw/sw.ts shows them.
import { kern } from "./kern";

const KEY = "k2:alerts";
/** Which sign-in the server knows this phone's alerts under: signing in again needs them sent again. */
const mark = (): string => kern.token.slice(-8);

export const alertsWork = (): boolean => kern.alerts && "serviceWorker" in navigator && "PushManager" in globalThis && "Notification" in globalThis;
export const alertsOn = (): boolean => !!localStorage.getItem(KEY) && Notification.permission === "granted";

const ask = (method: string, body?: unknown): Promise<Response> =>
  fetch(kern.origin + "/api/v1/push", {
    method,
    headers: { Authorization: "Bearer " + kern.token, "X-Kern-Channel": "app", ...(body ? { "Content-Type": "application/json" } : {}) },
    ...(body ? { body: JSON.stringify(body) } : {}),
    cache: "no-store",
    signal: AbortSignal.timeout(12_000),
  });

export const bytes = (b64: string): Uint8Array<ArrayBuffer> => Uint8Array.from(atob(b64.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));

/** Call from a tap: the phone asks for permission. Resolves to what to say when it can't. */
export async function alertsStart(): Promise<string | null> {
  if ((await Notification.requestPermission()) !== "granted") return "Alerts are blocked. Allow them in your phone's settings.";
  try {
    const got = await ask("GET");
    if (!got.ok) return "Couldn't turn on alerts. Try again.";
    const { key } = (await got.json()) as { key: string };
    const reg = await navigator.serviceWorker.ready;
    const sub = (await reg.pushManager.getSubscription()) ?? (await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: bytes(key) }));
    const { endpoint, keys } = sub.toJSON();
    const res = await ask("POST", { endpoint, p256dh: keys?.p256dh, auth: keys?.auth });
    if (!res.ok) return "Couldn't turn on alerts. Try again.";
    localStorage.setItem(KEY, mark());
    return null;
  } catch {
    return "Couldn't turn on alerts. Try again.";
  }
}

/** Off on this phone first: nothing shows even if the server can't be told. */
export async function alertsStop(tell = true): Promise<void> {
  if (!localStorage.getItem(KEY)) return;
  localStorage.removeItem(KEY);
  try {
    const reg = await navigator.serviceWorker.getRegistration();
    await (await reg?.pushManager.getSubscription())?.unsubscribe();
    if (tell) await ask("DELETE");
  } catch {
    // the server drops the address when its push service says it's gone
  }
}

let kept = "";
/** After signing in again, the same phone keeps its alerts. Tried once per sign-in. */
export async function alertsKeep(): Promise<void> {
  const was = localStorage.getItem(KEY);
  if (!was || !kern.token || kern.refused || was === mark() || kept === mark() || !alertsWork() || Notification.permission !== "granted") return;
  kept = mark();
  await alertsStart();
}
