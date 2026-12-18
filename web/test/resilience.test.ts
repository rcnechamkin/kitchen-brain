// node --test: the phone app's offline queue and sync against a fake server that drops requests,
// loses answers, fails with 5xx and turns the phone away for want of the household key.
import "./support/browser.ts";
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { FakeServer } from "./support/server.ts";
import { saved } from "./support/browser.ts";
import { state } from "../src/state.ts";
import { sync } from "../src/sync.ts";
import { addTo, commit, editEntry, setKey, setStock, tapStaple, toggle } from "../src/actions.ts";
import { settle } from "../src/notice.ts";
import { limits } from "../src/api.ts";

let server: FakeServer;
/** Every tap starts a sync of its own in the background; give it (and the fake network) a moment. */
const wait = (): Promise<void> => new Promise((r) => setTimeout(r, 30));
/** Let anything running finish, run one more sync, let its follow-up finish. */
const idle = async (): Promise<void> => {
  await wait();
  await sync();
  await wait();
};

beforeEach(async () => {
  server = new FakeServer();
  server.install();
  Object.assign(state, { lists: [], entries: {}, pantry: [], list: null, online: true, locked: false, key: "", me: "Cody", tickedAt: {}, notice: null });
  state.queue.length = 0;
  state.hidden.clear();
  await idle(); // first look: lists and pantry
  state.list = "fm";
});
afterEach(() => settle());

const names = (listId: string) => (state.entries[listId] ?? []).map((e) => e.name);
const reached = () => server.seen.filter((r) => r.method !== "GET").map((r) => `${r.method} ${r.path.replace(/\/[a-z]+-\d+/, "/:id")}`);

test("offline: taps change the screen at once and the queue keeps their order", async () => {
  server.offline = true;
  const milk = addTo("fm", "oat milk")!;
  toggle(milk);
  addTo("fm", "soap");
  await wait();
  assert.equal(state.online, false);
  assert.deepEqual(state.queue.map((o) => o.op), ["add", "check", "add"]);
  assert.deepEqual(names("fm"), ["Oat milk", "Soap"], "both lines are on screen");
  assert.equal(state.entries.fm!.find((e) => e.name === "Oat milk")!.checked, true);
  assert.deepEqual(saved("queue"), JSON.parse(JSON.stringify(state.queue)), "the queue is saved, so it survives the app closing");
  assert.equal(server.seen.filter((r) => r.method !== "GET").length, 0, "nothing reached the server");
});

test("back online: the queue replays in order, once, and placeholder ids become the real ones", async () => {
  server.offline = true;
  const milk = addTo("fm", "oat milk")!;
  toggle(milk);
  addTo("fm", "soap");
  await wait();
  server.offline = false;
  await idle();
  assert.equal(state.online, true);
  assert.equal(state.queue.length, 0);
  assert.deepEqual(reached(), ["POST /lists/fm/items", "PATCH /entries/:id", "POST /lists/fm/items"]);
  assert.equal(server.entries.fm!.length, 2);
  assert.equal(server.entries.fm![0]!.checked, true, "the tick followed the line it was made on, to its real id");
  assert.deepEqual(server.history, ["OUT Oat milk", "BOUGHT Oat milk", "OUT Soap"]);
  assert.ok(state.entries.fm!.every((e) => !e.id.startsWith("tmp")), "no placeholder ids left");
});

test("a request that arrived but whose answer was lost is replayed without a second line or a second purchase", async () => {
  server.faults.push({ when: (r) => r.method === "POST" && r.path.endsWith("/items"), kind: "drop-after" });
  addTo("fm", "oat milk");
  await wait();
  assert.equal(state.online, false);
  assert.equal(state.queue.length, 1, "kept: the phone never heard back");
  assert.equal(server.entries.fm!.length, 1, "but the server has it");
  await idle(); // the next try
  assert.equal(state.queue.length, 0);
  assert.equal(server.entries.fm!.length, 1, "one line, not two");
  assert.deepEqual(server.history, ["OUT Oat milk"], "one history row");
  assert.deepEqual(names("fm"), ["Oat milk"]);
});

test("a tick whose answer was lost is replayed without a second purchase", async () => {
  const eggs = server.line("fm", "Eggs");
  await idle();
  server.faults.push({ when: (r) => r.method === "PATCH", kind: "drop-after" });
  toggle(state.entries.fm!.find((e) => e.id === eggs.id)!);
  await wait();
  assert.equal(state.queue.length, 1);
  await idle();
  assert.equal(state.queue.length, 0);
  assert.deepEqual(server.history.filter((h) => h.startsWith("BOUGHT")), ["BOUGHT Eggs"]);
});

test("a 503 in the middle keeps that change and everything after it, in order", async () => {
  server.faults.push({ when: (r) => r.method === "POST" && r.body?.item === "soap", kind: "status", status: 503 });
  addTo("fm", "oat milk");
  addTo("fm", "soap");
  addTo("fm", "rice");
  await wait();
  assert.deepEqual(state.queue.map((o) => (o as { item: string }).item), ["soap", "rice"]);
  assert.deepEqual(server.open("fm"), ["Oat milk"]);
  assert.deepEqual(names("fm"), ["Oat milk", "Soap", "Rice"], "the screen still shows all three");
  await idle();
  assert.deepEqual(server.open("fm"), ["Oat milk", "Soap", "Rice"], "in the order they were made");
});

test("the household key: turned away keeps the queue and says locked; the key unlocks and sends it", async () => {
  server.requiredKey = "house-key";
  addTo("fm", "oat milk");
  await wait();
  assert.equal(state.locked, true);
  assert.equal(state.queue.length, 1, "nothing is lost while locked");
  setKey("house-key");
  await idle();
  assert.equal(state.locked, false);
  assert.equal(state.queue.length, 0);
  assert.deepEqual(server.open("fm"), ["Oat milk"]);
});

test("a refused change (404: gone on the other phone) is dropped with a note and the rest still goes", async () => {
  const eggs = server.line("fm", "Eggs");
  await idle();
  const mine = state.entries.fm!.find((e) => e.id === eggs.id)!;
  server.other("DELETE", `/entries/${eggs.id}`); // the other phone took it off
  editEntry(mine, { quantity: 3 });
  addTo("fm", "soap");
  await idle();
  assert.equal(state.queue.length, 0, "not stuck behind the refusal");
  assert.equal(state.notice?.text, "Not saved. It was taken off on the other phone.");
  assert.deepEqual(server.open("fm"), ["Soap"]);
});

test("a tick or removal of a line that is already gone says nothing and loses nothing", async () => {
  const eggs = server.line("fm", "Eggs");
  await idle();
  server.other("DELETE", `/entries/${eggs.id}`);
  toggle(state.entries.fm!.find((e) => e.id === eggs.id)!);
  await idle();
  assert.equal(state.queue.length, 0);
  assert.equal(state.notice, null);
});

test("two phones tick the same line: one purchase, and this phone ends up showing what the server has", async () => {
  const eggs = server.line("fm", "Eggs");
  await idle();
  server.offline = true;
  toggle(state.entries.fm!.find((e) => e.id === eggs.id)!); // this phone, in the store with no signal
  server.other("PATCH", `/entries/${eggs.id}`, { checked: true }, "Sam"); // the other phone, with signal
  server.offline = false;
  await idle();
  assert.deepEqual(server.history.filter((h) => h.startsWith("BOUGHT")), ["BOUGHT Eggs"], "one purchase, not two");
  assert.equal(state.queue.length, 0);
  assert.equal(state.entries.fm![0]!.checked, true);
  assert.equal(server.entries.fm![0]!.checkedBy, "Sam", "first tick keeps its name");
});

test("one phone ticks a line while the other marks it Out: both end on the server's answer, nothing is stuck", async () => {
  const milkItem = server.pantry.find((s) => s.name === "Milk")!;
  const line = server.line("fm", "Milk", { itemId: milkItem.id });
  milkItem.state = "OUT";
  await idle();
  server.offline = true;
  toggle(state.entries.fm!.find((e) => e.id === line.id)!); // this phone ticks it in the store
  server.other("POST", `/stock/${milkItem.id}`, { state: "OUT" }); // the other phone says Out (already Out)
  server.offline = false;
  await idle();
  assert.equal(state.queue.length, 0);
  const local = state.entries.fm!.map((e) => `${e.name}:${e.checked}`);
  const there = server.entries.fm!.map((e) => `${e.name}:${e.checked}`);
  assert.deepEqual(local, there, "after a sync the phone shows what the server has");
  assert.deepEqual(server.history.filter((h) => h.startsWith("BOUGHT")), ["BOUGHT Milk"]);
});

test("Out then back: two quick Pantry taps are two queued changes, sent in order", async () => {
  server.offline = true;
  const milk = state.pantry.find((s) => s.name === "Milk")!;
  tapStaple(milk); // Out
  tapStaple(milk); // back to Have
  await idle();
  assert.deepEqual(state.queue.map((o) => (o as { state: string }).state), ["OUT", "STOCKED"]);
  server.offline = false;
  await idle();
  assert.equal(server.pantry.find((s) => s.name === "Milk")!.state, "STOCKED");
  assert.equal(state.pantry.find((s) => s.name === "Milk")!.state, "STOCKED");
});

test("changes made while a sync is in flight are sent by that sync's follow-up, not lost or doubled", async () => {
  addTo("fm", "oat milk");
  const first = sync();
  const second = sync(); // already running: returns at once
  addTo("fm", "soap"); // queued mid-sync
  await first;
  await second;
  await idle();
  assert.deepEqual(server.open("fm"), ["Oat milk", "Soap"]);
  assert.equal(state.queue.length, 0);
});

test("a pull never overwrites what is still waiting in the queue", async () => {
  server.faults.push({ when: (r) => r.method === "POST", kind: "status", status: 503 });
  addTo("fm", "oat milk");
  await wait();
  assert.equal(state.queue.length, 1);
  assert.deepEqual(names("fm"), ["Oat milk"], "still on screen, though the server has not got it");
  server.line("fm", "Eggs"); // the other phone adds eggs meanwhile
  await idle(); // sends the queue, then pulls
  assert.deepEqual(names("fm").sort(), ["Eggs", "Oat milk"]);
});

test("a rejected add (422) is dropped with the server's reason, and later changes still go", async () => {
  server.faults.push({ when: (r) => r.method === "POST" && r.body?.item === "bad", kind: "status", status: 422 });
  addTo("fm", "bad");
  addTo("fm", "soap");
  await idle();
  assert.equal(state.queue.length, 0);
  assert.match(state.notice?.text ?? "", /^Not saved\./);
  assert.deepEqual(server.open("fm"), ["Soap"]);
});

test("setStock then undo within the notice sends both, in order, and ends at the first state", async () => {
  const eggs = state.pantry.find((s) => s.name === "Eggs")!;
  setStock(eggs, "OUT");
  state.notice?.undo?.();
  await idle();
  assert.deepEqual(server.pantry.find((s) => s.name === "Eggs")!.state, "STOCKED");
  assert.equal(state.queue.length, 0);
});

test("a connection that never answers is given up on, so the next sync can send the queue", async () => {
  limits.timeoutMs = 60;
  server.faults.push({ when: (r) => r.method === "POST", kind: "hang" });
  addTo("fm", "oat milk");
  await new Promise((r) => setTimeout(r, 200)); // past the timeout
  assert.equal(state.online, false, "the hang ended in an offline state, not a stuck 'running'");
  assert.equal(state.queue.length, 1);
  await idle(); // the next try goes through
  assert.equal(state.queue.length, 0);
  assert.deepEqual(server.open("fm"), ["Oat milk"]);
  limits.timeoutMs = 20_000;
});

test("every try of one queued change carries the same X-Request-Id, and a replay after a lost answer is answered, not refused", async () => {
  // Creating a recipe is not idempotent: the second try would be refused ("already exists") and the phone would say
  // "Not saved" for something that was saved. With the id the server gives the first answer again.
  server.faults.push({ when: (r) => r.method === "POST" && r.path === "/recipes", kind: "drop-after" });
  commit({ op: "recipe", tmp: "tmp-r1", body: { name: "Soup", lines: ["1 onion"], steps: [], serves: "", sourceUrl: "" } as never });
  await wait();
  assert.equal(state.queue.length, 1, "kept: the phone never heard back");
  await idle();
  assert.equal(state.queue.length, 0);
  assert.equal(state.notice, null, "no 'Not saved' for a change that was saved");
  const tries = server.tried.filter((r) => r.method === "POST" && r.path === "/recipes");
  assert.equal(tries.length, 2);
  assert.ok(tries[0]!.rid && tries[0]!.rid === tries[1]!.rid, `same id both times: ${tries.map((t) => t.rid)}`);
  assert.equal(server.recipes.length, 1);
});

test("two different changes get different ids, and a plain read sends none", async () => {
  server.offline = true;
  commit({ op: "baseline" }, { op: "baseline" });
  const [a, b] = state.queue;
  assert.ok(a!.rid && b!.rid && a!.rid !== b!.rid);
  state.queue.length = 0;
  server.offline = false;
  await idle();
  assert.ok(server.seen.filter((r) => r.method === "GET").every((r) => r.rid === undefined));
});
