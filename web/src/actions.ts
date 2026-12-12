// What a tap does: change the saved state straight away, queue it for the server.
import { notify } from "./notice";
import { currentEntries, save, state } from "./state";
import { sync } from "./sync";
import type { Aisle, Entry, EntryPatch, ItemPatch, ItemSet, Op, Staple, StockChange, StockState, View } from "./types";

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
const listOf = (entry: Entry): string | undefined => Object.keys(state.entries).find((id) => state.entries[id]?.includes(entry));
const lower = (name: string): string => name.charAt(0).toLowerCase() + name.slice(1);

/** Take lines off every list on this phone. */
function drop(gone: (entry: Entry) => boolean): void {
  for (const id of Object.keys(state.entries)) state.entries[id] = (state.entries[id] ?? []).filter((e) => !gone(e));
}

/** Keep the Pantry in step with the list without waiting for the server. */
function mirror(name: string, next: StockState): void {
  const staple = state.pantry.find((s) => same(s.name, name));
  if (staple) staple.state = next;
}

/** In the cart, or back out of it. Ticking it here takes it off the other store's list. */
export function toggle(entry: Entry): void {
  entry.checked = !entry.checked;
  entry.checkedAt = entry.checked ? new Date().toISOString() : null;
  entry.checkedBy = entry.checked ? (state.me ?? "") : "";
  if (entry.checked && entry.itemId) drop((e) => e !== entry && !e.checked && e.itemId === entry.itemId);
  mirror(entry.name, entry.checked ? "STOCKED" : "OUT");
  commit({ op: "check", id: entry.id, checked: entry.checked });
}

/** Done shopping: say how it went, and only really clear once the message has gone. */
export function clearCart(): void {
  const listId = state.list;
  if (!listId) return;
  const all = currentEntries();
  const done = all.filter((e) => e.checked);
  const left = all.length - done.length;
  state.entries[listId] = all.filter((e) => !e.checked);
  for (const e of done) state.hidden.add(e.id); // until the server has them gone too
  const times = done.map((e) => Date.parse(e.checkedAt ?? "")).filter((t) => !Number.isNaN(t));
  const minutes = times.length > 1 ? Math.round((Math.max(...times) - Math.min(...times)) / 60_000) : 0;
  const words = [
    `Done. ${done.length === 1 ? "One thing" : done.length + " things"}${minutes >= 2 ? ` in ${minutes} minutes` : ""}.`,
    left ? `${left === 1 ? "One" : left} left for next time.` : "",
  ];
  notify(
    words.filter(Boolean).join(" "),
    () => {
      for (const e of done) state.hidden.delete(e.id);
      state.entries[listId] = [...(state.entries[listId] ?? []), ...done];
    },
    () => commit(...done.map((e): Op => ({ op: "del", id: e.id })), { op: "done" }),
  );
  save();
  redraw();
}

/** "2 oat milk", "oat milk x2" -> name and how many. */
export function parseQuantity(raw: string): { name: string; quantity?: number } {
  const text = raw.trim().replace(/\s+/g, " ");
  const front = /^(\d{1,2})\s*[x×]?\s+(.+)$/i.exec(text);
  const back = /^(.+?)\s+[x×]\s*(\d{1,2})$/i.exec(text);
  const [name, count] = front ? [front[2]!, front[1]!] : back ? [back[1]!, back[2]!] : [text, ""];
  const quantity = Math.min(99, Number(count));
  return quantity >= 1 ? { name, quantity } : { name: text };
}

export function addTo(listId: string, raw: string, quantity?: number): Entry | undefined {
  const name = raw.trim().replace(/\s+/g, " ");
  if (!name) return;
  const entries = (state.entries[listId] ??= []);
  const existing = entries.find((e) => same(e.name, name));
  if (existing) {
    if (existing.checked) toggle(existing);
    if (quantity && quantity !== existing.quantity) editEntry(existing, { quantity });
    return existing;
  }
  const tmp = "tmp" + Date.now().toString(36) + Math.random().toString(36).slice(2, 6);
  const usual = state.pantry.find((s) => same(s.name, name))?.usualQuantity ?? 1;
  const entry: Entry = {
    id: tmp,
    name: name.charAt(0).toUpperCase() + name.slice(1),
    quantity: quantity ?? usual,
    checked: false,
    aisle: "Just added",
    aislePos: -1,
    addedBy: state.me ?? "",
    addedAt: new Date().toISOString(),
  };
  entries.push(entry);
  mirror(name, "OUT");
  commit({ op: "add", tmp, listId, item: name, quantity });
  return entry;
}

export function addItem(raw: string): void {
  if (!state.list) return;
  const { name, quantity } = parseQuantity(raw);
  addTo(state.list, name, quantity);
}

/** An optional pickup went in the cart: it joins the list, already ticked. */
export function pickUp(name: string): void {
  if (!state.list) return;
  const entry = addTo(state.list, name);
  if (entry && !entry.checked) toggle(entry);
}

/** Take a line off the list. Straight after adding it, this is an undo; later, we don't need it. */
export function removeEntry(entry: Entry): void {
  const listId = listOf(entry);
  if (listId && !entry.checked) {
    notify("Removed " + lower(entry.name), () => {
      addTo(listId, entry.name, entry.quantity);
      const back = state.entries[listId]?.find((e) => same(e.name, entry.name));
      if (back && entry.note) editEntry(back, { note: entry.note });
    });
  }
  drop((e) => e === entry);
  if (!entry.checked && !allEntries().some((e) => !e.checked && same(e.name, entry.name))) mirror(entry.name, "STOCKED");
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

/** The other store, when there are exactly two. */
export const otherList = (listId?: string): string | undefined =>
  state.lists.length === 2 ? state.lists.find((l) => l.id !== listId)?.id : undefined;

/** Swipe "Move": to the other store, with a way back. */
export function moveEntry(entry: Entry, to?: string): void {
  const from = listOf(entry);
  const target = to ?? otherList(from);
  if (!from || !target) return;
  const name = state.lists.find((l) => l.id === target)?.name ?? "";
  editEntry(entry, { listId: target });
  notify(`Moved ${lower(entry.name)} to ${name}`, () => editEntry(entry, { listId: from }));
}

/** Where an aisle falls in the store walk, on the server's 0-1000 scale. */
const walkPos = (position: number): number =>
  Math.round((1000 * position) / Math.max(1, ...state.aisles.map((a) => a.position)));

/** Pantry rows sort by an aisle's place in the walk; list lines by the 0-1000 walk. */
function placeRows(from: string, to: Aisle): void {
  for (const s of state.pantry) if (s.aisle === from) Object.assign(s, { aisle: to.name, aislePos: to.position });
  for (const e of allEntries()) if (e.aisle === from) Object.assign(e, { aisle: to.name, aislePos: walkPos(to.position) });
}

const sortAisles = (): void => void state.aisles.sort((a, b) => a.position - b.position);

/** The aisle as it is now: a sync swaps in fresh copies (and a new one's real id). */
export const current = (aisle: Aisle): Aisle | undefined =>
  state.aisles.find((a) => a.id === aisle.id) ?? state.aisles.find((a) => a.name === aisle.name);

/** "Garage shelf": a new aisle, just before Other. Returns the existing one if the name is taken. */
export function newAisle(raw: string, at?: number, items: string[] = []): Aisle | undefined {
  const name = raw.trim().replace(/\s+/g, " ").slice(0, 40);
  if (!name) return undefined;
  const taken = state.aisles.find((a) => same(a.name, name));
  if (taken) return taken;
  const position = at ?? state.aisles.find((a) => a.name === "Other")?.position ?? state.aisles.length;
  for (const a of state.aisles) if (a.position >= position) a.position++;
  for (const s of state.pantry) if (s.aislePos >= position) s.aislePos++;
  const aisle: Aisle = { id: "tmp" + Date.now().toString(36) + Math.random().toString(36).slice(2, 6), name, position };
  state.aisles.push(aisle);
  sortAisles();
  commit({ op: "aisleNew", tmp: aisle.id, name, ...(at === undefined ? {} : { position: at, items }) });
  return aisle;
}

export function renameAisle(stale: Aisle, raw: string): boolean {
  const aisle = current(stale);
  if (!aisle) return false;
  const name = raw.trim().replace(/\s+/g, " ").slice(0, 40);
  if (!name || name === aisle.name) return false;
  if (aisle.name === "Other" || state.aisles.some((a) => a !== aisle && same(a.name, name))) {
    notify(aisle.name === "Other" ? "Other can't be renamed." : `There's already an aisle called ${name}.`);
    return false;
  }
  const was = aisle.name;
  aisle.name = name;
  placeRows(was, aisle);
  commit({ op: "aisleEdit", id: aisle.id, name });
  return true;
}

/** One step earlier (-1) or later (+1) in the store walk. */
export function shiftAisle(stale: Aisle, step: -1 | 1): void {
  const aisle = current(stale);
  if (!aisle) return;
  sortAisles();
  const neighbour = state.aisles[state.aisles.indexOf(aisle) + step];
  if (!neighbour) return;
  [aisle.position, neighbour.position] = [neighbour.position, aisle.position];
  placeRows(aisle.name, aisle);
  placeRows(neighbour.name, neighbour);
  sortAisles();
  commit({ op: "aisleEdit", id: aisle.id, shift: step });
}

/** Its things go to Other; the notice can put it all back. */
export function deleteAisle(stale: Aisle): void {
  const aisle = current(stale);
  if (!aisle) return;
  const other = state.aisles.find((a) => a.name === "Other");
  if (!other || aisle === other) return;
  const ids = [
    ...new Set([...state.pantry.filter((s) => s.aisle === aisle.name).map((s) => s.id), ...allEntries().filter((e) => e.aisle === aisle.name).flatMap((e) => (e.itemId ? [e.itemId] : []))]),
  ];
  const { name, position } = aisle;
  placeRows(name, other);
  state.aisles = state.aisles.filter((a) => a !== aisle);
  commit({ op: "aisleDel", id: aisle.id });
  notify(`Deleted ${name}.` + (ids.length ? ` ${ids.length === 1 ? "One thing" : ids.length + " things"} moved to Other.` : ""), () => {
    const back = newAisle(name, position, ids);
    if (back) for (const id of ids) for (const row of [...state.pantry, ...allEntries()]) if (row.id === id || ("itemId" in row && row.itemId === id)) {
      Object.assign(row, { aisle: back.name, aislePos: "itemId" in row ? walkPos(back.position) : back.position });
    }
    save();
    redraw();
  });
}

/** Rename, re-aisle, keep in the Pantry, usual store or quantity: applies everywhere the item shows. */
export function editItem(itemId: string, current: { name: string; aisle: string; aislePos: number }, patch: ItemPatch): void {
  const aisle = patch.aisleId ? state.aisles.find((a) => a.id === patch.aisleId) : undefined;
  const entries = allEntries().filter((e) => e.itemId === itemId);
  const staples = state.pantry.filter((s) => s.id === itemId);
  for (const row of [...entries, ...staples]) {
    if (patch.name) row.name = patch.name;
    if (patch.usualListId !== undefined) row.usualListId = patch.usualListId;
  }
  if (aisle) {
    for (const e of entries) Object.assign(e, { aisle: aisle.name, aislePos: walkPos(aisle.position) });
    for (const s of staples) Object.assign(s, { aisle: aisle.name, aislePos: aisle.position });
  }
  if (patch.usualQuantity !== undefined) {
    for (const s of staples) s.usualQuantity = patch.usualQuantity;
    for (const e of entries) if (!e.checked) e.quantity = Math.max(e.quantity, patch.usualQuantity);
    const stat = state.stats.find((s) => s.id === itemId);
    if (stat) stat.usualQuantity = patch.usualQuantity;
  }
  for (const entry of entries) if (patch.staple !== undefined) entry.staple = patch.staple;
  if (patch.staple === false) state.pantry = state.pantry.filter((s) => s.id !== itemId);
  if (patch.staple === true && !state.pantry.some((s) => s.id === itemId)) {
    const listed = entries[0];
    state.pantry.push({
      id: itemId,
      name: patch.name ?? current.name,
      aisle: aisle?.name ?? current.aisle,
      aislePos: aisle?.position ?? state.aisles.find((a) => a.name === current.aisle)?.position ?? 0,
      state: listed ? (listed.checked ? "STOCKED" : "OUT") : "UNKNOWN",
    });
  }
  commit({ op: "item", id: itemId, patch });
}

const WORDS: Record<StockState, string> = { UNKNOWN: "not marked", STOCKED: "have", LOW: "low", OUT: "out" };

/** Keep something in the Pantry from a search that didn't find it; Out if asked. */
export function keepInPantry(raw: string, out = false): void {
  const name = raw.trim();
  if (!name) return;
  const tmp = "tmp" + Date.now().toString(36) + Math.random().toString(36).slice(2, 6);
  const known = state.names.find((n) => same(n, name));
  const guess = state.aisles.find((a) => a.name === "Other");
  const staple: Staple = {
    id: tmp,
    name: known ?? name.charAt(0).toUpperCase() + name.slice(1),
    aisle: guess?.name ?? "Other",
    aislePos: guess?.position ?? 999,
    state: "UNKNOWN",
    staple: true,
    usualListId: null,
    usualQuantity: 1,
  };
  state.pantry.push(staple);
  state.find = "";
  commit({ op: "keep", tmp, item: name });
  if (out) setStock(staple, "OUT");
}

/** Change a Pantry row's stock, with a way back. */
export function setStock(staple: Staple, next: Exclude<StockState, "UNKNOWN">): void {
  const before = staple.state;
  const change = (to: StockState): void => {
    staple.state = to;
    if (to !== "OUT") drop((e) => !e.checked && e.itemId === staple.id);
    commit({ op: "stock", id: staple.id, state: to as StockChange });
  };
  change(next);
  notify(`${staple.name}: ${WORDS[next]}`, () => change(before));
}

/** A Pantry tap says it ran out, or that it's back. */
export function tapStaple(staple: Staple): void {
  setStock(staple, staple.state === "OUT" ? "STOCKED" : "OUT");
}

/** Bought without it being on a list (or without checking it off). */
export function bought(itemId: string): void {
  restocked(itemId, "BOUGHT");
}

/** "We have it", said on purpose (the review's Have it): the item's clock starts again. */
export function haveIt(itemId: string): void {
  restocked(itemId, "HAVE");
}

function restocked(itemId: string, how: "BOUGHT" | "HAVE"): void {
  const staple = state.pantry.find((s) => s.id === itemId);
  if (staple) staple.state = "STOCKED";
  if (staple?.staple === false) state.pantry = state.pantry.filter((s) => s !== staple); // was only listed for being low
  const stat = state.stats.find((s) => s.id === itemId);
  if (stat) Object.assign(stat, { due: false, daysSinceBought: 0 });
  drop((e) => !e.checked && e.itemId === itemId);
  commit({ op: "stock", id: itemId, state: how });
}

/** First-time setup: everything not marked yet is in the house. */
export function haveTheRest(): void {
  for (const staple of state.pantry) if (staple.state === "UNKNOWN") staple.state = "STOCKED";
  commit({ op: "baseline" });
}

/** "Not now" in the review: hide it until after the next trip. */
export function snooze(itemId: string): void {
  state.snoozed[itemId] = state.rhythm?.lastTrip ?? "";
  save();
  redraw();
}

export const snoozed = (itemId: string): boolean =>
  itemId in state.snoozed && state.snoozed[itemId] === (state.rhythm?.lastTrip ?? "");

/** Put a saved set on the current list, with a way back. */
export function addSet(set: ItemSet): void {
  const listId = state.list;
  if (!listId) return;
  const before = new Set((state.entries[listId] ?? []).filter((e) => !e.checked).map((e) => e.name.toLowerCase()));
  const added = set.items.map((name) => addTo(listId, name)).filter((e): e is Entry => !!e && !before.has(e.name.toLowerCase()));
  notify(`Added ${set.name}`, () => added.forEach(removeEntryQuietly));
}

function removeEntryQuietly(entry: Entry): void {
  drop((e) => e === entry);
  commit({ op: "del", id: entry.id });
}

export function saveSet(name: string, items: string[]): void {
  const clean = name.trim().replace(/\s+/g, " ");
  if (!clean || !items.length) return;
  state.sets = [...state.sets.filter((s) => !same(s.name, clean)), { id: "tmp-set", name: clean, items }];
  notify(`Saved ${clean}`);
  commit({ op: "set", name: clean, items });
}

export function deleteSet(set: ItemSet): void {
  state.sets = state.sets.filter((s) => s !== set);
  notify(`Deleted ${set.name}`, () => saveSet(set.name, set.items));
  if (set.id !== "tmp-set") commit({ op: "unset", id: set.id });
}

export function setMe(name: string): void {
  state.me = name.trim().slice(0, 30);
  save();
  redraw();
}

export function dismissHint(): void {
  state.hinted = true;
  save();
  redraw();
}

export function sortPantry(by: "az" | "aisle"): void {
  state.pantrySort = by;
  save();
  scrollTo(0, 0);
  redraw();
}

export function find(words: string): void {
  state.find = words;
  redraw();
}

export function showOnly(only: StockState | null): void {
  state.pantryOnly = only;
  scrollTo(0, 0);
  redraw();
}

/** Looking at a list: rows the other person adds from now on get a dot until next time. */
export function markSeen(): void {
  if (state.view === "list" && state.list) state.seenAt[state.list] = Date.now();
  save();
}

export function show(view: View, list = state.list): void {
  markSeen();
  if (view !== "pantry" || state.view === "pantry") state.find = ""; // tapping Pantry again starts over
  state.view = view;
  state.list = list;
  save();
  scrollTo(0, 0);
  redraw();
  void sync();
}
