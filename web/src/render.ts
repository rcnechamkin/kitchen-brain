// Draws the three places (List, Pantry, Trends) from the saved state.
import { addItem, clearCart, haveTheRest, show, tapStaple, toggle } from "./actions";
import { button, el, icon } from "./dom";
import { openEntrySheet, openStapleSheet } from "./sheet";
import { currentEntries, isTemp, state } from "./state";
import type { Entry, ItemStats, Staple, View } from "./types";

const $ = <T extends HTMLElement = HTMLElement>(id: string): T => document.getElementById(id) as T;
const head = $("head");
const view = $("view");
const places = $("places");
const status = $("status");
const form = $<HTMLFormElement>("add");
const input = $<HTMLInputElement>("item");
const suggestBox = $("suggest");

interface Row {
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
  if (s.bought) facts.push("Bought " + times(s.bought));
  if (s.daysBetweenBuys !== null) facts.push("every " + days(s.daysBetweenBuys));
  if (s.daysItLasts !== null) facts.push("lasts " + days(s.daysItLasts));
  if (s.ranOut) facts.push("ran out " + times(s.ranOut));
  if (s.daysWithout !== null) facts.push(days(s.daysWithout) + " without");
  const line = facts.join(" · ");
  return row({ title: s.name, sub: line.charAt(0).toUpperCase() + line.slice(1) });
}

function listView(): Node[] {
  const entries = currentEntries();
  const open = entries.filter((e) => !e.checked);
  const done = entries.filter((e) => e.checked);
  const listed = new Set(Object.values(state.entries).flat().filter((e) => !e.checked).map((e) => e.itemId));
  const low = state.stats.filter((s) => s.due && !listed.has(s.id));
  const out: Node[] = [];
  if (done.length) {
    const meter = el("progress", { max: entries.length, value: done.length });
    out.push(el("p", { className: "progress" }, `${done.length} of ${entries.length} in the cart`, meter));
  }
  out.push(...byAisle(open, entryRow));
  if (!open.length) out.push(empty(entries.length ? "That's everything." : "Nothing to buy."));
  const lowRow = (s: ItemStats): Node =>
    row({ title: s.name, sub: "About every " + days(s.runsOutEvery ?? 0), action: button("link", () => addItem(s.name), "Add") });
  if (low.length) out.push(...section("Probably running low", low.map(lowRow)));
  if (done.length) out.push(...section("In the cart", done.map(entryRow), button("link", clearCart, "Clear")));
  return out;
}

function pantryView(): Node[] {
  if (!state.pantry.length) return [empty("Nothing is kept in the Pantry yet.")];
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

function storeTabs(): Node {
  const tabs = state.lists.map((l) => {
    const open = (state.entries[l.id] ?? []).filter((e) => !e.checked).length;
    const tab = button("", () => show("list", l.id), l.name);
    Object.assign(tab, { role: "tab", ariaSelected: String(l.id === state.list) });
    if (open) tab.append(el("span", { className: "n" }, String(open)));
    return tab;
  });
  return el("div", { role: "tablist", ariaLabel: "Stores" }, ...tabs);
}

const PLACES: [View, string, () => Node[]][] = [
  ["list", "List", listView],
  ["pantry", "Pantry", pantryView],
  ["trends", "Trends", trendsView],
];

function statusWords(): string {
  const waiting = state.queue.length;
  if (!state.online) return waiting ? `Offline · ${waiting} to send` : "Offline";
  return waiting ? "Saving" : "";
}

export function render(): void {
  clearTimeout(later);
  const wait = quietUntil - Date.now();
  if (wait > 0) {
    later = window.setTimeout(render, wait);
    return;
  }
  const [, title, draw] = PLACES.find(([v]) => v === state.view) ?? PLACES[0]!;
  const onList = state.view === "list";
  head.replaceChildren(onList ? storeTabs() : el("h1", {}, title));
  form.hidden = !onList || !state.list;
  if (form.hidden) suggestBox.replaceChildren();
  view.replaceChildren(...(state.lists.length ? draw() : [empty(state.online ? "Getting your lists" : "Offline. Open this once at home first.")]));
  places.replaceChildren(
    ...PLACES.map(([v, label]) => {
      const place = button("", () => show(v), icon(v));
      place.append(label);
      if (v === state.view) place.ariaCurrent = "page";
      return place;
    }),
  );
  status.textContent = statusWords();
}

function suggest(typed: string): void {
  const q = typed.trim().toLowerCase();
  const hits = q.length < 2 ? [] : state.names.filter((n) => n.toLowerCase().includes(q));
  hits.sort((a, b) => Number(b.toLowerCase().startsWith(q)) - Number(a.toLowerCase().startsWith(q)));
  suggestBox.replaceChildren(
    ...hits.slice(0, 5).map((name) => el("li", {}, Object.assign(button("", () => add(name), name), { role: "option" }))),
  );
}

function add(name: string): void {
  addItem(name);
  input.value = "";
  suggest("");
  input.focus();
}

export function wireAddBox(): void {
  form.onsubmit = (event) => {
    event.preventDefault();
    add(input.value);
  };
  input.oninput = () => suggest(input.value);
}
