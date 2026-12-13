// Everything on screen comes from here, and all of it is saved on the phone,
// so the app opens instantly and works with no signal.
import type { Aisle, Category, Entry, ItemSet, ItemStats, ListSummary, Op, PantrySort, Rhythm, Settings, Shopper, Staple, StockState, View } from "./types";

function load<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem("k2:" + key);
    return raw === null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}

const saved = load<View | "trends">("view", "list");

export const DEFAULTS: Settings = {
  theme: "system",
  textSize: "standard",
  openTo: "last",
  keepAwake: true,
  showPickups: true,
  showDue: true,
  showWho: true,
  showAisle: true,
  hiddenStores: [],
};
const settings: Settings = { ...DEFAULTS, ...load<Partial<Settings>>("settings", {}) };
const opening = settings.openTo === "last" ? (saved === "trends" ? "list" : saved) : settings.openTo;

export const state = {
  lists: load<ListSummary[]>("lists", []),
  aisles: load<Aisle[]>("aisles", []),
  categories: load<Category[]>("categories", []),
  view: opening as View,
  settings,
  /** The store list showing in the List place. */
  list: load<string | null>("list", null),
  entries: load<Record<string, Entry[]>>("entries", {}),
  pantry: load<Staple[]>("pantry", []),
  stats: load<ItemStats[]>("stats", []),
  rhythm: load<Rhythm | null>("rhythm", null),
  sets: load<ItemSet[]>("sets", []),
  shopping: load<Shopper[]>("shopping", []),
  names: load<string[]>("names", []),
  queue: load<Op[]>("queue", []),
  syncedAt: load<number>("syncedAt", 0),
  /** What this phone calls itself ("" if they skipped it, null if never asked). */
  me: load<string | null>("me", null),
  /** When each list was last looked at, so rows added since then get a dot. */
  seenAt: load<Record<string, number>>("seenAt", {}),
  /** "Not now" in the review: item id -> the last trip it was put off until after. */
  snoozed: load<Record<string, string>>("snoozed", {}),
  /** The Pantry in A to Z order (nothing to remember), by aisle or by category. */
  pantrySort: load<PantrySort>("pantrySort", "az"),
  online: true,
  /** Lines cleared on this phone that the server has not been told about yet. */
  hidden: new Set<string>(),
  /** Pantry is showing only what is low, or only what is out. */
  pantryOnly: null as StockState | null,
  /** What's typed in the Pantry's find box. */
  find: "",
  /** The message bar, while it is up. */
  notice: null as { text: string; undo?: () => void; label?: string } | null,
};

const SAVED = [
  "lists", "aisles", "categories", "view", "list", "entries", "pantry", "stats", "rhythm", "sets", "shopping",
  "names", "queue", "syncedAt", "me", "seenAt", "snoozed", "pantrySort", "settings",
] as const;

export function save(): void {
  for (const key of SAVED) localStorage.setItem("k2:" + key, JSON.stringify(state[key]));
}

export function currentEntries(): Entry[] {
  return state.list ? (state.entries[state.list] ??= []) : [];
}

export const isTemp = (id: string): boolean => id.startsWith("tmp");

/** Someone else's name, if a row was added or ticked by them. */
export const other = (who?: string): string => (state.settings.showWho && who && who !== state.me ? who : "");

/** Store tabs this phone shows: all but the hidden ones, unless something is still on them. */
export const shownLists = (): ListSummary[] =>
  state.lists.filter((l) => !state.settings.hiddenStores.includes(l.id) || l.id === state.list || (state.entries[l.id] ?? []).some((e) => !e.checked));
