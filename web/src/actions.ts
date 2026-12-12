// What a tap does: change the saved state straight away, queue it for the server.
import { currentEntries, save, state } from "./state";
import { sync } from "./sync";
import { isListTab } from "./types";
import type { Entry, EntryPatch, ItemPatch, Op, Staple, StockState } from "./types";

let redraw: () => void = () => {};
export function onAction(fn: () => void): void {
  redraw = fn;
}

function commit(...ops: Op[]): void {
  state.queue.push(...ops);
  save();
  redraw();
  void sync();
}

const same = (a: string, b: string): boolean => a.toLowerCase() === b.toLowerCase();
const allEntries = (): Entry[] => Object.values(state.entries).flat();

/** Keep the Pantry in step with the list without waiting for the server. */
function mirror(name: string, next: StockState): void {
  const staple = state.pantry.find((s) => same(s.name, name));
  if (staple) staple.state = next;
}

export function toggle(entry: Entry): void {
  entry.checked = !entry.checked;
  mirror(entry.name, entry.checked ? "STOCKED" : "OUT");
  commit({ op: "check", id: entry.id, checked: entry.checked });
}

export function clearCart(): void {
  if (!isListTab(state.tab)) return;
  const done = currentEntries().filter((e) => e.checked);
  state.entries[state.tab] = currentEntries().filter((e) => !e.checked);
  commit(...done.map((e): Op => ({ op: "del", id: e.id })));
}

export function addTo(listId: string, raw: string): void {
  const name = raw.trim().replace(/\s+/g, " ");
  if (!name) return;
  const entries = (state.entries[listId] ??= []);
  const existing = entries.find((e) => same(e.name, name));
  if (existing) {
    if (existing.checked) toggle(existing);
    return;
  }
  const tmp = "tmp" + Date.now().toString(36) + Math.random().toString(36).slice(2, 6);
  entries.push({
    id: tmp,
    name: name.charAt(0).toUpperCase() + name.slice(1),
    quantity: 1,
    checked: false,
    aisle: "Just added",
    aislePos: -1,
  });
  mirror(name, "OUT");
  commit({ op: "add", tmp, listId, item: name });
}

export function addItem(raw: string): void {
  if (isListTab(state.tab)) addTo(state.tab, raw);
}

/** Take a line off the list. Straight after adding it, this is an undo. */
export function removeEntry(entry: Entry): void {
  for (const [listId, entries] of Object.entries(state.entries)) {
    state.entries[listId] = entries.filter((e) => e !== entry);
  }
  if (!entry.checked && !allEntries().some((e) => !e.checked && same(e.name, entry.name))) mirror(entry.name, "UNKNOWN");
  commit({ op: "del", id: entry.id });
}

export function editEntry(entry: Entry, patch: EntryPatch): void {
  if (patch.quantity !== undefined) entry.quantity = patch.quantity;
  if (patch.note !== undefined) entry.note = patch.note;
  if (patch.listId !== undefined) {
    for (const [listId, entries] of Object.entries(state.entries)) {
      state.entries[listId] = entries.filter((e) => e !== entry);
    }
    const target = (state.entries[patch.listId] ??= []);
    if (!target.some((e) => same(e.name, entry.name))) target.push(entry);
  }
  commit({ op: "entry", id: entry.id, patch });
}

/** Rename, re-aisle, keep in the Pantry, usual store: applies everywhere the item shows. */
export function editItem(itemId: string, current: { name: string; aisle: string; aislePos: number }, patch: ItemPatch): void {
  const aisle = patch.aisleId ? state.aisles.find((a) => a.id === patch.aisleId) : undefined;
  const shown = [...allEntries().filter((e) => e.itemId === itemId), ...state.pantry.filter((s) => s.id === itemId)];
  for (const row of shown) {
    if (patch.name) row.name = patch.name;
    if (aisle) Object.assign(row, { aisle: aisle.name, aislePos: aisle.position });
    if (patch.usualListId !== undefined) row.usualListId = patch.usualListId;
  }
  for (const entry of allEntries()) if (entry.itemId === itemId && patch.staple !== undefined) entry.staple = patch.staple;
  if (patch.staple === false) state.pantry = state.pantry.filter((s) => s.id !== itemId);
  if (patch.staple === true && !state.pantry.some((s) => s.id === itemId)) {
    const listed = allEntries().find((e) => e.itemId === itemId);
    state.pantry.push({
      id: itemId,
      name: patch.name ?? current.name,
      aisle: aisle?.name ?? current.aisle,
      aislePos: aisle?.position ?? current.aislePos,
      state: listed ? (listed.checked ? "STOCKED" : "OUT") : "UNKNOWN",
    });
  }
  commit({ op: "item", id: itemId, patch });
}

export function tapStaple(staple: Staple): void {
  const next = staple.state === "OUT" ? "STOCKED" : "OUT";
  staple.state = next;
  commit({ op: "stock", id: staple.id, state: next });
}

/** Bought without it ever being on a list (or without checking it off). */
export function boughtStaple(staple: Staple): void {
  staple.state = "STOCKED";
  for (const [listId, entries] of Object.entries(state.entries)) {
    state.entries[listId] = entries.filter((e) => e.checked || e.itemId !== staple.id);
  }
  commit({ op: "stock", id: staple.id, state: "BOUGHT" });
}

/** First-time setup: everything not marked yet is in the house. */
export function haveTheRest(): void {
  for (const staple of state.pantry) if (staple.state === "UNKNOWN") staple.state = "STOCKED";
  commit({ op: "baseline" });
}

export function openTab(tab: string): void {
  state.tab = tab;
  save();
  redraw();
  void sync();
}
