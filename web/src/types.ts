export interface ListSummary {
  id: string;
  name: string;
}

/** One line on a shopping list. `id` starts with "tmp" until the server has seen it. */
export interface Entry {
  id: string;
  itemId?: string;
  name: string;
  quantity: number;
  checked: boolean;
  aisle: string;
  aislePos: number;
}

export type StockState = "UNKNOWN" | "STOCKED" | "OUT";

export interface Staple {
  id: string;
  name: string;
  aisle: string;
  aislePos: number;
  state: StockState;
}

export interface Added {
  result: "added" | "already_on_list";
  list: string;
  item: Entry;
  known: boolean;
}

/** A change made on this phone that the server has not confirmed yet. */
export type Op =
  | { op: "add"; tmp: string; listId: string; item: string }
  | { op: "check"; id: string; checked: boolean }
  | { op: "del"; id: string }
  | { op: "stock"; id: string; state: "STOCKED" | "OUT" };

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
}

export const PANTRY = "pantry";
export const TRENDS = "trends";
export const isListTab = (tab: string | null): tab is string => tab !== null && tab !== PANTRY && tab !== TRENDS;
