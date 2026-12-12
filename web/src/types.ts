export interface ListSummary {
  id: string;
  name: string;
}

export interface Aisle {
  id: string;
  name: string;
  position: number;
}

/** One line on a shopping list. `id` starts with "tmp" until the server has seen it. */
export interface Entry {
  id: string;
  itemId?: string;
  name: string;
  quantity: number;
  note?: string;
  checked: boolean;
  aisle: string;
  aislePos: number;
  staple?: boolean;
  usualListId?: string | null;
  /** The name the adding phone gave itself; empty for voice. */
  addedBy?: string;
  checkedBy?: string;
  addedAt?: string;
  checkedAt?: string | null;
}

export type StockState = "UNKNOWN" | "STOCKED" | "LOW" | "OUT";

export interface Staple {
  id: string;
  name: string;
  aisle: string;
  aislePos: number;
  state: StockState;
  usualListId?: string | null;
  /** Kept in the Pantry; a low item that isn't is still listed. */
  staple?: boolean;
  usualQuantity?: number;
}

/** Items that go on a list together ("Taco night"). */
export interface ItemSet {
  id: string;
  name: string;
  items: string[];
}

/** Someone ticking things off in a store right now. */
export interface Shopper {
  who: string;
  listId: string;
  list: string;
  since: string;
}

/** How the household shops. */
export interface Rhythm {
  trips4w: number;
  /** 0 = Sunday; null until a day stands out. */
  usualDay: number | null;
  lastTrip: string | null;
}

export interface Added {
  result: "added" | "already_on_list";
  list: string;
  item: Entry;
  known: boolean;
}

/** Buying history for one item. Averages are in days; null until there is enough history. */
export interface ItemStats {
  id: string;
  name: string;
  aisle: string;
  state: StockState;
  bought: number;
  ranOut: number;
  lastBought: string | null;
  lastOut: string | null;
  daysBetweenBuys: number | null;
  daysItLasts: number | null;
  daysWithout: number | null;
  runsOutEvery?: number | null;
  /** Typical gap between recent purchases. */
  usualGap?: number | null;
  /** Days since it was bought or someone said we have it. */
  daysSinceBought?: number | null;
  /** How much recent gaps differ, as a share of the usual one. */
  gapSpread?: number | null;
  /** Last few purchases, oldest first. */
  recent?: string[];
  usualQuantity?: number;
  due?: boolean;
}

/** Changes to the item itself, wherever it is listed. */
export interface ItemPatch {
  name?: string;
  aisleId?: string;
  staple?: boolean;
  usualListId?: string | null;
  usualQuantity?: number;
}

export interface EntryPatch {
  quantity?: number;
  note?: string;
  listId?: string;
}

/** A change made on this phone that the server has not confirmed yet. */
export type Op =
  | { op: "add"; tmp: string; listId: string; item: string; quantity?: number }
  | { op: "check"; id: string; checked: boolean }
  | { op: "del"; id: string }
  | { op: "entry"; id: string; patch: EntryPatch }
  | { op: "item"; id: string; patch: ItemPatch }
  | { op: "stock"; id: string; state: StockChange }
  | { op: "baseline" }
  | { op: "set"; name: string; items: string[] }
  | { op: "unset"; id: string }
  | { op: "done" }
  | { op: "keep"; tmp: string; item: string }
  | { op: "aisleNew"; tmp: string; name: string; position?: number; items?: string[] }
  | { op: "aisleEdit"; id: string; name?: string; shift?: number }
  | { op: "aisleDel"; id: string };

/** UNKNOWN only undoes a tap; HAVE is "we have it" said on purpose. */
export type StockChange = "UNKNOWN" | "STOCKED" | "LOW" | "OUT" | "BOUGHT" | "HAVE";

/** The places in the bottom bar. */
export type View = "list" | "pantry";
