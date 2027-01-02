/* ===== the household: one append-only log on this device, shared when signed in =====
   The screen is always drawn from what is on this device. The network is never waited for. */
const HOUSE = (() => {
  const web = /^https?:$/.test(location.protocol);
  const rows = new Map();   /* id -> { id, ts, body } */
  let box = null, signedIn = false, version = 0, cached = null, cachedAt = "", sync = { state: "idle", pending: 0, stuck: 0, held: 0, rejected: 0, volatile: false };
  const signedCookie = () => web && document.cookie.split("; ").includes("fondue_household=1");
  /* `edit` is both the list's new amount and the recipe log's record of an edit: the list's names a row. */
  const RECIPE_TYPES = new Set(["commit", "head", "canon", "profile", "pref", "cook_log", "publish", "session", "shop", "time_log", "label", "retract", "edit", "undo", "reset", "unreset"]);
  const isRecipe = (b) => RECIPE_TYPES.has(b.type) && !(b.type === "edit" && b.key !== undefined);
  const envelopes = () => [...rows.values()];
  let unsaved = false;   /* a write failed in this visit */
  const complain = (e) => { toast("This change is on screen but could not be saved on this phone: " + e.message, true); unsaved = true; drawSync(); };

  /* The list, trip, scans and flags, folded by the engine. */
  function view(code) {
    const at = version + "|" + (code || "");
    if (at !== cachedAt) {
      const fold = (events) => call({ op: "household", cook: COOK, events, code: code || null });
      /* The engine sets bad events aside one by one. Should it ever fail anyway, the app still has to open. */
      try { cached = fold(envelopes()); }
      catch (e) { cached = { ...fold([]), unreadable: [...rows.keys()] }; }
      cachedAt = at;
    }
    return cached;
  }

  /* IndexedDB drops a write still in flight when the page goes. A change is noted here first, in the
     same tap, and struck out once IndexedDB has it. */
  const JOURNAL = "fondue.household.journal";
  function journal(change) {
    try {
      const j = JSON.parse(localStorage.getItem(JOURNAL) || "{}");
      change(j);
      if (Object.keys(j).length) localStorage.setItem(JOURNAL, JSON.stringify(j)); else localStorage.removeItem(JOURNAL);
    } catch (e) {}
  }
  function persist(body, id, ts) {
    const held = !signedIn;
    journal((j) => { j[id] = { body, ts, held }; });
    box.enqueue(body, { id, client_ts: ts, held }).then(() => { journal((j) => { delete j[id]; }); return signedIn ? box.sync() : null; }).catch(complain);
  }
  async function replayJournal() {
    let left = {};
    try { left = JSON.parse(localStorage.getItem(JOURNAL) || "{}"); } catch (e) {}
    for (const [id, x] of Object.entries(left)) await box.enqueue(x.body, { id, client_ts: x.ts, held: x.held });
    try { localStorage.removeItem(JOURNAL); } catch (e) {}
  }
  function add(body, id, ts) {
    rows.set(id, { id, ts, body }); version++;
    persist(body, id, ts);
  }
  /* Half an emoji would make the event unreadable everywhere. */
  const whole = (body) => JSON.parse(JSON.stringify(body), (k, v) => (typeof v === "string" ? v.replace(/\p{Cs}/gu, "\uFFFD") : v));
  function emit(body, id = uid()) { if (!rows.has(id)) add(whole(body), id, box.tick()); return id; }
  /* Every event the recipe log takes also goes in the household log, under the same id. */
  function appended(r) {
    version++;
    if (!box || !r || r.duplicate || !r.event) return;
    const { id, ...body } = r.event;
    if (!rows.has(id)) add(body, id, box.tick());
  }

  /* Replay the seed and the household's recipe events: every phone gets the same result. */
  function rebuild() {
    try {
      const before = localStorage.getItem("fondue.log.v2");
      if (before && !localStorage.getItem("fondue.log.v2.previous")) localStorage.setItem("fondue.log.v2.previous", before);
    } catch (e) {}
    call({ op: "merge", seed: JSON.parse(seedJson), events: envelopes() });
    version++; save(); refreshNames(); lastLock = [];
    if (banner.known) baselineBanner();   /* another phone's changes are not offered as "just now, Undo" */
  }

  /* What came down from the household. */
  async function received(list) {
    let recipes = false, fresh = 0;
    for (const e of list) {
      const had = rows.get(e.id);
      if (had && had.ts === e.client_ts && JSON.stringify(had.body) === JSON.stringify(e.body)) continue;
      rows.set(e.id, { id: e.id, ts: e.client_ts, body: e.body });
      fresh++;
      if (!had && isRecipe(e.body)) recipes = true;
    }
    if (!fresh) return;
    version++;
    if (recipes) rebuild();
    redraw();
  }
  /* A redraw from another phone must not take the cursor out of a box being typed in. */
  function redraw() {
    const typing = document.activeElement && document.activeElement.dataset ? document.activeElement.dataset.draft : null;
    try { render(); } catch (e) { toast(e.message, true); }
    if (typing) { const again = document.querySelector(`[data-draft="${CSS.escape(typing)}"]`); if (again) again.focus({ preventScroll: true }); }
  }

  /* Recipe changes this browser made before it kept a household log. */
  function adopt() {
    const log = call({ op: "events" }).slice(JSON.parse(seedJson).length), first = !rows.size;
    log.forEach((e, i) => { const { id, ...body } = e; if (!rows.has(id)) add(body, id, first ? Outbox.dated(i + 1) : box.tick()); });
  }
  /* Ticks used to be marks beside the log. Each one that still matches its line goes in the cart. */
  function migrateTicks() {
    const old = ticks();
    if (!Object.keys(old).length) return;
    const info = new Map(groceryNow().items.map((i) => [i.key, i]));
    for (const row of view().list.rows) {
      const i = info.get(row.key);
      if (i && !row.in_cart && old[row.key] === signature(i)) emit({ type: "cart", key: row.key, had: row.amount, code: null });
    }
    try { localStorage.removeItem(TICKS_STORED_AS); } catch (e) {}
    ticksHeld = null;
  }

  const flagOn = (id) => { const f = view().flags.find((x) => x.id === id); return !!f && f.on; };
  const AREA = { recipes: "recipes", recipe: "recipes", compare: "recipes", cook: "cook", list: "shopping_list", trip: "trip" };
  const allowed = (r) => !AREA[r] || flagOn(AREA[r]);

  const STATE_WORDS = {
    auth: () => `<a href="account">Sign in to keep saving</a>`,
    household: () => "Signed in to a different household",
    stuck: (s) => `${s.pending + s.stuck} not saved <button type="button" class="act" data-house="retry">Retry</button>`,
    offline: (s) => (s.pending ? `Offline · ${s.pending} waiting` : "Offline"),
    retrying: () => "Saving…",
    sending: () => "Saving…",
  };
  const heldWords = (n) => (n === 1 ? "1 change was made on this phone before you signed in." : n + " changes were made on this phone before you signed in.");
  const refusedWords = (n) => (n === 1 ? "1 change was refused by the household and is not shared" : n + " changes were refused by the household and are not shared");

  /* Refused changes, read again only when their number changes. Dismissed ones are remembered by id. */
  const SEEN = "fondue.rejected.seen";
  let refused = [], refusedCount = 0, seen = new Set(), noticeHtml = "";
  try { seen = new Set(JSON.parse(localStorage.getItem(SEEN) || "[]")); } catch (e) {}
  function readRefused() {
    if (sync.rejected === refusedCount) return;
    const count = (refusedCount = sync.rejected);
    box.rejected().then((list) => { if (count === refusedCount) { refused = list; drawSync(); } }).catch(complain);
  }
  const unseen = () => refused.filter((r) => !seen.has(r.id));
  function dismissRefused() {
    for (const r of refused) seen.add(r.id);
    try { localStorage.setItem(SEEN, JSON.stringify([...seen])); } catch (e) {}
    drawSync();
  }
  /* Every refusal counts, whatever its reason. A list item or product carries its name; a recipe change
     carries it one level down. */
  function refusedName({ body }) {
    const name = body?.name ?? body?.body?.name;
    const chars = typeof name === "string" ? Array.from(name.trim().slice(0, 122)) : [];
    return chars.length > 60 ? chars.slice(0, 60).join("") + "…" : chars.join("");
  }

  function drawNotice() {
    const notice = $("list-notice");
    if (!notice) return;
    const parts = [];
    if (sync.volatile || unsaved) parts.push(esc("This browser can't keep changes. They will be lost when you close it."));
    if (signedIn && sync.held) parts.push(`${esc(heldWords(sync.held))} <button type="button" class="act" data-house="release">Add them to the household</button>`);
    const fresh = unseen();
    if (fresh.length) {
      const names = [...new Set(fresh.map(refusedName).filter(Boolean))].slice(0, 3);
      parts.push(`${esc(refusedWords(fresh.length) + (names.length ? ": " + names.join(", ") : "") + ".")} <button type="button" class="act" data-house="dismiss">Dismiss</button>`);
    }
    const html = parts.map((p) => `<div class="ck-row">${p}</div>`).join("");
    if (html !== noticeHtml) notice.innerHTML = noticeHtml = html;
    notice.hidden = !html;
  }

  const refusedLine = () => { const n = unseen().length; return n ? refusedWords(n) + "." : ""; };

  /* What the More screen says. Refused changes are counted whatever else is going on, offline too. */
  function lineWords(busy) {
    const fresh = esc(refusedLine());
    if (busy) return fresh ? busy + " · " + fresh : busy;
    const parts = [];
    if (sync.held) parts.push(esc(sync.held === 1 ? "1 change is only on this phone." : sync.held + " changes are only on this phone."));
    if (fresh) parts.push(fresh);
    return parts.length ? parts.join(" ") : "Everything on this phone is saved to your household.";
  }

  function drawSync(next) {
    if (next) sync = next;
    const chip = $("sync-chip");
    if (!chip) return;
    const words = signedIn && STATE_WORDS[sync.state] ? STATE_WORDS[sync.state](sync) : "";
    if (chip.innerHTML !== words) chip.innerHTML = words;
    chip.hidden = !words;
    const line = $("sync-line");
    if (line) line.innerHTML = lineWords(words || (sync.pending ? "Saving…" : ""));
    const alone = $("refused-line");
    if (alone) { alone.textContent = refusedLine(); alone.hidden = !alone.textContent; }
    const held = $("held-box");
    if (held) {
      held.hidden = !(signedIn && sync.held);
      held.querySelector("span").textContent = heldWords(sync.held);
    }
    readRefused();
    drawNotice();
  }

  /* The More screen: household, features, bringing a list in. */
  function morePanel() {
    const house = !web ? `<p class="note">Open Fondue from its web address to share a household list.</p>`
      : !signedIn ? `<p class="note">Signed out: everything stays on this phone.</p><a class="act" href="account">Sign in to your household</a>`
      : `<p class="note" id="sync-line" role="status"></p>
         <div class="gr-note" id="held-box" hidden><span></span> <button type="button" class="act" data-house="release">Add them to the household</button></div>`;
    /* Signed in, #sync-line carries the count of refused changes. */
    const alone = web && signedIn ? "" : `<p class="note" id="refused-line" role="status" hidden></p>`;
    const flags = view().flags.filter((f) => f.compiled_in);
    const byId = new Map(flags.map((f) => [f.id, f.label]));
    const lost = view().unreadable.length;
    const damaged = (lost ? `<p class="note" role="status" id="unreadable-line">${lost === 1 ? "1 entry" : lost + " entries"} in the household log could not be read and ${lost === 1 ? "is" : "are"} left out.</p>` : "");
    return `<h2>Household</h2>${house}${alone}${damaged}
      <h2>Bring in a list or receipts</h2>
      <label class="field"><span class="cap">A trip list or receipt file</span><input type="file" id="import-file" accept=".json,application/json"></label>
      <p class="note" id="import-note" role="status"></p>
      <h2>Features</h2>
      <ul class="flags">${flags.map((f) => `<li><label class="chk"><input type="checkbox" data-flag="${esc(f.id)}"${f.switched_on ? " checked" : ""}> ${esc(f.label)}</label>${f.switched_on && f.blocked_by ? `<span class="note">Needs ${esc(byId.get(f.blocked_by) || f.blocked_by)}</span>` : ""}</li>`).join("")}</ul>`;
  }

  function shell() {
    if (!box) return;
    for (const [area, flag] of [["recipes", "recipes"], ["list", "shopping_list"], ["cook", "cook"]]) document.querySelector(`#nav a[data-area="${area}"]`).hidden = !flagOn(flag);
    if (!allowed(route)) queueMicrotask(() => goTo(allowed("list") ? "#list" : "#more"));
    const panel = $("app-more");
    if (route === "more") { const html = morePanel(); if (panel.dataset.html !== html) { panel.dataset.html = html; panel.innerHTML = html; } }
    drawSync();
  }

  async function start() {
    box = Outbox.createOutbox({ onEvents: received, onStatus: drawSync });
    await box.load();
    signedIn = signedCookie();
    await replayJournal();
    for (const r of await box.all()) if (r.state !== "rejected") rows.set(r.id, { id: r.id, ts: r.client_ts, body: r.body });
    version++;
    adopt();
    migrateTicks();
    /* Only the installable copy (index.html) has a worker to register; a saved file keeps to itself. */
    if (web && "serviceWorker" in navigator && document.querySelector('meta[name="fondue-app"]')) navigator.serviceWorker.register("sw.js").catch(() => {});
    const privacy = document.createElement("p");
    privacy.className = "note"; privacy.style.cssText = "margin:8px 0 0;max-width:75ch";
    privacy.textContent = "If you sign in to a household, your list, trip, scans, photos and recipe changes are also stored in your household's private store on Cloudflare, where the people in your household and whoever runs the account can read them. A barcode your household does not know yet is sent, as the number alone, to Open Food Facts to find its name; you can switch that off under Features. Signed out, none of that is sent.";
    $("privacy-box").append(privacy);
    const notice = document.createElement("div");
    notice.id = "list-notice"; notice.className = "gr-note gr-screen"; notice.setAttribute("role", "status"); notice.hidden = true;
    notice.style.cssText = "display:flex;flex-direction:column;gap:8px;box-sizing:border-box;max-width:52rem;width:100%;align-self:center";
    $("ls-pane").before(notice);
    drawSync(box.status());
    document.addEventListener("click", (ev) => {
      const b = ev.target.closest("button[data-house]");
      if (!b) return;
      if (b.dataset.house === "retry") box.retry().catch(complain);
      else if (b.dataset.house === "release") box.release().catch(complain);
      else if (b.dataset.house === "dismiss") dismissRefused();
    });
    $("app-more").addEventListener("change", (ev) => {
      if (ev.target.id === "import-file") {
        const file = ev.target.files && ev.target.files[0];
        ev.target.value = "";
        if (file) file.text().then((text) => { $("import-note").textContent = IMPORT.run(text); }).catch((e) => { $("import-note").textContent = e.message; });
        return;
      }
      const flag = ev.target.dataset.flag;
      if (!flag) return;
      emit({ type: ev.target.checked ? "feature_enabled" : "feature_disabled", flag });
      $("app-more").dataset.html = "";
      render();
      const again = document.querySelector(`input[data-flag="${CSS.escape(flag)}"]`); if (again) again.focus();
    });
    if (signedIn) {
      box.listen(window);
      box.sync().catch(complain);
      setInterval(() => { if (!document.hidden) box.poll().catch(() => {}); }, 4000);
    }
  }

  return {
    start, emit, view, flagOn, shell, redraw, appended,
    changed: () => { version++; },
    get signedIn() { return signedIn; },
    get web() { return web; },
    body: (id) => rows.get(id)?.body,
    events: () => envelopes().sort((a, b) => a.ts - b.ts || (a.id < b.id ? -1 : 1)),
    addPhoto: (id, blob) => box.addPhoto(id, blob, { held: !signedIn }).then(() => (signedIn ? box.sync() : null)).catch(complain),
    photoBlob: (id) => box.photo(id),
    reset: () => { version++; const id = emit({ type: "reset" }); try { localStorage.setItem("fondue.reset.id", id); } catch (e) {} },
    unreset: () => { version++; let id = null; try { id = localStorage.getItem("fondue.reset.id"); } catch (e) {} if (id) emit({ type: "unreset", reset: id }); },
  };
})();
