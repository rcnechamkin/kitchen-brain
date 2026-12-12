// Sends queued changes in order, then pulls the latest lists and pantry.
// Offline or server down: the queue simply waits.
import { api, HttpError } from "./api";
import { isTemp, save, state } from "./state";
import { isListTab } from "./types";
import type { Op } from "./types";

let running = false;
let onChange: () => void = () => {};

export function onSyncChange(fn: () => void): void {
  onChange = fn;
}

async function send(op: Op): Promise<void> {
  switch (op.op) {
    case "add": {
      const { item: real } = await api.add(op.listId, op.item);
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
      await api.setStock(op.id, op.state);
      return;
  }
}

export async function sync(): Promise<void> {
  if (running) return;
  running = true;
  try {
    for (let op = state.queue[0]; op; op = state.queue[0]) {
      try {
        await send(op);
      } catch (e) {
        // 4xx: the thing is gone on the server (the other phone cleared it). Drop the change.
        if (!(e instanceof HttpError) || e.status >= 500) throw e;
      }
      state.queue.shift();
      save();
    }
    const lists = await api.lists();
    const details = await Promise.all(lists.map((l) => api.list(l.id)));
    const pantry = await api.pantry();
    const stats = await api.stats();
    const aisles = await api.aisles();
    if (state.queue.length === 0) {
      state.lists = lists;
      state.entries = Object.fromEntries(details.map((d) => [d.id, d.items]));
      state.pantry = pantry;
      state.stats = stats;
      state.aisles = aisles;
      if (state.tab === null || (isListTab(state.tab) && !lists.some((l) => l.id === state.tab))) state.tab = lists[0]?.id ?? null;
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
