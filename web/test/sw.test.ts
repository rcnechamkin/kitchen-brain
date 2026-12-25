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
const fetched: { url: string; cache?: string }[] = [];
g.fetch = async (req: { url: string }, init?: { cache?: string }) => {
  fetched.push({ url: req.url, cache: init?.cache });
  if (!online) throw new TypeError("Failed to fetch");
  return answer(req.url);
};
const added: { url: string; cache?: string }[] = [];
g.Request = class {
  url: string;
  cache?: string;
  constructor(url: string, init?: { cache?: string }) {
    this.url = url;
    this.cache = init?.cache;
  }
};
const keyOf = (r: any) => (typeof r === "string" ? r : r.url).replace("https://kitchen.example", "");
g.caches = {
  open: async (name: string) => {
    const c = cache.get(name) ?? new Map();
    cache.set(name, c);
    return {
      addAll: async (requests: any[]) =>
        requests.forEach((r) => {
          added.push(r);
          const u = keyOf(r);
          c.set(u, new Response(u === "/" ? "shell /" : "shell " + u));
        }),
      match: async (r: any) => c.get(keyOf(r))?.clone(),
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
async function ask(url: string, method = "GET", mode = "no-cors"): Promise<string> {
  let responded: Promise<Response> | null = null;
  handlers.fetch!({ request: { url: "https://kitchen.example" + url, method, mode }, respondWith: (p: Promise<Response>) => (responded = p) });
  if (!responded) return "passed";
  const res = (await responded) as Response;
  return res.type === "error" ? "error" : await res.text();
}
const wait = async (name: string): Promise<void> => {
  let p: Promise<unknown> = Promise.resolve();
  handlers[name]!({ waitUntil: (x: Promise<unknown>) => (p = x) });
  await p;
};

test("install takes every file from the server, never from the browser's cache", async () => {
  cache.set("kitchen-shell-older", new Map());
  cache.set("kitchen-shell-old", new Map([["/app.js", new Response("old app")]]));
  await wait("install");
  await wait("activate");
  assert.ok(added.length > 3);
  assert.deepEqual([...new Set(added.map((r) => r.cache))], ["reload"]);
  assert.deepEqual([...cache.keys()], ["kitchen-shell-old", "kitchen-shell-b1"], "one build back stays for a page still on screen");
  assert.ok(cache.get("kitchen-shell-b1")!.has("/app.js?v=b1"));
  assert.ok(cache.get("kitchen-shell-b1")!.has("/style.css?v=b1"));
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

test("a page load gets one build: its page and its files from this build's cache, even online", async () => {
  answer = () => new Response("from a later deploy", { status: 200 });
  assert.equal(await ask("/", "GET", "navigate"), "shell /");
  assert.equal(await ask("/app.js?v=b1"), "shell /app.js?v=b1");
  assert.equal(await ask("/style.css?v=b1"), "shell /style.css?v=b1");
  assert.equal(await ask("/some/page", "GET", "navigate"), "shell /", "an unknown address opens the app");
});

test("the old page's unversioned app.js comes from the old build's cache", async () => {
  assert.equal(await ask("/app.js"), "old app");
});

test("anything else is asked for again with no-cache, and nothing is added to the shell", async () => {
  assert.equal(await ask("/notes.txt"), "from a later deploy");
  assert.equal(fetched.at(-1)!.cache, "no-cache");
  online = false;
  assert.equal(await ask("/notes.txt"), "error");
  assert.equal(await ask("/", "GET", "navigate"), "shell /");
  online = true;
});

test("a timer alert shows once per timer, and opens the app", async () => {
  const shown: any[] = [];
  let opened = "";
  g.self.registration = { showNotification: async (title: string, o: any) => void shown.push([title, o.tag]) };
  const waits: Promise<unknown>[] = [];
  const event = (data?: unknown) => ({ data: data && { json: () => data }, waitUntil: (p: Promise<unknown>) => waits.push(p), notification: { close() {} } });
  handlers.push!(event({ title: "Pasta timer's done", tag: "T1" }));
  handlers.push!(event());
  handlers.push!({ ...event(), data: { json: () => { throw new Error("not json"); } } });
  assert.deepEqual(shown, [["Pasta timer's done", "T1"], ["Timer's done", "timer"], ["Timer's done", "timer"]], "every push shows something");
  let focused = 0;
  g.self.clients = { matchAll: async () => [{ focus: () => focused++ }], openWindow: async (u: string) => (opened = u) };
  handlers.notificationclick!(event());
  await Promise.all(waits);
  g.self.clients.matchAll = async () => [];
  handlers.notificationclick!(event());
  await Promise.all(waits);
  assert.deepEqual([focused, opened], [1, "/"]);
});
