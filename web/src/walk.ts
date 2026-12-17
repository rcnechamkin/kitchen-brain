// The Kroger (Fred Meyer) store's real walking order, prices and what still needs a product
// picked. Pure functions over entries and what Kroger said, so they can be tested alone.
//
// Ordering: the list keeps the household's own aisle headings (and an item stays under the
// aisle someone moved it to), but the headings go in Kroger's order: each one sits at the
// middle Kroger aisle number of its items. A heading with no Kroger number yet (produce,
// unknown items) keeps its place in the learned walk, right after the heading it follows
// there. Inside a heading, items go by Kroger aisle, side, bay and shelf; ones Kroger
// hasn't placed come last, A to Z.
import type { Entry, KInfo, KProduct } from "./types";

/** Kroger's aisle number ("12" -> 12); null for unnumbered places like Produce. */
export function aisleNumber(p?: KProduct | null): number | null {
  const n = p?.aisle?.number?.trim() ?? "";
  return /^\d+$/.test(n) ? Number(n) : null;
}

const num = (s?: string): number => {
  const n = parseInt(s ?? "", 10);
  return Number.isFinite(n) ? n : 0;
};

function median(sorted: number[]): number {
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[mid]! : (sorted[mid - 1]! + sorted[mid]!) / 2;
}

export interface WalkGroup {
  aisle: string;
  entries: Entry[];
}

/** Open lines in Kroger's walking order, under the household's aisle headings. */
export function krogerWalk(entries: Entry[], info: Record<string, KInfo>): WalkGroup[] {
  const product = (e: Entry): KProduct | null => (e.itemId ? info[e.itemId]?.product : undefined) ?? null;
  const groups = new Map<string, { aisle: string; pos: number; entries: Entry[] }>();
  for (const e of entries) {
    const g = groups.get(e.aisle) ?? { aisle: e.aisle, pos: e.aislePos, entries: [] };
    g.pos = Math.min(g.pos, e.aislePos);
    g.entries.push(e);
    groups.set(e.aisle, g);
  }
  const walk = [...groups.values()].sort((a, b) => a.pos - b.pos || a.aisle.localeCompare(b.aisle));
  let last = -Infinity;
  let since = 0;
  const ranked = walk.map((g, i) => {
    const nums = g.entries.map((e) => aisleNumber(product(e))).filter((n): n is number => n !== null).sort((a, b) => a - b);
    if (nums.length) {
      last = median(nums);
      since = 0;
      return { g, rank: last, i };
    }
    since++;
    return { g, rank: last + since / 1000, i };
  });
  ranked.sort((a, b) => a.rank - b.rank || a.i - b.i);
  const shelf = (a: Entry, b: Entry): number => {
    const [pa, pb] = [product(a), product(b)];
    const [na, nb] = [aisleNumber(pa), aisleNumber(pb)];
    if (na === null || nb === null) return (na === null ? 1 : 0) - (nb === null ? 1 : 0) || a.name.localeCompare(b.name);
    return na - nb || (pa?.aisle?.side ?? "").localeCompare(pb?.aisle?.side ?? "") || num(pa?.aisle?.bay) - num(pb?.aisle?.bay)
      || num(pa?.aisle?.shelf) - num(pb?.aisle?.shelf) || a.name.localeCompare(b.name);
  };
  return ranked.map(({ g }) => ({ aisle: g.aisle, entries: [...g.entries].sort(shelf) }));
}

/** "Aisle 12" (or "Produce"); a guess from the top search result reads "Likely aisle 12". */
export function aisleLabel(i?: KInfo | null): string {
  const spot = i?.product.aisle;
  if (!i || !spot) return "";
  const said = /^\d+$/.test(spot.number.trim()) ? `Aisle ${spot.number.trim()}` : spot.description;
  if (!said) return "";
  return i.chosen ? said : `Likely ${said.charAt(0).toLowerCase()}${said.slice(1)}`;
}

export const money = (cents: number): string => "$" + (cents / 100).toFixed(2);

/** "$3.49", or "$2.99 sale" when it's on sale. Empty when Kroger gave no price (or it's over a day old). */
export function priceLabel(p?: KProduct | null): string {
  if (p?.promo) return `${money(p.promo)} sale`;
  return p?.price ? money(p.price) : "";
}

/** "Any brand" on a line whose pick is the cheapest of a search, rather than one product. */
export const brandLabel = (i?: KInfo | null): string => (i?.chosen && i.anyBrand ? "Any brand" : "");

/** Only worth saying when the store has none. */
export const stockLabel = (p?: KProduct | null): string => (p?.stock === "TEMPORARILY_OUT_OF_STOCK" ? "Out at the store" : "");

/** Lines with no product picked yet (a guess doesn't count: the cart only takes picks). */
export const needsPick = (entries: Entry[], info: Record<string, KInfo>): Entry[] =>
  entries.filter((e) => !!e.itemId && !e.id.startsWith("tmp") && !info[e.itemId]?.chosen);

/** What the picked lines probably cost (sale price when there is one, times how many). */
export function estimate(entries: Entry[], info: Record<string, KInfo>): { cents: number; priced: number; unpriced: number } {
  let cents = 0;
  let priced = 0;
  for (const e of entries) {
    const got = e.itemId ? info[e.itemId] : undefined;
    const each = got?.chosen ? (got.product.promo ?? got.product.price ?? 0) : 0;
    if (each > 0) {
      cents += each * Math.max(1, e.quantity);
      priced++;
    }
  }
  return { cents, priced, unpriced: entries.length - priced };
}
