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
