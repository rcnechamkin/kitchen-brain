// node --test (type stripping): how a receipt line waiting for review reads.
import { test } from "node:test";
import assert from "node:assert/strict";
import { aliasLabel, dayLabel, dollars, facts, storeName, summary } from "../src/receipt-lines.ts";
import type { ReceiptLine } from "../src/types.ts";

const line = (more: Partial<ReceiptLine> = {}): ReceiptLine => ({
  id: "l1", receiptId: "r1", retailer: "fred_meyer", purchasedAt: "2026-12-15T01:42:00Z", name: "OATLY OAT MILK", raw: "OATLY OAT MILK 64OZ 0019064664101 4.99 F",
  quantity: 1, size: "64OZ", priceCents: 499, candidates: [], ...more,
});

test("store names read the way people say them", () => {
  assert.equal(storeName("fred_meyer"), "Fred Meyer");
  assert.equal(storeName("costco"), "Costco");
  assert.equal(storeName("natural_grocers"), "Natural grocers");
});

test("prices are cents shown as dollars", () => {
  assert.equal(dollars(499), "$4.99");
  assert.equal(dollars(5), "$0.05");
  assert.equal(dollars(123456), "$1234.56");
});

test("the day is the household's day, not the phone's", () => {
  // 01:42 UTC on the 15th is the evening of the 14th in Portland.
  assert.equal(dayLabel("2026-12-15T01:42:00Z"), "Dec 14");
});

test("the facts line leaves out what is missing", () => {
  assert.equal(facts(line()), "Fred Meyer · Dec 14 · 64OZ · $4.99");
  assert.equal(facts(line({ size: "", priceCents: null })), "Fred Meyer · Dec 14");
});

test("the screen asks a question only when it has something to offer", () => {
  assert.equal(summary(line()), "Nothing close in the Pantry.");
  assert.equal(summary(line({ candidates: [{ id: "i1", name: "Oat Milk" }] })), "Which one is it?");
});

test("a saved answer reads as what the register printed and what it means", () => {
  assert.equal(aliasLabel({ kind: "name", key: "fred_meyer:oatly oat milk", itemId: "i1", itemName: "Oat Milk", confirmedBy: "Sam" }), "oatly oat milk → Oat Milk");
  assert.equal(aliasLabel({ kind: "code", key: "costco_item:1850733", itemId: "i2", itemName: "Toilet Paper", confirmedBy: "Sam" }), "Code 1850733 → Toilet Paper");
  assert.equal(aliasLabel({ kind: "gtin", key: "00190646641", itemId: null, itemName: null, confirmedBy: "Sam" }), "Product 00190646641 → Not an item");
});

test("the day follows the zone the server reads receipts in (KB_TZ), and a bad zone is ignored", async () => {
  const { setHouseholdZone } = await import("../src/receipt-lines.ts");
  setHouseholdZone("Pacific/Auckland");
  assert.equal(dayLabel("2026-12-15T01:42:00Z"), "Dec 15", "13:42 on the 15th in Auckland");
  setHouseholdZone("Not/AZone");
  assert.equal(dayLabel("2026-12-15T01:42:00Z"), "Dec 15", "a bad name changes nothing");
  setHouseholdZone(null);
  setHouseholdZone("America/Los_Angeles");
  assert.equal(dayLabel("2026-12-15T01:42:00Z"), "Dec 14");
});
