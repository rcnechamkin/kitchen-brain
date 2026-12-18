// node --test: typing an item says what happened and makes a wrong one a single tap to take back (sprint 2, WS5).
import "./support/browser.ts";
import { afterEach, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { FakeServer } from "./support/server.ts";
import { state } from "../src/state.ts";
import { sync } from "../src/sync.ts";
import { addItem, addTo, toggle } from "../src/actions.ts";
import { notify, settle } from "../src/notice.ts";

let server: FakeServer;
const wait = (): Promise<void> => new Promise((r) => setTimeout(r, 30));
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
  await idle();
  state.list = "fm";
});
afterEach(() => settle());

const names = (listId: string) => (state.entries[listId] ?? []).filter((e) => !e.checked).map((e) => e.name);

test("a typed item gets a notice with Undo, and one tap takes it back", async () => {
  addItem("Bananna");
  assert.equal(state.notice?.text, "Added bananna");
  assert.equal(state.notice?.label ?? "Undo", "Undo");
  assert.deepEqual(names("fm"), ["Bananna"]);
  state.notice!.undo!();
  assert.deepEqual(names("fm"), []);
  await idle();
  assert.deepEqual(names("fm"), []); // and the server never keeps it
});

test("Undo still works after the server swapped the row for its own copy", async () => {
  addItem("Oat milk");
  await idle();
  addItem("Flour");
  await idle();
  addItem("Oat milk"); // already there: no Undo, just says so
  assert.equal(state.notice?.text, "You've already got oat milk on the list");
  assert.equal(state.notice?.undo, undefined);
  addItem("Tortillas");
  await idle();
  state.notice?.undo?.();
  await idle();
  assert.ok(!names("fm").includes("Tortillas"));
  assert.ok(names("fm").includes("Flour"));
});

test("typing something that was ticked puts it back, and Undo ticks it again", async () => {
  const milk = addTo("fm", "Oat milk")!;
  await idle();
  toggle(state.entries["fm"]!.find((e) => e.name === "Oat milk") ?? milk);
  addItem("oat milk");
  assert.equal(state.notice?.text, "Put oat milk back on the list");
  state.notice!.undo!();
  assert.deepEqual(names("fm"), []);
});

test("a notice can carry a second action, and using either clears it", () => {
  let said = "";
  notify("Bananna went in Other", () => (said += "undo"), undefined, "Undo", { label: "Change", act: () => (said += "change") });
  assert.equal(state.notice?.more?.label, "Change");
  state.notice!.more!.act();
  assert.equal(said, "change");
  assert.equal(state.notice, null);
});
