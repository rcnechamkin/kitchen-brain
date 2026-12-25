import { state } from "./state";
import type { Added, Aisle, CaptureInfo, CartReport, Category, ConfirmBody, ConfirmResult, Entry, KInfo, KLocation, KProduct, KrogerStatus, EntryPatch, ItemPatch, ItemSet, ItemStats, ListSummary, ReceiptAlias, ReceiptReview, Recipe, RecipeDraft, Rhythm, ScanView, Shopper, Staple, StockChange, Tonight } from "./types";

export class HttpError extends Error {
  constructor(
    public status: number,
    public detail = "",
  ) {
    super("http " + status);
  }
}

function headers(): Record<string, string> {
  const h: Record<string, string> = { "X-Who": encodeURIComponent(state.me ?? "") };
  if (state.key) h["X-API-Key"] = state.key;
  return h;
}

/** A request still unanswered after this long is given up. Without it a hung connection (a tunnel, a captive
 *  portal) would keep the one running sync waiting for minutes and nothing queued would be sent meanwhile.
 *  The change stays in the queue and is tried again, with the same effect as any lost answer. */
export const limits = { timeoutMs: 20_000 };

/** The id the next call sends as X-Request-Id; taken (and cleared) by the very next call, synchronously. */
let nextRid: string | undefined;
export function useRid(rid: string | undefined): void {
  nextRid = rid;
}

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers_ = headers();
  const rid = nextRid;
  nextRid = undefined;
  if (rid && method !== "GET") headers_["X-Request-Id"] = rid;
  if (body !== undefined) headers_["Content-Type"] = "application/json";
  const cut = new AbortController();
  const timer = setTimeout(() => cut.abort(), limits.timeoutMs);
  try {
    const res = await fetch("/api/v1" + path, { method, headers: headers_, body: body === undefined ? undefined : JSON.stringify(body), signal: cut.signal });
    if (!res.ok) {
      const said = (await res.json().catch(() => ({}))) as { detail?: string };
      throw new HttpError(res.status, said.detail ?? "");
    }
    return (await res.json()) as T;
  } finally {
    clearTimeout(timer);
  }
}

export function authHeaders(): Record<string, string> {
  return headers();
}

/** The one cart send in flight (or lost): taps while it is unanswered reuse its id, so a double tap or a retry after a
 *  timeout is one add on the server (`requestId` replays). Cleared when the server answers; a new tap then gets a new id. */
let cartTry: { id: string; again: boolean; at: number } | null = null;
const CART_TRY_MS = 5 * 60_000;
function newCartId(): string {
  return "cart-" + Date.now().toString(36) + "-" + Math.random().toString(36).slice(2, 12);
}

export const api = {
  lists: () => call<ListSummary[]>("GET", "/lists"),
  list: (id: string) => call<{ id: string; name: string; items: Entry[] }>("GET", `/lists/${id}`),
  aisles: () => call<Aisle[]>("GET", "/aisles"),
  createAisle: (name: string, position?: number, items?: string[]) => call<Aisle>("POST", "/aisles", { name, position, items }),
  updateAisle: (id: string, change: { name?: string; shift?: number; categoryId?: string | null }) => call<Aisle>("PATCH", `/aisles/${id}`, change),
  categories: () => call<Category[]>("GET", "/categories"),
  createCategory: (name: string, position?: number, items?: string[]) => call<Category>("POST", "/categories", { name, position, items }),
  updateCategory: (id: string, change: { name?: string; shift?: number }) => call<Category>("PATCH", `/categories/${id}`, change),
  deleteCategory: (id: string) => call<unknown>("DELETE", `/categories/${id}`),
  createStore: (name: string, position?: number) => call<ListSummary>("POST", "/lists", { name, position }),
  updateStore: (id: string, change: { name?: string; shift?: number; main?: boolean }) => call<ListSummary>("PATCH", `/lists/${id}`, change),
  deleteStore: (id: string) => call<{ name: string; position: number; movedTo: string; moved: number }>("DELETE", `/lists/${id}`),
  deleteAisle: (id: string) => call<unknown>("DELETE", `/aisles/${id}`),
  add: (listId: string, item: string, quantity?: number) => call<Added>("POST", `/lists/${listId}/items`, { item, quantity }),
  /** `at`: the store it was ticked in, when the line is on another store's list. */
  check: (entryId: string, checked: boolean, at?: string) => call<unknown>("PATCH", `/entries/${entryId}`, { checked, at }),
  updateEntry: (entryId: string, patch: EntryPatch) => call<unknown>("PATCH", `/entries/${entryId}`, patch),
  remove: (entryId: string) => call<unknown>("DELETE", `/entries/${entryId}`),
  updateItem: (itemId: string, patch: ItemPatch) => call<unknown>("PATCH", `/items/${itemId}`, patch),
  itemNames: () => call<string[]>("GET", "/items"),
  pantry: () => call<Staple[]>("GET", "/stock"),
  keep: (item: string) => call<Staple>("POST", "/stock", { item }),
  stats: () => call<ItemStats[]>("GET", "/stats"),
  rhythm: () => call<Rhythm>("GET", "/rhythm"),
  setStock: (itemId: string, state: StockChange) => call<unknown>("POST", `/stock/${itemId}`, { state }),
  baseline: () => call<unknown>("POST", "/stock/baseline"),
  sets: () => call<ItemSet[]>("GET", "/sets"),
  saveSet: (name: string, items: string[]) => call<ItemSet>("POST", "/sets", { name, items }),
  deleteSet: (id: string) => call<unknown>("DELETE", `/sets/${id}`),
  shopping: () => call<Shopper[]>("GET", "/shopping"),
  doneShopping: () => call<unknown>("DELETE", "/shopping"),
  tonight: (day: string) => call<Tonight>("GET", `/tonight?day=${day}`),
  pickTonight: (day: string, recipeId: string) => call<Tonight>("PUT", "/tonight", { day, recipeId }),
  clearTonight: (day: string) => call<Tonight>("DELETE", `/tonight?day=${day}`),
  createRecipe: (body: RecipeDraft) => call<Recipe>("POST", "/recipes", body),
  updateRecipe: (id: string, body: RecipeDraft) => call<Recipe>("PUT", `/recipes/${id}`, body),
  deleteRecipe: (id: string) => call<unknown>("DELETE", `/recipes/${id}`),
  examples: () => call<{ added: number }>("POST", "/recipes/examples"),
  importRecipe: (url: string) => call<RecipeDraft>("POST", "/recipes/import", { url }),
  kern: () => call<{ origin: string | null; tz?: string }>("GET", "/kern"),
  kroger: () => call<KrogerStatus>("GET", "/kroger"),
  krogerItems: () => call<{ listId: string | null; items: Record<string, KInfo> }>("GET", "/kroger/items"),
  krogerSearch: (q: string) => call<{ products: KProduct[] }>("GET", `/kroger/search?q=${encodeURIComponent(q)}`),
  /** One product, or `anyBrand`: the cheapest of what these search words turn up, each time. */
  krogerChoose: (itemId: string, choice: { productId: string } | { anyBrand: string }) => call<KInfo>("PUT", `/kroger/choices/${itemId}`, choice),
  krogerForget: (itemId: string) => call<unknown>("DELETE", `/kroger/choices/${itemId}`),
  krogerLocations: (zip: string) => call<{ locations: KLocation[] }>("GET", `/kroger/locations?zip=${encodeURIComponent(zip)}`),
  setKrogerStore: (change: { locationId?: string; listId?: string }) => call<KrogerStatus>("PUT", "/kroger/store", change),
  krogerDisconnect: () => call<unknown>("DELETE", "/kroger/account"),
  /** Adds to the household's Kroger cart only; checkout stays in Kroger's app. */
  krogerCart: async (again = false): Promise<CartReport> => {
    if (!cartTry || cartTry.again !== again || Date.now() - cartTry.at > CART_TRY_MS) cartTry = { id: newCartId(), again, at: Date.now() };
    try {
      const report = await call<CartReport>("POST", "/kroger/cart", { again, requestId: cartTry.id });
      cartTry = null;
      return report;
    } catch (e) {
      // The server answered (an error): that attempt is over. No answer at all (timeout, offline): the next tap is the same one.
      if (e instanceof HttpError) cartTry = null;
      throw e;
    }
  },
  /** Receipt lines waiting for a person. */
  receiptReview: () => call<ReceiptReview>("GET", "/receipts/review"),
  /** `remember`: save the answer for the same product, code and printed name. Off unless the person ticks it. */
  confirmReceiptLine: (id: string, itemId: string, remember = false) => call<unknown>("POST", `/receipts/lines/${id}/confirm`, { itemId, remember }),
  receiptAliases: () => call<{ aliases: ReceiptAlias[] }>("GET", "/receipts/aliases"),
  forgetReceiptAlias: (a: { kind: string; key: string }) => call<unknown>("DELETE", `/receipts/aliases?kind=${encodeURIComponent(a.kind)}&key=${encodeURIComponent(a.key)}`),
  ignoreReceiptLine: (id: string) => call<unknown>("POST", `/receipts/lines/${id}/ignore`, {}),
  /** Photo receipts (docs/receipts-photo-api.md). */
  capture: () => call<CaptureInfo>("GET", "/receipts/capture"),
  scans: () => call<{ scans: ScanView[] }>("GET", "/receipts/scans"),
  scan: (id: string) => call<ScanView>("GET", `/receipts/scans/${id}`),
  receiptItems: (q: string) => call<{ items: { id: string; name: string }[] }>("GET", `/receipts/items?q=${encodeURIComponent(q)}`),
  confirmScan: (id: string, body: ConfirmBody) => call<ConfirmResult>("POST", `/receipts/scans/${id}/confirm`, body),
  discardScan: (id: string) => call<unknown>("POST", `/receipts/scans/${id}/discard`, {}),
  undoReceipt: (id: string) => call<unknown>("POST", `/receipts/${id}/undo`, {}),
  itemPrices: (id: string) => call<{ prices: { retailer: string; day: string; cents: number; quantity: number; size: string }[] }>("GET", `/items/${id}/prices`),
  /** The export, fetched with the key (a plain link can't send it). */
  exportFile: async (): Promise<Blob> => {
    const res = await fetch("/api/v1/export", { headers: headers() });
    if (!res.ok) throw new HttpError(res.status);
    return res.blob();
  },
};
