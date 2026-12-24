// Caches the app shell so it opens with no signal. List data is never cached
// here; it lives in the page's own storage.
declare const self: ServiceWorkerGlobalScope;
declare const BUILD_ID: string;
export {};

const CACHE = "kitchen-shell-" + BUILD_ID;
// The page names app.js and style.css by build (stamp.mjs).
const SHELL = ["/", `/app.js?v=${BUILD_ID}`, `/style.css?v=${BUILD_ID}`, "/manifest.webmanifest", "/icon-192.png", "/icon-180.png", "/plus-jakarta-sans-latin.woff2"];

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches
      .open(CACHE)
      // "reload": from the server, never from the browser's own cache, which may hold the build before.
      .then((cache) => cache.addAll(SHELL.map((url) => new Request(url, { cache: "reload" }))))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      // The build before stays: a page from it may still be loading its files.
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).slice(0, -1).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (event) => {
  const { request } = event;
  const url = new URL(request.url);
  // Only this app's own shell. Kern (another origin), the API and the Kroger pages and pictures are never cached.
  if (request.method !== "GET" || url.origin !== self.location.origin || url.pathname.startsWith("/api/") || url.pathname.startsWith("/kroger/") || url.pathname === "/healthz") return;
  event.respondWith(serve(request, url.pathname));
});

/** One build per page load: the page and its files come from the cache that install filled, online or not. A new build
 * arrives as a new service worker, and is what the next load gets. */
async function serve(request: Request, path: string): Promise<Response> {
  const own = await caches.open(CACHE);
  // "/", or any address the app would answer with it.
  if (request.mode === "navigate" && !path.slice(1).replace("index.html", "").includes(".")) {
    const page = await own.match("/");
    if (page) return page;
  }
  // This build's file, or one an earlier build saved under that exact address.
  const saved = (await own.match(request)) ?? (await caches.match(request));
  if (saved) return saved;
  try {
    return await fetch(request, { cache: "no-cache" });
  } catch {
    return Response.error();
  }
}
