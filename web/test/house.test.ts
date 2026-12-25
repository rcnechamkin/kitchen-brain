// The house as the app keeps it: taps show at once, go back when the house says no, and nothing stays after unpairing.
import { saved, wipeStorage } from "./support/browser.ts";
import { beforeEach, mock, test } from "node:test";
import assert from "node:assert/strict";
import { kern } from "../src/kern.ts";
import { allOff, house, isLight, minutesLeft, refreshHouse, SETTLE_MS, tap, type Device } from "../src/house.ts";

const lamp = (more: Partial<Device> = {}): Device => ({ id: "light.lamp", name: "Library Lamp", kind: "light", state: "on", reachable: true, on: true, can: ["on", "off", "brightness"], brightness: 60, ...more });
const shelf = (more: Partial<Device> = {}): Device => ({ id: "switch.shelf", name: "Bookshelf lights", kind: "switch", state: "on", reachable: true, on: true, can: ["on", "off"], ...more });

let devices: Device[] = [];
let calls: { method: string; body?: any; headers: Record<string, string> }[] = [];
let answer: (body: any) => { status: number; body: unknown } = () => ({ status: 200, body: { ok: true, device: null } });
let read = 200;

beforeEach(async () => {
  mock.timers.reset();
  mock.timers.enable({ apis: ["Date", "setTimeout"], now: 1_000_000 });
  wipeStorage();
  Object.assign(kern, { origin: "https://gemmy.test", token: "t", refused: false });
  [devices, calls, read] = [[lamp(), shelf()], [], 200];
  answer = () => ({ status: 200, body: { ok: true, device: null } });
  (globalThis as any).fetch = async (_url: string, init: RequestInit = {}) => {
    const body = init.body ? JSON.parse(String(init.body)) : undefined;
    calls.push({ method: init.method ?? "GET", body, headers: init.headers as Record<string, string> });
    const r = init.method === "POST" ? answer(body) : { status: read, body: { connected: true, control: true, devices } };
    return new Response(JSON.stringify(r.body), { status: r.status });
  };
  house.failed.clear();
  mock.timers.tick(SETTLE_MS * 2);
  await refreshHouse();
  calls = [];
});
const now = (id: string): Device => house.devices.find((d) => d.id === id)!;

test("a tap shows at once and says where the light should end up", async () => {
  const done = tap("light.lamp", "off");
  assert.equal(now("light.lamp").on, false, "before the house answers");
  assert.ok(house.trying.has("light.lamp"));
  assert.equal(await done, true);
  assert.deepEqual(calls[0]!.body, { id: "light.lamp", action: "off", value: 0 });
  assert.equal(calls[0]!.headers["X-Kern-Channel"], "app");
  assert.equal(house.trying.size, 0);
});

test("a lamp that is slow to report doesn't flicker back, and the truth wins in the end", async () => {
  await tap("light.lamp", "brightness", 20);
  await refreshHouse(); // still says 60
  assert.equal(now("light.lamp").brightness, 20);
  mock.timers.setTime(Date.now() + SETTLE_MS + 1);
  await refreshHouse();
  assert.equal(now("light.lamp").brightness, 60, "it never took: say so");
});

test("a tap that fails goes back and says why", async () => {
  answer = () => ({ status: 502, body: { code: "failed" } });
  assert.equal(await tap("light.lamp", "off"), false);
  assert.equal(now("light.lamp").on, true);
  assert.equal(house.failed.get("light.lamp"), "Didn't respond");
  mock.timers.tick(12_000);
  assert.equal(house.failed.size, 0, "said for a while, not forever");
  answer = () => ({ status: 504, body: { code: "unsure" } });
  await tap("light.lamp", "off");
  assert.match(house.failed.get("light.lamp")!, /may have changed/);
});

test("two quick taps: the last one stands, whichever answer comes first", async () => {
  const first = tap("light.lamp", "off");
  const second = tap("light.lamp", "on");
  await Promise.all([first, second]);
  assert.equal(now("light.lamp").on, true);
  assert.equal(house.trying.size, 0);
});

test("all off, and back as they were", async () => {
  const back = allOff();
  await new Promise(setImmediate);
  assert.deepEqual(house.devices.map((d) => d.on), [false, false]);
  calls = [];
  back();
  assert.deepEqual(calls.map((c) => [c.body.id, c.body.action, c.body.value]), [["light.lamp", "brightness", 60], ["switch.shelf", "on", 0]]);
});

test("out of reach keeps what was last seen; a Gemmy with no house shows none", async () => {
  read = 503;
  await refreshHouse();
  assert.equal(house.status, "down");
  assert.equal(house.devices.length, 2);
  read = 404;
  await refreshHouse();
  assert.equal(house.status, "none");
});

test("unpaired: nothing of the house stays on the phone", async () => {
  assert.ok(saved("kernHome"));
  kern.token = "";
  await refreshHouse();
  assert.equal(house.devices.length, 0);
  assert.equal(saved("kernHome"), undefined);
});

test("what counts as a light, and how long is left", () => {
  assert.ok(isLight(shelf()));
  assert.ok(!isLight(shelf({ name: "Coffee maker" })));
  const tv: Device = { id: "media_player.tv", name: "TV", kind: "media_player", state: "playing", reachable: true, on: true, can: [], playing: { title: "Dune", position: 600, duration: 3600, at: new Date(0).toISOString() } };
  assert.equal(minutesLeft(tv, 600_000), 40);
  assert.equal(minutesLeft({ ...tv, state: "paused" }, 600_000), 50);
  assert.equal(minutesLeft({ ...tv, playing: { title: "Live" } }), null);
});
