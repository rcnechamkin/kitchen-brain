// node --test: the one-time code `kern-admin pair` prints is traded for this phone's token.
import "./support/browser.ts";
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { readPairing, redeem } from "../src/kern-pair.ts";

// Kern's own test vector shape: devices.rs pair_payload = "kern-pair:" + unpadded base64url of {"code": …, "v": 1}.
const code = "kpc_" + "0a1b2c3d".repeat(8);
const pack = (o: unknown) => "kern-pair:" + Buffer.from(JSON.stringify(o)).toString("base64url");
const origin = "https://kern.example.test";
const realFetch = globalThis.fetch;
let calls: { url: string; init: RequestInit }[];
const answer = (status: number, body: unknown) => {
  globalThis.fetch = (async (url: string, init: RequestInit) => (calls.push({ url, init }), new Response(JSON.stringify(body), { status }))) as typeof fetch;
};
beforeEach(() => (calls = []));
afterEach(() => (globalThis.fetch = realFetch));

test("every way a code reaches the phone is read as a code, never as a token", () => {
  const payload = pack({ v: 1, code });
  for (const raw of [payload, `  ${payload}\n`, `https://kitchen.example.test/#kern-pair=${payload}`, `#kern-pair=${payload}`, `#kern-pair=${encodeURIComponent(payload)}`, code])
    assert.deepEqual(readPairing(raw), { code }, raw);
});

test("a device token still works, and junk is refused", () => {
  assert.deepEqual(readPairing("kdt_0123456789abcdef"), { token: "kdt_0123456789abcdef" });
  assert.deepEqual(readPairing(pack({ token: "kdt_0123456789abcdef" })), { token: "kdt_0123456789abcdef" });
  for (const raw of ["", "short", "two words and more here", "kern-pair:!!!", pack({ v: 1 }), pack({ code: 7 }), "klk_" + "a".repeat(43), "some-password-or-other-1234", pack({ token: "klk_" + "a".repeat(43) }), pack({ code: "not-a-code-at-all-1234" })]) assert.equal(readPairing(raw), null, raw);
});

test("the code is traded once, in the body, with no credentials and never in the address", async () => {
  answer(201, { token: "kdt_" + "f".repeat(64), member: "cody" });
  assert.deepEqual(await redeem(origin, { code }), { token: "kdt_" + "f".repeat(64), member: "cody" });
  assert.equal(calls.length, 1);
  assert.equal(calls[0]!.url, origin + "/api/v1/pair");
  assert.equal(calls[0]!.init.method, "POST");
  assert.deepEqual(JSON.parse(calls[0]!.init.body as string), { code });
  assert.equal(new Headers(calls[0]!.init.headers).get("authorization"), null);
});

test("a token as it is needs no call", async () => {
  answer(500, {});
  assert.deepEqual(await redeem(origin, { token: "kdt_0123456789abcdef" }), { token: "kdt_0123456789abcdef" });
  assert.equal(calls.length, 0);
});

test("a refusal says what to do and gives no token", async () => {
  for (const [status, body, says] of [[401, {}, /been used or expired/], [429, {}, /Wait a minute/], [503, {}, /Couldn't pair/], [201, {}, /Couldn't pair/]] as const) {
    answer(status, body);
    const got = await redeem(origin, { code });
    assert.ok("said" in got && says.test(got.said), String(status));
  }
  globalThis.fetch = (async () => { throw new TypeError("failed"); }) as typeof fetch;
  const got = await redeem(origin, { code });
  assert.ok("said" in got && /Tailscale/.test(got.said));
});
