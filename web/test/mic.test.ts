// The mic's recording as the server wants it, what's said when it can't, and alerts surviving a new sign-in.
import { wipeStorage } from "./support/browser.ts";
import { beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { kern } from "../src/kern.ts";
import { toWav, words } from "../src/mic.ts";
import { alertsKeep, alertsStart, alertsStop, bytes } from "../src/alerts.ts";

let calls: { url: string; method: string; body: any }[] = [];
let answer: () => Response | Promise<Response> = () => new Response("{}");
beforeEach(() => {
  wipeStorage();
  Object.assign(kern, { origin: "https://gemmy.test", token: "token-one", refused: false, alerts: true, listen: true });
  calls = [];
  (globalThis as any).fetch = async (url: string, init: RequestInit) => (calls.push({ url, method: init.method!, body: init.body }), answer());
});
const json = (body: unknown, status = 200) => () => new Response(JSON.stringify(body), { status });

test("a plain 16 kHz mono recording", () => {
  const v = new DataView(toWav(Float32Array.from([0, 1, -1, 2])));
  const at = (i: number) => String.fromCharCode(...new Uint8Array(v.buffer, i, 4));
  assert.deepEqual([at(0), at(8), at(36)], ["RIFF", "WAVE", "data"]);
  assert.deepEqual([v.getUint16(22, true), v.getUint32(24, true), v.getUint16(34, true), v.getUint32(40, true)], [1, 16000, 16, 8]);
  assert.deepEqual([44, 46, 48, 50].map((i) => v.getInt16(i, true)), [0, 32767, -32767, 32767], "too loud is cut, not wrapped");
});

test("the words come back, or why not", async () => {
  const wav = toWav(new Float32Array(10));
  answer = json({ text: "Add eggs." });
  assert.deepEqual(await words(wav), { words: "Add eggs." });
  assert.equal(calls[0]!.url, "https://gemmy.test/api/v1/listen");
  answer = json({ text: "" });
  assert.deepEqual(await words(wav), { said: "Didn't catch that." });
  answer = json({ code: "failed" }, 502);
  assert.match((await words(wav) as { said: string }).said, /Try again/);
  answer = () => Promise.reject(new Error("gone"));
  assert.deepEqual(await words(wav), { said: "Couldn't reach Gemmy. Try again." });
  assert.equal(await words(wav, () => false), null, "cancelled meanwhile: nothing is said");
});

test("alerts: on, kept after signing in again, off", async () => {
  const g = globalThis as any;
  let permission = "granted";
  let subscribed: any = null;
  g.Notification = { get permission() { return permission; }, requestPermission: async () => permission };
  g.PushManager = class {};
  const pushManager = {
    getSubscription: async () => subscribed,
    subscribe: async (o: any) => (subscribed = { key: o.applicationServerKey, toJSON: () => ({ endpoint: "https://web.push.apple.com/x", keys: { p256dh: "k", auth: "a" } }), unsubscribe: async () => (subscribed = null) }),
  };
  const reg = { pushManager };
  Object.defineProperty(g.navigator, "serviceWorker", { configurable: true, value: { ready: Promise.resolve(reg), getRegistration: async () => reg } });
  answer = json({ key: "BAUG" });
  permission = "denied";
  assert.match((await alertsStart())!, /blocked/);
  assert.equal(calls.length, 0);
  permission = "granted";
  assert.equal(await alertsStart(), null);
  assert.deepEqual([...subscribed.key], [4, 5, 6]);
  assert.deepEqual(JSON.parse(calls[1]!.body), { endpoint: "https://web.push.apple.com/x", p256dh: "k", auth: "a" });
  await alertsKeep();
  assert.equal(calls.length, 2, "same sign-in: nothing to do");
  kern.token = "token-two";
  await alertsKeep();
  await alertsKeep();
  assert.equal(calls.length, 4, "told once under the new sign-in");
  await alertsStop();
  assert.equal(subscribed, null);
  assert.equal(calls.at(-1)!.method, "DELETE");
  assert.deepEqual([...bytes("-_8")], [251, 255]);
});
