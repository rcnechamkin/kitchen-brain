// node --test (type stripping): usual stores as a set; empty = any store.
import { test } from "node:test";
import assert from "node:assert/strict";
import { alsoHere, flipStore, homeOf, sellsAt, storesLabel, usualStores } from "../src/stores.ts";
import type { Entry, ListSummary } from "../src/types.ts";

const lists: ListSummary[] = [
  { id: "fm", name: "Fred Meyer", main: true },
  { id: "costco", name: "Costco" },
  { id: "target", name: "Target" },
  { id: "ng", name: "Natural Grocers" },
];
const line = (id: string, name: string, usualListIds: string[], more: Partial<Entry> = {}): Entry => ({
  id, itemId: "item-" + name, name, quantity: 1, checked: false, aisle: "Other", aislePos: 0, usualListIds, ...more,
});

test("no stores means any store", () => {
  assert.equal(sellsAt({ usualListIds: [] }, "target"), true);
  assert.equal(sellsAt({ usualListIds: ["costco", "target"] }, "target"), true);
  assert.equal(sellsAt({ usualListIds: ["costco"] }, "target"), false);
  assert.equal(sellsAt({ usualListIds: ["costco"] }, null), false);
});

test("rows saved before sets keep their one store", () => {
  assert.deepEqual(usualStores({ usualListId: "costco" }), ["costco"]);
  assert.deepEqual(usualStores({ usualListId: null }), []);
  assert.deepEqual(usualStores({ usualListIds: ["target"], usualListId: "costco" }), ["target"]);
});

test("the opener says the stores in tab order, or Any store", () => {
  assert.equal(storesLabel([], lists), "Any store");
  assert.equal(storesLabel(["target", "costco"], lists), "Costco, Target");
  assert.equal(storesLabel(["gone"], lists), "Any store");
});

test("ticking stores keeps the first picked first", () => {
  assert.deepEqual(flipStore([], "costco"), ["costco"]);
  assert.deepEqual(flipStore(["costco"], "target"), ["costco", "target"]);
  assert.deepEqual(flipStore(["costco", "target"], "costco"), ["target"]);
});

test("an any-store line on Fred Meyer shows at Target and Natural Grocers as the same line", () => {
  const rice = line("e1", "Arborio Rice", []);
  const entries = { fm: [rice], costco: [], target: [], ng: [] };
  assert.equal(alsoHere(entries, lists, "target")[0], rice, "the real line, not a copy");
  assert.deepEqual(alsoHere(entries, lists, "ng").map((e) => e.name), ["Arborio Rice"]);
  assert.deepEqual(alsoHere(entries, lists, "fm"), [], "not twice on its own list");
  assert.equal(homeOf(entries, alsoHere(entries, lists, "target")[0]!), "fm");
});

test("a line shows only at its own stores", () => {
  const entries = {
    fm: [line("e1", "Paper Towels", ["costco", "fm"]), line("e2", "Oat Milk", ["target"])],
    costco: [],
    target: [],
  };
  assert.deepEqual(alsoHere(entries, lists, "costco").map((e) => e.name), ["Paper Towels"]);
  assert.deepEqual(alsoHere(entries, lists, "target").map((e) => e.name), ["Oat Milk"]);
  assert.deepEqual(alsoHere(entries, lists, "ng"), []);
});

test("ticked, unsaved, or already here: not shown again", () => {
  const entries = {
    fm: [line("e1", "Eggs", [], { checked: true }), line("tmp1", "Bread", []), line("e3", "Milk", [])],
    costco: [line("e4", "Milk", [])],
    target: [line("e5", "Milk", [])],
  };
  assert.deepEqual(alsoHere(entries, lists, "target"), []);
  assert.deepEqual(alsoHere(entries, lists, "ng").map((e) => e.id), ["e3"], "one per item, first store in tab order");
});
