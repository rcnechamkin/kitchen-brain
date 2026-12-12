import type { Added, Aisle, Entry, EntryPatch, ItemPatch, ItemStats, ListSummary, Rhythm, Staple, StockChange } from "./types";

export class HttpError extends Error {
  constructor(public status: number) {
    super("http " + status);
  }
}

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch("/api/v1" + path, {
    method,
    headers: body === undefined ? {} : { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!res.ok) throw new HttpError(res.status);
  return (await res.json()) as T;
}

export const api = {
  lists: () => call<ListSummary[]>("GET", "/lists"),
  list: (id: string) => call<{ id: string; name: string; items: Entry[] }>("GET", `/lists/${id}`),
  aisles: () => call<Aisle[]>("GET", "/aisles"),
  add: (listId: string, item: string) => call<Added>("POST", `/lists/${listId}/items`, { item }),
  check: (entryId: string, checked: boolean) => call<unknown>("PATCH", `/entries/${entryId}`, { checked }),
  updateEntry: (entryId: string, patch: EntryPatch) => call<unknown>("PATCH", `/entries/${entryId}`, patch),
  remove: (entryId: string) => call<unknown>("DELETE", `/entries/${entryId}`),
  updateItem: (itemId: string, patch: ItemPatch) => call<unknown>("PATCH", `/items/${itemId}`, patch),
  itemNames: () => call<string[]>("GET", "/items"),
  pantry: () => call<Staple[]>("GET", "/stock"),
  stats: () => call<ItemStats[]>("GET", "/stats"),
  rhythm: () => call<Rhythm>("GET", "/rhythm"),
  setStock: (itemId: string, state: StockChange) => call<unknown>("POST", `/stock/${itemId}`, { state }),
  baseline: () => call<unknown>("POST", "/stock/baseline"),
};
