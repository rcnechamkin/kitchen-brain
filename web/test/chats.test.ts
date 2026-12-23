// node --test: the chats kept on the phone. The one that matters most: a phone that used the "Kern" version stays paired and
// keeps its conversation.
import { saved, wipeStorage } from "./support/browser.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { loadChats, MAX_CHATS, MAX_MESSAGES, saveChats, titleOf, trim, type Chat, type Msg } from "../src/chats.ts";

const put = (key: string, v: unknown): void => localStorage.setItem("k2:" + key, JSON.stringify(v));
const msg = (text: string, more: Partial<Msg> = {}): Msg => ({ id: "m" + Math.random(), who: "me", text, at: 1000, ...more });
const chat = (id: string, at: number, messages: Msg[] = [msg("hi " + id)]): Chat => ({ id, title: id, at, messages });
const none = new Set<string>();

test("the old single conversation becomes the first chat, with its id, and stays open", () => {
  wipeStorage();
  put("kernConversation", "0b5a6b3c-old");
  put("kernChat", [
    { id: "1", who: "me", text: "do we have eggs", at: 5 },
    { id: "2", who: "kern", text: "Yes, **we have** eggs.", at: 6, status: "done", mode: "deterministic" },
    { broken: true },
  ]);
  const { chats, open } = loadChats();
  assert.equal(open, "0b5a6b3c-old");
  assert.equal(chats.length, 1);
  assert.equal(chats[0]!.title, "do we have eggs");
  assert.deepEqual(chats[0]!.messages.map((m) => m.text), ["do we have eggs", "Yes, **we have** eggs."]);
  // Saved the new way, the old copy goes, and the next start reads the same thing.
  saveChats(chats, open, none);
  assert.equal(saved("kernChat"), undefined);
  assert.deepEqual(loadChats(), { chats, open });
});

test("nothing saved, or nonsense saved, is an empty start", () => {
  wipeStorage();
  assert.deepEqual(loadChats(), { chats: [], open: "" });
  localStorage.setItem("k2:kernChat", "{not json");
  assert.deepEqual(loadChats(), { chats: [], open: "" });
  localStorage.setItem("k2:gemmyChats", JSON.stringify([null, { id: 3 }, chat("ok", 1)]));
  put("gemmyChat", "gone");
  assert.deepEqual([loadChats().chats.map((c) => c.id), loadChats().open], [["ok"], ""]);
});

test("the caps: oldest chats go, long ones lose their start, open and busy ones stay", () => {
  const many = Array.from({ length: MAX_CHATS + 5 }, (_, n) => chat("c" + n, n));
  const kept = trim(many, new Set(["c0"]));
  assert.equal(kept.length, MAX_CHATS);
  assert.ok(kept.some((c) => c.id === "c0"), "the open one stays however old");
  assert.equal(kept[0]!.id, "c" + (MAX_CHATS + 4), "newest first");
  const long = chat("long", 1, Array.from({ length: MAX_MESSAGES + 10 }, (_, n) => msg("m" + n)));
  assert.equal(trim([long], none)[0]!.messages[0]!.text, "m10");
  const big = [chat("new", 2, [msg("x".repeat(500))]), chat("old", 1, [msg("y".repeat(500))])];
  assert.deepEqual(trim(big, none, 900).map((c) => c.id), ["new"]);
});

test("a full phone keeps the newest instead of failing", () => {
  wipeStorage();
  const real = localStorage.setItem;
  localStorage.setItem = (k: string, v: string) => {
    if (v.length > 100_000) throw new DOMException("full", "QuotaExceededError");
    real.call(localStorage, k, v);
  };
  try {
    const kept = saveChats([chat("new", 9, [msg("a".repeat(60_000))]), chat("old", 1, [msg("b".repeat(60_000))])], "new", new Set(["new"]));
    assert.deepEqual(kept.map((c) => c.id), ["new"]);
    assert.deepEqual(loadChats().chats.map((c) => c.id), ["new"]);
  } finally {
    localStorage.setItem = real;
  }
});

test("a reply that was still coming when the app closed comes back as cut off", () => {
  wipeStorage();
  const c = chat("a", 1, [msg("q"), msg("half an ans", { who: "kern", status: "streaming", doing: "Searching the web" })]);
  saveChats([c], "a", none);
  assert.equal(c.messages[1]!.status, "streaming", "the one on screen isn't touched");
  assert.equal(loadChats().chats[0]!.messages[1]!.status, "cut");
});

test("a chat is named after its first words", () => {
  assert.equal(titleOf("  what's on\tthe list?\nand more"), "what's on the list?");
  assert.equal(titleOf("could you please find me a good recipe for pancakes with blueberries"), "could you please find me a good recipe for…");
  assert.equal(titleOf("   "), "New chat");
});
