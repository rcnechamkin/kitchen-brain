// node --test: Sign in with Avrana, from the button to this phone's token, by what goes over the wire and what's kept.
import { saved, wipeStorage } from "./support/browser.ts";
import { beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";

const g = globalThis as Record<string, unknown>;
const at = { hash: "", pathname: "/", search: "" };
g.location = at;
g.history = { replaceState: () => (at.hash = "") };
const k = await import("../src/kern.ts");
const { readReturn, signInPage, startSignIn } = await import("../src/kern-signin.ts");

const origin = "https://kern.example.test";
const page = "https://avrana.example/me/gemmy/connect";
const token = "kdt_" + "f".repeat(64);
let calls: { method: string; path: string; body: any; auth: string | null }[];
let answer: (path: string, method: string) => [number, unknown];
g.fetch = async (url: string, init: RequestInit = {}) => {
  const path = new URL(url).pathname;
  calls.push({ method: init.method ?? "GET", path, body: init.body ? JSON.parse(init.body as string) : undefined, auth: new Headers(init.headers).get("authorization") });
  const [status, body] = answer(path, init.method ?? "GET");
  return new Response(JSON.stringify(body), { status });
};
const chat = () => ({ id: "c1", title: "Dinner", at: Date.now(), messages: [{ id: "m", who: "me" as const, text: "hi", at: Date.now() }] });

beforeEach(() => {
  k.unpair();
  wipeStorage();
  calls = [];
  Object.assign(k.kern, { origin, signIn: page, off: null });
  k.offered.said = k.offered.code = "";
  answer = (path, method) => (path === "/api/v1/signin" && method === "POST" ? [201, { token, member: "cody" }] : [200, { enabled: true, member: "cody", url: page }]);
});

/** Tap the button, and come back from Avrana with a code. */
async function allow(): Promise<URL> {
  let to = "";
  assert.equal(await k.signIn((url) => (to = url)), null);
  const url = new URL(to);
  at.hash = `#avrana-code=${"c".repeat(43)}&state=${url.searchParams.get("state")}`;
  return url;
}

test("the button opens Avrana with a hash, and coming back trades the code once for this phone's token", async () => {
  const url = await allow();
  assert.equal(url.origin + url.pathname, page);
  const { verifier } = saved("kernSignin") as { verifier: string };
  assert.equal(url.searchParams.get("challenge"), createHash("sha256").update(verifier).digest("base64url"));
  assert.ok(!url.href.includes(verifier), "the secret never leaves in the address");
  assert.equal(k.signInFromAddress(), true);
  assert.equal(at.hash, "", "the code is out of the address bar");
  assert.equal(await k.completeSignIn(), true);
  const post = calls.find((c) => c.method === "POST")!;
  assert.deepEqual([post.path, post.body, post.auth], ["/api/v1/signin", { code: "c".repeat(43), verifier }, null]);
  assert.equal(saved("kernToken"), token);
  assert.equal(saved("kernSignin"), undefined);
  assert.equal(await k.completeSignIn(), false, "used once");
});

test("a code this phone didn't ask for is never sent, and doesn't end a sign-in under way", async () => {
  at.hash = `#avrana-code=${"c".repeat(43)}&state=other`;
  assert.equal(k.signInFromAddress(), true);
  assert.equal(await k.completeSignIn(), false);
  assert.match(k.offered.said, /somewhere else/);
  const url = await allow();
  assert.ok("said" in readReturn(`#avrana-code=x&state=nope`)!);
  assert.ok("code" in readReturn(`#avrana-code=x&state=${url.searchParams.get("state")}`)!);
  assert.equal(calls.some((c) => c.method === "POST"), false);
  assert.equal(readReturn("#kern-pair=x"), null);
  assert.equal(readReturn(""), null);
});

test("one that took too long is dropped", async () => {
  const url = new URL(await startSignIn(page));
  const kept = saved("kernSignin") as object;
  localStorage.setItem("k2:kernSignin", JSON.stringify({ ...kept, at: Date.now() - 16 * 60_000 }));
  const got = readReturn(`#avrana-code=x&state=${url.searchParams.get("state")}`)!;
  assert.ok("said" in got && /too long/.test(got.said));
});

test("the same person keeps their chats; anyone else, or someone unknown, never finds them", async () => {
  for (const [before, member, left] of [["cody", "cody", 1], ["cody", "partner", 0], ["", "cody", 1]] as const) {
    Object.assign(k.kern, { token: "kdt_" + "0".repeat(64), member: before, chats: [chat()] });
    answer = (path, method) => (path === "/api/v1/signin" && method === "POST" ? [201, { token, member }] : [200, { enabled: true, member: "cody" }]);
    await allow();
    k.signInFromAddress();
    assert.equal(await k.completeSignIn(), true);
    assert.equal(k.kern.chats.length, left, `${before} -> ${member}`);
    assert.equal(calls.findLast((c) => c.method === "POST")!.body.replaces, "kdt_" + "0".repeat(64));
  }
  Object.assign(k.kern, { member: "", refused: true, chats: [chat()] }); // turned down before it learned whose it was
  await allow();
  k.signInFromAddress();
  await k.completeSignIn();
  assert.equal(k.kern.chats.length, 0);
});

test("a refusal says why and keeps the old token", async () => {
  for (const [status, body, says] of [[401, {}, /expired/], [429, {}, /Wait a minute/], [403, { detail: "That Avrana account isn't set up in Gemmy." }, /isn't set up/], [503, { detail: "database unavailable" }, /Couldn't sign you in/], [201, { token: "junk" }, /Couldn't sign you in/]] as const) {
    Object.assign(k.kern, { token: "kdt_old", member: "cody" });
    answer = () => [status, body];
    await allow();
    k.signInFromAddress();
    assert.equal(await k.completeSignIn(), false);
    assert.match(k.offered.said, says);
    assert.equal(k.kern.token, "kdt_old");
  }
});

test("a token Gemmy turns down shows as signed out, not as a quiet blank", async () => {
  Object.assign(k.kern, { token: "kdt_old", member: "cody", chats: [chat()] });
  answer = () => [401, { detail: "missing or invalid bearer token" }];
  await k.checkStatus();
  assert.equal(k.kern.refused, true);
  assert.equal(k.canSend(), false);
  assert.equal(k.kern.chats.length, 1);
  assert.match((await k.pair("klk_" + "a".repeat(43)))!, /Avrana link/);
});

test("only an https page is ever opened", async () => {
  for (const [url, want] of [[page, page], ["http://avrana.example/x", null], ["javascript:alert(1)", null], [null, null]] as const) {
    answer = () => [200, { url }];
    assert.equal(await signInPage(origin), want);
  }
  answer = () => [404, {}];
  assert.equal(await signInPage(origin), null, "an older Gemmy");
});
