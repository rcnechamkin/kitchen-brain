// node --test: a phone's Gemmy calls carry its own token and name nobody (sprint 2, WS5).
import "./support/browser.ts";
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { httpsAddress, ifThere, meApi, Refused, trouble } from "../src/me-api.ts";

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

test("what Gemmy remembers: own and household only, never what the other person shared", async () => {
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

test("a refusal or an unreachable Gemmy is an error the screen can word, not a silent success", async () => {
  await assert.rejects(meApi(codyPhone).setCloud(true)); // 404 here: no answer prepared
});

test("connections, Avrana and documents: the routes, and nothing in them that names a member", async () => {
  const api = meApi(codyPhone);
  answers["GET /api/v1/me/connectors"] = { connectors: [{ id: "web", kind: "builtin", name: "Web search", state: "on", tools: [], removable: false }] };
  answers["POST /api/v1/me/connectors"] = { id: "c1", name: "Family" };
  answers["PUT /api/v1/me/connectors/c%2F1"] = {};
  answers["DELETE /api/v1/me/connectors/c%2F1"] = {};
  answers["GET /api/v1/me/media-link"] = { linked: true, configured: true, voice: false, claude: false };
  answers["PUT /api/v1/me/media-link"] = { linked: true };
  answers["PUT /api/v1/me/media-link/voice"] = {};
  answers["GET /api/v1/knowledge"] = { sources: [{ id: "d1", title: "Washer", scope: "household" }] };
  answers["POST /api/v1/knowledge/upload"] = {};
  assert.equal((await api.connectors())[0]!.name, "Web search");
  await api.addConnector({ kind: "calendar", name: "Family", url: "https://cal.example/private.ics" });
  await api.setConnector("c/1", false);
  await api.removeConnector("c/1");
  assert.equal((await api.mediaLink()).voice, false);
  await api.linkMedia("synthetic-link");
  await api.setMediaVoice(true);
  assert.equal((await api.documents()).length, 1);
  await api.addDocument(new File(["hello"], "a b&c.txt", { type: "text/plain" }), "personal");
  const bodies = calls.map((c) => (typeof c.body === "string" ? JSON.parse(c.body) : c.body instanceof Blob ? "file" : null));
  assert.deepEqual(bodies, [null, { kind: "calendar", name: "Family", url: "https://cal.example/private.ics" }, { enabled: false }, null, null, { token: "synthetic-link" }, { enabled: true }, null, "file"]);
  assert.ok(calls.at(-1)!.url.endsWith("/api/v1/knowledge/upload?filename=a+b%26c.txt&title=a+b%26c&scope=personal"));
  assert.ok(!calls.some((c) => /private\.ics|synthetic-link/.test(c.url)), "no secret in an address");
});

test("an older server without a route: that part is null, and any other trouble is still trouble", async () => {
  assert.equal(await ifThere(meApi(codyPhone).connectors()), null);
  // kern-core 1bc9c21 (Sprint 2) says 403 for a path it doesn't know.
  for (const gone of [403, 405]) assert.equal(await ifThere(Promise.reject(new Refused(gone, ""))), null);
  await assert.rejects(ifThere(Promise.reject(new Refused(503, ""))));
  await assert.rejects(ifThere(Promise.reject(new TypeError("offline"))));
});

test("the server's own reason is shown when it's about what was sent", () => {
  assert.equal(trouble(new Refused(422, "that is not an Avrana Gemmy link token")), "That is not an Avrana Gemmy link token.");
  assert.equal(trouble(new Refused(503, "db down at 10.0.0.1")), "That didn't work. Try again.");
  assert.equal(trouble(new TypeError("Failed to fetch")), "Couldn't reach Gemmy. Try again.");
});

test("addresses: webcal becomes https; plain http and passwords in it are refused", () => {
  assert.equal(httpsAddress(" webcal://p1.example.com/pub/x "), "https://p1.example.com/pub/x");
  for (const bad of ["http://x.example/a.ics", "https://u:p@x.example/", "file:///etc", "family calendar", ""]) assert.equal(httpsAddress(bad), null, bad);
});
