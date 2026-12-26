// node --test: what the thread says about a turn's results, and when it may tick, undo or lead.
import "./support/browser.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import type { Exchange, Msg } from "../src/chats.ts";
import { actionOf, allDone, outcomeLine, readResults, shownRows, type Result } from "../src/results.ts";
import { briefly, clock, dayName, outcomeOf, splitLead, ticked } from "../src/words.ts";

const one = (raw: object): Result => readResults([raw])[0]!;
const list = (...states: [string, string][]): Result => one({ kind: "list", action: "add", title: "Fred Meyer", rows: states.map(([label, state]) => ({ label, state })), undo: { token: "u", expiresAt: "2099-01-01T00:00:00Z" } });
const lamps = (a: string, b: string): Result => one({ kind: "device", action: "off", rows: [{ label: "Living Room Lamp", state: a }, { label: "Ceiling Light", state: b }] });
const exchange = (more: Partial<Msg>): Exchange => ({ mine: { id: "q", who: "me", text: "x", at: 0 }, reply: { id: "r", who: "kern", text: "", at: 0, status: "done", ...more }, conts: [] });
const words = (r: Result): [string, string][] => shownRows(r).rows.map((x) => [x.row.label, x.word]);

test("say it once: one write has no rows, and rows that agree say nothing", () => {
  assert.equal(outcomeLine(list(["Oat milk", "done"])), "Oat milk is on Fred Meyer.");
  assert.deepEqual(words(list(["Oat milk", "done"])), []);
  const two = list(["Oat milk", "done"], ["Bread", "done"]);
  assert.equal(outcomeLine(two), "Added to Fred Meyer.");
  assert.deepEqual(words(two), [["Oat milk", ""], ["Bread", ""]]);
  assert.equal(outcomeLine(lamps("done", "done")), "2 lights off.");
});

test("what changed in Avrana is named for what it was", () => {
  const did = (action: string, state = "done", title?: string): string => outcomeLine(one({ kind: "request", action, title, rows: [{ label: "Dune (2021, film)", state }] }));
  assert.equal(did("cancelled"), "Cancelled the request.");
  assert.equal(did("marked"), "Marked it finished in Avrana.");
  assert.equal(did("listed", "done", "Cozy"), "Put it on your Cozy list in Avrana.");
  assert.equal(did("unlisted", "done", "Cozy"), "Took it off your Cozy list in Avrana.");
  assert.equal(did("cancelled", "failed"), "That didn't change in Avrana.");
  assert.equal(did("asked", "failed"), "Couldn't ask Avrana for it.");
});

test("a part that failed is said, row by row", () => {
  const mixed = list(["Oat milk", "already"], ["Bread", "done"]);
  assert.equal(outcomeLine(mixed), "Added bread to Fred Meyer.");
  assert.deepEqual(words(mixed), [["Oat milk", "Already on it"], ["Bread", "Added"]]);
  const lamp = lamps("failed", "done");
  assert.equal(outcomeLine(lamp), "One light didn't answer.");
  assert.deepEqual(words(lamp), [["Living Room Lamp", "No answer"], ["Ceiling Light", "Off"]]);
  assert.deepEqual(actionOf(lamp), { label: "Try the lamp again", send: "turn off Living Room Lamp" });
  assert.equal(outcomeLine(list(["Oat milk", "unsure"])), "Oat milk may not have been added.");
});

test("fourteen things show five and a count; a very long name is clipped", () => {
  const many = list(...Array.from({ length: 14 }, (_, i): [string, string] => ["Item " + i, "done"]));
  assert.equal(shownRows(many).rows.length, 5);
  assert.equal(shownRows(many).more, 9);
  assert.equal(shownRows(many, true).rows.length, 14);
  assert.ok(list(["word ".repeat(60), "done"], ["b", "done"]).rows[0]!.label.length <= 120);
  assert.equal(readResults(Array.from({ length: 9 }, () => ({ kind: "list", rows: Array.from({ length: 20 }, () => ({ label: "x" })) }))).reduce((n, r) => n + r.rows.length, 0), 30);
  assert.deepEqual([readResults("x"), readResults([null, {}, 3])], [[], []]);
});

test("actions are named for their effect and go when they expire", () => {
  assert.equal(actionOf(lamps("done", "done")), null, "no token, no button");
  assert.equal(actionOf(one({ kind: "device", action: "off", rows: [{ label: "a" }], undo: { token: "t" } }))!.label, "Turn back on");
  assert.equal(actionOf(list(["Oat milk", "done"]))!.label, "Undo");
  assert.equal(actionOf(list(["Oat milk", "done"]), Date.parse("2100-01-01")), null);
});

test("the tick is for what is simply done", () => {
  assert.ok(ticked(exchange({ results: [list(["a", "done"], ["b", "already"])] })));
  assert.ok(!ticked(exchange({ results: [list(["a", "done"], ["b", "failed"])] })));
  assert.ok(!ticked(exchange({ results: [one({ kind: "request", action: "asked", rows: [{ label: "Dune", state: "done" }] })] })), "asking for a film is not the film");
  assert.ok(!ticked(exchange({ results: [one({ kind: "stock", rows: [{ label: "Eggs", state: "have" }] })] })), "an answer is not a chore done");
  assert.ok(!ticked(exchange({ text: "Added milk.", changed: true })), "an older server can't say, so no tick");
  assert.ok(!ticked(exchange({ status: "cut", results: [list(["a", "done"])] })));
  assert.ok(!ticked(exchange({ results: [list(["a", "done"])], confirm: { token: "t", question: "?" } })));
  assert.ok(!allDone([]));
  assert.ok(!ticked(exchange({ results: [list(["a", "done"])], outcome: "partial" })), "the server's verdict wins");
  assert.ok(ticked(exchange({ outcome: "done", changed: true })), "done, with no rows to show");
});

test("a prose answer leads with its first sentence only when there is more under it", () => {
  assert.deepEqual(splitLead("Yes, but it closes early. Christmas Eve hours are 8 am to 5 pm."), { lead: "Yes, but it closes early.", rest: "Christmas Eve hours are 8 am to 5 pm." });
  assert.equal(splitLead("Yes, we have eggs."), null);
  assert.equal(splitLead("Use vinegar, e.g. white vinegar"), null);
  assert.equal(splitLead("1. Boil it. 2. Pour it."), null);
  assert.deepEqual(splitLead("Coffee is low.", true), { lead: "Coffee is low.", rest: "" });
});

test("what came of an ask, for Earlier; times with no AM or PM; days in words", () => {
  assert.equal(outcomeOf(exchange({ results: [lamps("done", "done")] })), "2 lights off");
  assert.equal(outcomeOf(exchange({ status: "error", text: "Lost the connection." })), "Lost the connection");
  assert.doesNotMatch(clock(new Date(2026, 11, 23, 19, 41).getTime()), /[AP]M/i);
  assert.equal(dayName(new Date(2026, 11, 22, 9).getTime(), new Date(2026, 11, 23, 9).getTime()), "Tuesday, December 22");
});

// Copied from the server branch's report (sprint/gemmy-results, 929d49b).
const SERVER: { results?: unknown[]; reply?: string }[] = [
  {"changed": true, "outcome": "done", "reply": "eggs is already on the Fred Meyer list. Added oat milk to the Fred Meyer list.", "results": [{"action": "add", "kind": "list", "more": 0, "rows": [{"label": "eggs", "state": "already"}, {"label": "oat milk", "state": "done"}], "title": "Fred Meyer", "undo": {"token": "t", "expiresAt": "2099-01-01T00:00:00Z"}}]},
  {"changed": true, "outcome": "partial", "reply": "Added bread to the Fred Meyer list. I don't know an item called unobtainium, so nothing was added.", "results": [{"action": "add", "kind": "list", "more": 0, "rows": [{"label": "bread", "state": "done"}, {"detail": "not an item I know", "label": "unobtainium", "state": "failed"}], "title": "Fred Meyer", "undo": {"token": "t", "expiresAt": "2099-01-01T00:00:00Z"}}]},
  {"changed": true, "outcome": "done", "reply": "Library Lamp is off.", "results": [{"action": "off", "kind": "device", "more": 0, "rows": [{"label": "Library Lamp", "state": "done"}], "undo": {"token": "t", "expiresAt": "2099-01-01T00:00:00Z"}}]},
  {"changed": true, "outcome": "done", "reply": "Got it.", "results": [{"action": "saved", "kind": "memory", "more": 0, "rows": [{"label": "the shed key is under the blue pot", "scope": "personal", "state": "done"}], "undo": {"token": "t", "expiresAt": "2099-01-01T00:00:00Z"}}]},
  {"changed": false, "outcome": "answered", "reply": "Yes, we have Eggs.", "results": [{"kind": "stock", "more": 0, "rows": [{"label": "Eggs", "state": "have"}]}]},
  {"changed": false, "outcome": "answered", "reply": "Carrot soup, nearly.", "results": [{"kind": "dishes", "more": 0, "rows": [{"label": "Carrot soup", "missing": ["Carrots", "Leeks"], "send": "add carrots and leeks to the list", "state": "missing"}, {"label": "Toast", "state": "ready"}]}]},
  {"results": [{"kind": "events", "more": 0, "rows": [{"allDay": false, "calendar": "Work", "end": "2027-01-08T16:00:00+00:00", "label": "Dentist", "start": "2027-01-08T15:00:00+00:00"}, {"allDay": false, "calendar": "House", "end": "2027-01-08T16:00:00+00:00", "label": "Bin day", "start": "2027-01-08T15:00:00+00:00"}]}]},
  {"changed": true, "outcome": "done", "reply": "Asked for Dune (2021, film).", "results": [{"action": "asked", "kind": "request", "more": 0, "rows": [{"label": "Dune (2021, film)", "state": "done"}]}]},
  {"changed": true, "outcome": "done", "reply": "Put The Long Thaw (2024, show) on Saved. Saved.", "results": [{"action": "save", "kind": "request", "more": 0, "rows": [{"label": "The Long Thaw (2024, show)", "state": "done"}], "undo": {"token": "t", "expiresAt": "2099-01-01T00:00:00Z"}}]},
  {"changed": false, "outcome": "asked", "reply": "Which one did you mean: Dune (2021, film) or Dune (1984, film)?", "choices": [{"label": "Dune (2021, film)", "send": "the first one", "detail": "not on Avrana yet"}, {"label": "Dune (1984, film)", "send": "the second one", "detail": "not on Avrana yet"}]},
  {"reply": "Took oat milk off the Fred Meyer list.", "outcome": "done", "changed": true, "results": [{"action": "add", "kind": "list", "more": 0, "rows": [{"label": "oat milk", "state": "undone"}], "title": "Fred Meyer"}]},
  {"reply": "Library Lamp has changed since, so I left it alone.", "outcome": "failed", "changed": false, "results": [{"action": "off", "kind": "device", "more": 0, "rows": [{"label": "Library Lamp", "state": "changed"}]}]},
];

test("every example the server branch reports is read in full", () => {
  for (const e of SERVER) {
    const raw = (e.results ?? []) as { kind: string; rows: unknown[] }[];
    const got = readResults(raw);
    assert.equal(got.length, raw.length);
    got.forEach((r, i) => assert.equal(r.rows.length, raw[i]!.rows.length, r.kind));
  }
  assert.equal(briefly("Which one did you mean: Dune (2021, film) or Dune (1984, film)?"), "Which one?");
  assert.equal(briefly("Which room?"), "Which room?");
});

test("a light that was set says where it is, not that it changed", () => {
  const set = (action: string, ...values: (number | undefined)[]): Result => one({ kind: "device", action, rows: values.map((value, i) => ({ label: i ? "Bookshelf Light" : "Library Lamp", ...(value === undefined ? {} : { value }) })) });
  assert.equal(outcomeLine(set("brightness", 30)), "Library Lamp is at 30%.");
  assert.equal(outcomeLine(set("volume", 20)), "Library Lamp volume is at 20%.");
  assert.equal(outcomeLine(set("color_temp", 2700)), "Library Lamp changed.");
  assert.equal(outcomeLine(set("brightness", 30, 30)), "2 lights at 30%.");
  assert.equal(outcomeLine(set("brightness", 30, 40)), "2 lights changed.");
  assert.equal(outcomeLine(set("dimmer", undefined)), "Library Lamp changed.");
});
