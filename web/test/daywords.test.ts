// The weather and the calendar, said out loud.
import { test } from "node:test";
import assert from "node:assert/strict";
import { byDay, dayWords, daysAhead, happensWords, isNear, isSoon, skyWords, timeWords, upcoming, type Happening, type Weather } from "../src/daywords.ts";

const now = +new Date(2026, 11, 26, 9, 42);
const at = (d: number, h: number, m = 0): string => new Date(2026, 11, d, h, m).toISOString();
const sky = (...chances: (number | [number, string])[]): Weather => ({
  hours: chances.map((c, i) => ({ at: at(26, 8 + i), temp: 46, chance: typeof c === "number" ? c : c[0], day: 8 + i < 17, sky: typeof c === "number" ? "rain showers" : c[1] })),
  days: [],
  sunset: null,
});

test("the sky in a few words", () => {
  // The first is 8 o'clock, already over.
  assert.equal(skyWords(sky(0, 80, 90, 20, 10), now), "rain till 11 AM");
  assert.equal(skyWords(sky(90, 80, 20, 70, 30, 20), now), "rain till 12 PM", "one dry hour isn't the end of it");
  assert.equal(skyWords(sky(0, 80, 90, 85), now), "rain all day");
  assert.equal(skyWords(sky(0, 10, 20, 60, 70), now), "rain from 11 AM");
  assert.equal(skyWords(sky(0, 41, 20), now), "maybe rain");
  assert.equal(skyWords(sky(0, [5, "mostly cloudy"], [70, "snow likely"]), now), "snow from 10 AM");
  assert.equal(skyWords(sky(0, [5, "mostly cloudy then rain"]), now), "cloudy");
  assert.equal(skyWords(sky(0, [0, "partly sunny"]), now), "partly cloudy");
  assert.equal(skyWords(sky(0, [0, "mostly clear"]), now), "mostly clear");
  assert.equal(skyWords(sky(0, [12, "slight chance rain showers"]), now), "cloudy");
  assert.equal(skyWords(sky(0), now), "", "a forecast that's run out says nothing");
  assert.equal(dayWords({ date: "2026-12-27", high: 51, low: 43, sky: "chance rain", chance: 40 }), "maybe rain");
  const d = (date: string) => ({ date, high: 1, low: 1, sky: "", chance: 0 });
  assert.deepEqual(daysAhead({ hours: [], sunset: null, days: [d("2026-12-25"), d("2026-12-26"), d("2026-12-27")] }, now).map((x) => x.date), ["2026-12-26", "2026-12-27"]);
});

const e = (title: string, start: string, end: string, more: Partial<Happening> = {}): Happening => ({ title, from: "a", allDay: false, start, end, ...more });
const all = { allDay: true };

test("when something is", () => {
  assert.equal(happensWords(e("a", at(26, 15), at(26, 16)), now), "today at 3 PM");
  assert.equal(happensWords(e("a", at(27, 11), at(27, 12)), now), "tomorrow at 11 AM");
  assert.equal(happensWords(e("a", at(26, 9), at(26, 10, 30)), now), "till 10:30 AM");
  assert.equal(happensWords(e("a", at(26, 9), at(27, 1)), now), "till tomorrow at 1 AM");
  assert.equal(happensWords(e("a", "2026-12-26", "2026-12-26", all), now), "today");
  assert.equal(happensWords(e("a", "2026-12-27", "2026-12-28", all), now), "tomorrow");
  assert.equal(happensWords(e("a", "2026-12-24", "2026-12-28", all), now), "till Monday");
  assert.equal(happensWords(e("a", "2026-12-24", "2027-01-05", all), now), "till January 5");
  assert.equal(timeWords(e("a", "2026-12-26", "2026-12-26", all), now), "all day");
  assert.equal(timeWords(e("a", "2026-12-24", "2026-12-28", all), now), "till Monday");
  assert.equal(timeWords(e("a", at(26, 15), at(26, 16)), now), "3 PM");
});

test("over is gone, soon is a sign, and the week is by day", () => {
  const over = e("over", at(26, 8), at(26, 9)), on = e("on", at(26, 9), at(26, 11)), next = e("next", at(26, 10, 30), at(26, 11));
  const trip = e("trip", "2026-12-25", "2026-12-27", all), point = e("point", at(26, 10), at(26, 10)), later = e("later", at(28, 9), at(28, 10)), week = e("week", at(33, 9), at(33, 10));
  assert.deepEqual(upcoming([week, later, next, over, on, trip, point], now).map((x) => x.title), ["trip", "on", "point", "next", "later", "week"]);
  assert.deepEqual([on, next, point, trip, later].map((x) => isSoon(x, now)), [false, true, true, false, false]);
  assert.equal(isSoon(e("x", at(26, 9, 35), at(26, 10)), now), true, "just began");
  assert.deepEqual([next, later, trip].map((x) => isNear(x, now)), [true, false, true]);
  assert.equal(isNear(e("x", at(27, 23), at(27, 24)), now), true);
  assert.deepEqual(byDay([week, later, next, trip], now).map((d) => [d.day, d.items.length]), [["Today", 2], ["Monday 28", 1], ["Saturday 2", 1]]);
});
