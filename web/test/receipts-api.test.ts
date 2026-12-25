// node --test: what the phone sends when a receipt line is confirmed (rev2 M4): nothing is remembered unless asked.
import "./support/browser.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { api } from "../src/api.ts";

const sent: { method: string; url: string; body: unknown }[] = [];
(globalThis as Record<string, unknown>).fetch = async (url: string, init: { method: string; body?: string }) => {
  sent.push({ method: init.method, url, body: init.body === undefined ? undefined : JSON.parse(init.body) });
  return { ok: true, status: 200, json: async () => ({}) };
};

test("confirming a line does not remember by default", async () => {
  await api.confirmReceiptLine("l1", "i1");
  assert.deepEqual(sent.at(-1), { method: "POST", url: "/api/v1/receipts/lines/l1/confirm", body: { itemId: "i1", remember: false } });
});

test("confirming a line remembers only when the person ticked the box", async () => {
  await api.confirmReceiptLine("l1", "i1", true);
  assert.deepEqual(sent.at(-1)!.body, { itemId: "i1", remember: true });
});

test("forgetting a saved answer is a DELETE with the kind and key in the query", async () => {
  await api.forgetReceiptAlias({ kind: "name", key: "fred_meyer:oatly oat milk" });
  assert.deepEqual(sent.at(-1), { method: "DELETE", url: "/api/v1/receipts/aliases?kind=name&key=fred_meyer%3Aoatly%20oat%20milk", body: undefined });
});

// L5: the Kroger cart tap carries an id, and a double tap or a retry after no answer is the same id.
test("a cart send carries a request id; a second tap while it is unanswered reuses it", async () => {
  let release: () => void = () => {};
  const held = new Promise<void>((r) => (release = r));
  const before = sent.length;
  const realFetch = (globalThis as Record<string, unknown>).fetch as (u: string, i: { method: string; body?: string }) => Promise<unknown>;
  (globalThis as Record<string, unknown>).fetch = async (u: string, i: { method: string; body?: string }) => {
    await held;
    return realFetch(u, i);
  };
  const first = api.krogerCart();
  const second = api.krogerCart();
  release();
  await Promise.all([first, second]);
  (globalThis as Record<string, unknown>).fetch = realFetch;
  const bodies = sent.slice(before).map((s) => s.body as { again: boolean; requestId: string });
  assert.equal(bodies.length, 2);
  assert.match(bodies[0]!.requestId, /^cart-[a-z0-9-]{8,}$/);
  assert.equal(bodies[0]!.requestId, bodies[1]!.requestId, "same tap, same id");
  await api.krogerCart();
  assert.notEqual((sent.at(-1)!.body as { requestId: string }).requestId, bodies[0]!.requestId, "an answered send is over: the next tap is new");
});

test("after no answer (timeout), the retry is the same send; after an error answer it is not", async () => {
  const realFetch = (globalThis as Record<string, unknown>).fetch;
  let fail: "net" | "http" | null = "net";
  (globalThis as Record<string, unknown>).fetch = async (url: string, init: { method: string; body?: string }) => {
    sent.push({ method: init.method, url, body: init.body === undefined ? undefined : JSON.parse(init.body) });
    if (fail === "net") throw new TypeError("offline");
    if (fail === "http") return { ok: false, status: 502, json: async () => ({ detail: "kroger down" }) };
    return { ok: true, status: 200, json: async () => ({}) };
  };
  const id = () => (sent.at(-1)!.body as { requestId: string }).requestId;
  await assert.rejects(api.krogerCart());
  const lost = id();
  fail = "http";
  await assert.rejects(api.krogerCart());
  assert.equal(id(), lost, "no answer last time: same id");
  await assert.rejects(api.krogerCart());
  assert.notEqual(id(), lost, "the server answered with an error: a fresh send");
  (globalThis as Record<string, unknown>).fetch = realFetch;
});
