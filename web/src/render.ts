// Draws the three places (List, Pantry, Trends) from the saved state.
import { addItem, clearCart, haveTheRest, show, showOut, tapStaple, toggle } from "./actions";
import { button, el, icon } from "./dom";
import { openEntrySheet, openStapleSheet } from "./sheet";
import { currentEntries, isTemp, state } from "./state";
import type { Entry, ItemStats, Staple, View } from "./types";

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
  /** Makes the whole row a button. */
  tap?: () => void;
  label?: string;
  action?: Node;
  more?: () => void;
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
  if (r.more) li.append(button("more", r.more, icon("more"), "More about " + r.title));
  return li;
}

function section(title: string, rows: Node[], action?: Node): Node[] {
  return [el("h2", {}, title, ...(action ? [action] : [])), el("ul", {}, ...rows)];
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

function entryRow(entry: Entry): HTMLLIElement {
  const li: HTMLLIElement = row({
    key: entry.name.toLowerCase(),
    title: entry.name,
    sub: entry.note,
    trail: entry.quantity > 1 ? "×" + entry.quantity : "",
    cls: (entry.checked ? "done " : "") + (isTemp(entry.id) ? "pending" : ""),
    lead: el("span", { className: "box" }),
    tap: () => {
      quietUntil = Date.now() + 600;
      toggle(entry);
      li.classList.toggle("done", entry.checked);
      li.firstElementChild?.setAttribute("aria-pressed", String(entry.checked));
    },
    more: () => openEntrySheet(entry),
  });
  li.firstElementChild?.setAttribute("aria-pressed", String(entry.checked));
  return li;
}

function stapleRow(staple: Staple): HTMLLIElement {
  const out = staple.state === "OUT";
  return row({
    key: staple.id,
    title: staple.name,
    trail: out ? "Out" : staple.state === "STOCKED" ? "Have" : "",
    cls: out ? "out" : "",
    tap: () => tapStaple(staple),
    label: staple.name + (out ? ", out. Tap if you have it." : ". Tap if you're out."),
    more: () => openStapleSheet(staple),
  });
}

function days(n: number): string {
  const whole = Math.round(n);
  return n < 1 ? "under a day" : whole === 1 ? "a day" : whole + " days";
}

const times = (n: number): string => (n === 1 ? "once" : n + " times");

function trendRow(s: ItemStats): HTMLLIElement {
  const facts: string[] = [];
  if (s.bought) facts.push("bought " + times(s.bought));
  if (s.daysBetweenBuys !== null) facts.push("every " + days(s.daysBetweenBuys));
  if (s.daysItLasts !== null) facts.push("lasts " + days(s.daysItLasts));
  if (s.ranOut) facts.push("ran out " + times(s.ranOut));
  if (s.daysWithout !== null) facts.push(days(s.daysWithout) + " without");
  const line = facts.join(" · ");
  return row({ key: s.id, title: s.name, sub: line.charAt(0).toUpperCase() + line.slice(1) });
}

/** Item ids that are waiting on any list. */
const listed = (): Set<string | undefined> => new Set(Object.values(state.entries).flat().filter((e) => !e.checked).map((e) => e.itemId));

function listView(): Node[] {
  const entries = currentEntries();
  const open = entries.filter((e) => !e.checked);
  const done = entries.filter((e) => e.checked);
  const waiting = listed();
  const low = state.stats.filter((s) => s.due && !waiting.has(s.id));
  const out: Node[] = [];
  if (done.length) {
    const meter = el("progress", { max: entries.length, value: done.length });
    out.push(el("p", { className: "progress" }, `${done.length} of ${entries.length} in the cart`, meter));
  }
  out.push(...byAisle(open, entryRow));
  if (!open.length) out.push(empty(entries.length ? "That's everything." : "Nothing to buy."));
  const lowRow = (s: ItemStats): Node =>
    row({ key: "low" + s.id, title: s.name, sub: "About every " + days(s.runsOutEvery ?? 0), action: button("link", () => addItem(s.name), "Add") });
  if (low.length) out.push(...section("Probably running low", low.map(lowRow)));
  if (done.length) out.push(...section("In the cart", done.map(entryRow), button("link", clearCart, "Clear")));
  return out;
}

function pantryView(): Node[] {
  if (!state.pantry.length) return [empty("Nothing is kept in the Pantry yet.")];
  if (state.outOnly) return byAisle(state.pantry.filter((s) => s.state === "OUT"), stapleRow);
  const unmarked = state.pantry.filter((s) => s.state === "UNKNOWN").length;
  const all = unmarked === state.pantry.length;
  const setup = unmarked
    ? [
        el("p", { className: "lead" }, "Tap anything you're out of. Then:"),
        button("accent", haveTheRest, all ? "We have all of it" : `We have the other ${unmarked}`),
      ]
    : [];
  return [...setup, ...byAisle(state.pantry, stapleRow)];
}

function trendsView(): Node[] {
  return state.stats.length ? [el("ul", {}, ...state.stats.map(trendRow))] : [empty("Nothing yet. This fills in as you shop.")];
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
  const out = state.pantry.filter((s) => s.state === "OUT").length;
  if (state.view === "trends" || !out) return el("h1", {}, state.view === "trends" ? "Trends" : "Pantry");
  return tabs("Pantry", [
    { name: "Pantry", on: !state.outOnly, pick: () => showOut(false) },
    { name: "Out", count: out, on: state.outOnly, pick: () => showOut(true) },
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
  if (state.outOnly && !state.pantry.some((s) => s.state === "OUT")) state.outOnly = false;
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
  const wait = quietUntil - Date.now();
  if (wait > 0) {
    later = window.setTimeout(render, wait);
    return;
  }
  const { view: place, list, outOnly, lists, entries, pantry, stats, online, queue, notice: note } = state;
  const next = JSON.stringify([place, list, outOnly, lists, entries, pantry, stats, online, queue.length, note?.text]);
  if (next === drawn) return; // nothing on screen would change
  drawn = next;
  const here = `${place} ${list} ${outOnly} ${lists.length}`;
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
