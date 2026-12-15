// Which stores a thing can be bought at. An item has a set of usual stores; none means
// any store. Pure functions over the saved state, so they can be tested on their own.
import type { Entry, ListSummary } from "./types";

interface Usual {
  usualListIds?: string[];
  usualListId?: string | null;
}

/** Its usual stores, first = where "out" files it; [] = any store. Rows saved before sets carry only the one. */
export const usualStores = (row: Usual): string[] => row.usualListIds ?? (row.usualListId ? [row.usualListId] : []);

/** It can be bought at this store: any store, or one of its stores. */
export function sellsAt(row: Usual, listId: string | null): boolean {
  const stores = usualStores(row);
  return !stores.length || (!!listId && stores.includes(listId));
}

/** "Any store", or the stores by name in tab order ("Costco, Target"). */
export function storesLabel(ids: string[], lists: ListSummary[]): string {
  const names = lists.filter((l) => ids.includes(l.id)).map((l) => l.name);
  return names.length ? names.join(", ") : "Any store";
}

/** Tick or untick one store in a set, keeping the order they were picked in. */
export const flipStore = (ids: string[], listId: string): string[] => (ids.includes(listId) ? ids.filter((id) => id !== listId) : [...ids, listId]);

/** Lines waiting on other stores' lists that can be bought at `listId` too: the real lines
 *  (never copies), one per item, first store in tab order, none already on this list.
 *  Lines the server hasn't seen yet are left out until it has. */
export function alsoHere(entries: Record<string, Entry[]>, lists: ListSummary[], listId: string): Entry[] {
  const here = entries[listId] ?? [];
  const taken = new Set(here.map((e) => e.itemId ?? e.name.toLowerCase()));
  const out: Entry[] = [];
  for (const l of lists) {
    if (l.id === listId) continue;
    for (const e of entries[l.id] ?? []) {
      if (e.checked || !e.itemId || e.id.startsWith("tmp") || taken.has(e.itemId) || !sellsAt(e, listId)) continue;
      taken.add(e.itemId);
      out.push(e);
    }
  }
  return out;
}

/** The store a line is on. */
export const homeOf = (entries: Record<string, Entry[]>, entry: Entry): string | undefined =>
  Object.keys(entries).find((id) => entries[id]?.includes(entry));
