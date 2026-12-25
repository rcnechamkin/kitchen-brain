// node --test: talking to Gemmy. A small stand-in for kern-core answers fetch, so sending, streaming, stopping, trying again,
// editing, confirming and pairing are checked by what goes over the wire and what's left on the phone.
import { saved, wipeStorage } from "./support/browser.ts";
import { beforeEach, test } from "node:test";
import assert from "node:assert/strict";

// A phone paired by the old app, before any module loads.
localStorage.setItem("k2:kernToken", JSON.stringify("old-device-token-0123456789"));
localStorage.setItem("k2:kernOrigin", JSON.stringify("https://kern.example.test"));
localStorage.setItem("k2:kernConversation", JSON.stringify("old-conversation"));
localStorage.setItem("k2:kernChat", JSON.stringify([{ id: "1", who: "me", text: "hello", at: 1 }, { id: "2", who: "kern", text: "Hi.", at: 2, status: "done" }]));

const g = await import("../src/kern.ts");
const { exchanges } = await import("../src/chats.ts");
const { kern } = g;
const start = { token: kern.token, origin: kern.origin, open: kern.open, texts: g.messages().map((m) => m.text) };

interface Sent {
  url: string;
  headers: Record<string, string>;
  body: any;
}
let sent: Sent[] = [];
let respond: (s: Sent, signal: AbortSignal) => Response | Promise<Response>;
const json = (body: unknown, status = 200): Response => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const sse = (...events: [string, unknown][]): Response => new Response(events.map(([e, d]) => `event: ${e}\ndata: ${JSON.stringify(d)}\n\n`).join(""), { headers: { "content-type": "text/event-stream" } });
/** A stream the test feeds by hand, that ends with an error when it's aborted, like the browser's. */
function held(signal: AbortSignal): { res: Response; push: (event: string, data: unknown) => void } {
  let ctl!: ReadableStreamDefaultController<Uint8Array>;
  const body = new ReadableStream<Uint8Array>({ start: (c) => void (ctl = c) });
  signal.addEventListener("abort", () => ctl.error(new DOMException("aborted", "AbortError")));
  return { res: new Response(body, { headers: { "content-type": "text/event-stream" } }), push: (e, d) => ctl.enqueue(new TextEncoder().encode(`event: ${e}\ndata: ${JSON.stringify(d)}\n\n`)) };
}
(globalThis as any).fetch = async (url: string, init: RequestInit) => {
  const s = { url, headers: init.headers as Record<string, string>, body: init.body ? JSON.parse(String(init.body)) : undefined };
  sent.push(s);
  return respond(s, init.signal as AbortSignal);
};
const tick = (): Promise<void> => new Promise((r) => setTimeout(r, 5));
const reply = () => g.messages().at(-1)!;
const asks = () => g.messages().filter((m) => m.who === "me");
const again = (useApi = false) => g.retry(asks().at(-1)!, useApi);

beforeEach(() => {
  sent = [];
  kern.off = null;
  kern.refused = false;
  kern.token = "device-token-0123456789";
  g.newChat();
  respond = () => json({ reply: "ok", mode: "llm" });
});

test("the owner's phone, paired by the old app, is still paired and still in its conversation", () => {
  assert.deepEqual(start, { token: "old-device-token-0123456789", origin: "https://kern.example.test", open: "old-conversation", texts: ["hello", "Hi."] });
  assert.equal(typeof saved("kernToken"), "string", "the token keeps its key, so going back to the old app works too");
});

test("a message goes out with this phone's token and no made-up history; the reply streams in", async () => {
  respond = () => sse(["status", { label: "Checking the kitchen" }], ["delta", { text: "You have " }], ["delta", { text: "eggs." }], ["done", { reply: "You have eggs.", mode: "llm", degraded: [] }]);
  await g.send("  do we have eggs?  ");
  const [s] = sent;
  assert.equal(s!.url, "https://kern.example.test/v1/chat");
  assert.equal(s!.headers.Authorization, "Bearer device-token-0123456789");
  assert.equal(s!.headers["X-Kern-Channel"], "app");
  assert.deepEqual(Object.keys(s!.body).sort(), ["conversationId", "message", "stream", "turnId"]);
  assert.equal(s!.body.message, "do we have eggs?");
  assert.deepEqual(g.messages().map((m) => [m.who, m.text, m.status]), [["me", "do we have eggs?", undefined], ["kern", "You have eggs.", "done"]]);
  assert.equal(g.chat()!.title, "do we have eggs?");
  assert.equal(s!.body.conversationId, kern.open);
});

test("stop: what came is kept and marked, and the box is free again", async () => {
  let stream!: ReturnType<typeof held>;
  respond = (_s, signal) => (stream = held(signal)).res;
  const going = g.send("tell me a story");
  await tick();
  stream.push("status", { label: "Searching the web" });
  await tick();
  assert.equal(reply().doing, "Searching the web");
  assert.ok(g.replying() && !g.canSend());
  stream.push("delta", { text: "Once upon" });
  await tick();
  assert.equal(reply().text, "Once upon");
  g.stop();
  await going;
  assert.deepEqual([reply().status, reply().text, reply().doing], ["stopped", "Once upon", undefined]);
  assert.ok(g.canSend());
  // Trying again after a stop keeps the id: if the server had finished it, it isn't done twice.
  respond = () => json({ reply: "The whole story.", replayed: true });
  await again();
  assert.equal(sent[1]!.body.turnId, sent[0]!.body.turnId);
  assert.deepEqual(g.messages().map((m) => m.text), ["tell me a story", "The whole story."]);
});

test("a finished answer is asked again only when the server said it changed nothing", async () => {
  // An older server says neither: it may have changed something, so it is never repeated.
  await g.send("add milk");
  await again();
  assert.equal(sent.length, 1);
  assert.equal(g.canRetry(asks()[0]!, reply()), false);
  respond = () => json({ reply: "Added.", changed: true });
  await g.send("add bread");
  await again();
  assert.equal(sent.length, 2);
  respond = () => json({ reply: "Yes.", changed: false });
  await g.send("do we have eggs");
  await again();
  assert.equal(sent.length, 4);
  assert.notEqual(sent[3]!.body.turnId, sent[2]!.body.turnId);
});

test("after a dropped line it's the same question, and it says it may have gone through", async () => {
  respond = () => Promise.reject(new TypeError("Failed to fetch"));
  await g.send("two");
  assert.deepEqual([reply().status, reply().text], ["error", "Lost the connection.\nIt may still have gone through."]);
  respond = () => json({ reply: "back" });
  await again();
  assert.equal(sent[1]!.body.turnId, sent[0]!.body.turnId);
  assert.equal(reply().text, "back");
  assert.equal(g.messages().length, 2);
});

test("edit: an ask that may have changed something stays in the log; a harmless one makes way", async () => {
  respond = () => json({ reply: "Added.", changed: true });
  await g.send("add milc");
  await g.resend(asks()[0]!, "add milk");
  assert.deepEqual(asks().map((m) => m.text), ["add milc", "add milk"]);
  respond = () => json({ reply: "No.", changed: false });
  await g.send("do we have egs");
  await g.resend(asks().at(-1)!, "do we have eggs");
  assert.deepEqual(asks().map((m) => m.text), ["add milc", "add milk", "do we have eggs"]);
  assert.notEqual(sent[3]!.body.turnId, sent[2]!.body.turnId);
});

test("a held write: Yes sends the server's own token, once; saying something else lets it lapse", async () => {
  respond = () => json({ reply: "Should I?", confirmation: { token: "held-1", question: "Add eggs to the list?" } });
  await g.send("add eggs");
  const asked = reply();
  respond = () => json({ reply: "Added eggs." });
  await g.answer(asked, "yes");
  await g.answer(asked, "yes");
  assert.equal(sent.length, 2);
  assert.deepEqual([sent[1]!.body.message, sent[1]!.body.confirmation], ["Yes", { token: "held-1", answer: "yes" }]);
  assert.equal(asked.confirm!.answer, "yes");
  assert.equal(g.canRetry(asks().at(-1)!, reply()), false, "a Yes that was carried out can't be said twice");
  assert.equal(asks().at(-1)!.cont, asks()[0]!.id, "the answer sits under its question, with no ask of its own");
  assert.equal(exchanges(g.messages()).length, 1);
  respond = () => json({ reply: "Should I?", confirmation: { token: "held-2", question: "Add milk?" } });
  await g.send("add milk");
  const second = reply();
  respond = () => json({ reply: "ok" });
  await g.send("never mind");
  assert.equal(second.confirm!.answer, "expired");
  assert.equal(sent.at(-1)!.body.confirmation, undefined);
});

test("a Yes whose answer got lost is sent again with its token and its id", async () => {
  respond = () => json({ reply: "?", confirmation: { token: "held-3", question: "Do it?" } });
  await g.send("do it");
  respond = () => Promise.reject(new TypeError("Failed to fetch"));
  await g.answer(reply(), "yes");
  assert.ok(g.canRetry(asks().at(-1)!, reply()));
  respond = () => json({ reply: "Done." });
  await again();
  assert.deepEqual(sent.at(-1)!.body.confirmation, { token: "held-3", answer: "yes" });
  assert.equal(sent.at(-1)!.body.turnId, sent.at(-2)!.body.turnId);
});

test("the paid API only when asked: the offer resends the same message with useApi", async () => {
  respond = () => json({ reply: "Your account isn't answering.", mode: "fallback", degraded: ["personal-provider"], offer: { kind: "use_api", reason: "rate_limited" } });
  await g.send("plan my week");
  assert.equal(reply().offer, true);
  assert.ok(!("useApi" in sent[0]!.body));
  respond = () => json({ reply: "Here's a plan." });
  await again(true);
  assert.equal(sent[1]!.body.useApi, true);
  assert.equal(sent[1]!.body.message, "plan my week");
  assert.equal(reply().offer, undefined);
});

test("sources and choices: safe links only, one of each, and the citation isn't said twice", async () => {
  respond = () =>
    json({
      reply: "Press reset.\n\nSource: Washer manual, Errors",
      sources: [
        { citation: "Washer manual, Errors", title: "Washer manual", locator: "Errors", sourceId: "a", chunkId: "b" },
        { citation: "Washer manual, Errors", title: "Washer manual", locator: "Errors", sourceId: "a", chunkId: "c" },
      ],
      choices: [{ label: "Dune (2021)", send: "the 2021 one" }, { label: "" }, { label: "Dune (1984)" }],
    });
  await g.send("washer");
  assert.equal(reply().text, "Press reset.");
  assert.deepEqual(reply().sources, [{ kind: "document", title: "Washer manual", locator: "Errors" }]);
  assert.deepEqual(reply().choices, [{ label: "Dune (2021)", send: "the 2021 one" }, { label: "Dune (1984)", send: "Dune (1984)" }]);
  assert.deepEqual(
    g.readSources([{ kind: "web", title: "News", url: "https://news.example/a" }, { kind: "web", title: "Again", url: "https://news.example/a" }, { kind: "web", title: "Bad", url: "javascript:alert(1)" }, { kind: "web", title: "No link" }, { kind: "web", url: "https://bare.example/x" }]),
    [{ kind: "web", title: "News", url: "https://news.example/a" }, { kind: "web", title: "bare.example", url: "https://bare.example/x" }],
  );
  assert.deepEqual([g.readSources("x"), g.readChoices(null)], [[], []]);
});

test("what's said when it goes wrong never says Kern", async () => {
  for (const [status, body] of [[401, {}], [403, {}], [429, {}], [500, {}], [503, { code: "kill_switch", detail: "Gemmy is switched off for everyone" }]] as const) {
    kern.off = null;
    respond = () => json(body, status);
    kern.refused = false;
    await g.send("hi " + status);
    assert.equal(reply().status, "error");
    assert.doesNotMatch(reply().text, /kern/i);
  }
  assert.equal(kern.off, "Gemmy is switched off for everyone");
  kern.off = null;
  respond = () => sse(["delta", { text: "Well" }], ["error", { detail: "this turn is still running; retry in a moment", code: "chat_failed" }]);
  await g.send("again");
  assert.match(reply().text, /still finishing/);
  respond = () => sse(["delta", { text: "Half" }]);
  await g.send("cut");
  assert.deepEqual([reply().status, reply().text], ["cut", "Half"]);
});

test("each chat waits for its own reply; a deleted one can come back", async () => {
  let stream!: ReturnType<typeof held>;
  respond = (_s, signal) => (stream = held(signal)).res;
  const going = g.send("slow one");
  await tick();
  const slow = kern.open;
  g.newChat();
  assert.ok(g.canSend(), "another chat isn't held up");
  respond = () => json({ reply: "quick" });
  await g.send("quick one");
  assert.equal(reply().text, "quick");
  stream.push("done", { reply: "slow answer" });
  await going;
  assert.equal(reply().text, "quick", "it lands in its own chat");
  g.openChat(slow);
  assert.equal(reply().text, "slow answer");
  const back = g.deleteChat(slow);
  assert.equal(kern.open, "");
  assert.ok(!JSON.stringify(saved("gemmyChats")).includes("slow answer"), "gone from the phone's storage");
  back();
  assert.equal(kern.open, slow);
  g.clearChats();
  assert.deepEqual([saved("gemmyChats"), kern.chats], [[], []]);
});

const added = {
  reply: "Added oat milk and bread to Fred Meyer.",
  results: [{ kind: "list", action: "add", title: "Fred Meyer", rows: [{ label: "Oat milk", state: "done" }, { label: "Bread", state: "done" }], undo: { token: "u1", expiresAt: "2099-01-01T00:00:00Z" } }],
};

test("results: kept with the reply, mark that it changed something, and Undo posts the token", async () => {
  respond = () => json(added);
  await g.send("add oat milk and bread");
  const msg = reply();
  assert.equal(msg.changed, true);
  assert.equal(msg.results![0]!.rows.length, 2);
  respond = () => json({ reply: "Took both off the Fred Meyer list.", results: [{ kind: "list", rows: [{ label: "Oat milk", state: "undone" }, { label: "Bread", state: "undone" }] }] });
  await g.undo(msg, 0);
  assert.equal(sent[1]!.url, "https://kern.example.test/api/v1/undo");
  assert.deepEqual(sent[1]!.body, { token: "u1" });
  assert.equal(sent[1]!.headers.Authorization, "Bearer device-token-0123456789");
  assert.equal(msg.results![0]!.undo, undefined);
  assert.equal(msg.results![0]!.after!.line, "Took both off the Fred Meyer list.");
  assert.deepEqual(msg.results![0]!.rows.map((r) => r.state), ["undone", "undone"]);
});

test("Undo that didn't work says so; a lost connection keeps the button for the same token", async () => {
  respond = () => json(added);
  await g.send("add them");
  const msg = reply();
  respond = () => Promise.reject(new TypeError("Failed to fetch"));
  await g.undo(msg, 0);
  assert.equal(msg.results![0]!.after!.line, "Lost the connection. It may not be undone.");
  assert.equal(msg.results![0]!.undo!.token, "u1");
  respond = () => json({}, 410);
  await g.undo(msg, 0);
  assert.equal(msg.results![0]!.after!.line, "Couldn't undo that.");
});

test("which one: the tap goes under the same ask, once", async () => {
  respond = () => json({ reply: "Which Dune?", choices: [{ label: "Dune, 2021 film", send: "the 2021 film", detail: "Not on Avrana" }] });
  await g.send("make sure Dune is downloaded");
  const asked = reply();
  respond = () => json({ reply: "Asked Avrana for it.", changed: true });
  await g.choose(asked, asked.choices![0]!);
  await g.choose(asked, asked.choices![0]!);
  assert.equal(sent.length, 2);
  assert.equal(sent[1]!.body.message, "the 2021 film");
  assert.equal(asked.chosen!.detail, "Not on Avrana");
  const [only, ...rest] = exchanges(g.messages());
  assert.equal(rest.length, 0);
  assert.equal(only!.conts[0]!.reply!.text, "Asked Avrana for it.");
  assert.equal(g.canRetry(only!.mine, asked), false);
});

test("after half an hour of quiet the next message starts a new chat; one picked from Earlier goes on", async () => {
  await g.send("first");
  const first = kern.open;
  g.chat()!.at = Date.now() - g.QUIET_MS - 1000;
  await g.send("second");
  assert.notEqual(kern.open, first);
  assert.equal(g.chat()!.after, first);
  assert.notEqual(sent[1]!.body.conversationId, sent[0]!.body.conversationId);
  g.openChat(first);
  g.chat()!.at = Date.now() - g.QUIET_MS - 1000;
  await g.send("and more");
  assert.equal(kern.open, first);
});

test("a row's follow-up is said once, and a light is retried on its own", async () => {
  respond = () => json({ reply: "x", results: [{ kind: "dishes", rows: [{ label: "Chicken", state: "missing", missing: ["carrots"], send: "add carrots to the list" }] }] });
  await g.send("what can we make");
  const msg = reply();
  respond = () => json({ reply: "Added carrots.", changed: true });
  await g.follow(msg, 0, "add carrots to the list");
  assert.equal(msg.results![0]!.rows[0]!.sent, true);
  assert.equal(sent[1]!.body.message, "add carrots to the list");
});

test("pairing: the codes the old app took still work, and unpairing forgets the token", async () => {
  respond = () => json({ revoked: "d1" });
  const unpaired = g.unpair();
  assert.equal(saved("kernToken"), "", "gone from the phone before Gemmy answers");
  assert.equal(g.canSend(), false);
  assert.equal(await unpaired, true);
  assert.equal(sent[0]!.url, "https://kern.example.test/api/v1/devices/this");
  assert.equal(sent[0]!.headers.authorization, "Bearer device-token-0123456789");
  for (const [answer, cancelled] of [[() => json({}, 401), true], [() => json({}, 404), false], [() => { throw new TypeError("offline"); }, false]] as const) {
    kern.token = "device-token-0123456789";
    respond = answer;
    assert.equal(await g.unpair(), cancelled);
    assert.equal(saved("kernToken"), "");
  }
  sent = [];
  respond = (s) => (s.url.endsWith("/api/v1/pair") ? json({ token: "kdt-synthetic-token-0123456789" }) : json({ enabled: true }));
  const code = "kern-pair:" + Buffer.from(JSON.stringify({ code: "kpc_synthetic-code-0123" })).toString("base64url");
  assert.equal(await g.pair("https://kitchen.example.test/#" + code.replace("kern-pair:", "kern-pair=kern-pair:")), null);
  assert.deepEqual(sent[0]!.body, { code: "kpc_synthetic-code-0123" });
  assert.equal(saved("kernToken"), "kdt-synthetic-token-0123456789");
  assert.equal(await g.pair("nope"), "That doesn't look like a pairing code.");
  wipeStorage();
});
