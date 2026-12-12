// What a tap does: change the saved state straight away, queue it for the server.
import { currentEntries, save, state } from "./state";
import { sync } from "./sync";
import type { Entry, EntryPatch, ItemPatch, Op, Staple, StockState, View } from "./types";

/** Pantry taps go Have, Low, Out, Have, the way things run down. */
const NEXT: Record<StockState, "STOCKED" | "LOW" | "OUT"> = { UNKNOWN: "LOW", STOCKED: "LOW", LOW: "OUT", OUT: "STOCKED" };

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

/** Take lines off every list on this phone. */
function drop(gone: (entry: Entry) => boolean): void {
  for (const id of Object.keys(state.entries)) state.entries[id] = (state.entries[id] ?? []).filter((e) => !gone(e));
}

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
  if (!state.list) return;
  const all = currentEntries();
  state.entries[state.list] = all.filter((e) => !e.checked);
  commit(...all.filter((e) => e.checked).map((e): Op => ({ op: "del", id: e.id })));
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
  if (state.list) addTo(state.list, raw);
}

let noticeTimer = 0;

/** Say what just happened and offer to take it back for a few seconds. */
function notify(text: string, undo: () => void): void {
  const clear = (): void => {
    clearTimeout(noticeTimer);
    state.notice = null;
  };
  clear();
  state.notice = { text, undo: () => (clear(), undo()) };
  noticeTimer = window.setTimeout(() => (clear(), redraw()), 6000);
}

/** Take a line off the list. Straight after adding it, this is an undo. */
export function removeEntry(entry: Entry): void {
  const listId = Object.keys(state.entries).find((id) => state.entries[id]?.includes(entry));
  if (listId && !entry.checked) {
    notify("Removed " + entry.name, () => {
      addTo(listId, entry.name);
      const back = state.entries[listId]?.find((e) => same(e.name, entry.name));
      if (back && (entry.quantity > 1 || entry.note)) editEntry(back, { quantity: entry.quantity, note: entry.note ?? "" });
    });
  }
  drop((e) => e === entry);
  if (!entry.checked && !allEntries().some((e) => !e.checked && same(e.name, entry.name))) mirror(entry.name, "UNKNOWN");
  commit({ op: "del", id: entry.id });
}

export function editEntry(entry: Entry, patch: EntryPatch): void {
  if (patch.quantity !== undefined) entry.quantity = patch.quantity;
  if (patch.note !== undefined) entry.note = patch.note;
  if (patch.listId !== undefined) {
    drop((e) => e === entry);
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
  const next = NEXT[staple.state];
  staple.state = next;
  if (next !== "OUT") drop((e) => !e.checked && e.itemId === staple.id);
  commit({ op: "stock", id: staple.id, state: next });
}

/** Bought without it being on a list (or without checking it off). */
export function bought(itemId: string): void {
  const staple = state.pantry.find((s) => s.id === itemId);
  if (staple) staple.state = "STOCKED";
  if (staple?.staple === false) state.pantry = state.pantry.filter((s) => s !== staple); // was only listed for being low
  const stat = state.stats.find((s) => s.id === itemId);
  if (stat) Object.assign(stat, { due: false, daysSinceBought: 0 });
  drop((e) => !e.checked && e.itemId === itemId);
  commit({ op: "stock", id: itemId, state: "BOUGHT" });
}

/** First-time setup: everything not marked yet is in the house. */
export function haveTheRest(): void {
  for (const staple of state.pantry) if (staple.state === "UNKNOWN") staple.state = "STOCKED";
  commit({ op: "baseline" });
}

export function showOnly(only: StockState | null): void {
  state.pantryOnly = only;
  scrollTo(0, 0);
  redraw();
}

export function show(view: View, list = state.list): void {
  state.view = view;
  state.list = list;
  save();
  scrollTo(0, 0);
  redraw();
  void sync();
}
