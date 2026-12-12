// Everything on screen comes from here, and all of it is saved on the phone,
// so the app opens instantly and works with no signal.
import type { Aisle, Entry, ItemStats, ListSummary, Op, Rhythm, Staple, StockState, View } from "./types";

function load<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem("k2:" + key);
    return raw === null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}

export const state = {
  lists: load<ListSummary[]>("lists", []),
  aisles: load<Aisle[]>("aisles", []),
  view: load<View>("view", "list"),
  /** The store list showing in the List place. */
  list: load<string | null>("list", null),
  entries: load<Record<string, Entry[]>>("entries", {}),
  pantry: load<Staple[]>("pantry", []),
  stats: load<ItemStats[]>("stats", []),
  rhythm: load<Rhythm | null>("rhythm", null),
  names: load<string[]>("names", []),
  queue: load<Op[]>("queue", []),
  syncedAt: load<number>("syncedAt", 0),
  online: true,
  /** Pantry is showing only what is low, or only what is out. */
  pantryOnly: null as StockState | null,
  /** The undo bar, while it is up. */
  notice: null as { text: string; undo: () => void } | null,
};

const SAVED = ["lists", "aisles", "view", "list", "entries", "pantry", "stats", "rhythm", "names", "queue", "syncedAt"] as const;

export function save(): void {
  for (const key of SAVED) localStorage.setItem("k2:" + key, JSON.stringify(state[key]));
}

export function currentEntries(): Entry[] {
  return state.list ? (state.entries[state.list] ??= []) : [];
}

export const isTemp = (id: string): boolean => id.startsWith("tmp");
