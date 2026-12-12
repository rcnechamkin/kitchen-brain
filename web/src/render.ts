import { addItem, clearCart, openTab, tapStaple, toggle } from "./actions";
import { currentEntries, isTemp, state } from "./state";
import { isListTab, PANTRY, TRENDS } from "./types";
import type { Entry, ItemStats, Staple } from "./types";

type Child = Node | string;

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<HTMLElementTagNameMap[K]> = {},
  ...kids: Child[]
): HTMLElementTagNameMap[K] {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...kids);
  return node;
}

function need<T extends HTMLElement>(id: string): T {
  const node = document.getElementById(id);
  if (!node) throw new Error("missing #" + id);
  return node as T;
}

const tabs = need<HTMLElement>("tabs");
const main = need<HTMLElement>("list");
const status = need<HTMLElement>("status");
const form = need<HTMLFormElement>("add");
const input = need<HTMLInputElement>("item");
const suggestBox = need<HTMLElement>("suggest");

function groupByAisle<T extends { aisle: string; aislePos: number; name: string }>(rows: T[]): Map<string, T[]> {
  const sorted = [...rows].sort((a, b) => a.aislePos - b.aislePos || a.name.localeCompare(b.name));
  const groups = new Map<string, T[]>();
  for (const row of sorted) groups.set(row.aisle, [...(groups.get(row.aisle) ?? []), row]);
  return groups;
}

function tab(label: string, id: string, count: number): HTMLButtonElement {
  const b = el("button", { type: "button" }, label);
  b.setAttribute("role", "tab");
  b.setAttribute("aria-selected", String(state.tab === id));
  if (count) b.append(el("span", { className: "n" }, String(count)));
  b.onclick = () => openTab(id);
  return b;
}

function entryRow(entry: Entry): HTMLLIElement {
  const classes = [entry.checked ? "done" : "", isTemp(entry.id) ? "pending" : ""].join(" ").trim();
  const b = el("button", { type: "button" }, el("span", { className: "box" }), el("span", {}, entry.name));
  if (entry.quantity > 1) b.append(el("span", { className: "qty" }, "×" + entry.quantity));
  b.setAttribute("aria-pressed", String(entry.checked));
  b.onclick = () => toggle(entry);
  return el("li", { className: classes }, b);
}

function stapleRow(staple: Staple): HTMLLIElement {
  const out = staple.state === "OUT";
  const have = staple.state === "STOCKED";
  const b = el("button", { type: "button" }, el("span", { className: "dot" }), el("span", {}, staple.name));
  b.append(el("span", { className: "qty" }, out ? "Out" : have ? "Have it" : ""));
  b.setAttribute("aria-label", staple.name + (out ? ", out. Tap if you have it." : ". Tap if you're out."));
  b.onclick = () => tapStaple(staple);
  return el("li", { className: out ? "out" : have ? "have" : "" }, b);
}

function ago(time: number): string {
  const minutes = Math.round((Date.now() - time) / 60000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return minutes + " min ago";
  return new Date(time).toLocaleString([], { weekday: "short", hour: "numeric", minute: "2-digit" });
}

function renderList(): Node[] {
  const entries = currentEntries();
  const open = entries.filter((e) => !e.checked);
  const done = entries.filter((e) => e.checked);
  const out: Node[] = [];
  for (const [aisle, rows] of groupByAisle(open)) out.push(el("h2", {}, aisle), el("ul", {}, ...rows.map(entryRow)));
  if (!entries.length) out.push(el("p", { className: "empty" }, "Nothing on the list."));
  else if (!open.length) out.push(el("p", { className: "empty" }, "Got everything."));
  if (done.length) {
    const clear = el("button", { type: "button" }, "Clear");
    clear.onclick = clearCart;
    out.push(el("div", { className: "donehead" }, el("h2", {}, "In the cart"), clear), el("ul", {}, ...done.map(entryRow)));
  }
  return out;
}

function renderPantry(): Node[] {
  const out: Node[] = [];
  for (const [aisle, rows] of groupByAisle(state.pantry)) out.push(el("h2", {}, aisle), el("ul", {}, ...rows.map(stapleRow)));
  if (!state.pantry.length) out.push(el("p", { className: "empty" }, "No staples yet."));
  return out;
}

function days(n: number): string {
  if (n < 1) return "under a day";
  const whole = Math.round(n);
  return whole === 1 ? "a day" : whole + " days";
}

function trendRow(s: ItemStats): HTMLLIElement {
  const facts: string[] = [];
  if (s.bought) facts.push(s.bought === 1 ? "Bought once" : `Bought ${s.bought} times`);
  if (s.daysBetweenBuys !== null) facts.push("every " + days(s.daysBetweenBuys));
  if (s.daysItLasts !== null) facts.push("lasts " + days(s.daysItLasts));
  if (s.ranOut) facts.push(s.ranOut === 1 ? "ran out once" : `ran out ${s.ranOut} times`);
  if (s.daysWithout !== null) facts.push(days(s.daysWithout) + " without");
  const text = el("span", { className: "two" }, el("span", {}, s.name), el("small", {}, facts.join(" · ")));
  return el("li", {}, el("div", { className: "static" }, text));
}

function renderTrends(): Node[] {
  if (!state.stats.length) return [el("p", { className: "empty" }, "Nothing yet. This fills in as you shop.")];
  return [el("ul", { className: "trends" }, ...state.stats.map(trendRow))];
}

export function render(): void {
  const listTabs = state.lists.map((l) => tab(l.name, l.id, (state.entries[l.id] ?? []).filter((e) => !e.checked).length));
  const pantryTab = state.lists.length ? [tab("Pantry", PANTRY, state.pantry.filter((s) => s.state === "OUT").length)] : [];
  const trendsTab = state.lists.length ? [tab("Trends", TRENDS, 0)] : [];
  tabs.replaceChildren(...listTabs, ...pantryTab, ...trendsTab);
  form.hidden = !isListTab(state.tab);

  if (!state.lists.length) main.replaceChildren(...[0, 1, 2, 3].map(() => el("div", { className: "skel" })));
  else if (state.tab === PANTRY) main.replaceChildren(...renderPantry());
  else if (state.tab === TRENDS) main.replaceChildren(...renderTrends());
  else main.replaceChildren(...renderList());

  const waiting = state.queue.length;
  status.className = waiting || !state.online ? "waiting" : "";
  if (waiting) status.textContent = `${state.online ? "Sending" : "Offline"} · ${waiting} change${waiting > 1 ? "s" : ""} waiting`;
  else if (!state.online) status.textContent = "Offline · showing your saved list";
  else status.textContent = state.syncedAt ? "Up to date " + ago(state.syncedAt) : "";
}

function suggest(typed: string): void {
  const q = typed.trim().toLowerCase();
  const starts = q.length < 2 ? [] : state.names.filter((n) => n.toLowerCase().startsWith(q));
  const contains = q.length < 2 ? [] : state.names.filter((n) => !n.toLowerCase().startsWith(q) && n.toLowerCase().includes(q));
  suggestBox.replaceChildren(
    ...[...starts, ...contains].slice(0, 6).map((name) => {
      const b = el("button", { type: "button" }, name);
      b.setAttribute("role", "option");
      b.onclick = () => {
        addItem(name);
        input.value = "";
        suggest("");
        input.focus();
      };
      return b;
    }),
  );
}

export function wireAddBox(): void {
  form.onsubmit = (event) => {
    event.preventDefault();
    addItem(input.value);
    input.value = "";
    suggest("");
  };
  input.oninput = () => suggest(input.value);
}
