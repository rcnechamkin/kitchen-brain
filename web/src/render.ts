// Draws the three places (List, Pantry, Trends) from the saved state.
import { addItem, bought, clearCart, haveTheRest, removeEntry, show, showOnly, tapStaple, toggle } from "./actions";
import { button, el, icon } from "./dom";
import { openEntrySheet, openStapleSheet } from "./sheet";
import { currentEntries, isTemp, state } from "./state";
import { busy, swipeable, type SwipeAction } from "./swipe";
import type { Entry, ItemStats, Staple, StockState, View } from "./types";

const $ = <T extends HTMLElement = HTMLElement>(id: string): T => document.getElementById(id) as T;
const head = $("head");
const view = $("view");
const status = $("status");
const notice = $("notice");
const form = $<HTMLFormElement>("add");
const input = $<HTMLInputElement>("item");
const suggestBox = $("suggest");
const still = matchMedia("(prefers-reduced-motion: reduce)");
const EASE = "cubic-bezier(.23, 1, .32, 1)";

interface Row {
  /** Identifies the row across redraws so it can glide to its new spot. */
  key: string;
  title: string;
  sub?: string;
  trail?: string;
  cls?: string;
  lead?: Node;
  /** What a tap on the row does. */
  tap?: () => void;
  label?: string;
  /** A text button at the end of the row. */
  action?: Node;
  /** Behind the row, shown by swiping left. The last one also runs on a long swipe. */
  swipe?: SwipeAction[];
  /** Long press, or the screen reader's Details button. */
  details?: () => void;
}

function row(r: Row): HTMLLIElement {
  const text = el("span", { className: "text" }, el("span", {}, r.title), ...(r.sub ? [el("small", {}, r.sub)] : []));
  const trail = r.trail ? [el("span", { className: "trail" }, r.trail)] : [];
  const body = el(r.tap ? "button" : "div", { className: "body" }, ...(r.lead ? [r.lead] : []), text, ...trail);
  if (r.tap) body.onclick = r.tap;
  if (r.label) body.ariaLabel = r.label;
  const li = el("li", { className: r.cls ?? "" }, body);
  li.dataset.key = r.key;
  if (r.action) li.append(r.action);
  if (r.details) li.append(button("sr", r.details, "Details", "Details for " + r.title));
  if (r.swipe || r.details) swipeable(li, body, r.swipe ?? [], r.details);
  return li;
}

/** A heading like a receipt's: name, a dashed rule, then how many (or an action). */
function section(title: string, rows: Node[], action?: Node, cls = ""): Node[] {
  const end = action ?? el("span", { className: "n" }, String(rows.length));
  return [el("h2", { className: cls }, el("span", {}, title), el("i", { className: "rule" }), end), el("ul", { className: cls }, ...rows)];
}

function byAisle<T extends { aisle: string; aislePos: number; name: string }>(rows: T[], draw: (row: T) => Node): Node[] {
  const sorted = [...rows].sort((a, b) => a.aislePos - b.aislePos || a.name.localeCompare(b.name));
  const groups = new Map<string, Node[]>();
  for (const r of sorted) groups.set(r.aisle, [...(groups.get(r.aisle) ?? []), draw(r)]);
  return [...groups].flatMap(([aisle, drawn]) => section(aisle, drawn));
}

const empty = (words: string): HTMLElement => el("p", { className: "empty" }, words);

// A checked row stays where it is while more are being tapped, then they all move together.
let quietUntil = 0;
let later = 0;

/** Tick the row now; the list catches up once the tapping stops. */
function tick(li: HTMLLIElement, on: boolean): void {
  quietUntil = Date.now() + 600;
  li.classList.toggle("done", on);
  li.querySelector(".body")?.setAttribute("aria-pressed", String(on));
}

function entryRow(entry: Entry): HTMLLIElement {
  const li: HTMLLIElement = row({
    key: entry.name.toLowerCase(),
    title: entry.name,
    sub: entry.note,
    trail: entry.quantity > 1 ? String(entry.quantity) : "",
    cls: (entry.checked ? "done " : "") + (isTemp(entry.id) ? "pending" : ""),
    lead: el("span", { className: "box" }),
    tap: () => {
      toggle(entry);
      tick(li, entry.checked);
    },
    swipe: [
      { label: "Edit", act: () => openEntrySheet(entry) },
      { label: "Remove", act: () => removeEntry(entry), cls: "danger" },
    ],
    details: () => openEntrySheet(entry),
  });
  li.querySelector(".body")?.setAttribute("aria-pressed", String(entry.checked));
  return li;
}

const WORD: Record<StockState, string> = { UNKNOWN: "", STOCKED: "Have", LOW: "Low", OUT: "Out" };

function stapleRow(staple: Staple): HTMLLIElement {
  const word = WORD[staple.state];
  return row({
    key: staple.id,
    title: staple.name,
    trail: staple.state === "STOCKED" ? "" : word, // "Have" on every row is noise; Low and Out stand out
    cls: staple.state.toLowerCase(),
    tap: () => tapStaple(staple),
    label: staple.name + (word ? ", " + word.toLowerCase() : ""),
    swipe: [
      { label: "Edit", act: () => openStapleSheet(staple) },
      { label: "Bought", act: () => bought(staple.id) },
    ],
    details: () => openStapleSheet(staple),
  });
}

function days(n: number): string {
  const whole = Math.round(n);
  return n < 1 ? "under a day" : whole === 1 ? "a day" : whole + " days";
}

const times = (n: number): string => (n === 1 ? "once" : n === 2 ? "twice" : n + " times");
const DAYS = ["Sundays", "Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays"];

/** Item ids that are waiting on any list. */
const listed = (): Set<string | undefined> => new Set(Object.values(state.entries).flat().filter((e) => !e.checked).map((e) => e.itemId));

/** Worth grabbing at this store: marked low, or due going by how often it gets bought. */
function pickups(): { id: string; name: string; why?: string }[] {
  const waiting = listed();
  const here = (usual?: string | null): boolean => !usual || usual === state.list;
  const low = state.pantry.filter((s) => s.state === "LOW" && here(s.usualListId) && !waiting.has(s.id));
  const lowIds = new Set(low.map((s) => s.id));
  const usual = new Map(state.pantry.map((s) => [s.id, s.usualListId]));
  const due = state.stats.filter((s) => s.due && !lowIds.has(s.id) && !waiting.has(s.id) && here(usual.get(s.id)));
  return [
    ...low.map((s) => ({ id: s.id, name: s.name, why: "Low" })),
    ...due.map((s) => ({ id: s.id, name: s.name, why: s.usualGap ? "Every " + days(s.usualGap) + " or so" : undefined })),
  ];
}

function pickupRow(p: { id: string; name: string; why?: string }): HTMLLIElement {
  const staple = state.pantry.find((s) => s.id === p.id);
  const li: HTMLLIElement = row({
    key: "pick" + p.id,
    title: p.name,
    sub: p.why,
    lead: el("span", { className: "box" }),
    tap: () => {
      tick(li, true);
      bought(p.id);
    },
    label: p.name + ", optional. Tap when it's in the cart.",
    swipe: [{ label: "Need it", act: () => addItem(p.name) }],
    details: staple ? () => openStapleSheet(staple) : undefined,
  });
  return li;
}

function listView(): Node[] {
  const entries = currentEntries();
  const open = entries.filter((e) => !e.checked);
  const done = entries.filter((e) => e.checked);
  const extra = pickups();
  const out: Node[] = [];
  if (done.length) {
    const meter = el("progress", { max: entries.length, value: done.length });
    out.push(el("p", { className: "progress" }, `${done.length} of ${entries.length} in the cart`, meter));
  }
  out.push(...byAisle(open, entryRow));
  if (!open.length) out.push(empty(entries.length ? "That's everything." : "Nothing to buy."));
  if (extra.length) out.push(...section("If you're there", extra.map(pickupRow), undefined, "optional"));
  if (done.length) out.push(...section("In the cart", done.map(entryRow), button("link", clearCart, "Clear")));
  return out;
}

function pantryView(): Node[] {
  if (!state.pantry.length) return [empty("Nothing in the Pantry yet.")];
  if (state.pantryOnly) return byAisle(state.pantry.filter((s) => s.state === state.pantryOnly), stapleRow);
  const kept = state.pantry.filter((s) => s.staple !== false);
  const unmarked = kept.filter((s) => s.state === "UNKNOWN").length;
  const setup = unmarked
    ? [el("p", { className: "lead" }, `${unmarked} not marked yet`, button("link", haveTheRest, "We have them"))]
    : [];
  return [...setup, ...byAisle(state.pantry, stapleRow)];
}

/** Sentences, not a dashboard: what's due, what keeps running out, how often things get bought. */
function trendsView(): Node[] {
  const out: Node[] = [];
  const r = state.rhythm;
  if (r?.lastTrip) {
    const ago = (Date.now() - Date.parse(r.lastTrip)) / 86_400_000;
    const last = ago < 1 ? "Last trip today." : ago < 2 ? "Last trip yesterday." : `Last trip ${days(ago)} ago.`;
    const weekly = r.trips4w / 4;
    const often = r.trips4w < 2 ? "" : `About ${weekly >= 1.5 ? Math.round(weekly) + " trips a week" : weekly >= 0.75 ? "one trip a week" : "a trip every other week"}`;
    const day = r.usualDay === null ? "" : (often ? ", mostly " : "Mostly ") + DAYS[r.usualDay];
    out.push(el("p", { className: "lead" }, [often + day, last].filter(Boolean).join(often || day ? ". " : "")));
  }
  const waiting = listed();
  const due = state.stats.filter((s) => s.due);
  const addLink = (s: ItemStats): Node | undefined => (waiting.has(s.id) ? undefined : button("link", () => addItem(s.name), "Add"));
  if (due.length)
    out.push(
      ...section(
        "Due soon",
        due.map((s) =>
          row({
            key: "due" + s.id,
            title: s.name,
            sub: s.usualGap && s.daysSinceBought !== null && s.daysSinceBought !== undefined
              ? `Every ${days(s.usualGap)} or so. It's been ${days(s.daysSinceBought)}.`
              : undefined,
            action: addLink(s),
          }),
        ),
      ),
    );
  const runsOut = state.stats.filter((s) => s.ranOut >= 2).sort((a, b) => b.ranOut - a.ranOut).slice(0, 6);
  if (runsOut.length)
    out.push(
      ...section(
        "Keeps running out",
        runsOut.map((s) =>
          row({
            key: "out" + s.id,
            title: s.name,
            sub: `Out ${times(s.ranOut)}` + (s.daysWithout !== null && s.daysWithout >= 1 ? `, about ${days(s.daysWithout)} without each time` : ""),
          }),
        ),
      ),
    );
  const regular = state.stats.filter((s) => s.bought >= 2 && s.daysBetweenBuys !== null).sort((a, b) => (a.usualGap ?? a.daysBetweenBuys!) - (b.usualGap ?? b.daysBetweenBuys!));
  if (regular.length)
    out.push(
      ...section(
        "How often",
        regular.map((s) =>
          row({ key: "often" + s.id, title: s.name, cls: "freq", trail: "every " + days(s.usualGap ?? s.daysBetweenBuys!) }),
        ),
      ),
    );
  return out.length ? out : [empty("Check back after a few more trips.")];
}

/** The screen's title, as text tabs when there is more than one thing to show. */
function tabs(label: string, items: { name: string; count?: number; on: boolean; pick: () => void }[]): Node {
  const drawn = items.map((t) => {
    const tab = Object.assign(button("", t.pick, t.name), { role: "tab", ariaSelected: String(t.on) });
    if (t.count) tab.append(el("span", { className: "n" }, String(t.count)));
    return tab;
  });
  return el("div", { role: "tablist", ariaLabel: label }, ...drawn);
}

function title(): Node {
  if (!state.lists.length) return el("i", { className: "skel-title" });
  if (state.view === "list") {
    const open = (id: string): number => (state.entries[id] ?? []).filter((e) => !e.checked).length;
    return tabs("Stores", state.lists.map((l) => ({ name: l.name, count: open(l.id), on: l.id === state.list, pick: () => show("list", l.id) })));
  }
  const count = (s: StockState): number => state.pantry.filter((p) => p.state === s).length;
  const filters = (["LOW", "OUT"] as const).filter((s) => count(s));
  if (state.view === "trends" || !filters.length) return el("h1", {}, state.view === "trends" ? "Trends" : "Pantry");
  return tabs("Pantry", [
    { name: "Pantry", on: !state.pantryOnly, pick: () => showOnly(null) },
    ...filters.map((s) => ({ name: WORD[s], count: count(s), on: state.pantryOnly === s, pick: () => showOnly(s) })),
  ]);
}

const VIEWS: Record<View, () => Node[]> = { list: listView, pantry: pantryView, trends: trendsView };
const places = (Object.keys(VIEWS) as View[]).map((v) => {
  const place = button("", () => show(v), icon(v));
  place.append(v.charAt(0).toUpperCase() + v.slice(1));
  $("places").append(place);
  return [v, place] as const;
});

/** Rows waiting for the first load: the shape of a list, gently pulsing. */
const skeleton = (): Node[] =>
  [44, 62, 38, 54, 70, 46].map((width) => {
    const bar = el("i");
    bar.style.width = width + "%";
    return el("div", { className: "skel" }, el("i"), bar);
  });

function draw(): void {
  if (state.pantryOnly && !state.pantry.some((s) => s.state === state.pantryOnly)) state.pantryOnly = null;
  head.replaceChildren(title());
  form.hidden = state.view !== "list" || !state.list;
  if (form.hidden) suggestBox.replaceChildren();
  const loading = state.online ? skeleton() : [empty("Offline. Open this once at home first.")];
  view.replaceChildren(...(state.lists.length ? VIEWS[state.view]() : loading));
  for (const [v, place] of places) place.ariaCurrent = v === state.view ? "page" : null;
  const waiting = state.queue.length;
  status.textContent = !state.online ? (waiting ? `Offline · ${waiting} to send` : "Offline") : waiting ? "Saving" : "";
  status.className = state.online ? "late" : ""; // "Saving" only shows if it takes a while
  notice.hidden = !state.notice;
  if (state.notice) notice.replaceChildren(state.notice.text, button("link", state.notice.undo, "Undo"));
}

/** Redraw, then glide rows that moved and fade in rows that are new. */
function glide(): void {
  const rows = (): HTMLElement[] => [...view.querySelectorAll<HTMLElement>("li[data-key]")];
  for (const li of rows()) for (const running of li.getAnimations()) running.cancel(); // measure where rows really are
  const before = new Map(rows().map((li) => [li.dataset.key, li.getBoundingClientRect().top]));
  draw();
  if (still.matches || !before.size) return;
  for (const li of rows()) {
    const was = before.get(li.dataset.key);
    const moved = was === undefined ? 0 : was - li.getBoundingClientRect().top;
    if (was === undefined) li.animate([{ opacity: 0, transform: "translateY(-8px)" }, {}], { duration: 180, easing: EASE });
    else if (Math.abs(moved) > 1) li.animate([{ transform: `translateY(${moved}px)` }, {}], { duration: 240, easing: EASE });
  }
}

let drawn = "";
let scope = "";

export function render(): void {
  clearTimeout(later);
  const wait = busy() ? 300 : quietUntil - Date.now();
  if (wait > 0) {
    later = window.setTimeout(render, wait);
    return;
  }
  const { view: place, list, pantryOnly, lists, entries, pantry, stats, rhythm, online, queue, notice: note } = state;
  const next = JSON.stringify([place, list, pantryOnly, lists, entries, pantry, stats, rhythm, online, queue.length, note?.text]);
  if (next === drawn) return; // nothing on screen would change
  drawn = next;
  const here = `${place} ${list} ${pantryOnly} ${lists.length}`;
  if (here === scope) return glide();
  scope = here;
  draw();
  if (!still.matches) view.animate([{ opacity: 0, transform: "translateY(6px)" }, {}], { duration: 180, easing: EASE });
}

/** What the add box offers: catalog matches, or what gets bought most while it is empty. */
function suggest(): void {
  const q = input.value.trim().toLowerCase();
  const waiting = listed();
  const often = state.stats.filter((s) => s.bought > 1 && !waiting.has(s.id)).map((s) => s.name);
  const hits = q.length < 2 ? (q || document.activeElement !== input ? [] : often) : state.names.filter((n) => n.toLowerCase().includes(q));
  if (q) hits.sort((a, b) => Number(b.toLowerCase().startsWith(q)) - Number(a.toLowerCase().startsWith(q)));
  suggestBox.replaceChildren(
    ...hits.slice(0, 5).map((name) => {
      const pick = Object.assign(button("body", () => add(name), name), { role: "option" });
      pick.onpointerdown = (event) => event.preventDefault(); // keep the keyboard up
      return el("li", {}, pick);
    }),
  );
}

function add(name: string): void {
  addItem(name);
  input.value = "";
  suggest();
}

export function wireAddBox(): void {
  form.onsubmit = (event) => {
    event.preventDefault();
    add(input.value);
  };
  input.oninput = input.onfocus = suggest;
  input.onblur = () => suggestBox.replaceChildren();
}
