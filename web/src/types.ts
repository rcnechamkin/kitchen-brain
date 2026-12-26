export interface ListSummary {
  id: string;
  name: string;
  /** The main store: voice and Pantry "out" taps go here when no store is named. */
  main?: boolean;
}

export interface Aisle {
  id: string;
  name: string;
  position: number;
  /** The category its things are in unless they pick their own; null = Other. */
  categoryId?: string | null;
}

/** What kind of thing ("Cleaning & laundry"), whatever store it comes from. */
export interface Category {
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
  /** The first of its usual stores (where "out" files it). */
  usualListId?: string | null;
  /** Its usual stores; [] = any store. */
  usualListIds?: string[];
  /** The list it is on. */
  listId?: string;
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
  category?: string;
  categoryPos?: number;
  /** Set when it picked its own category instead of following its aisle. */
  categoryId?: string | null;
  state: StockState;
  usualListId?: string | null;
  /** Its usual stores; [] = any store. */
  usualListIds?: string[];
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
  /** Its usual stores, first = where "out" files it; [] = any store. */
  usualListIds?: string[];
  usualQuantity?: number;
  /** null = follow its aisle's category again. */
  categoryId?: string | null;
}

export interface EntryPatch {
  quantity?: number;
  note?: string;
  listId?: string;
}

/** A change made on this phone that the server has not confirmed yet. */
type OpBody =
  | { op: "add"; tmp: string; listId: string; item: string; quantity?: number }
  | { op: "check"; id: string; checked: boolean; at?: string }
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
  | { op: "aisleEdit"; id: string; name?: string; shift?: number; categoryId?: string | null }
  | { op: "aisleDel"; id: string }
  | { op: "catNew"; tmp: string; name: string; position?: number; items?: string[] }
  | { op: "catEdit"; id: string; name?: string; shift?: number }
  | { op: "catDel"; id: string }
  | { op: "storeNew"; tmp: string; name: string; position?: number }
  | { op: "storeEdit"; id: string; name?: string; shift?: number; main?: boolean }
  | { op: "storeDel"; id: string }
  | { op: "tonight"; day: string; recipeId: string | null }
  | { op: "recipe"; tmp?: string; id?: string; body: RecipeDraft }
  | { op: "recipeDel"; id: string }
  | { op: "examples" };

/** A queued change. `rid` is chosen when it is queued and sent as X-Request-Id on every try, so a replay after a lost answer is recognised by the server. */
export type Op = OpBody & { rid?: string };

/** How one recipe line stands against the Pantry. */
export type Need = "have" | "low" | "missing" | "check" | "untracked";

export interface RecipeLine {
  /** As written: "2 cups flour". */
  line: string;
  need: Need;
  optional: boolean;
  /** The catalog item it means (exact name or plural only), if any. */
  item: { id: string; name: string; state: StockState; usualListId?: string | null } | null;
}

export interface Recipe {
  id: string;
  name: string;
  lines: RecipeLine[];
  steps: string[];
  serves: string;
  sourceUrl: string;
  /** One of the made-up examples. */
  example: boolean;
  lastMade: string | null;
  /** Start to eating; null when nobody said. */
  minutes?: number | null;
  /** ready: nothing to buy or check; check: nothing to buy; short: something to buy. */
  status: "ready" | "check" | "short";
  have: number;
  low: number;
  missing: number;
  check: number;
  untracked: number;
}

/** A recipe as typed or imported, before the server has matched it. */
export interface RecipeDraft {
  name: string;
  ingredients: string[];
  steps: string[];
  serves: string;
  sourceUrl: string;
  /** Start to eating; null when nobody said. */
  minutes?: number | null;
}

/** Tonight's pick and "what can we make", best first. */
export interface Tonight {
  day: string;
  pick: Recipe | null;
  canMake: Recipe[];
}

/** UNKNOWN only undoes a tap; HAVE is "we have it" said on purpose. */
export type StockChange = "UNKNOWN" | "STOCKED" | "LOW" | "OUT" | "BOUGHT" | "HAVE";

/** The places: Home, the three rooms of Kitchen, and the whole conversation with Gemmy. */
export type View = "home" | "list" | "pantry" | "tonight" | "kern";

/** How the Pantry is grouped. */
export type PantrySort = "az" | "aisle" | "category";

/** This phone's own choices, from Settings. */
export interface Settings {
  theme: "system" | "light" | "dark";
  textSize: "standard" | "large";
  /** Which place the app opens to: the last one used, or always the same. */
  openTo: "last" | "home" | "list" | "pantry" | "tonight";
  /** Which design these settings were last saved under. */
  look: number;
  keepAwake: boolean;
  /** "If you're there": low things worth grabbing. */
  showPickups: boolean;
  /** "N usual things due, Review". */
  showDue: boolean;
  /** Who added or ticked a line, under it. */
  showWho: boolean;
  /** Each Pantry row's aisle under its name. */
  showAisle: boolean;
  /** Stores this phone doesn't show as tabs (still shown while something is on them). */
  hiddenStores: string[];
}

/** Where a product sits in the Kroger store: "Aisle 12" (number "12"), side, bay, shelf. */
export interface KSpot {
  description: string;
  number: string;
  side: string;
  bay: string;
  shelf: string;
}

/** A Kroger (Fred Meyer) product as the household's store has it. Money is in cents. */
export interface KProduct {
  productId: string;
  upc: string;
  brand: string;
  description: string;
  size: string;
  /** Set when Kroger has a picture; the phone loads it from /kroger/img/{productId}. */
  image?: string | null;
  price?: number | null;
  /** Sale price, when lower than the regular one. */
  promo?: number | null;
  /** HIGH, LOW or TEMPORARILY_OUT_OF_STOCK. */
  stock?: string | null;
  aisle?: KSpot | null;
}

/** The product an item means at the Kroger store. With `anyBrand` (the search words) it is
 *  "any brand": today's cheapest in the top result's size. `auto`: nothing was picked, so
 *  it's the default, any brand of the item's name. (`chosen: false`, a guess, is no longer sent.) */
export interface KInfo {
  product: KProduct;
  chosen: boolean;
  anyBrand?: string;
  auto?: boolean;
}

export interface KLocation {
  locationId: string;
  chain: string;
  name: string;
  address: string;
}

/** GET /api/v1/kroger. `enabled` is false (and nothing shows) until the server has Kroger's keys. */
export interface KrogerStatus {
  enabled: boolean;
  store?: { locationId: string; name: string; address: string } | null;
  /** The list that shops at the Kroger store ("Fred Meyer"). */
  listId?: string | null;
  connected?: boolean;
  /** Where the account is connected from (a PC browser, for now). */
  connectUrl?: string;
}

export interface KrogerState {
  status: KrogerStatus | null;
  /** Item id -> its product at the store, for the lines open at the Kroger list. */
  items: Record<string, KInfo>;
}

/** What "Send to cart" did. */
export interface CartReport {
  list: string;
  sent: string[];
  already: string[];
  needPick: string[];
}

/** A receipt line that waits for a person: what the receipt printed, and items it might mean. */
export interface ReceiptLine {
  id: string;
  receiptId: string;
  retailer: string;
  purchasedAt: string;
  name: string;
  raw: string;
  quantity: number;
  size: string;
  priceCents: number | null;
  candidates: { id: string; name: string }[];
}

/** An answer the receipt review was asked to remember: a product, a store code or a printed name, and the item it means. */
export interface ReceiptAlias {
  kind: "gtin" | "code" | "name";
  key: string;
  itemId: string | null;
  itemName: string | null;
  confirmedBy: string;
}

export interface ReceiptReview {
  total: number;
  lines: ReceiptLine[];
}

// ---- Photo receipts (docs/receipts-photo-api.md) ----

export type ScanState = "queued" | "reading" | "extracting" | "ready" | "failed" | "confirmed" | "discarded";

export interface ScanItem {
  id: string;
  name: string;
  how?: "name" | "gtin" | "alias";
}

export interface ScanLine {
  n: number;
  raw: string;
  name: string;
  quantity: number;
  size: string;
  priceCents: number | null;
  code: string | null;
  item: ScanItem | null;
  certain: boolean;
  candidates: { id: string; name: string }[];
  flags: ("price" | "name" | "arithmetic" | "model")[];
  onList: { list: string } | null;
  ignored: boolean;
}

export interface ScanProposal {
  retailer: string | null;
  purchasedAt: string | null;
  time: string | null;
  totalCents: number | null;
  subtotalCents: number | null;
  sumCents: number;
  checks: { store: "ok" | "missing"; date: "ok" | "missing" | "odd"; arithmetic: "ok" | "off" | "unknown" };
  model: "off" | "used" | "failed" | "skipped";
  sameTrip: { receiptId: string; retailer: string; purchasedAt: string; lines: number } | null;
  lines: ScanLine[];
}

export interface ScanView {
  id: string;
  state: ScanState;
  step: string;
  createdAt: string;
  error: string | null;
  receiptId: string | null;
  proposal: ScanProposal | null;
}

export interface CaptureInfo {
  enabled: boolean;
  reason: string | null;
  maxBytes: number;
}

export type ConfirmLine =
  | { n: number; action: "item"; itemId: string; name?: string; quantity?: number; priceCents?: number | null; remember?: boolean }
  | { n: number; action: "ignore"; remember?: boolean }
  | { n: number; action: "new"; itemName: string; name?: string; quantity?: number; priceCents?: number | null };

export interface ConfirmBody {
  retailer: string | null;
  purchasedAt: string | null;
  time: string | null;
  totalCents: number | null;
  lines: ConfirmLine[];
}

export interface ConfirmResult {
  receiptId: string;
  duplicate: boolean;
  counts: { bought: number; covered: number; ignored: number; created: number };
  ticked: string[];
  stocked: string[];
  lines: { n: number; status: "bought" | "covered" | "ignored"; item: { id: string; name: string } | null }[];
}
