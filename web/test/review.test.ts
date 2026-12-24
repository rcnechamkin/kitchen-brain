// node --test: the review's findings (reports/rev-gemmy-app.md). Each failed before its fix.
import "./support/browser.ts";
import { beforeEach, test } from "node:test";
import assert from "node:assert/strict";

localStorage.setItem("k2:kernToken", JSON.stringify("tok-0123456789abcdef"));
localStorage.setItem("k2:kernOrigin", JSON.stringify("https://kern.example.test"));
const g = await import("../src/kern.ts");

let sent: any[] = [];
let respond: (url: string) => Response | Promise<Response>;
let status: Record<string, unknown> = { enabled: true, replayOnly: true };
const json = (b: unknown, code = 200): Response => new Response(JSON.stringify(b), { status: code, headers: { "content-type": "application/json" } });
(globalThis as any).fetch = async (url: string, init?: RequestInit) => {
  if (url.endsWith("/v1/status")) return json(status);
  if (init?.body) sent.push(JSON.parse(String(init.body)));
  return respond(url);
};
const lost = (): never => {
  throw new TypeError("Failed to fetch");
};
const last = () => g.messages().at(-1)!;
const mine = () => g.messages().findLast((m) => m.who === "me")!;
const pick = (name: string) => json({ reply: "Which one did you mean?", outcome: "asked", changed: false, choices: [{ label: name + " 1", send: "the first one" }, { label: name + " 2", send: "the second one" }] });

beforeEach(async () => {
  sent = [];
  status = { enabled: true, replayOnly: true };
  g.kern.token = "tok-0123456789abcdef";
  g.kern.chats = [];
  g.newChat();
  await g.checkStatus();
});

test("only the newest open question can be tapped", async () => {
  respond = () => pick("Dune");
  await g.send("get dune");
  const older = last();
  assert.equal(g.openQuestion(), older);
  respond = () => pick("Alien");
  await g.send("get alien");
  const newer = last();
  assert.equal(g.openQuestion(), newer);
  await g.choose(older, older.choices![1]!); // Kern holds only the Alien offer now
  assert.deepEqual(sent.map((b) => b.message), ["get dune", "get alien"]);
  assert.equal(older.chosen, undefined);
  await g.choose(newer, newer.choices![1]!);
  assert.equal(sent.at(-1).message, "the second one");
});

test("a question older than the server keeps it can't be tapped", async () => {
  respond = () => pick("Dune");
  await g.send("get dune");
  last().at = Date.now() - 11 * 60_000;
  assert.equal(g.openQuestion(), undefined);
});

test("Check only looks: it sends replayOnly, and says so when the server can't tell", async () => {
  respond = lost;
  await g.send("toggle the lamp");
  assert.equal(g.failedButton(mine(), last()), "Check");
  respond = () => json({ turnState: "unknown" });
  await g.check(mine());
  assert.equal(sent.at(-1).replayOnly, true);
  assert.equal(sent.at(-1).turnId, sent[0].turnId);
  assert.equal(last().text, "Gemmy can't tell whether that happened.");
  assert.equal(g.failedButton(mine(), last()), "Send again");
  // Only the separate, named choice runs it.
  respond = () => json({ reply: "Done.", changed: true });
  await g.retry(mine());
  assert.equal(sent.at(-1).replayOnly, undefined);
  assert.equal(last().text, "Done.");
});

test("Check shows the answer the server already has", async () => {
  respond = lost;
  await g.send("add eggs");
  respond = () => json({ reply: "Added eggs.", changed: true, replayed: true });
  await g.check(mine());
  assert.equal(last().text, "Added eggs.");
  assert.equal(last().status, "done");
});

test("a refused look never turns into a button that runs it", async () => {
  respond = lost;
  await g.send("toggle the lamp");
  respond = () => json({ detail: "slow down" }, 429);
  await g.check(mine());
  assert.equal(g.failedButton(mine(), last()), "Check");
});

test("an older server gets no Check, and a rolled-back one is asked before looking", async () => {
  respond = lost;
  await g.send("toggle the lamp");
  status = { enabled: true };
  await g.check(mine()); // rolled back since: the status is read again first
  assert.equal(sent.length, 1, "nothing was sent");
  assert.equal(g.failedButton(mine(), last()), null);
});

test("an ask saved by the old app without a turnId is never re-sent by Check", async () => {
  respond = lost;
  await g.send("slow one");
  delete mine().turnId;
  assert.equal(g.failedButton(mine(), last()), null);
  await g.check(mine());
  assert.equal(sent.length, 1);
});

test("unpairing deletes this person's chats from the phone", async () => {
  localStorage.setItem("k2:kernChat", JSON.stringify([{ id: "1", who: "me", text: "old secret", at: 1 }]));
  respond = () => json({ reply: "Remembered, only you.", changed: true });
  await g.send("remember my present for Sam is in the loft");
  g.unpair();
  assert.deepEqual(g.kern.chats, []);
  assert.equal(g.kern.open, "");
  assert.ok(!JSON.stringify([localStorage.getItem("k2:gemmyChats"), localStorage.getItem("k2:kernChat")]).match(/loft|secret/));
});

test("an Undo the server couldn't do just now keeps its button", async () => {
  respond = () => json({ reply: "Added.", changed: true, results: [{ kind: "list", action: "add", rows: [{ label: "Eggs", state: "done" }], undo: { token: "u1", expiresAt: "2099-01-01T00:00:00Z" } }] });
  await g.send("add eggs");
  const msg = last();
  respond = () => json({ detail: "off", code: "kill_switch" }, 503);
  await g.undo(msg, 0);
  assert.equal(msg.results![0]!.after!.kept, true);
  assert.equal(msg.results![0]!.undo!.token, "u1");
  respond = () => json({ detail: "gone", code: "expired" }, 410);
  await g.undo(msg, 0);
  assert.equal(msg.results![0]!.after!.kept, undefined);
});

const asks = () => g.messages().filter((m) => m.who === "me");
const ran = () => sent.filter((b) => !b.replayOnly).map((b) => b.message);
const replyTo = (m: (typeof g.kern.chats)[number]["messages"][number]) => g.messages()[g.messages().indexOf(m) + 1]!;

test("a lost answer to an older 'which one?' can't be sent again once a newer one is open", async () => {
  respond = () => pick("Dune");
  await g.send("get dune");
  respond = lost;
  await g.choose(last(), last().choices![1]!);
  const answer = asks().at(-1)!;
  respond = () => pick("Alien");
  await g.send("get alien");
  respond = () => json({ turnState: "unknown" });
  await g.check(answer);
  assert.equal(g.failedButton(answer, replyTo(answer)), null, "closed: 'the second one' now means an Alien");
  await g.retry(answer);
  assert.deepEqual(ran(), ["get dune", "the second one", "get alien"]);
});

test("a lost answer to the question still open can be sent again", async () => {
  respond = () => pick("Dune");
  await g.send("get dune");
  respond = lost;
  await g.choose(last(), last().choices![1]!);
  const answer = asks().at(-1)!;
  respond = () => json({ turnState: "unknown" });
  await g.check(answer);
  assert.equal(g.failedButton(answer, replyTo(answer)), "Send again");
});

test("Check that fetches an older question's choices doesn't reopen it", async () => {
  respond = lost;
  await g.send("get dune");
  const dune = asks().at(-1)!;
  dune.at -= 60_000;
  respond = () => pick("Alien");
  await g.send("get alien");
  const alien = last();
  alien.at -= 1_000; // asked a moment ago: the fetched one must not count as newer
  respond = () => pick("Dune"); // the stored answer
  await g.check(dune);
  assert.equal(replyTo(dune).choices![0]!.label, "Dune 1");
  assert.equal(g.openQuestion(), alien);
});

test("'Forget our conversations' also deletes the old app's copy, and keeps the pairing", async () => {
  localStorage.setItem("k2:kernChat", JSON.stringify([{ id: "1", who: "me", text: "old secret", at: 1 }]));
  localStorage.setItem("k2:kernConversation", JSON.stringify("c-old"));
  g.clearChats();
  assert.equal(localStorage.getItem("k2:kernChat"), null);
  assert.equal(localStorage.getItem("k2:kernConversation"), null);
  assert.equal(JSON.parse(localStorage.getItem("k2:kernToken")!), "tok-0123456789abcdef");
});
