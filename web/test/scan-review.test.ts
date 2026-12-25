// node --test: checking a scanned receipt: what the person changes, what Confirm sends.
import "./support/browser.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import * as R from "../src/scan-review.ts";

import type { ScanLine, ScanProposal } from "../src/types.ts";

const line = (n: number, more: Partial<ScanLine> = {}): ScanLine => ({
  n, raw: `LINE ${n}`, name: `LINE ${n}`, quantity: 1, size: "", priceCents: 100 * n, code: null,
  item: { id: `i${n}`, name: `Item ${n}`, how: "name" }, certain: true, candidates: [], flags: [], onList: null, ignored: false, ...more,
});
const proposal = (lines: ScanLine[], more: Partial<ScanProposal> = {}): ScanProposal => ({
  retailer: "fred_meyer", purchasedAt: "2026-12-14", time: "17:42", totalCents: 600, subtotalCents: 600, sumCents: 600,
  checks: { store: "ok", date: "ok", arithmetic: "ok" }, model: "off", sameTrip: null, lines, ...more,
});
const clean = () => R.start(proposal([line(1), line(2), line(3)]));

test("a clean receipt says Looks right", () => {
  assert.equal(R.confirmLabel(clean()), "Looks right");
});

test("an uncertain line, a flag, a missing day or off sums make it Confirm", () => {
  assert.equal(R.confirmLabel(R.start(proposal([line(1, { certain: false, item: null, candidates: [{ id: "x", name: "X" }] })]))), "Confirm");
  assert.equal(R.confirmLabel(R.start(proposal([line(1, { flags: ["price"] })]))), "Confirm");
  assert.equal(R.confirmLabel(R.start(proposal([line(1)], { purchasedAt: null, checks: { store: "ok", date: "missing", arithmetic: "ok" } }))), "Confirm");
  assert.equal(R.confirmLabel(R.start(proposal([line(1)], { checks: { store: "ok", date: "ok", arithmetic: "off" } }))), "Confirm");
});

test("lines that need a look come first, the rest keep receipt order", () => {
  const r = R.start(proposal([line(1), line(2, { certain: false, item: null }), line(3), line(4, { flags: ["name"] })]));
  assert.deepEqual(R.ordered(r).map((s) => s.line.n), [2, 4, 1, 3]);
});

test("choosing an item settles the line and shows the chosen name", () => {
  let r = R.start(proposal([line(1, { certain: false, item: null })]));
  assert.equal(R.shown(r, r.proposal.lines[0]!).settled, false);
  r = R.chooseItem(r, 1, "milk", "Milk");
  const s = R.shown(r, r.proposal.lines[0]!);
  assert.equal(s.settled, true);
  assert.deepEqual(s.choice, { action: "item", itemId: "milk", itemName: "Milk" });
});

test("not an item, and a new item", () => {
  let r = clean();
  r = R.ignoreLine(r, 1);
  r = R.newItem(r, 2, " Oat milk ");
  const body = R.confirmBody(r);
  assert.deepEqual(body.lines[0], { n: 1, action: "ignore" });
  assert.deepEqual(body.lines[1], { n: 2, action: "new", itemName: "Oat milk" });
  assert.deepEqual(body.lines[2], { n: 3, action: "item", itemId: "i3" });
});

test("undo takes back changes one at a time, in order", () => {
  let r = clean();
  r = R.ignoreLine(r, 1);
  r = R.fixLine(r, 2, { quantity: 3 });
  r = R.undo(r);
  assert.equal(r.edits[2], undefined);
  assert.equal(r.edits[1]?.choice?.action, "ignore");
  r = R.undo(r);
  assert.deepEqual(r.edits, {});
  assert.equal(R.undo(r), r, "nothing left to undo");
});

test("reset line drops that line's changes and can itself be undone", () => {
  let r = R.chooseItem(clean(), 1, "z", "Z");
  r = R.resetLine(r, 1);
  assert.deepEqual(R.confirmBody(r).lines[0], { n: 1, action: "item", itemId: "i1" });
  r = R.undo(r);
  assert.deepEqual(R.confirmBody(r).lines[0], { n: 1, action: "item", itemId: "z" });
});

test("fixes are sent only where they differ from what was read", () => {
  let r = R.fixLine(clean(), 1, { name: "LINE 1", quantity: 2, priceCents: null });
  const first = R.confirmBody(r).lines[0]!;
  assert.deepEqual(first, { n: 1, action: "item", itemId: "i1", quantity: 2, priceCents: null });
  r = R.fixLine(r, 1, { name: "Banana" });
  assert.equal((R.confirmBody(r).lines[0] as { name?: string }).name, "Banana");
});

test("nothing is remembered unless the switch was turned on", () => {
  let r = R.chooseItem(clean(), 1, "m", "Milk");
  assert.equal("remember" in R.confirmBody(r).lines[0]!, false);
  r = R.setRemember(r, 1, true);
  assert.equal((R.confirmBody(r).lines[0] as { remember?: boolean }).remember, true);
});

test("the confirm body carries the store, day, time and total", () => {
  const body = R.confirmBody(clean());
  assert.equal(body.retailer, "fred_meyer");
  assert.equal(body.purchasedAt, "2026-12-14");
  assert.equal(body.time, "17:42");
  assert.equal(body.totalCents, 600);
});

test("a missing store or day stops Confirm until the person gives it", () => {
  let r = R.start(proposal([line(1)], { retailer: null, purchasedAt: null, checks: { store: "missing", date: "missing", arithmetic: "ok" } }));
  assert.deepEqual(R.problems(r).needs, ["store", "date"]);
  r = R.setStore(r, R.retailerKey("Natural Grocers"));
  r = R.setDay(r, "2026-12-17");
  assert.deepEqual(R.problems(r).needs, []);
  assert.equal(R.confirmBody(r).retailer, "natural_grocers");
});

test("an unanswered line is left out of the body, which means ignored", () => {
  const r = R.start(proposal([line(1), line(2, { certain: false, item: null })]));
  assert.equal(R.unanswered(r), 1);
  assert.deepEqual(R.confirmBody(r).lines.map((l) => l.n), [1]);
});

test("a line the person said earlier is not an item is sent as ignore", () => {
  const r = R.start(proposal([line(1, { item: null, ignored: true, certain: false })]));
  assert.deepEqual(R.confirmBody(r).lines, [{ n: 1, action: "ignore" }]);
  assert.equal(R.shown(r, r.proposal.lines[0]!).settled, true);
});

test("the result in words", () => {
  const res = { receiptId: "r", duplicate: false, counts: { bought: 6, covered: 1, ignored: 0, created: 0 }, ticked: ["Milk", "Eggs"], stocked: [], lines: [] };
  assert.equal(R.resultWords(res), "6 bought, 2 ticked off the list, 1 already logged");
  assert.equal(R.resultWords({ ...res, duplicate: true }), "Already added. Nothing twice.");
});

test("scan states in the household's words", () => {
  assert.equal(R.stateWord("queued"), "Waiting");
  assert.equal(R.stateWord("reading"), "Reading the photo");
  assert.equal(R.stateWord("extracting"), "Sorting the lines");
  assert.equal(R.stateWord("ready"), "Ready to check");
  assert.equal(R.stateWord("failed"), "Couldn't read it");
});

test("typed prices", () => {
  assert.equal(R.parsePrice("3.49"), 349);
  assert.equal(R.parsePrice("$12"), 1200);
  assert.equal(R.parsePrice(""), null);
  assert.equal(R.parsePrice("abc"), undefined);
});
