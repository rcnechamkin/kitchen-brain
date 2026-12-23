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

beforeEach(() => {
  sent = [];
  kern.off = null;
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
  await g.retry();
  assert.equal(sent[1]!.body.turnId, sent[0]!.body.turnId);
  assert.deepEqual(g.messages().map((m) => m.text), ["tell me a story", "The whole story."]);
});

test("trying a finished answer again is a new question; after a dropped line it's the same one", async () => {
  await g.send("one");
  await g.retry();
  assert.notEqual(sent[1]!.body.turnId, sent[0]!.body.turnId);
  assert.equal(g.messages().length, 2);
  respond = () => Promise.reject(new TypeError("Failed to fetch"));
  await g.send("two");
  assert.deepEqual([reply().status, reply().text], ["error", "Couldn't reach Gemmy."]);
  respond = () => json({ reply: "back" });
  await g.retry();
  assert.equal(sent.at(-1)!.body.turnId, sent.at(-2)!.body.turnId);
  assert.equal(reply().text, "back");
});

test("edit and resend: the last exchange makes way, the ones before stay", async () => {
  await g.send("first");
  await g.send("add milc");
  await g.resend("add milk");
  assert.deepEqual(g.messages().filter((m) => m.who === "me").map((m) => m.text), ["first", "add milk"]);
  assert.equal(g.messages().length, 4);
  assert.notEqual(sent[2]!.body.turnId, sent[1]!.body.turnId);
  assert.equal(sent[2]!.body.conversationId, sent[0]!.body.conversationId);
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
  assert.equal(g.canRetry(), false, "a Yes that was carried out can't be said twice");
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
  assert.ok(g.canRetry());
  respond = () => json({ reply: "Done." });
  await g.retry();
  assert.deepEqual(sent.at(-1)!.body.confirmation, { token: "held-3", answer: "yes" });
  assert.equal(sent.at(-1)!.body.turnId, sent.at(-2)!.body.turnId);
});

test("the paid API only when asked: the offer resends the same message with useApi", async () => {
  respond = () => json({ reply: "Your account isn't answering.", mode: "fallback", degraded: ["personal-provider"], offer: { kind: "use_api", reason: "rate_limited" } });
  await g.send("plan my week");
  assert.equal(reply().offer, true);
  assert.ok(!("useApi" in sent[0]!.body));
  respond = () => json({ reply: "Here's a plan." });
  await g.retry(true);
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
  g.renameChat(slow, "  My   chat ");
  assert.equal(g.chat()!.title, "My chat");
  const back = g.deleteChat(slow);
  assert.equal(kern.open, "");
  assert.ok(!JSON.stringify(saved("gemmyChats")).includes("slow answer"), "gone from the phone's storage");
  back();
  assert.equal(kern.open, slow);
  g.clearChats();
  assert.deepEqual([saved("gemmyChats"), kern.chats], [[], []]);
});

test("pairing: the codes the old app took still work, and unpairing forgets the token", async () => {
  g.unpair();
  assert.equal(saved("kernToken"), "");
  assert.equal(g.canSend(), false);
  respond = (s) => (s.url.endsWith("/api/v1/pair") ? json({ token: "kdt-synthetic-token-0123456789" }) : json({ enabled: true }));
  const code = "kern-pair:" + Buffer.from(JSON.stringify({ code: "kpc_synthetic-code-0123" })).toString("base64url");
  assert.equal(await g.pair("https://kitchen.example.test/#" + code.replace("kern-pair:", "kern-pair=kern-pair:")), null);
  assert.deepEqual(sent[0]!.body, { code: "kpc_synthetic-code-0123" });
  assert.equal(saved("kernToken"), "kdt-synthetic-token-0123456789");
  assert.equal(await g.pair("nope"), "That doesn't look like a pairing code.");
  wipeStorage();
});
