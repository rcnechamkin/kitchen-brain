// node --test: the photo queue, the upload (progress and what each status means) and the resize maths.
import "./support/browser.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { fitSize } from "../src/scan-prep.ts";
import { createQueue, memoryStore, newId, type Uploader } from "../src/scan-queue.ts";
import { classify, uploadScan, type XhrLike } from "../src/scan-upload.ts";

const photo = (n: string): Blob => new Blob([n], { type: "image/jpeg" });
let k = 0;
const ids = () => `id-${++k}`;

test("a photo is kept the moment it is added, before any upload", async () => {
  const store = memoryStore();
  const q = createQueue(store, async () => ({ kind: "retry" }), ids);
  const id = await q.add(photo("a"));
  assert.deepEqual((await store.all()).map((x) => x.id), [id]);
});

test("flush sends oldest first and removes each once the server said yes", async () => {
  const store = memoryStore();
  const sent: string[] = [];
  const up: Uploader = async (id) => (sent.push(id), { kind: "ok" });
  const q = createQueue(store, up, ids);
  const a = await q.add(photo("a"));
  await new Promise((r) => setTimeout(r, 2));
  const b = await q.add(photo("b"));
  const told: string[] = [];
  q.onSent = (id) => told.push(id);
  await q.flush();
  assert.deepEqual(sent, [a, b]);
  assert.deepEqual(told, [a, b]);
  assert.equal((await store.all()).length, 0);
});

test("offline: the photo stays queued and the next flush retries with the same id", async () => {
  const store = memoryStore();
  const seen: string[] = [];
  let online = false;
  const up: Uploader = async (id) => (seen.push(id), online ? { kind: "ok" } : { kind: "retry" });
  const q = createQueue(store, up, ids);
  const id = await q.add(photo("a"));
  await q.flush();
  assert.equal((await store.all()).length, 1);
  online = true;
  await q.flush();
  assert.deepEqual(seen, [id, id]);
  assert.equal((await store.all()).length, 0);
});

test("a failed photo stops the run so later ones keep their order", async () => {
  const store = memoryStore();
  const seen: string[] = [];
  const up: Uploader = async (id) => (seen.push(id), { kind: "retry" });
  const q = createQueue(store, up, ids);
  await q.add(photo("a"));
  await new Promise((r) => setTimeout(r, 2));
  await q.add(photo("b"));
  await q.flush();
  assert.equal(seen.length, 1);
  assert.equal((await store.all()).length, 2);
});

test("a photo the server will never take is dropped with its reason", async () => {
  const store = memoryStore();
  const q = createQueue(store, async () => ({ kind: "drop", message: "That photo is too big." }), ids);
  const said: string[] = [];
  q.onDropped = (_id, m) => said.push(m);
  await q.add(photo("a"));
  await q.flush();
  assert.deepEqual(said, ["That photo is too big."]);
  assert.equal((await store.all()).length, 0);
});

test("two flushes at once do not send a photo twice", async () => {
  const store = memoryStore();
  let calls = 0;
  const up: Uploader = async () => (calls++, await new Promise((r) => setTimeout(r, 5)), { kind: "ok" });
  const q = createQueue(store, up, ids);
  await q.add(photo("a"));
  await Promise.all([q.flush(), q.flush()]);
  assert.equal(calls, 1);
});

test("progress is reported while a photo goes", async () => {
  const store = memoryStore();
  const q = createQueue(store, async (_id, _b, p) => (p(0.5), { kind: "ok" }), ids);
  const seen: number[] = [];
  q.onChange = () => {
    for (const f of q.progress.values()) seen.push(f);
  };
  await q.add(photo("a"));
  await q.flush();
  assert.ok(seen.includes(0.5));
  assert.equal(q.progress.size, 0);
});

test("ids made on the phone are uuids", () => {
  assert.match(newId(), /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/);
});

// --- the upload itself, with a stand-in for XMLHttpRequest -------------------------------------

function fakeXhr(status: number | "error", progress: [number, number][] = []): { x: XhrLike; sent: { method: string; url: string; headers: Record<string, string> } } {
  const sent = { method: "", url: "", headers: {} as Record<string, string> };
  const x: XhrLike = {
    open: (m, u) => ((sent.method = m), (sent.url = u)),
    setRequestHeader: (n, v) => void (sent.headers[n] = v),
    send: () => {
      for (const [loaded, total] of progress) x.upload.onprogress?.({ lengthComputable: true, loaded, total });
      queueMicrotask(() => (status === "error" ? x.onerror?.() : ((x.status = status), x.onload?.())));
    },
    abort: () => {},
    upload: { onprogress: null },
    onload: null,
    onerror: null,
    ontimeout: null,
    onabort: null,
    status: 0,
    timeout: 0,
  };
  return { x, sent };
}

test("the upload is a PUT to the scan id with the phone's headers and reports progress", async () => {
  const { x, sent } = fakeXhr(202, [[50, 200], [200, 200]]);
  const got: number[] = [];
  const r = await uploadScan("abc", photo("a"), (f) => got.push(f), () => x);
  assert.deepEqual(r, { kind: "ok" });
  assert.equal(sent.method, "PUT");
  assert.equal(sent.url, "/api/v1/receipts/scans/abc");
  assert.equal(sent.headers["Content-Type"], "image/jpeg");
  assert.ok("X-Who" in sent.headers);
  assert.deepEqual(got, [0.25, 1]);
});

test("a dead connection is a retry", async () => {
  assert.deepEqual(await uploadScan("a", photo("a"), () => {}, () => fakeXhr("error").x), { kind: "retry" });
});

test("what each status means for the waiting photo", () => {
  assert.equal(classify(200).kind, "ok");
  assert.equal(classify(202).kind, "ok");
  assert.deepEqual(classify(413), { kind: "drop", message: "That photo is too big." });
  assert.deepEqual(classify(415), { kind: "drop", message: "That isn't a photo we can read." });
  assert.equal(classify(500).kind, "retry");
  assert.equal(classify(503).kind, "retry");
  assert.equal(classify(401).kind, "retry");
  assert.equal(classify(422).kind, "drop");
});

// --- resizing ----------------------------------------------------------------------------------

test("a big photo is scaled so the long side is 2000", () => {
  assert.deepEqual(fitSize(4000, 3000), { width: 2000, height: 1500 });
  assert.deepEqual(fitSize(3000, 4000), { width: 1500, height: 2000 });
});

test("a small photo is never scaled up", () => {
  assert.deepEqual(fitSize(800, 600), { width: 800, height: 600 });
  assert.deepEqual(fitSize(2000, 2000), { width: 2000, height: 2000 });
});

test("a very thin photo keeps at least one pixel", () => {
  assert.deepEqual(fitSize(40000, 10), { width: 2000, height: 1 });
});
