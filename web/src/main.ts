// Kitchen: offline-first shopping list and pantry.
import { keyFromAddress, markSeen, onAction, show, undoAdd, whenShown } from "./actions";
import { announce, paintReply } from "./chat";
import { forgetDay, onDay } from "./day";
import { onHouse, refreshHouse } from "./house";
import { alertsKeep } from "./alerts";
import { forgetReminders, onReminders } from "./reminders";
import { onTimers } from "./timers";
import { checkStatus, completeSignIn, loadOrigin, kern, replying, loadSignIn, offered, onKernChange, pairFromAddress, pairOffered, signInFromAddress } from "./kern";
import { onKrogerChange, refreshKroger } from "./kroger";
import { onNotice } from "./notice";
import { paint } from "./palette";
import { render, wireAddBox } from "./render";
import { flushScans } from "./scan";
import { askWho, openAislePicker } from "./sheet";
import { state } from "./state";
import { notify } from "./notice";
import { loadNames, onGuessed, onSyncChange, sync } from "./sync";

/** How much bigger than standard the iPhone's Text Size is set; 1 anywhere else. */
function phoneTextScale(): number {
  if (typeof CSS === "undefined" || !CSS.supports("-webkit-touch-callout", "none")) return 1;
  const probe = document.createElement("span");
  probe.style.font = "-apple-system-body"; // 17px at the standard setting
  document.body.append(probe);
  const px = parseFloat(getComputedStyle(probe).fontSize);
  probe.remove();
  return px > 17 ? Math.min(2, px / 17) : 1;
}

/** The phone's own light or dark, followed unless Settings pins one. */
const night = matchMedia("(prefers-color-scheme: dark)");
night.addEventListener("change", () => applySettings());

/** Theme and text size from Settings; the screen stays on only if asked. */
function applySettings(): void {
  const root = document.documentElement;
  const { theme, textSize, keepAwake: awake } = state.settings;
  paint(theme === "system" ? night.matches : theme === "dark");
  if (textSize === "large") root.dataset.text = "large";
  else delete root.dataset.text;
  // Type is in rem, so this grows all of it: the phone's own Text Size, on top of Large.
  const scale = phoneTextScale();
  root.style.fontSize = scale > 1 ? scale * (textSize === "large" ? 125 : 100) + "%" : "";
  if (awake) void keepAwake();
  else void lock?.release().catch(() => {});
}

onAction(() => {
  applySettings();
  render();
});
onNotice(render);
let waiting = false;
let who = { member: kern.member, token: kern.token };
onKernChange(() => {
  // Someone else signed in here: what was the last person's own goes before anything is drawn.
  const was = who;
  who = { member: kern.member, token: kern.token };
  if (who.member !== was.member || (!who.member && who.token !== was.token)) {
    forgetReminders();
    forgetDay();
    void refreshHouse();
  }
  render();
  // What Gemmy just did may be a light, or a line on the list: look, rather than wait for the next round.
  const now = replying();
  if (waiting && !now) (void refreshHouse(), void sync());
  waiting = now;
  void alertsKeep();
  if (!kern.token) void refreshHouse(); // unpaired: forgets the house
}, paintReply, announce);
onHouse(render);
onTimers(render);
onReminders(render);
onDay(render);
onKrogerChange(render);
whenShown((view) => {
  if (view === "home") void refreshHouse();
  if (view === "kern") (void checkStatus(), void loadSignIn());
});
onSyncChange(() => {
  render();
  void refreshKroger(); // Kroger's aisles and prices for the Fred Meyer list, when Kroger is on
  // First time the lists arrive: ask what this phone is called, once.
  if (state.me === null && state.lists.length && !document.querySelector("dialog[open]")) askWho();
});
wireAddBox();
// A new thing's aisle was a guess: say where it went, and let it be changed in a tap.
onGuessed((itemId, name, aisle) => {
  // The row may already have been taken back (Undo) before the server answered.
  const here = state.list && (state.entries[state.list] ?? []).some((e) => !e.checked && e.name.toLowerCase() === name.toLowerCase());
  if (!here) return;
  const listId = state.list!;
  notify(`${name} went in ${aisle}`, () => undoAdd(listId, name), undefined, "Undo", { label: "Change", act: () => openAislePicker({ itemId, name, aisle, aislePos: 0 }) });
});

// Keep the screen on while the list is open in the store.
let lock: WakeLockSentinel | null = null;
async function keepAwake(): Promise<void> {
  if (!state.settings.keepAwake || lock || document.visibilityState !== "visible" || !("wakeLock" in navigator)) return;
  try {
    lock = await navigator.wakeLock.request("screen");
    lock.addEventListener("release", () => (lock = null));
  } catch {
    // not allowed right now; try again next time the app is opened
  }
}

document.addEventListener("visibilitychange", () => {
  if (document.visibilityState !== "visible") return markSeen();
  void keepAwake();
  applySettings(); // the phone's Text Size may have changed meanwhile
  void sync();
  flushScans();
  void refreshHouse();
  void checkStatus();
  void loadSignIn();
});
addEventListener("online", () => (void sync(), flushScans(), void refreshHouse()));
addEventListener("offline", () => {
  state.online = false;
  render();
});
// Often while a list is open (the other person may be adding to it in the store), less elsewhere.
let ticks = 0;
setInterval(() => {
  ticks++;
  if (document.visibilityState === "visible" && (state.view === "list" || ticks % 4 === 0)) void sync();
  if (document.visibilityState === "visible" && state.view === "home" && ticks % 2 === 0) void refreshHouse();
  if (document.visibilityState === "visible" && (state.view === "home" || state.view === "tonight")) render(); // "12 min ago", and when dinner would be done
  if (document.visibilityState === "visible" && ticks % 12 === 0) void checkStatus(); // the kill switch, once a minute
}, 5_000);

// iOS only shows :active styles when something listens for touches.
addEventListener("touchstart", () => {}, { passive: true });

if ("serviceWorker" in navigator) {
  navigator.serviceWorker.register("/sw.js", { updateViaCache: "none" }).catch(() => {});
  // The app is often resumed rather than opened: look for a new build then too, so the next open has it.
  addEventListener("visibilitychange", () => document.visibilityState === "visible" && void navigator.serviceWorker.getRegistration().then((r) => r?.update()).catch(() => {}));
}

// Ask the phone not to throw the saved list away when it is short on space.
void navigator.storage?.persist?.();

/** After Allow in Avrana. Already signed in, there's no sign-in form on screen to say why it didn't work. */
async function finishReturn(): Promise<void> {
  if (await completeSignIn()) notify("Signed in. Avrana is connected.");
  else if (offered.said && kern.token && !kern.refused) {
    notify(offered.said);
    offered.said = "";
  }
}
// An app that was still open when Avrana sent the browser back only sees the address change.
addEventListener("hashchange", () => {
  if (!signInFromAddress()) return;
  show("kern");
  void finishReturn();
});
// Signed in, switched or unpaired in another tab: this one must not go on with, or save back, the old token and chats.
addEventListener("storage", (event) => {
  if (event.key === "k2:kernToken" && event.newValue !== JSON.stringify(kern.token)) location.reload();
});

applySettings();
keyFromAddress();
pairFromAddress();
if (signInFromAddress()) show("kern");
render();
void sync();
flushScans();
void loadNames();
void loadOrigin()
  .then(() => void loadSignIn())
  .then(finishReturn)
  .then(pairOffered)
  .then(() => (void checkStatus(), refreshHouse()));
