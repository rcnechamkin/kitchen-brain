// What a tap does: change the saved state straight away, queue it for the server.
import { closeTalk } from "./talk";
import { toTop } from "./dom";
import { notify } from "./notice";
import { currentEntries, save, state } from "./state";
import { homeOf, usualStores } from "./stores";
import { sync } from "./sync";
import type { Aisle, Category, Entry, EntryPatch, ItemPatch, ItemSet, ListSummary, Op, PantrySort, Settings, Staple, StockChange, StockState, View } from "./types";

let redraw: () => void = () => {};
export function onAction(fn: () => void): void {
  redraw = fn;
}

/** A stable id for one queued change (8-100 characters the server accepts). Saved with the queue, so it survives the app closing. */
function newRid(): string {
  return "q-" + Date.now().toString(36) + "-" + Math.random().toString(36).slice(2, 12);
}

export function commit(...ops: Op[]): void {
  for (const op of ops) op.rid ??= newRid();
  state.queue.push(...ops);
  recategorize();
  save();
  redraw();
  void sync();
}

const same = (a: string, b: string): boolean => a.toLowerCase() === b.toLowerCase();
const allEntries = (): Entry[] => Object.values(state.entries).flat();
const listOf = (entry: Entry): string | undefined => homeOf(state.entries, entry);
const lower = (name: string): string => name.toLowerCase();

/** Take lines off every list on this phone. */
function drop(gone: (entry: Entry) => boolean): void {
  for (const id of Object.keys(state.entries)) state.entries[id] = (state.entries[id] ?? []).filter((e) => !gone(e));
}

/** Keep the Pantry in step with the list without waiting for the server. */
function mirror(name: string, next: StockState): void {
  const staple = state.pantry.find((s) => same(s.name, name));
  if (staple) staple.state = next;
}

/** In the cart, or back out of it. Ticking it here takes it off the other store's list.
 *  A line shown at this store from another store's list is ticked on its own list, and
 *  stays in this store's cart. */
/** The line as it is now. A sync swaps every line for a new copy, and a row or sheet may still be holding the old one. */
export const lineNow = (entry: Entry): Entry => Object.values(state.entries).flat().find((e) => e.id === entry.id) ?? entry;

export function toggle(line: Entry): void {
  const entry = lineNow(line);
  entry.checked = !entry.checked;
  entry.checkedAt = entry.checked ? new Date().toISOString() : null;
  entry.checkedBy = entry.checked ? (state.me ?? "") : "";
  if (entry.checked && entry.itemId) drop((e) => e !== entry && !e.checked && e.itemId === entry.itemId);
  mirror(entry.name, entry.checked ? "STOCKED" : "OUT");
  const here = state.view === "list" ? state.list : null;
  const away = here && listOf(entry) !== here ? here : undefined;
  if (entry.checked && away) state.tickedAt[entry.id] = away;
  else delete state.tickedAt[entry.id];
  commit({ op: "check", id: entry.id, checked: entry.checked, ...(away ? { at: away } : {}) });
}

/** In this store's cart: its own ticked lines, and lines from other lists ticked here. */
export function cartHere(listId: string): Entry[] {
  const own = (state.entries[listId] ?? []).filter((e) => e.checked);
  const away = Object.entries(state.entries).flatMap(([id, lines]) => (id === listId ? [] : lines.filter((e) => e.checked && state.tickedAt[e.id] === listId)));
  return [...own, ...away];
}

/** Done shopping: say how it went, and only really clear once the message has gone. */
export function clearCart(): void {
  const listId = state.list;
  if (!listId) return;
  const all = currentEntries();
  const done = cartHere(listId);
  const homes = new Map(done.map((e) => [e, listOf(e) ?? listId]));
  const left = all.filter((e) => !e.checked).length;
  drop((e) => done.includes(e));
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
      for (const e of done) {
        state.hidden.delete(e.id);
        const home = homes.get(e) ?? listId;
        state.entries[home] = [...(state.entries[home] ?? []), e];
      }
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
  const listId = state.list;
  const had = (state.entries[listId] ?? []).find((e) => same(e.name, name));
  const wasTicked = !!had?.checked; // addTo puts a ticked one back
  const entry = addTo(listId, name, quantity);
  if (!entry) return;
  // Say what happened, and make a wrong one a single tap to take back (the new row may be below the fold).
  if (!had) notify(`Added ${lower(entry.name)}`, () => undoAdd(listId, entry.name));
  else if (wasTicked) notify(`Put ${lower(had.name)} back on the list`, () => toggle(had));
  else notify(`You've already got ${lower(had.name)} on the list`);
}

/** Take back an add by name: the row may have been swapped for the server's copy since. */
export function undoAdd(listId: string, name: string): void {
  const now = (state.entries[listId] ?? []).find((e) => !e.checked && same(e.name, name));
  if (now) removeEntryQuietly(now);
}

/** An optional pickup went in the cart: it joins the list, already ticked. */
export function pickUp(name: string): void {
  if (!state.list) return;
  const entry = addTo(state.list, name);
  if (entry && !entry.checked) toggle(entry);
}

/** Take a line off the list. Straight after adding it, this is an undo; later, we don't need it. */
export function removeEntry(line: Entry): void {
  const entry = lineNow(line);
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

export function editEntry(line: Entry, patch: EntryPatch): void {
  const entry = lineNow(line);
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
export function moveEntry(line: Entry, to?: string): void {
  const entry = lineNow(line);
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
    if (patch.usualListId !== undefined) Object.assign(row, { usualListId: patch.usualListId, usualListIds: patch.usualListId ? [patch.usualListId] : [] });
    if (patch.usualListIds !== undefined) Object.assign(row, { usualListId: patch.usualListIds[0] ?? null, usualListIds: patch.usualListIds });
  }
  if (patch.categoryId !== undefined) for (const s of staples) s.categoryId = patch.categoryId;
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
    usualListIds: [],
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

export function sortPantry(by: PantrySort): void {
  state.pantrySort = by;
  save();
  toTop();
  redraw();
}

export function find(words: string): void {
  state.find = words;
  redraw();
}

export function showOnly(only: StockState | null): void {
  state.pantryOnly = only;
  toTop();
  redraw();
}

/** Looking at a list: rows the other person adds from now on get a dot until next time. */
export function markSeen(): void {
  if (state.view === "list" && state.list) state.seenAt[state.list] = Date.now();
  save();
}

let onShow: (view: View) => void = () => {};
/** Something to do when a place is opened (the Kern tab checks its kill switch). */
export function whenShown(fn: (view: View) => void): void {
  onShow = fn;
}

export function show(view: View, list = state.list): void {
  markSeen();
  closeTalk();
  if (view !== state.view) onShow(view);
  if (view !== "pantry" || state.view === "pantry") state.find = ""; // tapping Pantry again starts over
  state.view = view;
  state.list = list;
  save();
  toTop();
  redraw();
  void sync();
}

const tmpId = (): string => "tmp" + Date.now().toString(36) + Math.random().toString(36).slice(2, 6);
const clean = (raw: string): string => raw.trim().replace(/\s+/g, " ").slice(0, 40);

/** Each Pantry row's category: its own, else its aisle's, else Other. */
function recategorize(): void {
  if (!state.categories.length) return;
  const byId = new Map(state.categories.map((c) => [c.id, c]));
  const aisles = new Map(state.aisles.map((a) => [a.name, a]));
  const other = state.categories.find((c) => c.name === "Other");
  for (const s of state.pantry) {
    const c = (s.categoryId && byId.get(s.categoryId)) || byId.get(aisles.get(s.aisle)?.categoryId ?? "") || other;
    if (c) Object.assign(s, { category: c.name, categoryPos: c.position });
  }
}

// ---- This phone's settings ----

/** Pasted keys often carry the .env line ("BRAIN_API_KEY=...") or spaces; keep only the key. */
const cleanKey = (raw: string): string => raw.trim().replace(/^BRAIN_API_KEY\s*=\s*/i, "").replace(/\s+/g, "");

/** Opened from the key QR (ops/key-qr.sh) with `#household-key=…`: keep the key, then take it out of the address bar. */
export function keyFromAddress(): void {
  const m = /^#household-key=(.+)$/.exec(location.hash);
  if (!m) return;
  state.key = cleanKey(decodeURIComponent(m[1]!));
  state.locked = false;
  save();
  history.replaceState(null, "", location.pathname + location.search);
}

/** The household key (BRAIN_API_KEY) for this phone; anything waiting is sent with it. */
export function setKey(raw: string): void {
  state.key = cleanKey(raw);
  state.locked = false;
  save();
  redraw();
  void sync();
}

export function setSetting<K extends keyof Settings>(key: K, value: Settings[K]): void {
  state.settings = { ...state.settings, [key]: value };
  save();
  redraw();
}

export function toggleStoreShown(listId: string): void {
  const hidden = state.settings.hiddenStores;
  setSetting("hiddenStores", hidden.includes(listId) ? hidden.filter((id) => id !== listId) : [...hidden, listId]);
}

// ---- Categories ----

const sortCategories = (): void => void state.categories.sort((a, b) => a.position - b.position);

export const currentCategory = (c: Category): Category | undefined =>
  state.categories.find((x) => x.id === c.id) ?? state.categories.find((x) => x.name === c.name);

/** A new category, just before Other. Returns the existing one if the name is taken. */
export function newCategory(raw: string, at?: number, items: string[] = []): Category | undefined {
  const name = clean(raw);
  if (!name) return undefined;
  const taken = state.categories.find((c) => same(c.name, name));
  if (taken) return taken;
  const position = at ?? state.categories.find((c) => c.name === "Other")?.position ?? state.categories.length;
  for (const c of state.categories) if (c.position >= position) c.position++;
  const category: Category = { id: tmpId(), name, position };
  state.categories.push(category);
  sortCategories();
  for (const s of state.pantry) if (items.includes(s.id)) s.categoryId = category.id;
  commit({ op: "catNew", tmp: category.id, name, ...(at === undefined ? {} : { position: at, items }) });
  return category;
}

export function renameCategory(stale: Category, raw: string): boolean {
  const category = currentCategory(stale);
  const name = clean(raw);
  if (!category || !name || name === category.name) return false;
  if (category.name === "Other" || state.categories.some((c) => c !== category && same(c.name, name))) {
    notify(category.name === "Other" ? "Other can't be renamed." : `There's already a category called ${name}.`);
    return false;
  }
  category.name = name;
  commit({ op: "catEdit", id: category.id, name });
  return true;
}

export function shiftCategory(stale: Category, step: -1 | 1): void {
  const category = currentCategory(stale);
  if (!category) return;
  sortCategories();
  const neighbour = state.categories[state.categories.indexOf(category) + step];
  if (!neighbour) return;
  [category.position, neighbour.position] = [neighbour.position, category.position];
  sortCategories();
  commit({ op: "catEdit", id: category.id, shift: step });
}

/** Its things fall back to Other; the notice can put it all back. */
export function deleteCategory(stale: Category): void {
  const category = currentCategory(stale);
  if (!category || category.name === "Other") return;
  const ids = state.pantry.filter((s) => s.category === category.name).map((s) => s.id);
  const { name, position } = category;
  state.categories = state.categories.filter((c) => c !== category);
  for (const a of state.aisles) if (a.categoryId === category.id) a.categoryId = null;
  for (const s of state.pantry) if (s.categoryId === category.id) s.categoryId = null;
  commit({ op: "catDel", id: category.id });
  notify(`Deleted ${name}.` + (ids.length ? ` ${ids.length === 1 ? "One thing" : ids.length + " things"} moved to Other.` : ""), () => {
    newCategory(name, position, ids);
  });
}

/** Which category an aisle's things go in (null = Other). */
export function setAisleCategory(stale: Aisle, categoryId: string | null): void {
  const aisle = current(stale);
  if (!aisle) return;
  aisle.categoryId = categoryId;
  commit({ op: "aisleEdit", id: aisle.id, categoryId });
}

// ---- Stores ----

export const currentStore = (l: ListSummary): ListSummary | undefined =>
  state.lists.find((x) => x.id === l.id) ?? state.lists.find((x) => x.name === l.name);

export const mainStore = (): ListSummary | undefined => state.lists.find((l) => l.main) ?? state.lists[0];

/** A new store tab, at the end (or back where a deleted one was). */
export function newStore(raw: string, at?: number): ListSummary | undefined {
  const name = clean(raw);
  if (!name) return undefined;
  const taken = state.lists.find((l) => same(l.name, name));
  if (taken) {
    notify(`There's already a store called ${taken.name}.`);
    return undefined;
  }
  const store: ListSummary = { id: tmpId(), name, main: false };
  state.lists.splice(at === undefined ? state.lists.length : Math.min(at, state.lists.length), 0, store);
  state.entries[store.id] = [];
  commit({ op: "storeNew", tmp: store.id, name, ...(at === undefined ? {} : { position: at }) });
  return store;
}

export function renameStore(stale: ListSummary, raw: string): boolean {
  const store = currentStore(stale);
  const name = clean(raw);
  if (!store || !name || name === store.name) return false;
  if (state.lists.some((l) => l !== store && same(l.name, name))) {
    notify(`There's already a store called ${name}.`);
    return false;
  }
  store.name = name;
  commit({ op: "storeEdit", id: store.id, name });
  return true;
}

/** One tab earlier (-1) or later (+1). */
export function shiftStore(stale: ListSummary, step: -1 | 1): void {
  const store = currentStore(stale);
  if (!store) return;
  const at = state.lists.indexOf(store);
  const to = at + step;
  if (to < 0 || to >= state.lists.length) return;
  [state.lists[at], state.lists[to]] = [state.lists[to]!, store];
  commit({ op: "storeEdit", id: store.id, shift: step });
}

/** Where voice and Pantry "out" taps go when no store is named. */
export function makeMain(stale: ListSummary): void {
  const store = currentStore(stale);
  if (!store || store.main) return;
  for (const l of state.lists) l.main = l === store;
  commit({ op: "storeEdit", id: store.id, main: true });
}

/** Its unbought lines go to the main store. Undo brings the tab back (the lines stay put). */
export function deleteStore(stale: ListSummary): void {
  const store = currentStore(stale);
  const main = mainStore();
  if (!store || !main || store === main) return;
  const at = state.lists.indexOf(store);
  const target = (state.entries[main.id] ??= []);
  const open = (state.entries[store.id] ?? []).filter((e) => !e.checked && !target.some((t) => same(t.name, e.name)));
  target.push(...open);
  delete state.entries[store.id];
  state.lists = state.lists.filter((l) => l !== store);
  // Out of every thing's set of stores; the next one becomes its usual store.
  for (const row of [...state.pantry, ...Object.values(state.entries).flat()]) {
    const stores = usualStores(row);
    if (!stores.includes(store.id)) continue;
    const rest = stores.filter((id) => id !== store.id);
    Object.assign(row, { usualListIds: rest, usualListId: rest[0] ?? null });
  }
  if (state.list === store.id) state.list = main.id;
  state.settings.hiddenStores = state.settings.hiddenStores.filter((id) => id !== store.id);
  commit({ op: "storeDel", id: store.id });
  const moved = open.length ? ` ${open.length === 1 ? "One thing" : open.length + " things"} moved to ${main.name}.` : "";
  notify(`Deleted ${store.name}.${moved}`, () => void newStore(store.name, at));
}
