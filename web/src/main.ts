// Kitchen: offline-first shopping list and pantry.
import { onAction } from "./actions";
import { render, wireAddBox } from "./render";
import { state } from "./state";
import { loadNames, onSyncChange, sync } from "./sync";

onAction(render);
onSyncChange(render);
wireAddBox();

// Keep the screen on while the list is open in the store.
let lock: WakeLockSentinel | null = null;
async function keepAwake(): Promise<void> {
  if (lock || document.visibilityState !== "visible" || !("wakeLock" in navigator)) return;
  try {
    lock = await navigator.wakeLock.request("screen");
    lock.addEventListener("release", () => (lock = null));
  } catch {
    // not allowed right now; try again next time the app is opened
  }
}

document.addEventListener("visibilitychange", () => {
  if (document.visibilityState !== "visible") return;
  void keepAwake();
  void sync();
});
addEventListener("online", () => void sync());
addEventListener("offline", () => {
  state.online = false;
  render();
});
setInterval(() => {
  if (document.visibilityState === "visible") void sync();
}, 20_000);

// A hairline under the header once the page has scrolled beneath it.
addEventListener("scroll", () => document.body.classList.toggle("scrolled", scrollY > 4), { passive: true });
// iOS only shows :active styles when something listens for touches.
addEventListener("touchstart", () => {}, { passive: true });

if ("serviceWorker" in navigator) navigator.serviceWorker.register("/sw.js").catch(() => {});

// Ask the phone not to throw the saved list away when it is short on space.
void navigator.storage?.persist?.();

render();
void sync();
void loadNames();
void keepAwake();
