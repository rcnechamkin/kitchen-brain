// Kitchen: offline-first shopping list and pantry.
import { keyFromAddress, markSeen, onAction, show, undoAdd, whenShown } from "./actions";
import { announce, paintReply } from "./chat";
import { checkStatus, completeSignIn, loadOrigin, kern, loadSignIn, offered, onKernChange, pairFromAddress, pairOffered, signInFromAddress } from "./kern";
import { onKrogerChange, refreshKroger } from "./kroger";
import { onNotice } from "./notice";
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

/** Theme and text size from Settings; the screen stays on only if asked. */
function applySettings(): void {
  const root = document.documentElement;
  const { theme, textSize, keepAwake: awake } = state.settings;
  if (theme === "system") delete root.dataset.theme;
  else root.dataset.theme = theme;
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
onKernChange(render, paintReply, announce);
onKrogerChange(render);
whenShown((view) => view === "kern" && (void checkStatus(), void loadSignIn()));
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
  if (state.view === "kern") (void checkStatus(), void loadSignIn());
});
addEventListener("online", () => (void sync(), flushScans()));
addEventListener("offline", () => {
  state.online = false;
  render();
});
// Often while a list is open (the other person may be adding to it in the store), less elsewhere.
let ticks = 0;
setInterval(() => {
  ticks++;
  if (document.visibilityState === "visible" && (state.view === "list" || ticks % 4 === 0)) void sync();
  if (document.visibilityState === "visible" && state.view === "kern" && ticks % 12 === 0) void checkStatus(); // the kill switch, once a minute
}, 5_000);

// A hairline under the header once the page has scrolled beneath it.
addEventListener("scroll", () => state.view !== "kern" && document.body.classList.toggle("scrolled", scrollY > 4), { passive: true });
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
  .then(checkStatus);
