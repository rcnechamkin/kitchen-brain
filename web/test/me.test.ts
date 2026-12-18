// node --test: a phone's Kern privacy calls carry its own token and name nobody (sprint 2, WS5).
import "./support/browser.ts";
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { meApi } from "../src/me-api.ts";

type Call = { method: string; url: string; auth: string | null; body: string | undefined };
let calls: Call[];
let answers: Record<string, unknown>;
const realFetch = globalThis.fetch;
const codyPhone = { origin: "https://kern.example.test", token: "cody-device-token-0123456789" };

beforeEach(() => {
  calls = [];
  answers = {};
  globalThis.fetch = (async (url: string, init: RequestInit = {}) => {
    const h = new Headers(init.headers);
    calls.push({ method: init.method ?? "GET", url, auth: h.get("authorization"), body: init.body as string | undefined });
    const key = `${init.method ?? "GET"} ${new URL(url).pathname}`;
    return new Response(JSON.stringify(answers[key] ?? {}), { status: key in answers ? 200 : 404, headers: { "content-type": "application/json" } });
  }) as typeof fetch;
});
afterEach(() => {
  globalThis.fetch = realFetch;
});

test("settings go to kern-core with this phone's token and no member field anywhere", async () => {
  answers["GET /api/v1/me/settings"] = { member: "cody", cloudOptIn: false, cloudOptInSource: "default" };
  answers["PUT /api/v1/me/settings"] = { member: "cody", cloudOptIn: true, cloudOptInSource: "member" };
  const api = meApi(codyPhone);
  assert.equal((await api.get()).cloudOptIn, false);
  assert.equal((await api.setCloud(true)).cloudOptIn, true);
  assert.deepEqual(JSON.parse(calls[1]!.body!), { cloudOptIn: true });
  assert.equal(calls[1]!.method, "PUT");
  for (const c of calls) {
    assert.equal(c.auth, "Bearer cody-device-token-0123456789");
    assert.ok(!/member/.test(c.url), c.url);
  }
});

test("two phones, two tokens: each call carries only its own phone's token", async () => {
  answers["GET /api/v1/me/settings"] = { member: "x", cloudOptIn: false, cloudOptInSource: "default" };
  await meApi(codyPhone).get();
  await meApi({ origin: codyPhone.origin, token: "partner-device-token-9876543210" }).get();
  assert.deepEqual(calls.map((c) => c.auth), ["Bearer cody-device-token-0123456789", "Bearer partner-device-token-9876543210"]);
});

test("what Kern remembers: own and household only, never what the other person shared", async () => {
  answers["GET /api/v1/memory"] = {
    items: [
      { id: "1", content: "likes oat milk", scope: "personal:cody", kind: "preference" },
      { id: "2", content: "partner allergy note", scope: "personal:sam", kind: "fact" },
      { id: "3", content: "we shop on Sundays", scope: "household", kind: "fact" },
    ],
  };
  assert.deepEqual((await meApi(codyPhone).memory("cody")).map((i) => i.id), ["1", "3"]);
});

test("forgetting one item and forgetting conversations", async () => {
  answers["DELETE /api/v1/memory/abc%2F1"] = { deleted: "x" };
  answers["DELETE /api/v1/me/conversations"] = { scrubbed: 4 };
  const api = meApi(codyPhone);
  await api.forget("abc/1");
  assert.equal(await api.forgetConversations(), 4);
  assert.equal(calls.every((c) => c.body === undefined), true);
});

test("not paired: nothing is sent", async () => {
  await assert.rejects(meApi({ origin: codyPhone.origin, token: "" }).get());
  await assert.rejects(meApi({ origin: null, token: "t" }).get());
  assert.equal(calls.length, 0);
});

test("a refusal or an unreachable Kern is an error the screen can word, not a silent success", async () => {
  await assert.rejects(meApi(codyPhone).setCloud(true)); // 404 here: no answer prepared
});
