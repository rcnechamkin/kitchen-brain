// What a tap does: change the saved state straight away, queue it for the server.
import { currentEntries, save, state } from "./state";
import { sync } from "./sync";
import { PANTRY } from "./types";
import type { Entry, Op, Staple, StockState } from "./types";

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

/** Keep the Pantry in step with the list without waiting for the server. */
function mirror(name: string, next: StockState): void {
  const staple = state.pantry.find((s) => s.name.toLowerCase() === name.toLowerCase());
  if (staple) staple.state = next;
}

export function toggle(entry: Entry): void {
  entry.checked = !entry.checked;
  mirror(entry.name, entry.checked ? "STOCKED" : "OUT");
  commit({ op: "check", id: entry.id, checked: entry.checked });
}

export function clearCart(): void {
  if (!state.tab || state.tab === PANTRY) return;
  const done = currentEntries().filter((e) => e.checked);
  state.entries[state.tab] = currentEntries().filter((e) => !e.checked);
  commit(...done.map((e): Op => ({ op: "del", id: e.id })));
}

export function addItem(raw: string): void {
  const name = raw.trim().replace(/\s+/g, " ");
  if (!name || !state.tab || state.tab === PANTRY) return;
  const same = currentEntries().find((e) => e.name.toLowerCase() === name.toLowerCase());
  if (same) {
    if (same.checked) toggle(same);
    return;
  }
  const tmp = "tmp" + Date.now().toString(36) + Math.random().toString(36).slice(2, 6);
  currentEntries().push({
    id: tmp,
    name: name.charAt(0).toUpperCase() + name.slice(1),
    quantity: 1,
    checked: false,
    aisle: "Just added",
    aislePos: -1,
  });
  mirror(name, "OUT");
  commit({ op: "add", tmp, listId: state.tab, item: name });
}

export function tapStaple(staple: Staple): void {
  const next = staple.state === "OUT" ? "STOCKED" : "OUT";
  staple.state = next;
  commit({ op: "stock", id: staple.id, state: next });
}

export function openTab(tab: string): void {
  state.tab = tab;
  save();
  redraw();
  void sync();
}
