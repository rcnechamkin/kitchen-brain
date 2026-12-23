// Caches the app shell so it opens with no signal. List data is never cached
// here; it lives in the page's own storage.
declare const self: ServiceWorkerGlobalScope;
declare const BUILD_ID: string;
export {};

const CACHE = "kitchen-shell-" + BUILD_ID;
const SHELL = ["/", "/app.js", "/style.css", "/manifest.webmanifest", "/icon-192.png", "/icon-180.png", "/plus-jakarta-sans-latin.woff2"];

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches
      .open(CACHE)
      .then((cache) => cache.addAll(SHELL))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (event) => {
  const url = new URL(event.request.url);
  // Only this app's own shell. Kern (another origin), the API and the Kroger pages and pictures are never cached.
  if (event.request.method !== "GET" || url.origin !== self.location.origin || url.pathname.startsWith("/api/") || url.pathname.startsWith("/kroger/") || url.pathname === "/healthz") return;
  // Fresh copy when online, saved copy when not.
  event.respondWith(
    fetch(event.request)
      .then((response) => {
        if (response.ok) {
          const copy = response.clone();
          void caches.open(CACHE).then((cache) => cache.put(event.request, copy));
        }
        return response;
      })
      .catch(async () => {
        const hit = (await caches.match(event.request, { ignoreSearch: true })) ?? (await caches.match("/"));
        return hit ?? Response.error();
      }),
  );
});
