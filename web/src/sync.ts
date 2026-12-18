// Sends queued changes in order, then pulls the latest lists and pantry.
// Offline or server down: the queue simply waits.
import { api, HttpError, useRid } from "./api";
import { notify } from "./notice";
import { isTemp, save, state, today } from "./state";
import type { Op } from "./types";

let running = false;
let onChange: () => void = () => {};
let onGuess: (itemId: string, name: string, aisle: string) => void = () => {};

/** A new thing got an aisle the server guessed: show it, with a way to change it. */
export function onGuessed(fn: typeof onGuess): void {
  onGuess = fn;
}

export function onSyncChange(fn: () => void): void {
  onChange = fn;
}

async function send(op: Op): Promise<void> {
  switch (op.op) {
    case "add": {
      if (isTemp(op.listId)) return; // its store was never made
      const { item: real, known } = await api.add(op.listId, op.item, op.quantity);
      if (!known && real.itemId) onGuess(real.itemId, real.name, real.aisle);
      const list = state.entries[op.listId] ?? [];
      const at = list.findIndex((e) => e.id === op.tmp);
      const local = list[at];
      if (local) list[at] = { ...real, checked: local.checked };
      // Later changes to the placeholder now point at the real entry.
      for (const later of state.queue) {
        if ((later.op === "check" || later.op === "del" || later.op === "entry") && later.id === op.tmp) later.id = real.id;
      }
      return;
    }
    case "entry":
      if (!isTemp(op.id)) await api.updateEntry(op.id, op.patch);
      return;
    case "item":
      if (isTemp(op.id) || (op.patch.aisleId && isTemp(op.patch.aisleId)) || (op.patch.categoryId && isTemp(op.patch.categoryId))) return;
      await api.updateItem(op.id, op.patch);
      return;
    case "baseline":
      await api.baseline();
      return;
    case "check":
      if (!isTemp(op.id)) await api.check(op.id, op.checked, op.at && !isTemp(op.at) ? op.at : undefined);
      return;
    case "del":
      if (!isTemp(op.id)) await api.remove(op.id);
      return;
    case "stock":
      if (isTemp(op.id)) return;
      await api.setStock(op.id, op.state);
      return;
    case "set":
      await api.saveSet(op.name, op.items);
      return;
    case "unset":
      await api.deleteSet(op.id);
      return;
    case "done":
      await api.doneShopping();
      return;
    case "aisleNew": {
      const real = await api.createAisle(op.name, op.position, op.items?.filter((id) => !isTemp(id)));
      const local = state.aisles.find((a) => a.id === op.tmp);
      if (local) local.id = real.id;
      for (const later of state.queue) {
        if (later.op === "item" && later.patch.aisleId === op.tmp) later.patch.aisleId = real.id;
        if ((later.op === "aisleEdit" || later.op === "aisleDel") && later.id === op.tmp) later.id = real.id;
      }
      return;
    }
    case "aisleEdit":
      if (isTemp(op.id) || (op.categoryId && isTemp(op.categoryId))) return;
      await api.updateAisle(op.id, { name: op.name, shift: op.shift, ...(op.categoryId === undefined ? {} : { categoryId: op.categoryId }) });
      return;
    case "catNew": {
      const real = await api.createCategory(op.name, op.position, op.items?.filter((id) => !isTemp(id)));
      const local = state.categories.find((c) => c.id === op.tmp);
      if (local) local.id = real.id;
      for (const s of state.pantry) if (s.categoryId === op.tmp) s.categoryId = real.id;
      for (const a of state.aisles) if (a.categoryId === op.tmp) a.categoryId = real.id;
      for (const later of state.queue) {
        if (later.op === "item" && later.patch.categoryId === op.tmp) later.patch.categoryId = real.id;
        if (later.op === "aisleEdit" && later.categoryId === op.tmp) later.categoryId = real.id;
        if ((later.op === "catEdit" || later.op === "catDel") && later.id === op.tmp) later.id = real.id;
      }
      return;
    }
    case "catEdit":
      if (!isTemp(op.id)) await api.updateCategory(op.id, { name: op.name, shift: op.shift });
      return;
    case "catDel":
      if (!isTemp(op.id)) await api.deleteCategory(op.id);
      return;
    case "storeNew": {
      const real = await api.createStore(op.name, op.position);
      const swap = (id: string): string => (id === op.tmp ? real.id : id);
      const local = state.lists.find((l) => l.id === op.tmp);
      if (local) local.id = real.id;
      if (state.entries[op.tmp]) {
        state.entries[real.id] = state.entries[op.tmp]!;
        delete state.entries[op.tmp];
      }
      state.list = state.list && swap(state.list);
      state.settings.hiddenStores = state.settings.hiddenStores.map(swap);
      for (const row of [...state.pantry, ...Object.values(state.entries).flat()]) {
        if (row.usualListId === op.tmp) row.usualListId = real.id;
        if (row.usualListIds) row.usualListIds = row.usualListIds.map(swap);
      }
      for (const later of state.queue) {
        if (later.op === "add") later.listId = swap(later.listId);
        if (later.op === "check" && later.at) later.at = swap(later.at);
        if (later.op === "entry" && later.patch.listId) later.patch.listId = swap(later.patch.listId);
        if (later.op === "item" && later.patch.usualListId) later.patch.usualListId = swap(later.patch.usualListId);
        if (later.op === "item" && later.patch.usualListIds) later.patch.usualListIds = later.patch.usualListIds.map(swap);
        if ((later.op === "storeEdit" || later.op === "storeDel") && later.id === op.tmp) later.id = real.id;
      }
      return;
    }
    case "storeEdit":
      if (!isTemp(op.id)) await api.updateStore(op.id, { name: op.name, shift: op.shift, main: op.main });
      return;
    case "storeDel":
      if (!isTemp(op.id)) await api.deleteStore(op.id);
      return;
    case "aisleDel":
      if (!isTemp(op.id)) await api.deleteAisle(op.id);
      return;
    case "keep": {
      const real = await api.keep(op.item);
      if (!state.names.some((n) => n.toLowerCase() === real.name.toLowerCase())) onGuess(real.id, real.name, real.aisle);
      const local = state.pantry.find((s) => s.id === op.tmp);
      state.pantry = state.pantry.filter((s) => s.id !== op.tmp && s.id !== real.id);
      state.pantry.push(local ? { ...real, state: local.state === "UNKNOWN" ? real.state : local.state } : real);
      for (const later of state.queue) if ((later.op === "stock" || later.op === "item") && later.id === op.tmp) later.id = real.id;
      return;
    }
    case "tonight":
      if (op.recipeId && isTemp(op.recipeId)) return;
      await (op.recipeId ? api.pickTonight(op.day, op.recipeId) : api.clearTonight(op.day));
      return;
    case "recipe": {
      if (op.id && isTemp(op.id)) return;
      const real = op.id ? await api.updateRecipe(op.id, op.body) : await api.createRecipe(op.body);
      for (const later of state.queue) {
        if ((later.op === "recipe" || later.op === "recipeDel") && later.id === op.tmp) later.id = real.id;
        if (later.op === "tonight" && later.recipeId === op.tmp) later.recipeId = real.id;
      }
      return;
    }
    case "recipeDel":
      if (!isTemp(op.id)) await api.deleteRecipe(op.id);
      return;
    case "examples":
      await api.examples();
      return;
  }
}

/** What a change the server turned down was about, in a few words. */
function refused(op: Op, e: HttpError): string | null {
  if (op.op === "del" || op.op === "check" || op.op === "unset" || op.op === "done" || op.op === "aisleDel" || op.op === "catDel" || op.op === "storeDel") return null; // already done elsewhere; nothing lost
  if (e.status === 404) return "Not saved. It was taken off on the other phone.";
  return e.detail ? `Not saved. ${e.detail.charAt(0).toUpperCase() + e.detail.slice(1)}.` : "Not saved.";
}

export async function sync(): Promise<void> {
  if (running) return;
  running = true;
  try {
    for (let op = state.queue[0]; op; op = state.queue[0]) {
      try {
        // The call this change makes (the first await inside send) takes the id with it, on every try.
        useRid(op.rid);
        const sending = send(op);
        useRid(undefined);
        await sending;
      } catch (e) {
        // 4xx: the server won't take it (gone, or not allowed). Drop it and say so.
        // 401 is different: this phone needs the household key. Keep it for later.
        if (!(e instanceof HttpError) || e.status >= 500 || e.status === 401) throw e;
        const said = refused(op, e);
        if (said) notify(said);
      }
      state.queue.shift();
      save();
    }
    const lists = await api.lists();
    const [details, pantry, stats, aisles, categories, rhythm, sets, shopping, tonight] = await Promise.all([
      Promise.all(lists.map((l) => api.list(l.id))),
      api.pantry(),
      api.stats(),
      api.aisles(),
      api.categories(),
      api.rhythm(),
      api.sets(),
      api.shopping(),
      api.tonight(today()),
    ]);
    if (state.queue.length === 0) {
      state.lists = lists;
      state.entries = Object.fromEntries(details.map((d) => [d.id, d.items.filter((e) => !state.hidden.has(e.id))]));
      // Forget where lines were ticked once they're no longer in a cart.
      const inCart = new Set(details.flatMap((d) => d.items.filter((e) => e.checked).map((e) => e.id)));
      for (const id of Object.keys(state.tickedAt)) if (!inCart.has(id)) delete state.tickedAt[id];
      state.pantry = pantry;
      state.stats = stats;
      state.aisles = aisles;
      state.categories = categories;
      state.rhythm = rhythm;
      state.sets = sets;
      state.shopping = shopping;
      state.tonight = tonight;
      if (!lists.some((l) => l.id === state.list)) state.list = lists[0]?.id ?? null;
      for (const l of lists) state.seenAt[l.id] ??= Date.now(); // nothing counts as new on the first look
    }
    state.online = true;
    state.locked = false;
    state.syncedAt = Date.now();
    save();
  } catch (e) {
    // Turned away for want of the key: online, but locked until it's entered in Settings.
    state.locked = e instanceof HttpError && e.status === 401;
    state.online = state.locked;
  } finally {
    running = false;
    onChange();
  }
  if (state.online && !state.locked && state.queue.length) void sync(); // something was queued while we were busy
}

export async function loadNames(): Promise<void> {
  try {
    state.names = await api.itemNames();
    save();
  } catch {
    // keep the saved copy
  }
}
