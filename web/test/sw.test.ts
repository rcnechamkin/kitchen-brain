// node --test: the service worker caches the app's own shell only, and never the API.
import { test } from "node:test";
import assert from "node:assert/strict";

type Handler = (event: any) => void;
const handlers: Record<string, Handler> = {};
const cache = new Map<string, Map<string, Response>>();
const g = globalThis as any;
g.BUILD_ID = "b1";
g.self = {
  location: { origin: "https://kitchen.example" },
  skipWaiting: () => Promise.resolve(),
  clients: { claim: () => Promise.resolve() },
  addEventListener: (name: string, fn: Handler) => (handlers[name] = fn),
};
let online = true;
let answer: (url: string) => Response = () => new Response("fresh", { status: 200 });
g.fetch = async (req: { url: string }) => {
  if (!online) throw new TypeError("Failed to fetch");
  return answer(req.url);
};
const keyOf = (r: any) => (typeof r === "string" ? r : r.url).replace("https://kitchen.example", "").split("?")[0];
g.caches = {
  open: async (name: string) => {
    const c = cache.get(name) ?? new Map();
    cache.set(name, c);
    return {
      addAll: async (urls: string[]) => urls.forEach((u) => c.set(u, new Response("shell " + u))),
      put: async (r: any, res: Response) => void c.set(keyOf(r), res),
    };
  },
  keys: async () => [...cache.keys()],
  delete: async (k: string) => cache.delete(k),
  match: async (r: any) => {
    for (const c of cache.values()) {
      const hit = c.get(keyOf(r));
      if (hit) return hit.clone();
    }
    return undefined;
  },
};
await import("../sw/sw.ts");

/** Runs a fetch event; the answer, or "passed" when the worker did not respond (the browser handles it). */
async function ask(url: string, method = "GET"): Promise<string> {
  let responded: Promise<Response> | null = null;
  handlers.fetch!({ request: { url: "https://kitchen.example" + url, method }, respondWith: (p: Promise<Response>) => (responded = p) });
  if (!responded) return "passed";
  const res = (await responded) as Response;
  return res.type === "error" ? "error" : await res.text();
}
const wait = async (name: string): Promise<void> => {
  let p: Promise<unknown> = Promise.resolve();
  handlers[name]!({ waitUntil: (x: Promise<unknown>) => (p = x) });
  await p;
};

test("install caches the shell and activate drops other builds' caches", async () => {
  cache.set("kitchen-shell-old", new Map());
  await wait("install");
  await wait("activate");
  assert.deepEqual([...cache.keys()], ["kitchen-shell-b1"]);
  assert.ok(cache.get("kitchen-shell-b1")!.has("/app.js"));
});

test("the API, Kroger pages and /healthz are never touched, online or off", async () => {
  for (const path of ["/api/v1/lists", "/api/v1/inventory?item=eggs", "/kroger/connect", "/healthz"]) {
    assert.equal(await ask(path), "passed", path);
    online = false;
    assert.equal(await ask(path), "passed", path + " offline");
    online = true;
  }
  const keys = [...cache.get("kitchen-shell-b1")!.keys()];
  assert.ok(!keys.some((k) => k.startsWith("/api/") || k.startsWith("/kroger/")), "nothing from the API was cached");
});

test("writes and other origins pass straight through", async () => {
  assert.equal(await ask("/", "POST"), "passed");
  let responded = false;
  handlers.fetch!({ request: { url: "https://kern.example/v1/chat", method: "GET" }, respondWith: () => (responded = true) });
  assert.equal(responded, false);
});

test("the shell is fresh online, saved offline, and any unknown page falls back to the shell", async () => {
  assert.equal(await ask("/app.js"), "fresh");
  await new Promise((r) => setTimeout(r, 10)); // the copy is saved in the background
  online = false;
  assert.equal(await ask("/app.js"), "fresh", "the last good copy");
  assert.equal(await ask("/some/page"), "shell /", "an unknown address opens the app");
  online = true;
});

test("an error page is not cached over the good copy", async () => {
  answer = () => new Response("oops", { status: 500 });
  assert.equal(await ask("/style.css"), "oops");
  online = false;
  assert.equal(await ask("/style.css"), "shell /style.css", "still the shell's copy");
  online = true;
});
