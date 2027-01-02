// Local-first household log and outbox. An event is kept here first, sent when possible, and never
// deleted: the log on this device is append-only, and what changes is only whether the server has it.
// No dependencies. Uses IndexedDB, or an in-memory store where that is missing or will not open.

const BATCH = 100;
const BATCH_CHARS = 800_000; // the server takes 1 MB a request
const KEEPALIVE_LIMIT = 60_000; // browsers cap keepalive request bodies at 64 KiB
export const MAX_TRIES = 5; // times the server may fail to take an event before it waits for a person
export const MAX_RETRIES = 6; // automatic retries of a failing connection, with doubling delays
const MIN_TS = Date.UTC(2020, 0, 1); // the server refuses a time before this
const MAX_AHEAD = 23 * 3_600_000; // and one more than a day ahead; stay inside that
const MAX_DEPTH = 64; // far past any real event

// Whether `value` nests deeper than `limit`. A loop, not recursion: what it looks for would overflow that.
export function deeperThan(value, limit) {
  const todo = [[value, 1]];
  while (todo.length) {
    const [v, depth] = todo.pop();
    if (v === null || typeof v !== "object") continue;
    if (depth > limit) return true;
    for (const child of Object.values(v)) todo.push([child, depth + 1]);
  }
  return false;
}

/* Changes from before the household log are numbered 1, 2, 3…. The same order, as times the server takes.
   They count from the earliest such time, not from now, so what the household has done since stays after them. */
export const dated = (ts) => (ts < MIN_TS ? MIN_TS + Math.max(0, ts) : ts);

/* An earlier page kept those numbers in unsent rows, and the server may have refused a row for it. A sent
   row stays as it is: it matches the copy every other phone has. */
function redated(r) {
  if (r.state === "sent" || !(r.client_ts < MIN_TS)) return r;
  const again = r.state === "rejected" && r.rejected === "bad client_ts";
  return { ...r, client_ts: dated(r.client_ts), ...(again ? { state: "pending", tries: 0 } : null) };
}

// A body too deep to copy or store is dropped here. The engine counts it as unreadable.
const tame = (r) => (deeperThan(r.body, MAX_DEPTH) ? { ...r, body: { type: "unreadable" } } : r);

export function memoryStore() {
  const rows = new Map(), meta = new Map(), blobs = new Map();
  return {
    async all() { return [...rows.values()].map((r) => structuredClone(r)); },
    async put(list) { for (const r of list) rows.set(r.id, structuredClone(r)); },
    async get(key) { return meta.get(key); },
    async set(key, value) { meta.set(key, value); },
    async blobs() { return [...blobs.values()].map((b) => ({ ...b })); },
    async putBlob(item) { blobs.set(item.id, { ...item }); },
    async removeBlob(id) { blobs.delete(id); },
  };
}

export function idbStore(name = "fondue-household") {
  let opening;
  const open = () => (opening ??= new Promise((ok, fail) => {
    const req = indexedDB.open(name, 1);
    req.onupgradeneeded = () => {
      req.result.createObjectStore("log", { keyPath: "id" });
      req.result.createObjectStore("meta");
      req.result.createObjectStore("blobs", { keyPath: "id" });
    };
    req.onsuccess = () => ok(req.result);
    req.onerror = () => fail(req.error);
  }));
  // Resolves when the transaction commits, not when the request succeeds.
  async function run(store, mode, work) {
    const db = await open();
    return new Promise((ok, fail) => {
      const tx = db.transaction(store, mode, { durability: "strict" });
      const out = work(tx.objectStore(store));
      tx.oncomplete = () => ok(out?.result);
      tx.onabort = tx.onerror = () => fail(tx.error);
    });
  }
  return {
    all: () => run("log", "readonly", (os) => os.getAll()),
    put: (list) => run("log", "readwrite", (os) => { for (const r of list) os.put(r); }),
    get: (key) => run("meta", "readonly", (os) => os.get(key)),
    set: (key, value) => run("meta", "readwrite", (os) => os.put(value, key)),
    blobs: () => run("blobs", "readonly", (os) => os.getAll()),
    putBlob: (item) => run("blobs", "readwrite", (os) => os.put(item)),
    removeBlob: (id) => run("blobs", "readwrite", (os) => os.delete(id)),
  };
}

// IndexedDB when it opens, memory when it is missing or refuses (some private modes).
// `volatile` turns true on that fallback, so the page can say changes will not be kept.
export function defaultStore() {
  if (!globalThis.indexedDB) return { ...memoryStore(), volatile: true };
  const idb = idbStore();
  let chosen, volatile = false;
  const pick = () => (chosen ??= idb.get("device").then(() => idb, () => { volatile = true; return memoryStore(); }));
  const via = (name) => async (...args) => (await pick())[name](...args);
  return {
    ...Object.fromEntries(["all", "put", "get", "set", "blobs", "putBlob", "removeBlob"].map((name) => [name, via(name)])),
    get volatile() { return volatile; },
  };
}

const uuid = () => Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, "0")).join("");

export function createOutbox({
  store = defaultStore(),
  url = "/api/sync",
  photoUrl = url.replace(/sync$/, "catalog/photos/"),
  fetch: send = (...a) => globalThis.fetch(...a),
  headers = {},
  onEvents = async () => {},
  onStatus = () => {},
  now = () => Date.now(),
  later = (fn, ms) => { const t = setTimeout(fn, ms); t?.unref?.(); return t; },
} = {}) {
  const rows = new Map(); // id -> row, mirrored to the store
  const blobs = new Map(); // id -> { id, blob, state, tries }
  let loading = null, running = null, again = false, timer = null;
  let clock = 0, position = 0, device = "", household;
  let failures = 0, trouble = ""; // why the last round failed

  /* Follow other clocks, but not one so far ahead that the server would refuse what this phone stamps next. */
  const seen = (ts) => { if (Number.isFinite(ts) && ts <= now() + MAX_AHEAD) clock = Math.max(clock, ts); };
  /* A clock that once ran fast leaves times far ahead, which the server would refuse. */
  const stamp = (ts) => Math.min(ts, now() + MAX_AHEAD);

  const load = () => (loading ??= (async () => {
    const fixed = [];
    for (const r of await store.all()) {
      const row = redated(r);
      if (row !== r) fixed.push(row);
      rows.set(row.id, tame(row));
    }
    // Should this write fail, the rows are right in memory and the next load writes them.
    if (fixed.length) await store.put(fixed).catch(() => {});
    for (const b of await store.blobs()) blobs.set(b.id, b);
    for (const r of rows.values()) seen(r.client_ts);
    position = (await store.get("cursor")) ?? 0;
    household = await store.get("household");
    device = await store.get("device");
    if (!device) await store.set("device", (device = uuid()));
  })());

  /* Time that never runs backwards past anything this device has seen, so what is done after reading
     an event also sorts after it. */
  const tick = () => (clock = Math.max(now(), clock + 1));

  const inState = (state) => [...rows.values()].filter((r) => r.state === state).sort((a, b) => a.client_ts - b.client_ts);
  const blobsIn = (state) => [...blobs.values()].filter((b) => b.state === state);

  function status() {
    const pending = inState("pending").length + blobsIn("pending").length;
    const stuck = inState("stuck").length + blobsIn("stuck").length;
    const held = inState("held").length;
    const state = trouble === "auth" || trouble === "household" ? trouble
      : stuck || (failures > MAX_RETRIES && pending) ? "stuck"
      : trouble ? (trouble === "offline" ? "offline" : "retrying")
      : running && pending ? "sending"
      : "idle";
    return { state, pending, stuck, held, rejected: inState("rejected").length, volatile: store.volatile === true };
  }
  const tell = () => onStatus(status());

  async function write(list) {
    if (!list.length) return;
    for (const r of list) rows.set(r.id, r);
    await store.put(list);
  }

  // `held` events were made while signed out: they stay here until someone says to add them.
  async function enqueue(body, { id = uuid(), refs = null, client_ts, held = false } = {}) {
    await load();
    const ts = dated(client_ts ?? tick()); // an earlier page's journal may still hold 1, 2, 3…
    seen(ts);
    if (!rows.has(id)) await write([{ id, device, client_ts: ts, body, refs, state: held ? "held" : "pending", tries: 0 }]);
    tell();
    return id;
  }

  async function addPhoto(id, blob, { held = false } = {}) {
    await load();
    const item = { id, blob, state: held ? "held" : "pending", tries: 0 };
    blobs.set(id, item);
    await store.putBlob(item);
    tell();
  }

  // A person asked for the signed-out changes to join the household.
  async function release() {
    await load();
    await write(inState("held").map((r) => ({ ...r, state: "pending" })));
    for (const b of blobsIn("held")) { b.state = "pending"; await store.putBlob(b); }
    return sync();
  }

  const wire = ({ id, device, client_ts, body, refs }) => ({ id, device, client_ts, body, refs });

  function nextBatch() {
    const batch = [];
    let chars = 0;
    for (const r of inState("pending")) {
      chars += JSON.stringify(r.body).length;
      if (batch.length === BATCH || (batch.length && chars > BATCH_CHARS)) break;
      batch.push(r);
    }
    return batch;
  }

  async function round(sending) {
    const batch = sending ? nextBatch() : [];
    const body = JSON.stringify({ since: position, household, events: batch.map((r) => ({ ...wire(r), client_ts: stamp(r.client_ts) })) });
    let res;
    try {
      res = await send(url, {
        method: "POST",
        // X-Requested-With makes Access answer an expired session with 401 instead of a login redirect.
        headers: { "Content-Type": "application/json", "X-Requested-With": "XMLHttpRequest", ...headers },
        body,
        redirect: "manual",
        keepalive: new TextEncoder().encode(body).length < KEEPALIVE_LIMIT,
      });
    } catch {
      return { ok: false, reason: "offline" };
    }
    if (res.type === "opaqueredirect" || res.status === 401 || res.status === 403) return { ok: false, reason: "auth" };
    if (res.status === 409) return { ok: false, reason: "household" };
    let data = null;
    if (res.ok) { try { data = await res.json(); } catch { data = null; } }
    if (!data || !Array.isArray(data.events) || !Array.isArray(data.acked) || !Array.isArray(data.rejected)) {
      await missed(batch);
      return { ok: false, reason: "server", status: res.status };
    }
    // The caller saves what came down before anything is forgotten. If it throws, the next sync repeats the round.
    const events = data.events.map(tame);
    await onEvents(events);
    const came = [];
    for (const e of events) {
      seen(e.client_ts);
      const mine = rows.get(e.id);
      // The server's copy is the one every phone has: the first write of an id won.
      if (mine?.state !== "sent") came.push({ ...mine, ...wire(e), state: "sent", tries: 0 });
    }
    await write(came);
    const acked = new Set(data.acked);
    const refused = new Map(data.rejected.filter((r) => r.id).map((r) => [r.id, r.reason]));
    await write(batch.filter((r) => acked.has(r.id)).map((r) => ({ ...rows.get(r.id), state: "sent" })));
    await write(batch.filter((r) => refused.has(r.id)).map((r) => ({ ...rows.get(r.id), state: "rejected", rejected: refused.get(r.id) })));
    const ignored = batch.filter((r) => !acked.has(r.id) && !refused.has(r.id));
    await missed(ignored);
    household = data.household;
    await store.set("household", household);
    position = data.cursor;
    await store.set("cursor", position);
    // Go on only while something moves: an event the server neither takes nor refuses is not asked again at once.
    const moved = batch.length > ignored.length;
    return { ok: true, more: data.more || (moved && inState("pending").length > 0), pulled: data.events.length, ignored: ignored.length };
  }

  // The server answered but did not take these. Enough times, and they wait for a person.
  async function missed(batch) {
    await write(batch.map((r) => {
      const tries = (rows.get(r.id).tries || 0) + 1;
      return { ...rows.get(r.id), tries, state: tries >= MAX_TRIES ? "stuck" : "pending" };
    }));
  }

  async function uploadPhotos() {
    for (const item of blobsIn("pending")) {
      let res;
      try {
        res = await send(photoUrl + item.id, { method: "PUT", headers: { "Content-Type": item.blob.type || "image/jpeg", "X-Requested-With": "XMLHttpRequest", ...headers }, body: item.blob, redirect: "manual" });
      } catch { return; }
      if (res.ok) { blobs.delete(item.id); await store.removeBlob(item.id); continue; }
      if (res.type === "opaqueredirect" || res.status === 401 || res.status === 403) return;
      item.tries += 1;
      item.state = [400, 413, 415].includes(res.status) || item.tries >= MAX_TRIES ? "stuck" : "pending";
      await store.putBlob(item);
    }
  }

  // Polling only reads while a failing send is waiting its turn, so nothing is resent for ever.
  async function drain(mode) {
    await load();
    let pulled = 0, result;
    do {
      again = false;
      result = await round(mode === "send" || !trouble);
      pulled += result.pulled ?? 0;
    } while (result.ok && (result.more || again));
    if (result.ok) {
      trouble = result.ignored ? "server" : "";
      failures = result.ignored ? failures + 1 : 0;
      await uploadPhotos();
    } else {
      trouble = result.reason;
      if (mode === "send") failures += 1;
    }
    // A failing connection is retried a few times, further apart each time; then it waits to be asked.
    if (mode === "send" && !timer && (trouble === "offline" || trouble === "server") && failures <= MAX_RETRIES && inState("pending").length) {
      timer = later(() => { timer = null; sync().catch(() => {}); }, Math.min(60_000, 1000 * 2 ** failures));
    }
    return result.ok ? { ok: true, pulled } : result;
  }

  // One request at a time. A call made during a sync gets the same promise and causes one more round.
  function run(mode) {
    if (running) { again = true; return running; }
    running = drain(mode).finally(() => { running = null; tell(); });
    tell();
    return running;
  }
  const sync = () => run("send");
  // Look for what other phones did. It does not count as another try at a failing send.
  const poll = () => run("poll");

  // A person asked to try again: everything waiting gets a fresh set of tries.
  async function retry() {
    await load();
    failures = 0;
    trouble = "";
    await write(inState("stuck").map((r) => ({ ...r, state: "pending", tries: 0 })));
    for (const b of blobsIn("stuck")) { Object.assign(b, { state: "pending", tries: 0 }); await store.putBlob(b); }
    return sync();
  }

  // The page-lifecycle triggers. Call sync() after every append as well: these are the backstop.
  function listen(win = globalThis.window) {
    const fresh = () => { failures = 0; sync().catch(() => {}); };
    win.addEventListener("online", fresh);
    win.addEventListener("pagehide", () => sync().catch(() => {}));
    win.document.addEventListener("visibilitychange", () => { if (!win.document.hidden) fresh(); });
  }

  const list = async (state) => { await load(); return inState(state).map((r) => ({ ...r })); };
  return {
    load, enqueue, addPhoto, release, retry, sync, poll, listen, status, tick,
    all: async () => { await load(); return [...rows.values()].map((r) => ({ ...r })); },
    photo: (id) => blobs.get(id)?.blob,
    pending: () => list("pending"),
    rejected: () => list("rejected"),
    stuck: () => list("stuck"),
    cursor: async () => { await load(); return position; },
  };
}
