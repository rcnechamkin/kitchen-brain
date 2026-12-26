// Home, in signs: every kind of thing has a shape and a color of its own, and what needs you is the biggest thing on the
// page. Late is red. A timer is a block that empties. The TV and dinner are lengths that end at a time. A light is a well
// that fills with yellow. The rest is said in plain words. The page is one node; each part is redrawn only when it changed.
import { mainStore, show } from "./actions";
import { box } from "./chat";
import { askGemmy } from "./composer";
import { day, events, isOld, unread } from "./day";
import { openCalendar } from "./day-view";
import { begins, happensWords, isNear, isSoon, upcoming, type Happening } from "./daywords";
import { button, el, icon } from "./dom";
import { allOff, house, isLight, lit, minutesLeft, refreshHouse, tap, type Device } from "./house";
import { kern } from "./kern";
import { speak } from "./live";
import { openMenu } from "./menu";
import { notify } from "./notice";
import { pairingForm } from "./pair-form";
import { dueWords, finishReminder, isDue, reminders, restoreReminder, type Reminder } from "./reminders";
import { alertSwitch, close as closeSheet, field, open as openSheet } from "./sheet";
import { awayWords, bare, clockWords, lateWords, lengths, lowered, named, size, stepSeconds, whenWords } from "./signs";
import { other, shownLists, state } from "./state";
import { alsoHere, homeOf } from "./stores";
import { changeTimer, clockface, dismiss, isDone, leftOf, nameOf, shownTimers, timers, typedLength, type Counting, type TimerChange } from "./timers";
import { cook, cookingNow, openRecipe, stepTo, tonightNow } from "./tonight";
import { sameDay } from "./words";
import type { Recipe, Staple } from "./types";

const act = (cls: string, words: string, go: () => void, label?: string): HTMLButtonElement => button("btn " + cls, go, words, label);

/** The few words under a device's name. */
export function says(d: Device): string {
  const why = house.failed.get(d.id);
  if (why) return why;
  if (!d.reachable) return "can't reach";
  if (d.on === null) return "not sure";
  if (!d.on) return "off";
  if (d.kind === "media_player") return d.state === "playing" || d.state === "paused" ? (d.playing?.title ? `${d.playing.title} is ${d.state}` : d.state) : "on";
  return d.brightness && d.can.includes("brightness") ? d.brightness + "%" : "on";
}

/** "Office Closet Light" in the Office is "Closet": the room and "light" only say it twice. */
export function shortName(d: Device): string {
  const room = d.room ? d.room.toLowerCase() + " " : "";
  let rest = room && d.name.toLowerCase().startsWith(room) ? d.name.slice(room.length) : d.name;
  if (isLight(d)) rest = rest.replace(/\s+lights?$/i, "") || rest;
  if (rest.length < 3) rest = d.name;
  return rest.charAt(0).toUpperCase() + rest.slice(1);
}

const canReach = (): boolean => state.online && house.status !== "down";

/** What a tap on the thing itself does. */
function press(d: Device): void {
  if (!d.reachable) return void refreshHouse();
  if (!canReach()) return notify("Can't reach the house.");
  if (!house.control) return notify("Gemmy's home controls are off.");
  if (d.kind === "media_player" && d.on) {
    if (d.state === "playing" && d.can.includes("pause")) return void tap(d.id, "pause");
    if (d.state === "paused" && d.can.includes("play")) return void tap(d.id, "play");
    return openDevice(d.id);
  }
  void tap(d.id, d.on ? "off" : "on");
}

// ---- one device up close --------------------------------------------------------------------

/** The whole height is how much. Slide it, tap a height, or use the two buttons or the arrow keys. */
function filler(d: Device, unit: "brightness" | "volume", moved: () => void): HTMLElement {
  const least = unit === "brightness" ? 1 : 0;
  let now = unit === "brightness" ? (d.on ? (d.brightness ?? 100) : 0) : (d.volume ?? 0);
  // Written twice, like a timer: light on the empty part, dark on the full one.
  const nums = [el("span", {}), el("span", {})] as const;
  const big = (n: HTMLElement): HTMLElement => el("p", { className: "num", ariaHidden: "true" }, n, el("small", {}, "%"));
  const level = el("div", { className: "fill" }, big(nums[1]));
  const node = el("div", { className: "filler " + unit, role: "slider", tabIndex: 0, ariaLabel: `${d.name} ${unit}`, ariaValueMin: String(least), ariaValueMax: "100" }, big(nums[0]), level, ...(unit === "volume" ? [el("p", { className: "of", ariaHidden: "true" }, "Volume")] : []));
  const draw = (): void => {
    for (const n of nums) n.textContent = String(now);
    node.ariaValueNow = String(now);
    node.ariaValueText = now ? now + "%" : "off";
    node.style.setProperty("--lv", now + "%");
  };
  let sent = now;
  const send = (): void => {
    if (now === sent) return;
    const was = sent;
    sent = now;
    void tap(d.id, unit, now).then((ok) => {
      if (ok) return moved();
      [now, sent] = [was, was];
      draw();
      notify(`${d.name}: ${says(house.devices.find((x) => x.id === d.id) ?? d)}`);
    });
  };
  const step = (by: number): void => {
    now = Math.min(100, Math.max(least, Math.round((now + by) / 10) * 10 || least));
    draw();
    send();
  };
  node.onkeydown = (e) => {
    const by = { ArrowUp: 10, ArrowRight: 10, ArrowDown: -10, ArrowLeft: -10 }[e.key];
    if (by) (e.preventDefault(), step(by));
  };
  node.onpointerdown = (down) => {
    if (down.button !== 0) return;
    node.setPointerCapture(down.pointerId);
    node.classList.add("held");
    const at = (e: PointerEvent): void => {
      const r = node.getBoundingClientRect();
      now = Math.min(100, Math.max(least, Math.round(((r.bottom - e.clientY) / r.height) * 100)));
      draw();
    };
    at(down);
    node.onpointermove = at;
    node.onpointerup = node.onpointercancel = () => {
      node.onpointermove = node.onpointerup = node.onpointercancel = null;
      node.classList.remove("held");
      send();
    };
  };
  draw();
  const [up, less] = unit === "brightness" ? ["Brighter", "Dimmer"] : ["Louder", "Quieter"];
  return el("div", { className: "fillbox" }, node, el("div", { className: "nudge" }, button("", () => step(10), "+", up), button("", () => step(-10), "−", less)));
}

function openDevice(id: string): void {
  const d = house.devices.find((x) => x.id === id);
  if (!d) return;
  const go = (what: "on" | "off"): void => void tap(id, what).then((ok) => (ok ? closeSheet() : notify(`${d.name}: ${says(house.devices.find((x) => x.id === id) ?? d)}`)));
  const others = lit().filter((x) => x.id !== id).length;
  const pair = el("div", { className: "pair" });
  // Sliding a light up from off turns it on, so what the button offers changes too.
  const power = (): void => {
    const on = !!(house.devices.find((x) => x.id === id) ?? d).on;
    pair.replaceChildren(...(isLight(d) && on && others ? [act("line", "All lights off", () => (closeSheet(), everyLightOff()))] : []), act("ink", on ? "Turn off" : "Turn on", () => go(on ? "off" : "on")));
  };
  power();
  openSheet(
    d.name,
    el("p", { className: "where" }, [d.name.includes(d.room ?? "") ? "" : d.room, d.kind === "media_player" ? says(d) : ""].filter(Boolean).join(". ")),
    ...(d.can.includes("brightness") ? [filler(d, "brightness", power)] : typeof d.volume === "number" && d.can.includes("volume") ? [filler(d, "volume", power)] : []),
    pair,
  );
}

function everyLightOff(): void {
  const n = lit().length;
  const back = allOff();
  notify(n === 1 ? "Light off" : `${n} lights off`, back);
}

// ---- lights ------------------------------------------------------------------------------------

interface Light {
  node: HTMLElement;
  update: (d: Device) => void;
}
const wells = new Map<string, Light>();

/** A light: a well as full as it is bright. The well switches it; the name of one that dims opens it up close. */
function makeLight(first: Device): Light {
  let d = first;
  /** There's more to it than on and off. */
  const opens = (): boolean => d.reachable && canReach() && (d.can.includes("brightness") || (d.kind === "media_player" && !!d.on));
  const level = el("i", {});
  const well = button("well", () => press(d), level);
  const name = el("b", {});
  const now = el("span", {});
  const words = button("lname", () => (opens() ? openDevice(d.id) : press(d)), name);
  words.append(now);
  const node = el("div", { className: "light" }, well, words);
  const paint = (): void => {
    const gone = !d.reachable || !canReach();
    const dims = d.can.includes("brightness");
    if (house.failed.has(d.id) && now.textContent !== says(d)) speak(`${d.name}: ${says(d)}`);
    node.className = ["light", gone ? "gone" : "", house.failed.has(d.id) ? "bad" : "", dims && d.on ? "dim" : "", house.trying.has(d.id) ? "trying" : "", isLight(d) ? "" : "plug", !dims && opens() ? "more" : ""].filter(Boolean).join(" ");
    name.textContent = shortName(d);
    now.textContent = gone ? "can't reach" : says(d);
    level.style.transform = `scaleY(${d.on && !gone ? (dims ? (d.brightness ?? 100) : 100) / 100 : 0})`;
    well.ariaPressed = String(!!d.on);
    well.ariaLabel = `${d.name}, ${gone ? "can't reach" : says(d)}`;
    words.ariaLabel = opens() ? `${d.name}, ${says(d)}. ${dims ? "Brightness" : "Volume and off"}` : well.ariaLabel;
  };
  paint();
  return { node, update: (next) => ((d = next), paint()) };
}

const lightFor = (d: Device): HTMLElement => {
  let w = wells.get(d.id);
  if (!w) wells.set(d.id, (w = makeLight(d)));
  w.update(d);
  return w.node;
};

/** Too many to show one by one: each room, with its lights as a row of small wells. */
const FEW = 6;
function roomButton(room: string, all: Device[]): HTMLElement {
  const on = all.filter((d) => d.on).length;
  const b = button("room", () => openRoom(room), el("span", {}, el("b", {}, room), on ? `${on} on` : "all off"));
  b.append(el("span", { className: "wells", ariaHidden: "true" }, ...all.slice(0, 6).map((d) => {
    const i = el("i", {});
    i.style.transform = `scaleY(${d.on ? (d.can.includes("brightness") ? (d.brightness ?? 100) : 100) / 100 : 0})`;
    return el("span", {}, i);
  })));
  return b;
}

function openRoom(room: string): void {
  const mine = plainDevices().filter((d) => (d.room || "Elsewhere") === room);
  // Lights of their own, so the page behind keeps its nodes. They're redrawn when the house changes (updateBoard).
  roomOpen = { room, lights: mine.map((d) => [d.id, makeLight(d)]) };
  openSheet(room, el("div", { className: "lights" }, ...roomOpen.lights.map(([, l]) => l.node)));
}
let roomOpen: { room: string; lights: [string, Light][] } | null = null;

// ---- what's due ----------------------------------------------------------------------------------

function takeAway(r: Reminder): void {
  const words = isDue(r) ? "Done" : "Reminder deleted";
  void finishReminder(r).then((ok) => notify(ok ? words : "Couldn't save that. Try again.", ok ? () => void restoreReminder(r).then((back) => back || notify("Couldn't put that back.")) : undefined));
}

/** One is a sign you can read from across the kitchen. More than one share the red. */
function lateSigns(): Node[] {
  const due = reminders.items.filter((r) => isDue(r));
  if (!due.length) return [];
  const done = (r: Reminder): HTMLElement => act("onlate", "Done", () => takeAway(r), `Done: ${r.text}`);
  if (due.length === 1) {
    const [r] = due as [Reminder];
    return [el("div", { className: "late one" }, el("h2", { className: "sign " + size(r.text) }, r.text), el("div", { className: "foot" }, el("p", {}, lateWords(r.at)), done(r)))];
  }
  return [el("div", { className: "late" }, ...due.map((r) => el("div", { className: "lateline" }, el("div", { className: "g" }, el("h2", { className: "sign" }, r.text), el("p", {}, lateWords(r.at))), done(r))))];
}

function openReminders(): void {
  const list = el("ul", { className: "whens" }, ...reminders.items.map((r) => {
    const late = isDue(r);
    const gone = (): void => (takeAway(r), li.remove(), void (list.childElementCount || closeSheet()));
    const li: HTMLElement = el("li", { className: late ? "islate" : "" }, el("div", { className: "g" }, el("b", { className: "sign" }, r.text), el("span", {}, late ? lateWords(r.at) : sameDay(Date.parse(r.at), Date.now()) ? `${whenWords(r.at)}, ${awayWords(r.at)}` : whenWords(r.at))),
      late ? act("onlate", "Done", gone, `Done: ${r.text}`) : button("do", gone, "Delete", `Delete: ${r.text}`));
    return li;
  }));
  openSheet(
    "Reminders",
    ...(reminders.items.length ? [list] : [el("p", { className: "review" }, "Nothing coming up.")]),
    button("wide accent", () => {
      closeSheet();
      // The sheet has to be gone before the box behind it can take the keyboard.
      setTimeout(() => (askGemmy(), box.fill("Remind me to ")), 220);
    }, "New reminder"),
    ...alertSwitch("Timer and reminder alerts"),
  );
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
  void send({ action: "cancel", id: t.id }).then((ok) => ok && notify("Timer stopped", () => void send({ action: "start", seconds: Math.max(1, left), ...(t.name ? { name: t.name } : {}) })));
}
const longer = (t: Counting): void =>
  void (isDone(t) ? send({ action: "start", seconds: 60, ...(t.name ? { name: t.name } : {}) }).then((ok) => ok && dismiss(t.id)) : send({ action: "add", id: t.id, seconds: 60 }));

interface Clock {
  node: HTMLElement;
  update: (t: Counting, alone: boolean) => void;
  tick: () => void;
}
const clocks = new Map<string, Clock>();

function makeClock(first: Counting): Clock {
  let t = first;
  let alone = true;
  // Written twice, in ink where the block is empty and in white where it's full, so it reads at any level.
  const words = (): { node: HTMLElement; name: HTMLElement; time: HTMLElement } => {
    const [name, time] = [el("p", { className: "of" }), el("p", { className: "num" })];
    return { node: el("div", { className: "read" }, name, time), name, time };
  };
  const both = [words(), words()] as const;
  const level = el("div", { className: "fill", ariaHidden: "true" }, both[1].node);
  const tank = el("div", { className: "tank" }, both[0].node, level);
  const acts = el("div", { className: "acts" });
  const node = el("div", { role: "group" }, tank, acts);
  let drawn = "";
  const tick = (): void => {
    const done = isDone(t);
    const kind = `${done ? "done" : t.status} ${alone}`;
    const left = leftOf(t);
    if (kind !== drawn) {
      if (drawn && done && !drawn.startsWith("done")) speak(`${nameOf(t)}: time's up`);
      const at = [...node.querySelectorAll("button")].indexOf(document.activeElement as HTMLButtonElement);
      drawn = kind;
      node.className = `clock ${done ? "done" : t.status}${alone ? " alone" : ""}`;
      const toggle = t.status === "paused" ? act("line", "Resume", () => void send({ action: "resume", id: t.id })) : act("line", "Pause", () => void send({ action: "pause", id: t.id }));
      acts.replaceChildren(...(!alone ? [] : done ? [act("line", "+1 min", () => longer(t)), act("ink", "OK", () => dismiss(t.id))] : [act("line", "Stop", () => cancel(t)), toggle, act("ink", "+1 min", () => longer(t))]));
      // Side by side there's no room for buttons: the block is one, and it asks.
      tank.replaceChildren(both[0].node, level);
      if (!alone) {
        const more: HTMLButtonElement = button("over", () => openMenu(more, isDone(t)
          ? [{ label: "OK", act: () => dismiss(t.id) }, { label: "+1 min", act: () => longer(t) }]
          : [{ label: "+1 min", act: () => longer(t) }, t.status === "paused" ? { label: "Resume", act: () => void send({ action: "resume", id: t.id }) } : { label: "Pause", act: () => void send({ action: "pause", id: t.id }) }, { label: "Stop", act: () => cancel(t) }], nameOf(t)), "", `${nameOf(t)} timer`);
        more.ariaHasPopup = "menu";
        tank.append(more);
      }
      if (at >= 0) (node.querySelectorAll("button")[at] ?? node.querySelector("button"))?.focus({ preventScroll: true });
    }
    const face = done ? "Time's up" : clockface(left);
    const what = nameOf(t);
    const about = !alone ? what : done ? `${what}. Say "stop" to the speaker.` : `${what}${t.status === "paused" ? ", paused" : t.name ? `, out of ${clockface(t.total)}` : " timer"}`;
    for (const w of both) {
      w.time.textContent = face;
      w.time.classList.toggle("long", face.length > 5);
      w.name.textContent = about;
    }
    level.style.height = `${done ? 100 : t.total ? Math.min(100, (left / t.total) * 100) : 100}%`;
    node.ariaLabel = `${what} timer`;
  };
  tick();
  return { node, tick, update: (next, only) => ((t = next), (alone = only), tick()) };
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
  const typedIn = el("input", { type: "text", inputMode: "decimal", placeholder: "Other, in minutes", ariaLabel: "Other, in minutes", maxLength: 8, enterKeyHint: "go" });
  let busy = false;
  const start = (seconds: number): void => {
    if (busy) return;
    busy = true;
    void send({ action: "start", seconds, ...(about.value.trim() ? { name: about.value.trim() } : {}) }).then((ok) => ((busy = false), ok && closeSheet()));
  };
  const typed = (): void => {
    const secs = typedLength(typedIn.value);
    if (secs) return start(secs);
    notify("Type the minutes, like 12 or 1.5.");
    typedIn.focus();
  };
  typedIn.onkeydown = (event) => event.key === "Enter" && (event.preventDefault(), typed());
  openSheet(
    "Set a timer",
    ...(timers.ready ? [] : [el("p", { className: "review" }, "The speaker's offline, so it couldn't ring.")]),
    field("What for", about),
    el("div", { className: "minutes" }, ...[1, 3, 5, 10, 15, 20, 30, 45].map((m) => {
      const b = Object.assign(button("", () => start(m * 60), el("b", { className: "num" }, String(m))), { disabled: !timers.ready, ariaLabel: `${m} min` });
      b.append("min");
      return b;
    })),
    el("div", { className: "newaisle" }, typedIn, Object.assign(button("link", typed, "Start"), { disabled: !timers.ready })),
    ...alertSwitch("Alert this phone too"),
  );
}

// ---- dinner and the TV ------------------------------------------------------------------------------

/** From mid-afternoon to nine, dinner is worth a sign. Before and after, a line of words will do. */
const dinnertime = (now = new Date()): boolean => now.getHours() >= 15 && now.getHours() < 21;

const playing = (): Device | undefined =>
  !paired() ? undefined : (house.devices.find((d) => d.playing && d.state === "playing") ?? house.devices.find((d) => d.playing && d.state === "paused"));

/** The steps as a chain: the last one done, the one you're on, the next. */
function chain(r: Recipe, step: number): Node[] {
  const secs = stepSeconds(r.steps[step] ?? "");
  const last = step >= r.steps.length - 1;
  const line = (cls: string, words: string): HTMLElement => el("div", { className: "cstep " + cls }, el(cls === "now" ? "h2" : "p", { className: cls === "now" ? "bill " + (words.length > 60 ? "long" : "") : "" }, words));
  const steps = [
    ...(step ? [line("was", r.steps[step - 1]!)] : []),
    line("now", r.steps[step]!),
    ...(last ? [] : [line("next", r.steps[step + 1]!)]),
  ];
  const mins = secs ? (secs % 3600 ? `${Math.round(secs / 60)} min` : `${secs / 3600} hr`) : "";
  const ringing = shownTimers().some((t) => t.name?.toLowerCase() === r.name.slice(0, 40).toLowerCase());
  return [
    el("div", { className: "cookhead" }, el("p", {}, el("b", {}, r.name), r.serves ? `, serves ${r.serves}` : ""), button("link", () => openRecipe(r), "Recipe")),
    el("div", { className: "chain" }, ...steps),
    el("div", { className: "pair csteps" },
      ...(step ? [act("line", "Back", () => stepTo(step - 1))] : []),
      ...(secs && timers.ready && !ringing ? [act("food", `Start ${mins}`, () => void send({ action: "start", seconds: secs, name: r.name.slice(0, 40) }), `Start ${mins} timer`)] : []),
      act("ink", last ? "All done" : "Next step", () => stepTo(last ? null : step + 1))),
  ];
}

function dinnerSign(): Node[] {
  const now = cookingNow();
  if (now) return chain(now.recipe, now.step);
  const { pick: picked, canMake } = tonightNow();
  if (!dinnertime()) return [];
  const idea = picked ?? canMake.find((r) => r.status === "ready");
  if (!idea) return [];
  const words = button("dname", () => show("tonight"), el("span", { className: "k" }, picked ? "Tonight" : "We can make"));
  words.append(el("span", { className: "bill " + (idea.name.length > 24 ? "long" : "") }, idea.name));
  return [el("div", { className: "dinner" }, words, idea.steps.length ? act("food", "Cook", () => cook(idea), `Cook ${idea.name}`) : act("food", "Recipe", () => openRecipe(idea)))];
}

/** Dinner and the film as lengths from now on one scale, each ending at its time. */
function rulerSign(): Node[] {
  const tv = playing();
  const left = tv && tv.state === "playing" ? minutesLeft(tv) : null;
  const { pick: picked, canMake } = tonightNow();
  const idea = !cookingNow() && dinnertime() ? (picked ?? canMake.find((r) => r.status === "ready")) : undefined;
  const eat = idea?.minutes || null;
  const out: Node[] = [];
  const away = !canReach();
  if (tv && (left === null || left === 0)) {
    // Paused, or nobody knows how long it runs: words and the one thing to do.
    const on = tv.state === "playing";
    const words = button("tvname", () => openDevice(tv.id), el("b", {}, tv.playing!.title));
    words.append(on ? (left === 0 ? " is almost over" : " is playing") : " is paused");
    out.push(el("div", { className: "tvline" }, words, ...(away || !tv.can.includes(on ? "pause" : "play") ? [] : [act("watch", on ? "Pause" : "Play", () => press(tv), `${on ? "Pause" : "Play"} ${tv.playing!.title}`)])));
  }
  if (!eat && !left) return out;
  const wide = lengths([eat ?? 0, left ?? 0]);
  const bar = (cls: string, name: string, mins: string, width: number, end: number, before: string): HTMLElement => {
    // Long enough to hold it all, or only the name, or (a few minutes left) neither.
    const [inside, beside] = width >= 48 ? [`${name}, ${mins}`, ""] : width >= 22 && cls === "eat" ? [name, mins] : ["", `${name}, ${mins}`];
    const fill = el("i", {}, el("span", {}, inside));
    fill.style.width = `max(${width}%, 3.5rem)`;
    return el("div", { className: "len " + cls }, fill, ...(beside ? [el("span", { className: "beside" }, beside)] : []), el("p", {}, before, el("b", { className: "num" }, bare(end))));
  };
  const now = Date.now();
  out.unshift(el("div", { className: "ruler" },
    ...(eat ? [el("p", { className: "axis" }, "If you start now"), bar("eat", "Dinner", `${eat} min`, wide[0]!, now + eat * 60_000, "eat ")] : []),
    ...(left ? [(() => {
      const row = bar("tv" + (away ? " gone" : ""), tv!.playing!.title, `${left} min left`, wide[1]!, now + left * 60_000, "");
      const open = button("over", () => (away ? notify("Can't reach the house.") : openDevice(tv!.id)), "", `${tv!.playing!.title}, ${left} minutes left, ends ${bare(now + left * 60_000)}. ${tv!.name}`);
      row.append(open, ...(away || !tv!.can.includes("pause") ? [] : [button("pausebtn", () => press(tv!), icon("pause"), `Pause ${tv!.playing!.title}`)]));
      return row;
    })()] : []),
  ));
  return out;
}

// ---- the plain words -------------------------------------------------------------------------------

/** A line you can tap through to the rest of it. */
function run(go: () => void, ...words: (Node | string)[]): HTMLElement {
  const b = button("run", go, words[0]!);
  b.append(...words.slice(1));
  return b;
}
const b = (words: string): HTMLElement => el("b", {}, words);

/** The shopping, by name. Other stores in a line each, only when something's on them. */
function listWords(): Node[] {
  if (!state.lists.length) return [];
  const main = mainStore() && shownLists().some((l) => l.id === mainStore()!.id) ? mainStore()! : shownLists()[0];
  const open = (id: string): string[] => (state.entries[id] ?? []).filter((e) => !e.checked).map((e) => e.name);
  const out: Node[] = [];
  for (const s of state.shopping.filter((x) => other(x.who))) out.push(run(() => show("list", s.listId), b(s.who), ` is at ${s.list}`));
  if (main) {
    const names = [...open(main.id), ...alsoHere(state.entries, state.lists, main.id).map((e) => e.name)];
    out.push(run(() => show("list", main.id), el("b", { className: "sign" }, main.name), names.length ? named(names) : "Nothing to buy"));
  }
  for (const l of shownLists().filter((x) => x.id !== main?.id)) {
    const names = open(l.id);
    if (names.length) out.push(run(() => show("list", l.id), b(l.name), " ", named(names.map(lowered), 5)));
  }
  return out;
}

/** What's out, whether it's on a list, and what's low, by name. */
function shortWords(): { out: string; where: string; low: string } {
  const [out, low] = (["OUT", "LOW"] as const).map((is) => state.pantry.filter((s) => s.state === is)) as [Staple[], Staple[]];
  const entries = Object.values(state.entries).flat().filter((e) => !e.checked);
  const where = new Set(out.map((s) => {
    const e = entries.find((x) => x.itemId === s.id);
    return e ? homeOf(state.entries, e) : undefined;
  }));
  const store = where.size === 1 ? state.lists.find((l) => l.id === [...where][0])?.name : undefined;
  return {
    out: out.length ? `No ${named(out.map((s) => lowered(s.name)), 4, "or")}.` : "",
    where: store ? ` On the ${store} list.` : "",
    low: low.length ? `Low on ${named(low.map((s) => lowered(s.name)), 4)}.` : "",
  };
}

/** What's coming, in the order it comes: today and tomorrow off the calendar, and the next reminders. `said` and `big` are already signs above. */
function dayWords(big: Reminder | null, said: Happening[]): Node[] {
  if (!paired()) return [];
  const near = happenings().filter((e) => isNear(e) && !said.includes(e));
  const next = reminders.items.filter((r) => !isDue(r) && r !== big).sort((x, y) => Date.parse(x.at) - Date.parse(y.at));
  const most = near.length > 4 ? 3 : 4;
  return [
    ...[
      ...near.slice(0, most).map((e) => ({ at: begins(e), node: run(openCalendar, e.title, " ", b(happensWords(e))) })),
      ...next.slice(0, 2).map((r) => ({ at: Date.parse(r.at), node: run(openReminders, r.text, " ", b(whenWords(r.at))) })),
    ].sort((x, y) => x.at - y.at).map((x) => x.node),
    ...(near.length > most ? [run(openCalendar, `${near.length - most} more on the calendar`)] : []),
    ...(next.length > 2 ? [run(openReminders, `${next.length - 2} more ${next.length === 3 ? "reminder" : "reminders"}`)] : []),
    ...(unread().length ? [run(openCalendar, `Couldn't check ${named(unread())}`)] : isOld() && day.eventsAt ? [run(openCalendar, "Calendar last checked ", b(dueWords(new Date(day.eventsAt).toISOString()).replace(/^[TY]/, (c) => c.toLowerCase())))] : []),
  ];
}

function plainWords(): Node[] {
  const out: Node[] = [];
  const short = shortWords();
  if (short.out || short.low) out.push(run(() => show("pantry"), ...(short.out ? [b(short.out), short.where, short.low && " " + short.low] : [short.low])));
  if (!dinnertime() && !cookingNow()) {
    const { pick: picked, canMake } = tonightNow();
    const idea = picked ?? canMake.find((r) => r.status === "ready");
    if (idea) out.push(run(() => show("tonight"), ...(picked ? ["Tonight it's ", b(idea.name)] : ["We can make ", b(idea.name)])));
  }
  return out;
}

/** Starting within the hour: said big, where you'll see it on the way past. */
const soonSigns = (all: Happening[]): Node[] => all.map((e) => {
  const words = button("soon", openCalendar, el("span", { className: "sign " + (e.title.length > 24 ? "long" : "") }, e.title));
  words.append(el("span", {}, el("b", {}, begins(e) > Date.now() ? awayWords(e.start) : "now"), `, ${clockWords(begins(e))}${e.location ? `, ${e.location}` : ""}`));
  return words;
});

function quietEvent(e: Happening): Node[] {
  return [el("div", { className: "quiet" }, el("h2", { className: "sign " + size(e.title) }, e.title), el("p", { className: "at" }, happensWords(e)), el("p", { className: "soft" }, [awayWords(e.start), e.location].filter(Boolean).join(", ")))];
}

/** Nothing going on: the next thing today gets the room. */
function quietSign(r: Reminder): Node[] {
  return [el("div", { className: "quiet" }, el("h2", { className: "sign " + size(r.text) }, r.text), el("p", { className: "at" }, whenWords(r.at)), el("p", { className: "soft" }, awayWords(r.at)), button("link", () => void takeAway(r), "Already did it", `Already did it: ${r.text}`))];
}

// ---- the page ------------------------------------------------------------------------------------

/** What's still to come on this person's calendars. */
const happenings = (): Happening[] => (paired() ? upcoming(events()) : []);
const paired = (): boolean => !!kern.origin && !!kern.token && !kern.refused;
const plainDevices = (): Device[] => {
  const here = paired() && house.status !== "none" ? house.devices : [];
  // Lights you can dim, other lights, TVs, the rest; by name inside each, so nothing moves when something turns on.
  const rank = (d: Device): number => (isLight(d) ? (d.can.includes("brightness") ? 0 : 1) : d.kind === "media_player" ? 2 : 3);
  return here.filter((d) => d !== playing()).sort((x, y) => rank(x) - rank(y) || x.name.localeCompare(y.name));
};

/** A part of the page, redrawn only when what it says, or what it's about, changed. Whoever's on one of its buttons with a keyboard stays there. */
function part(cls: string): { node: HTMLElement; put: (kids: Node[], about?: unknown) => void } {
  const node = el("div", { className: cls });
  let was = "";
  return {
    node,
    put: (kids, about = "") => {
      const next = kids.map((k) => (k as HTMLElement).outerHTML).join("") + JSON.stringify(about);
      if (next === was) return;
      was = next;
      const [here, now] = [[...node.querySelectorAll("button")], document.activeElement as HTMLButtonElement];
      const at = here.indexOf(now);
      const said = (b: HTMLButtonElement): string => b.ariaLabel ?? b.textContent;
      node.replaceChildren(...kids);
      if (at < 0) return;
      // The one that says the same thing, or the last of them ("Next step" turns into "All done").
      const all = [...node.querySelectorAll("button")];
      (all.find((b) => said(b) === said(now)) ?? (at === here.length - 1 ? all.at(-1) : all[at]))?.focus({ preventScroll: true });
    },
  };
}
/** Put these children in, moving nothing that's already in place. */
function fill(into: HTMLElement, kids: Node[]): void {
  kids.forEach((k, i) => into.childNodes[i] !== k && into.insertBefore(k, into.childNodes[i] ?? null));
  while (into.childNodes.length > kids.length) into.lastChild!.remove();
}

const away = part("away");
const late = part("lates");
const soon = part("soons");
const running = el("div", { className: "clocks" });
const signIn = el("div", { className: "signin", hidden: true });
const dinner = part("dinners");
const ruler = part("rulers");
const quiet = part("quiets");
const ahead = part("runs");
const shopping = part("runs");
const plain = part("runs plain");
const doors = el("nav", { className: "doors", ariaLabel: "More" },
  button("link", () => show("tonight"), "Dinner"),
  button("link", () => show("pantry"), "Pantry"),
  ...[button("link", openTimer, "Timer"), button("link", openReminders, "Reminders"), button("link", openCalendar, "Calendar")]);
const lights = el("div", { className: "lights" });
const rooms = part("rooms");
const root = el("div", { className: "board" },
  el("div", { className: "loud" }, away.node, late.node, soon.node, running, signIn, quiet.node),
  el("div", { className: "side" }, dinner.node, ruler.node),
  el("div", { className: "words" }, ahead.node, shopping.node, plain.node, doors),
  lights, rooms.node);
const told = new Set<string>();

export function updateBoard(): void {
  const on = paired();
  const needsIn = !!kern.origin && !on;
  signIn.hidden = !needsIn;
  // The sign-in form is typed in: never swapped for a copy of itself.
  if (needsIn) fill(signIn, [signInWords, pairingForm()]);

  const gone = on && house.status !== "none" && !canReach();
  away.put(gone ? [el("div", { className: "awaybox", role: "status" }, el("h2", { className: "sign" }, state.online ? "Can't reach the house" : "No connection"), el("p", {}, `${house.devices.length ? `Lights and TV are as of ${bare(house.at)}. ` : ""}The lists still work.`), button("link", () => void refreshHouse(), "Try again"))] : []);

  late.put(on ? lateSigns() : [], reminders.items.map((r) => r.id));
  if (on) for (const r of reminders.items.filter((x) => isDue(x) && !told.has(x.id))) (told.add(r.id), speak(`Reminder: ${r.text}`));

  const ticking = on ? shownTimers() : [];
  clockLook = JSON.stringify(ticking.map((t) => [t.id, isDone(t)]));
  running.classList.toggle("many", ticking.length > 1);
  fill(running, ticking.map((t) => {
    let c = clocks.get(t.id);
    if (!c) clocks.set(t.id, (c = makeClock(t)));
    c.update(t, ticking.length === 1);
    return c.node;
  }));
  for (const id of clocks.keys()) if (!ticking.some((t) => t.id === id)) clocks.delete(id);
  if (ticking.length && !beat) beat = window.setInterval(count, 1000);

  dinner.put(dinnerSign(), state.tonight);
  ruler.put(rulerSign(), playing()?.id);

  const [next] = on ? reminders.items.filter((r) => !isDue(r)).sort((x, y) => Date.parse(x.at) - Date.parse(y.at)) : [];
  const calm = !gone && !ticking.length && !late.node.childElementCount && !dinner.node.childElementCount && !ruler.node.childElementCount;
  const first = calm && next && sameDay(Date.parse(next.at), Date.now()) ? next : null;
  const coming = happenings();
  const event = calm ? coming.find((e) => !e.allDay && begins(e) > Date.now() && sameDay(begins(e), Date.now()) && (!first || begins(e) <= Date.parse(first.at))) : undefined;
  const big = event ? null : first;
  quiet.put(event ? quietEvent(event) : big ? quietSign(big) : [], big?.id);
  const close = coming.filter((e) => isSoon(e) && e !== event);
  soon.put(soonSigns(close));
  shopping.put(listWords(), mainStore()?.id);
  ahead.put(dayWords(big, event ? [event, ...close] : close));
  plain.put(plainWords());
  const [, , timerDoor, reminderDoor, calendarDoor] = doors.children as unknown as HTMLElement[];
  timerDoor!.hidden = !on || !timers.has;
  reminderDoor!.hidden = !on;
  calendarDoor!.hidden = !on || !day.has;

  const all = plainDevices();
  const many = all.length > FEW;
  const byRoom = new Map<string, Device[]>();
  if (many) for (const d of all) byRoom.set(d.room || "Elsewhere", [...(byRoom.get(d.room || "Elsewhere") ?? []), d]);
  rooms.put([...[...byRoom].map(([room, mine]) => roomButton(room, mine)), ...(many && lit().length > 1 && canReach() ? [button("link alloff", everyLightOff, "All lights off")] : [])]);
  fill(lights, many ? [] : all.map(lightFor));
  for (const id of wells.keys()) if (many || !all.some((d) => d.id === id)) wells.delete(id);
  for (const [id, l] of roomOpen?.lights ?? []) {
    const d = house.devices.find((x) => x.id === id);
    if (d && l.node.isConnected) l.update(d);
  }
}
const signInWords = el("h2", { className: "sign" }, "Sign in for the lights and Gemmy");

export function homeView(): Node[] {
  updateBoard();
  return [root];
}

