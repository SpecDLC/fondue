/* ===== scan history, with what the receipts later said ===== */
const HISTORY = (() => {
  const dollars = (v) => (Number.isFinite(v) ? "$" + v.toFixed(2) : "");
  const obj = (v) => !!v && typeof v === "object" && !Array.isArray(v);
  const clock = (at) => new Date(at).toLocaleString([], { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });

  /* One row per scan made in this household, newest first, with what became of it. */
  function localScans() {
    const events = HOUSE.events(), view = HOUSE.view();
    const voided = new Set(), carts = new Map(), decided = new Map(), added = new Set(), priced = new Map(), scans = [];
    for (const { id, body } of events) {
      if (body.type === "scan") scans.push({ id, code: body.code, at: body.at });
      else if (body.type === "void") voided.add(body.scan);
      else if (body.type === "cart" && body.scan) carts.set(body.scan, body);
      else if (body.type === "decide") decided.set(body.scan, body);
      else if (body.type === "add" && body.scan) added.add(body.scan);
      else if (body.type === "price") priced.set(body.purchase, body.cents);
    }
    /* "Not this, pick another" scans the same barcode again at the same moment: one row, the newest. */
    const newest = new Map(scans.map((s) => [s.code + "@" + s.at, s.id]));
    return scans.filter((s) => !voided.has(s.id) || newest.get(s.code + "@" + s.at) === s.id).reverse().map((s) => {
      const cart = carts.get(s.id), d = decided.get(s.id), product = view.scans.products[s.code];
      const item = d?.item || view.list.rows.find((r) => r.key === cart?.key)?.name || "";
      const action = voided.has(s.id) ? "undone"
        : cart ? (added.has(s.id) ? `added and ticked “${item}”` : cart.instead ? `got instead of “${item}”` : `ticked “${item}”`)
        : d && d.key === null ? "skipped"
        : product ? "found, nothing chosen" : "scanned, nothing chosen";
      const cents = priced.get(s.id);
      return { ...s, name: product?.name || "", price: cents ? (cents / 100).toFixed(2) : "", action };
    });
  }

  /* Receipt events join a scan by barcode and time. Closest pairs first, each used once; two
     minutes covers a phone clock that is a little off. */
  function rowsFor(local, events) {
    const receipts = new Map();
    for (const e of events) {
      const ref = obj(e.ref) ? e.ref : {}, at = Date.parse(ref.scanAt);
      if (typeof ref.barcode !== "string" || !Number.isFinite(at)) continue;
      const k = ref.barcode + "@" + at;
      if (!receipts.has(k)) receipts.set(k, { code: ref.barcode, at, events: [], local: null });
      receipts.get(k).events.push(e);
    }
    const pairs = [];
    for (const row of receipts.values()) for (const r of local) if (r.code === row.code && Math.abs(r.at - row.at) <= 120000) {
      const penalty = r.action === "skipped" && row.events.some((e) => e.type === "PriceRecorded") ? 120001 : 0;
      pairs.push([Math.abs(r.at - row.at) + penalty, row, r]);
    }
    const used = new Set();
    for (const [, row, r] of pairs.sort((a, b) => a[0] - b[0])) if (!row.local && !used.has(r.id)) { row.local = r; used.add(r.id); }
    return {
      mine: local.map((r) => [...receipts.values()].find((row) => row.local === r) || { code: r.code, at: r.at, events: [], local: r }),
      rest: [...receipts.values()].filter((row) => !row.local).sort((a, b) => a.at - b.at),
    };
  }

  function describe(row) {
    const data = (e) => (obj(e.data) ? e.data : {});
    const price = row.events.filter((e) => e.type === "PriceRecorded").pop();
    const ids = row.events.filter((e) => e.type === "ProductIdentified");
    const sure = ids.filter((e) => data(e).certainty === "confirmed").pop();
    const r = row.local || {};
    const name = r.name || (sure && data(sure).name) || "Unknown product";
    let amount = r.price ? "$" + r.price : "";
    if (price && dollars(data(price).price)) {
      const d = data(price), got = dollars(d.price) + (d.qty > 1 ? " for " + d.qty : "");
      const from = price.source === "shelf sign photo" ? "shelf sign" + (d.store ? ", " + d.store : "") : "receipt";
      amount = [r.price && Number(r.price) !== d.price ? "typed $" + r.price : "", got + " (from " + from + ")"].filter(Boolean).join(" · ");
    }
    const notes = [];
    for (const e of ids) if (data(e).certainty !== "confirmed") notes.push("Possibly " + data(e).name + " (" + (data(e).confidence || "low") + " confidence, not confirmed). No receipt price assigned.");
    for (const e of row.events) if (typeof data(e).note === "string" && data(e).note && !notes.includes(data(e).note)) notes.push(data(e).note);
    for (const e of row.events) if (e.type === "SubstitutionRecorded") notes.push(data(e).got + " " + (data(e).relation || "instead of") + " " + data(e).for + (data(e).confidence === "certain" ? "." : " (inferred, not certain)."));
    return { name, amount, notes, time: clock(row.at), action: r.action || "", code: row.code };
  }

  /* Receipt lines that no scan is confirmed for. */
  function unscanned(events) {
    const plain = (e) => obj(e.data) && !(obj(e.ref) && e.ref.barcode);
    const prices = events.filter((e) => e.type === "PriceRecorded" && plain(e) && dollars(e.data.price));
    const subs = events.filter((e) => e.type === "SubstitutionRecorded" && plain(e));
    const itemOf = (e) => (obj(e.ref) ? e.ref.itemId : null);
    return prices.map((e) => {
      const same = (x) => x.source === e.source && itemOf(e) && itemOf(x) === itemOf(e);
      /* The nth price for an item goes with the nth substitution recorded for it. */
      const sub = subs.filter(same)[prices.filter(same).indexOf(e)];
      return {
        line: String(e.data.receiptLine || "Receipt line"),
        price: dollars(e.data.price) + (e.data.qty > 1 ? " for " + e.data.qty : ""),
        maybe: events.filter((p) => p.type === "ProductIdentified" && obj(p.data) && p.data.certainty !== "confirmed" && [].concat(p.data.receiptLines || []).includes(e.data.receiptLine))
          .map((p) => (p.ref?.barcode || "a scan") + " (" + (p.data.confidence || "low") + ")"),
        notes: [typeof e.data.note === "string" ? e.data.note : "", sub ? sub.data.got + " " + (sub.data.relation || "instead of") + " " + sub.data.for + (sub.data.confidence === "certain" ? "." : " (inferred, not certain).") : ""].filter(Boolean),
      };
    });
  }

  function totals(events) {
    const byStore = new Map();
    for (const e of events) if (e.type === "TripTotalRecorded" && obj(e.data) && dollars(e.data.total)) byStore.set(e.data.store || e.id, e.data);
    return [...byStore.values()].map((d) => {
      const saved = obj(d.savings) ? Object.values(d.savings).filter(Number.isFinite).reduce((a, b) => a + b, 0) : 0;
      return { sum: (d.store || "Store") + " receipt total: " + dollars(d.total), parts: [dollars(d.subtotal) && "subtotal " + dollars(d.subtotal), dollars(d.tax) && "tax " + dollars(d.tax), d.items && d.items + " items", saved && "savings " + dollars(saved)].filter(Boolean).join(" · ") };
    });
  }

  function build(events) {
    const { mine, rest } = rowsFor(localScans(), events);
    const rowHtml = (row) => { const d = describe(row); return `<div class="log"><b>${esc(d.time)}</b> ${esc(d.name)}${d.amount ? " · " + esc(d.amount) : ""}<span class="note">${esc([d.code, d.action].filter(Boolean).join(" · "))}</span>${d.notes.map((n) => `<span class="note">${esc(n)}</span>`).join("")}</div>`; };
    const sums = totals(events), missing = unscanned(events);
    const why = (m) => (m.maybe.length ? "Uncertain: may be " + (m.maybe.length > 1 ? "one of these scans" : "this scan") + ": " + m.maybe.join(", ") + "." : "");
    const html = sums.map((t) => `<p class="total"><b>${esc(t.sum)}</b><span class="note">${esc(t.parts)}</span></p>`).join("") +
      (mine.map(rowHtml).join("") || `<p class="note">Nothing scanned yet.</p>`) +
      (rest.length ? `<h2>On receipts, with no scan here</h2>${rest.map(rowHtml).join("")}` : "") +
      (missing.length ? `<h2>On receipt, not scanned</h2>${missing.map((m) => `<div class="log">${esc(m.line)} · ${esc(m.price)}${[why(m), ...m.notes].filter(Boolean).map((n) => `<span class="note">${esc(n)}</span>`).join("")}</div>`).join("")}` : "");
    const line = (row) => { const d = describe(row); return [d.time, row.code, d.name, d.amount, d.action, ...d.notes].filter(Boolean).join("  "); };
    const text = [...rest.map(line), ...mine.slice().reverse().map(line),
      ...missing.map((m) => ["On receipt, not scanned", m.line, m.price, why(m), ...m.notes].filter(Boolean).join("  ")),
      ...sums.map((t) => t.sum + " (" + t.parts + ")")].join("\n");
    return { html, text };
  }

  function show() {
    let events = HOUSE.flagOn("receipts") ? HOUSE.view().receipts : [];
    let view;
    try { view = build(events); } catch (e) { view = build([]); }   /* a bad receipt must not take the history away */
    TRIP.sheet(`<div class="sheet-head"><h2>Scan history</h2><button type="button" class="act" id="sh-close">Close</button></div>
      <button type="button" class="act wide" id="sh-copy">Copy scan log</button>${view.html}`);
    $("sh-close").onclick = TRIP.closeSheet;
    $("sh-copy").onclick = async () => {
      try { await navigator.clipboard.writeText(view.text); $("sh-copy").textContent = "Copied"; }
      catch (e) { $("sh-copy").insertAdjacentHTML("afterend", `<textarea readonly rows="10" class="gr-copy">${esc(view.text)}</textarea>`); }
    };
  }

  return { show };
})();

/* ===== bringing a trip list or a receipt file in ===== */
const IMPORT = (() => {
  const MAX_FILE_CHARS = 1_000_000, MAX_ENTRY_CHARS = 16_000;
  const RECEIPT_KINDS = new Set(["PriceRecorded", "ProductIdentified", "SubstitutionRecorded", "TripTotalRecorded", "Retracted"]);
  /* The same file brought in on two phones names the same events, so nothing doubles. */
  const idFor = (kind, id) => (kind + "-" + String(id).replace(/[^A-Za-z0-9_-]/g, "_") + "-00000000").slice(0, 64);
  const obj = (v) => !!v && typeof v === "object" && !Array.isArray(v);
  const optional = (v, ok) => v === undefined || v === null || ok(v);
  const text = (v) => typeof v === "string" && !/\p{Cs}/u.test(v);
  const named = (v) => text(v) && v.trim() !== "";
  /* By code point, so an emoji is never cut in half. */
  const clip = (s, n) => Array.from(s).slice(0, n).join("");

  /* A list line as the event it makes, or null when it cannot be read. */
  function listEntry(i, store) {
    if (!obj(i) || !named(i.id) || !named(i.text) || !optional(i.qty, (q) => text(q) || Number.isFinite(q)) || !optional(store, text)) return null;
    const match = Array.isArray(i.match) ? i.match.filter(text).slice(0, 20).map((m) => clip(m, 100)) : [];
    return { id: idFor("trip", i.id), body: { type: "add", item: i.id, name: clip(i.text, 200), qty: clip(String(i.qty ?? ""), 50), store: clip(store || "", 100), match } };
  }

  /* A receipt line likewise. It is kept whole, so it is checked whole. */
  function receiptEntry(e) {
    if (!obj(e) || !named(e.id) || !RECEIPT_KINDS.has(e.type) || !optional(e.ref, obj) || !optional(e.data, obj) || !optional(e.corrects, text)) return null;
    if (Outbox.deeperThan(e, 10)) return null;
    let sound = true;
    const size = JSON.stringify(e, (k, v) => { if (!text(k) || (typeof v === "string" && !text(v))) sound = false; return v; }).length;
    return sound && size <= MAX_ENTRY_CHARS ? { id: idFor("rcpt", e.id), body: { type: "receipt", event: e } } : null;
  }

  /* Every entry is checked before the first event is made. */
  function run(file) {
    if (file.length > MAX_FILE_CHARS) throw new Error("That file is too big to be a list or receipt file.");
    let data;
    try { data = JSON.parse(file); } catch (e) { throw new Error("That is not a list or receipt file."); }
    const isList = obj(data) && Array.isArray(data.stores);
    const lines = (g) => (obj(g) && Array.isArray(g.items ?? []) ? (g.items ?? []).map((i) => listEntry(i, g.name)) : [null]);
    const found = isList ? data.stores.flatMap(lines)
      : obj(data) && Array.isArray(data.events) ? data.events.map(receiptEntry) : [];
    const good = found.filter(Boolean), bad = found.length - good.length;
    if (!good.length) throw new Error("That file has no list items or receipt lines.");
    for (const { id, body } of good) HOUSE.emit(body, id);
    return `Brought in ${good.length} ${isList ? "list items" : "receipt lines"}.` + (bad ? ` ${bad} could not be read and ${bad === 1 ? "was" : "were"} left out.` : "");
  }
  return { run };
})();

/* ===== a copy of the household's data, to keep =====
   Read only when a button is pressed. Nothing is kept afterwards, and leaving the screen clears what was shown. */
const LOGCOPY = (() => {
  const urls = new Set();   /* object URLs not yet revoked */
  let visit = 0;            /* goes up on leaving, so a slow copy cannot write to a screen already left */

  const say = (words) => { $("log-copy-status").textContent = words; };
  const textBox = () => $("log-copy").querySelector("textarea");
  const revoke = (url) => { URL.revokeObjectURL(url); urls.delete(url); };

  /* The whole log as it stands, or null when there is nothing in it. */
  function read(now) {
    const events = HOUSE.events();
    if (!events.length) return null;
    const seed = JSON.parse(seedJson);
    return JSON.stringify({
      format: "fondue-household-log", version: 1, exported_at: now.toISOString(),
      seed: { id: call({ op: "seed_id", events: seed }), len: seed.length },
      count: events.length, events,
    }, null, 2);
  }

  function download(text, now) {
    const two = (n) => String(n).padStart(2, "0");
    const url = URL.createObjectURL(new Blob([text], { type: "application/json" }));
    urls.add(url);
    setTimeout(revoke, 5000, url);
    const link = document.createElement("a");
    link.href = url;
    link.download = `fondue-data-${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}.json`;   /* the day on this phone's clock */
    $("log-copy").append(link);
    try { link.click(); } finally { link.remove(); }
    say("Your data is downloading as " + link.download + ".");
  }

  async function copy(text) {
    const at = visit;
    let copied = true;
    try { await navigator.clipboard.writeText(text); } catch (e) { copied = false; }
    if (at !== visit) return;
    let box = textBox();
    if (copied) { if (box) box.remove(); say("Copied."); return; }
    if (!box) {
      box = document.createElement("textarea");
      box.className = "gr-copy"; box.readOnly = true; box.rows = 10;
      box.setAttribute("aria-label", "Your data as text");
      $("log-copy").append(box);
    }
    box.value = text;
    box.focus(); box.select();
    say("This browser would not copy it. The text is in the box, selected, for you to copy.");
  }

  async function press(act) {
    try {
      const now = new Date(), text = read(now);
      if (text === null) say("There is nothing to save yet.");
      else await act(text, now);
    } catch (e) { say("Your data could not be saved. Please try again."); }
  }

  function leave() {
    visit++;
    for (const url of urls) revoke(url);
    const box = textBox();
    if (box) box.remove();
    say("");
  }

  /* Beside #app-more, not in it: that panel is redrawn whole. */
  function mount() {
    const section = document.createElement("section");
    section.id = "log-copy";
    section.innerHTML = `<h2>Keep a copy of your data</h2>
      <p class="note">The file holds the recipes, lists, trips, prices and scans on this device, including anything not yet synced.</p>
      <p class="note">Photos and changes the household refused are left out, and Fondue can't load the file back in yet.</p>
      <div class="ck-row"><button type="button" class="act" id="log-copy-download">Download my data</button>
        <button type="button" class="act" id="log-copy-text">Copy as text</button></div>
      <p class="note" id="log-copy-status" role="status"></p>`;
    $("app-more").after(section);
    $("log-copy-download").onclick = () => press(download);
    $("log-copy-text").onclick = () => press(copy);
    window.addEventListener("hashchange", leave);
    window.addEventListener("pagehide", leave);
  }

  /* This script also starts the app, so a failure here must stop here. */
  try { mount(); } catch (e) { console.warn("Keep a copy of your data is unavailable: " + e.message); }
})();
