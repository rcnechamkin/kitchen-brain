// Everything on screen comes from here, and all of it is saved on the phone,
// so the app opens instantly and works with no signal.
import type { Aisle, Category, Entry, ItemSet, ItemStats, KrogerState, ListSummary, Op, PantrySort, Rhythm, Settings, Shopper, Staple, StockState, Tonight, View } from "./types";

function load<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem("k2:" + key);
    return raw === null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}

const saved = load<View | "trends">("view", "home");

export const DEFAULTS: Settings = {
  theme: "system",
  textSize: "standard",
  openTo: "home",
  look: 3,
  keepAwake: true,
  showPickups: true,
  showDue: true,
  showWho: true,
  showAisle: true,
  hiddenStores: [],
};
const kept = load<Partial<Settings>>("settings", {});
const settings: Settings = { ...DEFAULTS, ...kept, look: DEFAULTS.look };
// Home is new: a phone that never chose where to open starts there, once. A place picked on purpose stays.
if (kept.look === undefined && kept.openTo === "last") settings.openTo = "home";
const opening = settings.openTo === "last" ? (saved === "trends" || saved === "kern" ? "home" : saved) : settings.openTo;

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
  /** Lines ticked in a store other than their own (shown there from another store's list):
   *  entry id -> that store, so they stay in its cart. */
  tickedAt: load<Record<string, string>>("tickedAt", {}),
  /** "Not now" in the review: item id -> the last trip it was put off until after. */
  snoozed: load<Record<string, string>>("snoozed", {}),
  /** The Pantry in A to Z order (nothing to remember), by aisle or by category. */
  pantrySort: load<PantrySort>("pantrySort", "az"),
  /** Tonight's pick and the ranked recipes, as last fetched. */
  tonight: load<Tonight | null>("tonight", null),
  /** Cooking right now, and which step it's on (this phone only). */
  cooking: load<{ day: string; name: string; step: number } | null>("cooking", null),
  /** The household key (BRAIN_API_KEY), sent with every request when set. */
  key: load<string>("key", ""),
  /** Kroger (Fred Meyer): whether it's on, the store, and each open item's product there. */
  kroger: load<KrogerState>("kroger", { status: null, items: {} }),
  /** The server turned this phone away: it needs the household key. */
  locked: false,
  online: true,
  /** Lines cleared on this phone that the server has not been told about yet. */
  hidden: new Set<string>(),
  /** Pantry is showing only what is low, or only what is out. */
  pantryOnly: null as StockState | null,
  /** What's typed in the Pantry's find box. */
  find: "",
  /** The message bar, while it is up. */
  notice: null as { text: string; undo?: () => void; label?: string; more?: { label: string; act: () => void } } | null,
};

const SAVED = [
  "lists", "aisles", "categories", "view", "list", "entries", "pantry", "stats", "rhythm", "sets", "shopping",
  "names", "queue", "syncedAt", "me", "seenAt", "snoozed", "tickedAt", "pantrySort", "settings", "tonight", "cooking", "key", "kroger",
] as const;

export function save(): void {
  for (const key of SAVED) localStorage.setItem("k2:" + key, JSON.stringify(state[key]));
}

export function currentEntries(): Entry[] {
  return state.list ? (state.entries[state.list] ??= []) : [];
}

export const isTemp = (id: string): boolean => id.startsWith("tmp");

/** This phone's date, "2026-12-15": tonight is the phone's tonight, not the server's. */
export const today = (): string => {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};

/** Someone else's name, if a row was added or ticked by them. */
/** Programs that change lists for the household (voice through Gemmy; "Kern" on the wire): not a person, so not
 *  shown as "who" (the owner, 2026-12-16). */
const PROGRAMS = ["kern", "gemmy"];
export const other = (who?: string): string =>
  state.settings.showWho && who && who !== state.me && !PROGRAMS.includes(who.trim().toLowerCase()) ? who : "";

/** Store tabs this phone shows: all but the hidden ones, unless something is still on them. */
export const shownLists = (): ListSummary[] =>
  state.lists.filter((l) => !state.settings.hiddenStores.includes(l.id) || l.id === state.list || (state.entries[l.id] ?? []).some((e) => !e.checked));
