// The speaker's timers as the app counts them: no jumping, gone when put away, and a change never undone by an old read.
import { wipeStorage } from "./support/browser.ts";
import { beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { kern } from "../src/kern.ts";
import { changeTimer, clockface, dismiss, DONE_MS, forgetTimers, isDone, leftOf, nameOf, shownTimers, takeTimers, timerEpoch, timers, typedLength, type Timer } from "../src/timers.ts";

const t = (more: Partial<Timer> = {}): Timer => ({ id: "A", name: null, status: "active", setFor: 600, total: 600, left: 600, endedAt: null, ...more });
const NOW = 5_000_000;
const seen = (items: Timer[], now = NOW, asOf = timerEpoch()): void => takeTimers({ ready: true, items }, asOf, now);

beforeEach(() => {
  wipeStorage();
  Object.assign(kern, { origin: "https://gemmy.test", token: "t", refused: false });
  forgetTimers();
});

test("it counts down by itself and doesn't jump when the server is asked again", () => {
  seen([t()]);
  assert.equal(leftOf(timers.items[0]!, NOW + 30_000), 570);
  const rev = timers.rev;
  seen([t({ left: 569 })], NOW + 30_000); // a second lost on the way
  assert.equal(leftOf(timers.items[0]!, NOW + 30_000), 570);
  assert.equal(timers.rev, rev, "nothing to redraw");
  seen([t({ left: 630 })], NOW + 30_000); // a minute was added
  assert.equal(leftOf(timers.items[0]!, NOW + 30_000), 630);
});

test("paused stays put; done shows first, for a while, or until it's put away", () => {
  const ended = new Date(NOW).toISOString();
  seen([t({ id: "P", status: "paused", left: 90 }), t({ id: "R", left: 60 }), t({ id: "D", status: "finished", left: 0, endedAt: ended }), t({ id: "S", left: 30 })]);
  assert.deepEqual(shownTimers(NOW).map((x) => x.id), ["D", "S", "R", "P"]);
  assert.equal(leftOf(timers.items.find((x) => x.id === "P")!, NOW + 50_000), 90);
  assert.ok(isDone(timers.items.find((x) => x.id === "S")!, NOW + 30_000), "ran out here before the server said so");
  assert.ok(!shownTimers(NOW + DONE_MS).some((x) => x.id === "D"));
  dismiss("D");
  assert.ok(!shownTimers(NOW).some((x) => x.id === "D"));
});

test("a read from before a change is dropped, and no speaker is not the same as no answer", async () => {
  const before = timerEpoch();
  (globalThis as any).fetch = async () => new Response(JSON.stringify({ ok: true, timers: { ready: true, items: [t({ id: "N" })] } }), { status: 200 });
  assert.equal(await changeTimer({ action: "start", seconds: 600 }), null);
  seen([], NOW, before);
  assert.equal(timers.items.length, 1, "the old read didn't take the new timer away");
  takeTimers(undefined);
  assert.equal(timers.items.length, 1, "couldn't be read: keep counting");
  takeTimers(null);
  assert.deepEqual([timers.has, timers.items.length], [false, 0]);
});

test("a change that fails says why", async () => {
  (globalThis as any).fetch = async () => new Response(JSON.stringify({ code: "speaker_away" }), { status: 503 });
  assert.match((await changeTimer({ action: "start", seconds: 60 }))!, /couldn't ring/);
  (globalThis as any).fetch = async () => Promise.reject(new Error("gone"));
  assert.match((await changeTimer({ action: "cancel", id: "A" }))!, /before you try again/);
});

test("times as people read and type them", () => {
  assert.deepEqual([5, 65, 600, 3900].map(clockface), ["0:05", "1:05", "10:00", "1:05:00"]);
  assert.deepEqual([nameOf(t()), nameOf(t({ name: "garlic bread" })), nameOf(t({ setFor: 5400 }))], ["10 min", "Garlic bread", "1 hr 30 min"]);
  assert.deepEqual(["12", "1:30", "1.5", "12 min", " 90 "].map(typedLength), [720, 90, 90, 720, 5400]);
  assert.deepEqual(["", "0", "abc", "1:75", "9999", "-3"].map(typedLength), [null, null, null, null, null, null]);
});
