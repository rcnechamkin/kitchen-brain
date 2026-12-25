// How a receipt line waiting for review reads on the phone. Pure, so it can be tested alone.
import type { ReceiptAlias, ReceiptLine } from "./types";

const STORES: Record<string, string> = { fred_meyer: "Fred Meyer", costco: "Costco", target: "Target" };

/** `fred_meyer` -> "Fred Meyer", `natural_grocers` -> "Natural grocers". */
export function storeName(key: string): string {
  if (STORES[key]) return STORES[key];
  const words = key.replace(/_/g, " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** Cents as dollars: 499 -> "$4.99". */
export function dollars(cents: number): string {
  return `$${Math.floor(cents / 100)}.${String(cents % 100).padStart(2, "0")}`;
}

let zone = "America/Los_Angeles";

/** The household's zone, from the server (`KB_TZ` via GET /kern): the same one it read a receipt's time in. A bad name is ignored. */
export function setHouseholdZone(tz: string | null | undefined): void {
  if (!tz) return;
  try {
    new Intl.DateTimeFormat("en-US", { timeZone: tz });
    zone = tz;
  } catch {
    // keep the one we have
  }
}

/** The day it was bought, in the household's zone: "Dec 14". */
export function dayLabel(iso: string): string {
  return new Date(iso).toLocaleDateString("en-US", { month: "short", day: "numeric", timeZone: zone });
}

/** "Fred Meyer · Dec 14 · 64OZ · $4.99", leaving out what is missing. */
export function facts(line: ReceiptLine): string {
  return [storeName(line.retailer), dayLabel(line.purchasedAt), line.size, line.priceCents === null ? "" : dollars(line.priceCents)].filter(Boolean).join(" · ");
}

/** One saved answer in words: what the register printed, and what it was taken to be. */
export function aliasLabel(a: ReceiptAlias): string {
  const what = a.kind === "name" ? a.key.slice(a.key.indexOf(":") + 1) : a.kind === "gtin" ? `Product ${a.key}` : `Code ${a.key.slice(a.key.indexOf(":") + 1)}`;
  return `${what} → ${a.itemName ?? "Not an item"}`;
}

/** What the screen says it will do, in the household's words: the item, or "nothing". */
export function summary(line: ReceiptLine): string {
  return line.candidates.length ? "Which one is it?" : "Nothing close in the Pantry.";
}
