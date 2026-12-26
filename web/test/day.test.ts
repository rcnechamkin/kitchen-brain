// node --test: the weather and the calendar as they arrive, and what's kept when part of it doesn't.
import "./support/browser.ts";
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { calendars, day, events, forgetDay, isOld, refreshDay, unread, weatherNow } from "../src/day.ts";
import { kern } from "../src/kern.ts";

const real = globalThis.fetch;
let asked = 0;
let reply: () => Response;
beforeEach(() => {
  Object.assign(kern, { origin: "https://kern.example.test", token: "t", member: "cody", refused: false });
  forgetDay();
  asked = 0;
  globalThis.fetch = (async () => (asked++, reply())) as typeof fetch;
});
afterEach(() => {
  forgetDay();
  globalThis.fetch = real;
  kern.token = "";
});
const json = (v: unknown, status = 200): Response => new Response(JSON.stringify(v), { status });
const weather = { hours: [], days: [], sunset: "4:33 PM" };
const event = (title: string, from: string): object => ({ title, from, allDay: false, start: "2026-12-27T17:00:00Z", end: "2026-12-27T18:00:00Z" });
const titles = (): string[] => day.events.map((e) => e.title).sort();

const cals = (...ok: [string, boolean][]): object[] => ok.map(([id, good]) => ({ id, name: "Family", ok: good }));

test("a calendar that couldn't be read keeps what was known, even with a namesake", async () => {
  reply = () => json({ weather: { ...weather, age: 0 }, calendar: { calendars: cals(["a", true], ["b", true]), events: [event("Dentist", "a"), event("Bins", "b")] } });
  await refreshDay();
  assert.deepEqual([titles(), unread()], [["Bins", "Dentist"], []]);
  assert.equal(weatherNow()?.sunset, "4:33 PM");
  reply = () => json({ weather: null, calendar: { calendars: cals(["a", true], ["b", false]), events: [event("Standup", "a")] } });
  await refreshDay(true);
  assert.deepEqual([titles(), unread()], [["Bins", "Standup"], ["Family"]]);
  assert.ok(weatherNow(), "the last forecast still holds");
  assert.equal(weatherNow(Date.now() + 7 * 3_600_000), null, "but not for ever");
  // The list of calendars itself couldn't be read, or none of them: nothing new is known.
  day.eventsAt = 1;
  for (const calendar of [{ failed: true }, { calendars: cals(["a", false], ["b", false]), events: [] }]) {
    reply = () => json({ weather: null, calendar });
    await refreshDay(true);
    assert.deepEqual([titles(), day.eventsAt, isOld()], [["Bins", "Standup"], 1, true]);
  }
  reply = () => json({ weather: null, calendar: { calendars: [], events: [] } });
  await refreshDay(true);
  assert.deepEqual([titles(), calendars(), day.has], [[], [], true]);
});

test("a forecast is as old as the server's", async () => {
  reply = () => json({ weather: { ...weather, age: 5 * 3600 }, calendar: null });
  await refreshDay();
  assert.ok(weatherNow());
  assert.equal(weatherNow(Date.now() + 2 * 3_600_000), null);
});

test("asks every five minutes at most, and an older Gemmy has neither", async () => {
  reply = () => json({}, 404);
  await refreshDay();
  await refreshDay();
  assert.deepEqual([asked, day.has, calendars()], [1, false, []]);
  await refreshDay(true);
  assert.equal(asked, 2);
});

test("someone else's phone now: nothing of the day stays, not even an answer on its way", async () => {
  const mine = (): Response => json({ weather, calendar: { calendars: cals(["a", true]), events: [event("Dentist", "a")] } });
  reply = () => (forgetDay(), mine());
  await refreshDay();
  assert.deepEqual([events(), weatherNow(), localStorage.getItem("k2:kernDay")], [[], null, null]);
  reply = mine;
  await refreshDay();
  assert.equal(events().length, 1);
  // Signed in as someone else without unpairing first: hidden at once, asked for at once, and theirs only.
  Object.assign(kern, { token: "t2", member: "partner" });
  assert.deepEqual([events(), calendars(), weatherNow()], [[], [], null]);
  reply = () => json({ weather, calendar: { calendars: cals(["a", false]), events: [] } });
  await refreshDay();
  assert.deepEqual([events(), unread()], [[], ["Family"]]);
});
