// Home: the whole house on one screen. Everything keeps its place; only the top spot changes with what's going on.
// The page is one node that updates itself, so a light being dragged, or fading on, is never rebuilt under the finger.
import { mainStore, show } from "./actions";
import { button, el, icon, type IconName } from "./dom";
import { kern } from "./kern";
import { allOff, house, isLight, lit, minutesLeft, refreshHouse, tap, type Device } from "./house";
import { box } from "./chat";
import { askGemmy } from "./composer";
import { speak } from "./live";
import { notify } from "./notice";
import { pairingForm } from "./pair-form";
import { dueWords, finishReminder, isDue, reminders, restoreReminder, type Reminder } from "./reminders";
import { alertSwitch, close as closeSheet, field, open as openSheet } from "./sheet";
import { shownLists, state } from "./state";

import { alsoHere } from "./stores";
import { changeTimer, clockface, dismiss, isDone, leftOf, nameOf, shownTimers, timers, typedLength, type Counting, type TimerChange } from "./timers";
import { openAddRecipe, openRecipe, pick, tonightNow } from "./tonight";

const clock = (at: number): string => new Date(at).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" }).replace(/ [AP]M$/, "");

const iconFor = (d: Device): IconName =>
  d.kind === "media_player" ? (/\b(speaker|echo|alexa|puck)\b/i.test(d.name) ? "speaker" : "tv")
  : /shel(f|ves)/i.test(d.name) ? "shelf"
  : /\blamps?\b/i.test(d.name) ? "lamp"
  : isLight(d) ? "bulb"
  : d.kind === "fan" ? "fan" : "plug";

/** The few words under a device's name. */
export function says(d: Device): string {
  const why = house.failed.get(d.id);
  if (why) return why;
  if (!d.reachable) return "Not responding";
  if (d.on === null) return "Not sure";
  if (!d.on) return "Off";
  if (d.kind === "media_player") {
    if (d.state === "playing") return d.playing ? `Playing ${d.playing.title}` : "Playing";
    if (d.state === "paused") return d.playing ? `${d.playing.title}, paused` : "Paused";
    return "On";
  }
  return d.brightness && d.can.includes("brightness") ? d.brightness + "%" : "On";
}

/** "Office Closet Light" in the Office is "Closet Light": the room only says it twice. */
export function shortName(d: Device): string {
  const room = d.room ? d.room.toLowerCase() + " " : "";
  const rest = room && d.name.toLowerCase().startsWith(room) ? d.name.slice(room.length) : "";
  return rest.length > 2 ? rest.charAt(0).toUpperCase() + rest.slice(1) : d.name;
}

/** What a tap on the tile does. */
function press(d: Device): void {
  if (!d.reachable) return void refreshHouse();
  if (!state.online || house.status === "down") return notify("Can't reach home.");
  if (!house.control) return notify("Gemmy's home controls are off.");
  if (d.kind === "media_player" && d.on) {
    if (d.state === "playing" && d.can.includes("pause")) return void tap(d.id, "pause");
    if (d.state === "paused" && d.can.includes("play")) return void tap(d.id, "play");
    return openDevice(d.id);
  }
  void tap(d.id, d.on ? "off" : "on");
}

// ---- one device up close --------------------------------------------------------------------

function openDevice(id: string): void {
  const d = house.devices.find((x) => x.id === id);
  if (!d) return;
  const again = (): void => openDevice(id);
  const act = (label: string, go: () => Promise<unknown>, cls = "wide"): HTMLButtonElement =>
    button(cls, () => void go().then((ok) => (ok ? again() : (again(), notify(`${d.name}: ${says(house.devices.find((x) => x.id === id) ?? d).toLowerCase()}`)))), label);
  const slide = (label: string, now: number, unit: "brightness" | "volume"): Node[] => {
    const big = el("p", { className: "howmuch", ariaHidden: "true" }, unit === "brightness" && !d.on ? "Off" : now + "%");
    const range = el("input", { type: "range", min: unit === "brightness" ? "1" : "0", max: "100", step: "1", value: String(now), ariaLabel: `${d.name} ${label}`, className: unit });
    const fill = (): void => range.style.setProperty("--at", range.value + "%");
    fill();
    range.oninput = () => ((big.textContent = range.value + "%"), fill());
    range.onchange = () => void tap(id, unit, Number(range.value)).then((ok) => ok || again());
    return [big, range];
  };
  const body: Node[] = [];
  if (d.can.includes("brightness")) {
    body.push(...slide("brightness", d.on ? (d.brightness ?? 100) : (d.brightness ?? 1), "brightness"));
    body.push(el("div", { className: "four" }, ...[20, 60, 100].map((v) => act(v + "%", () => tap(id, "brightness", v))), act("Off", () => tap(id, "off"))));
  } else if (d.kind === "media_player") {
    body.push(el("p", { className: "review" }, says(d)));
    if (typeof d.volume === "number" && d.can.includes("volume")) body.push(el("h4", {}, "Volume"), ...slide("volume", d.volume, "volume"));
    body.push(d.on ? act("Turn off", () => tap(id, "off")) : act("Turn on", () => tap(id, "on"), "wide accent"));
  }
  openSheet(d.name, ...body);
}

// ---- a tile ------------------------------------------------------------------------------------

interface Tile {
  node: HTMLElement;
  update: (d: Device) => void;
}
const tiles = new Map<string, Tile>();
/** The light under a finger that's sliding it. */
let sliding = "";
export const holding = (): boolean => !!sliding;

function makeTile(first: Device): Tile {
  let d = first;
  const name = el("span", { className: "nm" });
  const now = el("span", { className: "st" });
  const pic = el("span", { className: "pic" });
  const hit = button("hit", () => press(d), pic);
  hit.append(el("span", { className: "g" }, name, now));
  const level = el("i");
  const bar = el("span", { className: "level", ariaHidden: "true" }, level);
  const more = button("tmore", () => openDevice(d.id), icon("more"));
  const node = el("div", { className: "tile" }, hit, bar, more);
  let drawnIcon = "";

  const paint = (): void => {
    const bad = house.failed.has(d.id) || !d.reachable;
    const dims = d.can.includes("brightness");
    node.className = ["tile", d.on && !bad && d.kind !== "media_player" ? "on" : "", bad ? "bad" : "", dims ? "dims" : "", house.trying.has(d.id) ? "trying" : ""].filter(Boolean).join(" ");
    const wants = bad ? "warn" : iconFor(d);
    if (wants !== drawnIcon) pic.replaceChildren(...icon((drawnIcon = wants)).childNodes);
    name.textContent = shortName(d);
    if (house.failed.has(d.id) && now.textContent !== says(d)) speak(`${d.name}: ${says(d)}`);
    now.textContent = says(d);
    level.style.transform = `scaleX(${d.on ? (d.brightness ?? 100) / 100 : 0})`;
    bar.hidden = !dims || bad;
    more.hidden = !(dims || d.kind === "media_player") || !d.reachable;
    more.ariaLabel = `More for ${d.name}`;
    const plays = d.kind === "media_player" && d.on;
    hit.ariaPressed = plays ? null : String(!!d.on);
    hit.ariaLabel = `${d.name}, ${says(d)}` + (plays && d.state === "playing" ? ". Tap to pause" : plays && d.state === "paused" ? ". Tap to play" : bad ? ". Tap to try again" : "");
  };

  // Slide along a light to dim it. Up and down still scrolls the page.
  let swallow = false;
  hit.addEventListener("click", (event) => {
    if (!swallow) return;
    swallow = false;
    event.stopImmediatePropagation();
  }, true);
  hit.addEventListener("pointerdown", (down) => {
    swallow = false;
    if (down.button !== 0 || !d.can.includes("brightness") || !d.reachable || !house.control || house.status === "down" || !state.online) return;
    const start = d.on ? (d.brightness ?? 100) : 0;
    const width = node.getBoundingClientRect().width;
    let at = start;
    const move = (e: PointerEvent): void => {
      if (e.pointerId !== down.pointerId) return;
      const dx = e.clientX - down.clientX;
      if (!sliding) {
        if (Math.abs(dx) < 10 || Math.abs(dx) < Math.abs(e.clientY - down.clientY)) return;
        sliding = d.id;
        hit.setPointerCapture(e.pointerId);
        node.classList.add("sliding", "on");
      }
      at = Math.round(Math.min(100, Math.max(1, start + (dx / width) * 100)));
      now.textContent = at + "%";
      level.style.transform = `scaleX(${at / 100})`;
    };
    const end = (e: PointerEvent): void => {
      if (e.pointerId !== down.pointerId) return;
      hit.removeEventListener("pointermove", move);
      hit.removeEventListener("pointerup", end);
      hit.removeEventListener("pointercancel", end);
      if (sliding !== d.id) return;
      sliding = "";
      swallow = e.type === "pointerup";
      if (e.type === "pointerup" && at !== start) void tap(d.id, "brightness", at);
      else updateBoard();
      paint();
    };
    hit.addEventListener("pointermove", move);
    hit.addEventListener("pointerup", end);
    hit.addEventListener("pointercancel", end);
  });

  paint();
  return { node, update: (next) => ((d = next), sliding !== d.id && paint()) };
}

const tileFor = (d: Device): HTMLElement => {
  let t = tiles.get(d.id);
  if (!t) tiles.set(d.id, (t = makeTile(d)));
  t.update(d);
  return t.node;
};

/** Put these children in, moving nothing that's already in place. */
function fill(into: HTMLElement, kids: Node[]): void {
  kids.forEach((k, i) => into.childNodes[i] !== k && into.insertBefore(k, into.childNodes[i] ?? null));
  while (into.childNodes.length > kids.length) into.lastChild!.remove();
}

// ---- timers ------------------------------------------------------------------------------------

/** Send a change, and say so if it didn't take. */
async function send(c: TimerChange): Promise<boolean> {
  const why = await changeTimer(c);
  if (why) notify(why);
  return !why;
}

function cancel(t: Counting): void {
  const left = leftOf(t);
  void send({ action: "cancel", id: t.id }).then((ok) => ok && notify("Timer cancelled", () => void send({ action: "start", seconds: Math.max(1, left), ...(t.name ? { name: t.name } : {}) })));
}

interface Clock {
  node: HTMLElement;
  update: (t: Counting) => void;
  tick: () => void;
}
const clocks = new Map<string, Clock>();

function makeClock(first: Counting): Clock {
  let t = first;
  const name = el("p", { className: "st" });
  const time = el("p", { className: "time" });
  const acts = el("div", { className: "acts" });
  const node = el("div", { className: "clock", role: "group" }, name, time, acts);
  let drawn = "";
  const tick = (): void => {
    const done = isDone(t);
    const kind = done ? "done" : t.status;
    if (kind !== drawn) {
      if (drawn && done) speak(`${nameOf(t)}: time's up`);
      const on = acts.contains(document.activeElement);
      drawn = kind;
      node.className = `clock ${kind}`;
      acts.replaceChildren(
        ...(done
          ? [button("", () => dismiss(t.id), "OK"), button("", () => void send({ action: "start", seconds: 60, ...(t.name ? { name: t.name } : {}) }).then((ok) => ok && dismiss(t.id)), "+1 min")]
          : [
              t.status === "paused" ? button("", () => void send({ action: "resume", id: t.id }), "Resume") : button("", () => void send({ action: "pause", id: t.id }), "Pause"),
              button("", () => void send({ action: "add", id: t.id, seconds: 60 }), "+1 min"),
              button("", () => cancel(t), "Cancel"),
            ]),
      );
      if (on) acts.querySelector("button")?.focus();
    }
    const left = leftOf(t);
    time.textContent = done ? "Time's up" : clockface(left);
    name.textContent = done ? `${nameOf(t)}. Say "stop" to the speaker.` : nameOf(t) + (t.status === "paused" ? ", paused" : "");
    node.style.setProperty("--gone", `${t.total && !done ? (1 - left / t.total) * 100 : 0}%`);
    node.ariaLabel = `${nameOf(t)} timer`;
  };
  tick();
  return { node, tick, update: (next) => ((t = next), tick()) };
}

/** Counts along once a second, and only while there's something to count and someone to see it. */
let beat = 0;
function count(): void {
  const on = shownTimers();
  if (!root.isConnected || !on.length) {
    clearInterval(beat);
    beat = 0;
    return;
  }
  if (document.visibilityState !== "visible") return;
  // One just ran out, or a finished one is old enough to go: redraw. Otherwise only the numbers move.
  const look = JSON.stringify(on.map((t) => [t.id, isDone(t)]));
  if (look !== clockLook) updateBoard();
  else for (const t of on) clocks.get(t.id)?.tick();
}
let clockLook = "";

function openTimer(): void {
  const about = el("input", { type: "text", placeholder: "Optional", maxLength: 40, autocapitalize: "none", enterKeyHint: "done" });
  const other = el("input", { type: "text", inputMode: "decimal", placeholder: "Other, in minutes", ariaLabel: "Other, in minutes", maxLength: 8, enterKeyHint: "go" });
  let busy = false;
  const start = (seconds: number): void => {
    if (busy) return;
    busy = true;
    void send({ action: "start", seconds, ...(about.value.trim() ? { name: about.value.trim() } : {}) }).then((ok) => ((busy = false), ok && closeSheet()));
  };
  const typed = (): void => {
    const secs = typedLength(other.value);
    if (secs) return start(secs);
    notify("Type the minutes, like 12 or 1.5.");
    other.focus();
  };
  other.onkeydown = (event) => event.key === "Enter" && (event.preventDefault(), typed());
  openSheet(
    "Set a timer",
    ...(timers.ready ? [] : [el("p", { className: "review" }, "The speaker's offline, so it couldn't ring.")]),
    field("What for", about),
    el("div", { className: "four minutes" }, ...[1, 3, 5, 10, 15, 20, 30, 45].map((m) => Object.assign(button("wide", () => start(m * 60), `${m} min`), { disabled: !timers.ready }))),
    el("div", { className: "newaisle" }, other, Object.assign(button("link", typed, "Start"), { disabled: !timers.ready })),
    ...alertSwitch("Alert this phone too"),
  );
}

// ---- reminders ---------------------------------------------------------------------------------

function takeAway(r: Reminder): void {
  const words = isDue(r) ? "Reminder done" : "Reminder deleted";
  void finishReminder(r).then((ok) => notify(ok ? words : "That didn't save. Try again.", ok ? () => void restoreReminder(r).then((back) => back || notify("Couldn't put that back.")) : undefined));
}

/** The ones whose time has come, until they're ticked off. */
function dueCards(): Node[] {
  return reminders.items.filter((r) => isDue(r)).map((r) =>
    el("div", { className: "card due" }, el("div", { className: "cardtop" }, el("div", { className: "g" }, el("p", { className: "big" }, r.text), el("p", { className: "st" }, dueWords(r.at))), button("pill accent", () => takeAway(r), "Done", `Done: ${r.text}`))),
  );
}

function openReminders(): void {
  const list = el("ul", { className: "rows" }, ...reminders.items.map((r) => {
    const li = el("li", { className: "row two" }, el("span", { className: "rl" }, r.text, el("small", {}, dueWords(r.at))),
      button("do", () => (takeAway(r), li.remove(), list.childElementCount || closeSheet()), isDue(r) ? "Done" : "Delete", `${isDue(r) ? "Done" : "Delete"}: ${r.text}`));
    return li;
  }));
  openSheet(
    "Reminders",
    ...(reminders.items.length ? [list] : [el("p", { className: "review" }, "Nothing coming up.")]),
    ...alertSwitch("Timer and reminder alerts"),
    button("wide accent", () => {
      closeSheet();
      // The sheet has to be gone before the box behind it can take the keyboard.
      setTimeout(() => (askGemmy(), box.fill("Remind me to ")), 220);
    }, "New reminder"),
  );
}

// ---- the page ------------------------------------------------------------------------------------

const old = el("div", { className: "strip", role: "status", hidden: true });
const due = el("div", { className: "dues" });
const running = el("div", { className: "clocks" });
const spot = el("div", { className: "now" });
const top = el("div", { className: "spot" }, due, running, spot);
const group = (title: string): { node: HTMLElement; tiles: HTMLElement; end: HTMLElement } => {
  const end = el("span", {});
  const grid = el("div", { className: "tiles" });
  return { node: el("section", { hidden: true }, el("h2", {}, el("span", { className: "g" }, title), end), grid), tiles: grid, end };
};
const around = group("House");
const kitchen = group("Kitchen");
const soon = group("Reminders and timers");
soon.node.classList.add("soon");
soon.tiles.className = "ledger";
kitchen.node.classList.add("kitchen");
kitchen.tiles.className = "ledger";
kitchen.node.hidden = false;
const off = button("link", () => {
  const n = lit().length;
  const back = allOff();
  notify(n === 1 ? "Light off" : `${n} lights off`, back);
}, "Turn all off");
const root = el("div", { className: "board" }, old, top, around.node, soon.node, kitchen.node);

/** A line of the kitchen: what it is on the left, how it stands on the right. */
function place(name: string, words: string, go: () => void): HTMLElement {
  const b = button("entry", go, el("span", { className: "nm" }, name), `${name}, ${words}`);
  b.append(el("span", { className: "st" }, words));
  return b;
}

/** The next reminder by name, and a timer to set. */
function soonRows(): HTMLElement[] {
  const next = reminders.items.filter((x) => !isDue(x));
  const [r] = next;
  return [
    r ? place(r.text, dueWords(r.at) + (next.length > 1 ? `, and ${next.length - 1} more` : ""), openReminders) : place("Reminders", "None", openReminders),
    ...(timers.has ? [place("Timer", timers.ready ? "Set one" : "Speaker's offline", openTimer)] : []),
  ];
}

function kitchenTiles(): Node[] {
  const main = mainStore() && shownLists().some((l) => l.id === mainStore()!.id) ? mainStore()! : shownLists()[0];
  const open = main ? (state.entries[main.id] ?? []).filter((e) => !e.checked).length + alsoHere(state.entries, state.lists, main.id).length : 0;
  const { pick: picked, canMake } = tonightNow();
  const ready = canMake.filter((r) => r.status === "ready").length;
  const count = (s: string): number => state.pantry.filter((p) => p.state === s).length;
  const short = [count("LOW") && `${count("LOW")} low`, count("OUT") && `${count("OUT")} out`].filter(Boolean).join(", ");
  return [
    ...(main ? [place(main.name, open ? `${open} to buy` : "Nothing to buy", () => show("list", main.id))] : []),
    place("Tonight", picked ? picked.name : ready ? `${ready} ready to make` : "Nothing picked", () => show("tonight")),
    place("Pantry", short || "Nothing low", () => show("pantry")),
  ];
}

/** The top spot: what's playing, else what's for dinner. */
function spotCard(): Node[] {
  if (kern.origin && (!kern.token || kern.refused)) {
    return [el("div", { className: "card" }, el("p", { className: "big" }, "Sign in for the lights and Gemmy."), pairingForm())];
  }
  const tv = house.status !== "none" && kern.token ? (house.devices.find((d) => d.playing && d.state === "playing") ?? house.devices.find((d) => d.playing && d.state === "paused")) : undefined;
  if (tv) {
    const on = tv.state === "playing";
    const left = minutesLeft(tv);
    const p = tv.playing!;
    const go = button("round", () => press(tv), icon(on ? "pause" : "play"), on ? `Pause ${p.title}` : `Play ${p.title}`);
    const words = [el("p", { className: "big" }, p.title), el("p", { className: "st" }, [tv.name, !on ? "paused" : left ? `${left} min left` : left === 0 ? "almost done" : "playing"].join(", "))];
    const how = p.duration && left !== null ? [el("progress", { max: 1, value: Math.min(1, 1 - (left * 60) / p.duration), ariaLabel: "How far along" })] : [];
    return [el("div", { className: "card" }, el("div", { className: "cardtop" }, el("div", { className: "g" }, ...words), go), ...how)];
  }
  if (shownTimers().length) return []; // the timers are what's going on
  const { pick: picked, canMake } = tonightNow();
  if (picked) {
    return [
      el("div", { className: "card" }, el("p", { className: "st" }, "Tonight"), el("p", { className: "big" }, picked.name),
        el("div", { className: "acts" }, button("pill accent", () => openRecipe(picked), "See the recipe"), button("pill", () => show("tonight"), "Change it"))),
    ];
  }
  const idea = canMake.find((r) => r.status === "ready");
  if (idea) {
    return [
      el("div", { className: "card" }, el("p", { className: "big" }, `${idea.name} tonight?`), el("p", { className: "st" }, "You've got everything."),
        el("div", { className: "acts" }, button("pill accent", () => pick(idea), "Make it"), button("pill", () => show("tonight"), "Something else"))),
    ];
  }
  if (!state.lists.length) return [];
  return [
    el("div", { className: "card" }, el("p", { className: "big" }, "What's for dinner?"), el("p", { className: "st" }, canMake.length ? "Every recipe's missing something." : "No recipes yet."),
      el("div", { className: "acts" }, canMake.length ? button("pill", () => show("tonight"), "See what's missing") : button("pill", openAddRecipe, "Add a recipe"))),
  ];
}

let spotLook = "";
let kitchenLook = "";
let dueLook = "";
let soonLook = "";
const told = new Set<string>();

export function updateBoard(): void {
  const paired = !!kern.origin && !!kern.token && !kern.refused;
  const here = paired && house.status !== "none" ? house.devices : [];
  // Lights you can dim, other lights, TVs, the rest; by name inside each, so nothing moves when something turns on.
  const rank = (d: Device): number => (isLight(d) ? (d.can.includes("brightness") ? 0 : 1) : d.kind === "media_player" ? 2 : 3);
  const order = [...here].sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name));
  around.node.hidden = !order.length;
  fill(around.tiles, order.map(tileFor));
  for (const id of tiles.keys()) if (!here.some((d) => d.id === id)) tiles.delete(id);
  const away = paired && here.length > 0 && (house.status === "down" || !state.online);
  fill(around.end, lit().length > 1 && house.control && !away ? [off] : []);

  old.hidden = !away;
  if (away) fill(old, [el("span", { className: "g" }, `Can't reach home. Last seen at ${clock(house.at)}.`), button("link", () => void refreshHouse(), "Retry")]);

  const ticking = paired ? shownTimers() : [];
  clockLook = JSON.stringify(ticking.map((t) => [t.id, isDone(t)]));
  fill(running, ticking.map((t) => {
    let c = clocks.get(t.id);
    if (!c) clocks.set(t.id, (c = makeClock(t)));
    c.update(t);
    return c.node;
  }));
  for (const id of clocks.keys()) if (!ticking.some((t) => t.id === id)) clocks.delete(id);
  if (ticking.length && !beat) beat = window.setInterval(count, 1000);

  const owed = paired ? JSON.stringify(reminders.items.filter((r) => isDue(r))) : "";
  if (owed !== dueLook) {
    fill(due, paired ? dueCards() : []);
    const now = reminders.items.filter((r) => isDue(r) && !told.has(r.id));
    if (paired) for (const r of now) (told.add(r.id), speak(`Reminder: ${r.text}`));
  }
  dueLook = owed;
  const s = JSON.stringify([paired, timers.has, timers.ready, reminders.items.filter((r) => !isDue(r)).map((r) => [r, dueWords(r.at)])]);
  soon.node.hidden = !paired;
  if (s !== soonLook) fill(soon.tiles, paired ? soonRows() : []);
  soonLook = s;

  const look = JSON.stringify([ticking.length > 0, kern.origin, kern.token, kern.refused, kern.signIn, house.status, here.filter((d) => d.playing).map((d) => [d, minutesLeft(d)]), state.tonight, state.lists.length]);
  // The sign-in form is typed in: never swapped for a copy of itself.
  if (look !== spotLook) fill(spot, spotCard());
  spotLook = look;
  const k = JSON.stringify([state.entries, state.lists, state.tonight, state.settings.hiddenStores, state.pantry.map((p) => p.state)]);
  if (k !== kitchenLook) fill(kitchen.tiles, kitchenTiles());
  kitchenLook = k;
}

export function homeView(): Node[] {
  updateBoard();
  return [root];
}

