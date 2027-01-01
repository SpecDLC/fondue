/* Fondue's service worker: the app opens from this phone, with or without a signal.
   web/build_shell.py fills in VERSION and SHELL. The household API is never cached here. */
const VERSION = "__VERSION__";
const SHELL = __SHELL__;
const SHELL_CACHE = "fondue-shell-" + VERSION, FONT_CACHE = "fondue-fonts";
const BASE = new URL("./", self.location.href).pathname;
const PAGE_MARK = '<meta name="fondue-app" content="shell">';

self.addEventListener("install", (ev) => {
  ev.waitUntil((async () => {
    /* A redirect or a sign-in page is not the app: refuse it and keep the old version. */
    const files = await Promise.all(SHELL.map(async (path) => {
      const res = await fetch(path, { cache: "reload", redirect: "error" });
      if (!res.ok || (path === "./" && !(await res.clone().text()).includes(PAGE_MARK))) throw new Error(path + " did not answer with the app");
      return [path, res];
    }));
    const cache = await caches.open(SHELL_CACHE);
    for (const [path, res] of files) await cache.put(path, res);
    await self.skipWaiting();
  })());
});

self.addEventListener("activate", (ev) => {
  ev.waitUntil((async () => {
    for (const name of await caches.keys()) if (name.startsWith("fondue-shell-") && name !== SHELL_CACHE) await caches.delete(name);
    await self.clients.claim();
  })());
});

const cached = async (key) => (await caches.open(SHELL_CACHE)).match(key);

self.addEventListener("fetch", (ev) => {
  const req = ev.request, url = new URL(req.url);
  if (req.method !== "GET") return;
  if (/^fonts\.(googleapis|gstatic)\.com$/.test(url.hostname)) {
    ev.respondWith((async () => {
      const cache = await caches.open(FONT_CACHE), hit = await cache.match(req);
      if (hit) return hit;
      const res = await fetch(req);
      if (res.ok || res.type === "opaque") await cache.put(req, res.clone());
      return res;
    })());
    return;
  }
  if (url.origin !== self.location.origin || !url.pathname.startsWith(BASE)) return;
  const path = url.pathname.slice(BASE.length);
  /* Sign-in, the household API and Cloudflare's own pages are the browser's business. */
  if (path === "account" || path.startsWith("api/") || path.includes("cdn-cgi/")) return;
  const key = path === "" || path === "index.html" ? "./" : path;
  if (!SHELL.includes(key)) return;
  ev.respondWith((async () => (await cached(key)) || fetch(req))());
});
