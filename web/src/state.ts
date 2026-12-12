// Everything on screen comes from here, and all of it is saved on the phone,
// so the app opens instantly and works with no signal.
import type { Entry, ListSummary, Op, Staple } from "./types";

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
  /** A list id, or PANTRY. */
  tab: load<string | null>("tab", null),
  entries: load<Record<string, Entry[]>>("entries", {}),
  pantry: load<Staple[]>("pantry", []),
  names: load<string[]>("names", []),
  queue: load<Op[]>("queue", []),
  syncedAt: load<number>("syncedAt", 0),
  online: true,
};

const SAVED = ["lists", "tab", "entries", "pantry", "names", "queue", "syncedAt"] as const;

export function save(): void {
  for (const key of SAVED) localStorage.setItem("k2:" + key, JSON.stringify(state[key]));
}

export function currentEntries(): Entry[] {
  return state.tab ? (state.entries[state.tab] ??= []) : [];
}

export const isTemp = (id: string): boolean => id.startsWith("tmp");
