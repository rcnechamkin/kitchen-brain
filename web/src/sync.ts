// Sends queued changes in order, then pulls the latest lists and pantry.
// Offline or server down: the queue simply waits.
import { api, HttpError } from "./api";
import { notify } from "./notice";
import { isTemp, save, state } from "./state";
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
      if (isTemp(op.id) || (op.patch.aisleId && isTemp(op.patch.aisleId))) return;
      await api.updateItem(op.id, op.patch);
      return;
    case "baseline":
      await api.baseline();
      return;
    case "check":
      if (!isTemp(op.id)) await api.check(op.id, op.checked);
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
      if (!isTemp(op.id)) await api.updateAisle(op.id, { name: op.name, shift: op.shift });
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
  }
}

/** What a change the server turned down was about, in a few words. */
function refused(op: Op, e: HttpError): string | null {
  if (op.op === "del" || op.op === "check" || op.op === "unset" || op.op === "done" || op.op === "aisleDel") return null; // already done elsewhere; nothing lost
  if (e.status === 404) return "Not saved. It was taken off on the other phone.";
  return e.detail ? `Not saved. ${e.detail.charAt(0).toUpperCase() + e.detail.slice(1)}.` : "Not saved.";
}

export async function sync(): Promise<void> {
  if (running) return;
  running = true;
  try {
    for (let op = state.queue[0]; op; op = state.queue[0]) {
      try {
        await send(op);
      } catch (e) {
        // 4xx: the server won't take it (gone, or not allowed). Drop it and say so.
        if (!(e instanceof HttpError) || e.status >= 500) throw e;
        const said = refused(op, e);
        if (said) notify(said);
      }
      state.queue.shift();
      save();
    }
    const lists = await api.lists();
    const [details, pantry, stats, aisles, rhythm, sets, shopping] = await Promise.all([
      Promise.all(lists.map((l) => api.list(l.id))),
      api.pantry(),
      api.stats(),
      api.aisles(),
      api.rhythm(),
      api.sets(),
      api.shopping(),
    ]);
    if (state.queue.length === 0) {
      state.lists = lists;
      state.entries = Object.fromEntries(details.map((d) => [d.id, d.items.filter((e) => !state.hidden.has(e.id))]));
      state.pantry = pantry;
      state.stats = stats;
      state.aisles = aisles;
      state.rhythm = rhythm;
      state.sets = sets;
      state.shopping = shopping;
      if (!lists.some((l) => l.id === state.list)) state.list = lists[0]?.id ?? null;
      for (const l of lists) state.seenAt[l.id] ??= Date.now(); // nothing counts as new on the first look
    }
    state.online = true;
    state.syncedAt = Date.now();
    save();
  } catch {
    state.online = false;
  } finally {
    running = false;
    onChange();
  }
  if (state.online && state.queue.length) void sync(); // something was queued while we were busy
}

export async function loadNames(): Promise<void> {
  try {
    state.names = await api.itemNames();
    save();
  } catch {
    // keep the saved copy
  }
}
