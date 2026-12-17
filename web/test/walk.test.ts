// node --test (type stripping): the Kroger store's walking order, labels, prices, picks.
import { test } from "node:test";
import assert from "node:assert/strict";
import { aisleLabel, brandLabel, estimate, krogerWalk, needsPick, priceLabel, stockLabel } from "../src/walk.ts";
import type { Entry, KInfo, KProduct } from "../src/types.ts";

const line = (name: string, aisle: string, aislePos: number, more: Partial<Entry> = {}): Entry => ({
  id: "e-" + name, itemId: "i-" + name, name, quantity: 1, checked: false, aisle, aislePos, ...more,
});
const product = (number: string, more: Partial<KProduct> = {}): KProduct => ({
  productId: "p" + number, upc: "u" + number, brand: "", description: "", size: "",
  aisle: number ? { description: /^\d+$/.test(number) ? "Aisle " + number : number, number: /^\d+$/.test(number) ? number : "", side: "", bay: "", shelf: "" } : null,
  ...more,
});
const at = (number: string, chosen = true, more: Partial<KProduct> = {}): KInfo => ({ product: product(number, more), chosen });

test("headings follow Kroger's aisle numbers, not the learned walk", () => {
  const entries = [line("Milk", "Dairy", 1), line("Pasta", "Pasta & rice", 5), line("Cereal", "Breakfast", 3)];
  const info = { "i-Milk": at("24"), "i-Pasta": at("6"), "i-Cereal": at("11") };
  assert.deepEqual(krogerWalk(entries, info).map((g) => g.aisle), ["Pasta & rice", "Breakfast", "Dairy"]);
});

test("a heading Kroger hasn't placed stays right after the one it follows in the walk", () => {
  const entries = [line("Apples", "Produce", 0), line("Milk", "Dairy", 2), line("Bread", "Bakery", 3), line("Pasta", "Pasta & rice", 5)];
  const info = { "i-Milk": at("20"), "i-Pasta": at("6") };
  // Produce has no number and comes first in the walk: it stays first. Bakery follows Dairy.
  assert.deepEqual(krogerWalk(entries, info).map((g) => g.aisle), ["Produce", "Pasta & rice", "Dairy", "Bakery"]);
});

test("the household's own aisle wins for the heading; Kroger only orders it", () => {
  const entries = [line("Oat Milk", "Breakfast", 3), line("Cereal", "Breakfast", 3)];
  const groups = krogerWalk(entries, { "i-Oat Milk": at("24"), "i-Cereal": at("11") });
  assert.equal(groups.length, 1);
  assert.deepEqual(groups[0]!.entries.map((e) => e.name), ["Cereal", "Oat Milk"], "aisle 11 before 24 inside it");
});

test("inside an aisle: side, bay, shelf; unplaced last A to Z", () => {
  const spot = (bay: string, shelf: string): KInfo => at("7", true, { aisle: { description: "Aisle 7", number: "7", side: "L", bay, shelf } });
  const entries = [line("Zucchini", "Canned", 4), line("Beans", "Canned", 4), line("Tomatoes", "Canned", 4), line("Corn", "Canned", 4)];
  const order = krogerWalk(entries, { "i-Beans": spot("5", "2"), "i-Tomatoes": spot("2", "4"), "i-Corn": spot("2", "1") })[0]!.entries.map((e) => e.name);
  assert.deepEqual(order, ["Corn", "Tomatoes", "Beans", "Zucchini"]);
});

test("labels: picked aisles plainly, guesses as likely, places without numbers by name", () => {
  assert.equal(aisleLabel(at("12")), "Aisle 12");
  assert.equal(aisleLabel(at("12", false)), "Likely aisle 12");
  assert.equal(aisleLabel(at("Produce")), "Produce");
  assert.equal(aisleLabel(at("")), "");
  assert.equal(aisleLabel(undefined), "");
});

test("prices: the sale price when there is one, out of stock only when it is", () => {
  assert.equal(priceLabel(product("1", { price: 349 })), "$3.49");
  assert.equal(priceLabel(product("1", { price: 349, promo: 299 })), "$2.99 sale");
  assert.equal(priceLabel(product("1")), "");
  assert.equal(stockLabel(product("1", { stock: "TEMPORARILY_OUT_OF_STOCK" })), "Out at the store");
  assert.equal(stockLabel(product("1", { stock: "LOW" })), "");
});

test("only picks count toward the total and the cart; guesses still need picking", () => {
  const entries = [line("Milk", "Dairy", 1, { quantity: 2 }), line("Eggs", "Dairy", 1), line("Bread", "Bakery", 2), line("New", "Other", 9, { id: "tmp1" })];
  const info = { "i-Milk": at("20", true, { price: 349, promo: 299 }), "i-Eggs": at("20", false, { price: 500 }) };
  assert.deepEqual(estimate(entries, info), { cents: 598, priced: 1, unpriced: 3 });
  assert.deepEqual(needsPick(entries, info).map((e) => e.name), ["Eggs", "Bread"], "unsaved lines wait until they're saved");
});

test("any brand: a pick (plain aisle, counts toward the total, needs no picking) that says so", () => {
  const any: KInfo = { ...at("24", true, { price: 349 }), anyBrand: "milk" };
  assert.equal(aisleLabel(any), "Aisle 24");
  assert.equal(brandLabel(any), "Any brand");
  assert.equal(brandLabel(at("24")), "");
  assert.equal(brandLabel({ ...at("24", false), anyBrand: "milk" }), "", "only a pick says it");
  const entries = [line("Milk", "Dairy", 1)];
  assert.deepEqual(estimate(entries, { "i-Milk": any }), { cents: 349, priced: 1, unpriced: 0 });
  assert.deepEqual(needsPick(entries, { "i-Milk": any }), []);
});
