// node --test: reminders on Home, and keeping what Gemmy asked about.
import "./support/browser.ts";
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { kern, keepIt, readKeep } from "../src/kern.ts";
import { dueWords, finishReminder, isDue, refreshReminders, reminders, remindersLook, restoreReminder } from "../src/reminders.ts";
import type { Msg } from "../src/chats.ts";

const real = globalThis.fetch;
let asked: [string, string, string?][] = [];
let reply: (method: string) => Response;
beforeEach(() => {
  kern.origin = "https://kern.example.test";
  kern.token = "t";
  asked = [];
  reminders.items = [];
  globalThis.fetch = (async (url: string, init: RequestInit = {}) => {
    asked.push([init.method ?? "GET", new URL(url).pathname, init.body as string | undefined]);
    return reply(init.method ?? "GET");
  }) as typeof fetch;
});
afterEach(() => {
  globalThis.fetch = real;
  kern.token = "";
});
const json = (v: unknown, status = 200): Response => new Response(JSON.stringify(v), { status });
const vet = { id: "a/1", text: "Call the vet", at: "2026-12-27T17:00:00Z" };

test("a day and a time, the way people say them", () => {
  const now = +new Date(2026, 11, 26, 14, 10);
  const at = (...d: [number, number, number, number, number]): string => dueWords(new Date(...d).toISOString(), now);
  assert.equal(at(2026, 11, 26, 17, 0), "Today, 5 PM");
  assert.equal(at(2026, 11, 27, 9, 30), "Tomorrow, 9:30 AM");
  assert.equal(at(2026, 11, 25, 9, 0), "Yesterday, 9 AM");
  assert.equal(at(2026, 11, 30, 9, 0), "Wednesday, 9 AM");
  assert.equal(at(2027, 0, 14, 9, 0), "Jan 14, 9 AM");
  assert.ok(isDue({ ...vet, at: new Date(now - 1).toISOString() }, now) && !isDue({ ...vet, at: new Date(now + 1).toISOString() }, now));
});

test("one that's put back, or has come due, counts as a change on Home", () => {
  const at = Date.parse(vet.at);
  reminders.items = [vet];
  const before = remindersLook(at - 1);
  assert.notEqual(remindersLook(at), before);
  reminders.items = [];
  assert.notEqual(remindersLook(at - 1), before);
});

test("ticked off at once, back if it didn't take, and put back by Undo", async () => {
  reply = () => json({ items: [vet] });
  await refreshReminders();
  assert.equal(reminders.items.length, 1);
  reply = (m) => (m === "DELETE" ? json({ ok: true }) : json({ items: [] }));
  const going = finishReminder(vet);
  assert.equal(reminders.items.length, 0);
  assert.equal(await going, true);
  assert.equal(asked.at(-1)![1], "/api/v1/reminders/a%2F1");
  reply = (m) => (m === "DELETE" ? json({}, 503) : json({ items: [vet] }));
  assert.equal(await finishReminder(vet), false);
  assert.equal(reminders.items.length, 1);
  assert.equal(await restoreReminder(vet), true);
  assert.deepEqual(JSON.parse(asked.at(-2)![2]!), { text: "Call the vet", at: vet.at });
});

test("nothing is kept until it's tapped, and no means no", async () => {
  assert.equal(readKeep({ text: "", kind: "fact" }), undefined);
  assert.equal(readKeep("x"), undefined);
  const keep = readKeep({ text: "My dentist is Dr. Patel", kind: "fact", replaces: { id: "m1", text: "My dentist is Dr. Lee" } })!;
  const msg = (): Msg => ({ id: "1", who: "kern", text: "", at: 0, status: "done", keep: { ...keep } });
  reply = () => json({ id: "m2" });
  const no = msg();
  await keepIt(no, false);
  assert.deepEqual([no.keep!.answer, asked.length], ["no", 0]);
  const yes = msg();
  await keepIt(yes, true);
  assert.equal(yes.keep!.answer, "yes");
  assert.deepEqual([asked[0]![1], JSON.parse(asked[0]![2]!)], ["/api/v1/me/keep", { text: "My dentist is Dr. Patel", kind: "fact", replaces: "m1" }]);
  reply = () => json({}, 503);
  const failed = msg();
  await keepIt(failed, true);
  assert.deepEqual([failed.keep!.answer, failed.keep!.failed], [undefined, true]);
});
