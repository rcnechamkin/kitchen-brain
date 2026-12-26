// What the signs say, and how long things take.
import { test } from "node:test";
import assert from "node:assert/strict";
import { awayWords, lateWords, lengths, lowered, named, runs, size, stepSeconds, whenWords, worksNow, yearOf } from "../src/signs.ts";
import type { Entry, Recipe } from "../src/types.ts";

const now = +new Date(2026, 11, 26, 17, 42);
const at = (...d: [number, number, number, number, number]): string => new Date(...d).toISOString();

test("when, the way you'd say it", () => {
  assert.equal(whenWords(at(2026, 11, 26, 20, 0), now), "today at 8 PM");
  assert.equal(whenWords(at(2026, 11, 27, 11, 0), now), "tomorrow at 11 AM");
  assert.equal(whenWords(at(2026, 11, 30, 9, 30), now), "Wednesday at 9:30 AM");
  assert.equal(whenWords(at(2027, 0, 14, 9, 0), now), "January 14");
  assert.equal(lateWords(at(2026, 11, 26, 17, 30), now), "was due 5:30, 12 min ago");
  assert.equal(lateWords(at(2026, 11, 26, 16, 0), now), "was due 4:00, 1 hr 42 min ago");
  assert.equal(lateWords(at(2026, 11, 26, 17, 42), now), "due now");
  assert.equal(lateWords(at(2026, 11, 25, 17, 0), now), "was due yesterday at 5 PM");
  assert.equal(lateWords(at(2026, 11, 20, 17, 0), now), "was due December 20");
  assert.equal(awayWords(at(2026, 11, 26, 18, 12), now), "in 30 min");
  assert.equal(awayWords(at(2026, 11, 26, 21, 30), now), "in about 4 hours");
});

test("things are named, and only counted when there are too many", () => {
  assert.equal(named(["Eggs"]), "Eggs");
  assert.equal(named(["Eggs", "Oat milk", "Bread"]), "Eggs, oat milk and bread");
  assert.equal(named(["Eggs", "TP"]), "Eggs and TP");
  assert.equal(named(["A1", "B", "C", "D", "E"], 3), "A1, B, C and 2 more");
  assert.equal(named(["Ax", "Bx", "Cx", "Dx"], 3), "Ax, bx, cx and dx", "never 'and 1 more'");
  assert.equal(named(["eggs", "half and half"], 4, "or"), "eggs or half and half");
  assert.deepEqual(["Oat milk", "Dr. Pepper", "TP", "Greek yogurt", "Hershey's Kisses"].map(lowered), ["oat milk", "Dr. Pepper", "TP", "Greek yogurt", "Hershey's Kisses"]);
  assert.deepEqual([size("Take the trash out"), size("Pick up Audrey's prescription"), size("Renew the car registration before the end of the month")], ["s1", "s2", "s3"]);
  assert.equal(size("Rezept unterschreiben"), "s2", "one long word can't be the biggest");
});

test("a step that names a time offers it", () => {
  assert.equal(stepSeconds("Cook the pasta for 10 minutes."), 600);
  assert.equal(stepSeconds("Simmer 20 to 25 min, stirring"), 1200);
  assert.equal(stepSeconds("Bake 1.5 hours at 350"), 5400);
  assert.equal(stepSeconds("Heat the oven to 350"), null);
  assert.equal(stepSeconds("Add 2 minced shallots"), null);
});

test("bars share one scale", () => {
  assert.deepEqual(lengths([30, 45]), [50, 75]);
  assert.deepEqual(lengths([30, 120]), [25, 100]);
});

const line = (id: string, need: string, optional = false): Recipe["lines"][number] => ({ line: id, need, optional, item: { id, name: id } }) as Recipe["lines"][number];
const recipe = (name: string, ...lines: Recipe["lines"]): Recipe => ({ name, lines }) as Recipe;
const entry = (itemId: string, more: Partial<Entry> = {}): Entry => ({ id: "e" + itemId, itemId, name: itemId, quantity: 1, checked: true, aisle: "", aislePos: 0, ...more });

test("eggs in the cart make fried rice work, and nothing else is claimed", () => {
  const rice = recipe("Fried rice", line("rice", "have"), line("eggs", "missing"));
  const tacos = recipe("Tacos", line("eggs", "missing"), line("tortillas", "check"));
  const pasta = recipe("Pasta", line("spaghetti", "have"));
  assert.deepEqual(worksNow([rice, tacos, pasta], [entry("eggs")]), ["Fried rice"]);
  assert.deepEqual(worksNow([rice], []), []);
});

test("who added a few things together is said once", () => {
  const by = (addedBy: string, addedAt = "2026-12-26T14:10:00Z"): Entry => entry(addedBy, { addedBy, addedAt });
  const got = runs([by("Audrey"), by("Audrey"), by(""), by("Audrey", "2026-12-24T14:10:00Z")], (e) => e.addedBy ?? "");
  assert.deepEqual(got.map((r) => [r.who, r.first, r.last]), [["Audrey", true, false], ["Audrey", false, true], ["", true, true], ["Audrey", true, true]]);
});

test("two films of one name are told apart by year", () => {
  assert.deepEqual(yearOf("Dune", "Film, 1984, on Avrana"), { year: "1984", label: "Dune", detail: "Film, on Avrana" });
  assert.deepEqual(yearOf("Dune (2021)"), { year: "2021", label: "Dune", detail: "" });
  assert.equal(yearOf("Blade Runner 2049", "Film"), null, "part of its name");
  assert.equal(yearOf("Carrots", "Fred Meyer"), null);
});
