/* ===== List and Trip, drawn from the household ===== */
const TRIP = (() => {
  const dollars = (cents) => "$" + (cents / 100).toFixed(2);
  const toCents = (v) => { const n = Math.round(parseFloat(String(v).replace(/^\s*\$/, "")) * 100); return Number.isFinite(n) && n >= 0 && n < 1e7 ? n : null; };
  const shopping = (code) => HOUSE.view(code).list;
  const rowBy = (key) => shopping().rows.find((r) => r.key === key);
  const productOf = (code) => HOUSE.view().scans.products[code];
  const paidFor = (purchase) => shopping().prices.find((p) => p.purchase === purchase)?.cents || 0;
  const amountOf = (r) => (r.buy ? r.buy.text : r.amount);
  const storeName = (s) => s || "Anywhere";
  const flag = (id) => HOUSE.flagOn(id);
  const drafts = {}, openRemoved = new Set();
  let finishing = false, lastStore = "", turn = 0;

  /* What the recipes say about a line beyond the household's own record of it. */
  const recipeInfo = (g) => new Map(g.items.map((i) => [i.key, i]));
  const notesFor = (r, info) => [
    r.buy ? r.buy.note : "",
    info.get(r.key)?.needs_choice ? "not picked yet: choose on Make it yours" : "",
    r.mixed ? "different measures, listed side by side, not added" : "",
  ].filter(Boolean);
  const amountChanged = (r) => !r.in_cart && /^You have /.test(r.note || "");
  function forLine(r) {
    const uses = r.needs.filter((n) => n.recipe !== "Added by hand").map((n) => [n.qty, n.role].filter(Boolean).join(" ") + (Math.abs(n.times - 1) > 1e-6 ? " " + times(n.times) : "") + " · " + n.recipe);
    return uses.length ? "for " + uses.join("; ") : "";
  }
  /* Under a ticked line: what was actually got, and what it cost. */
  function details(r) {
    if (!r.in_cart) return [];
    const lines = [];
    for (const id of r.scans) {
      const scan = HOUSE.body(id);
      if (!scan) continue;
      const product = productOf(scan.code), price = flag("price_entry") ? paidFor(id) : 0;
      const what = r.instead.includes(id) ? "got " + (product?.name || "item " + scan.code) + " instead of " + r.name : product?.name;
      lines.push([what, price ? dollars(price) : "", scan.code].filter(Boolean).join(" · "));
    }
    return lines;
  }

  function rowHtml(r, info, checkable) {
    const on = r.in_cart, changed = amountChanged(r);
    const notes = notesFor(r, info).map((n) => `<span class="note">${esc(n)}</span>`).join("") +
      (changed ? `<span class="note st-violates">The amount changed since you ticked this. ${esc(r.note)}</span>` : r.note ? `<span class="note">${esc(r.note)}</span>` : "") +
      (checkable ? details(r).map((l) => `<span class="note">${esc(l)}</span>`).join("") : "") +
      (forLine(r) ? `<span class="note">${esc(forLine(r))}</span>` : "");
    const body = `<span class="q">${esc(amountOf(r))}</span><span class="what"><b>${esc(r.name)}</b>${notes}</span>`;
    if (!checkable) {
      if (on) return `<li class="done" data-item="${esc(r.key)}"><div class="gr-line"><span class="mark" aria-hidden="true">✓</span>${body}<span class="sr">ticked</span></div></li>`;
      const mine = r.edited ? `<span class="note">${esc(r.computed ? "Your amount. Originally " + r.computed + "." : "Your amount.")}</span>` : "";
      return `<li class="trip-row" data-item="${esc(r.key)}"><div class="gr-line"><span class="mark" aria-hidden="true"></span>${body.replace(/<\/span>$/, () => mine + "</span>")}</div>
        <button type="button" class="act row-x gr-screen" data-line-edit="${esc(r.key)}" aria-label="Edit ${esc(r.name)}">Edit</button></li>`;
    }
    const draft = drafts["price:" + r.key];
    const paid = r.paid && r.paid.cents ? (r.paid.cents / 100).toFixed(2) : "";
    return `<li class="trip-row${on ? " done" : ""}" data-item="${esc(r.key)}">
      <label><input type="checkbox" data-tick="${esc(r.key)}"${on ? " checked" : ""}>${body}</label>
      <button type="button" class="act row-x gr-screen" data-trip="remove" data-key="${esc(r.key)}" aria-label="Remove ${esc(r.name)}">✕</button>
      ${on && flag("price_entry") ? `<label class="trip-price gr-screen">Price $<input type="text" inputmode="decimal" autocomplete="off" data-price="${esc(r.key)}" data-draft="price:${esc(r.key)}" value="${esc(draft ?? paid)}" aria-label="Price paid for ${esc(r.name)}"></label>` : ""}</li>`;
  }

  function addForm(store, where) {
    const draft = drafts["add:" + where + ":" + store] || "";
    return `<form class="trip-add gr-screen" data-add="${esc(store)}"><input type="text" data-draft="add:${where}:${esc(store)}" value="${esc(draft)}" placeholder="+ Add item" autocomplete="off" enterkeyhint="done" aria-label="Add item${store ? " to " + esc(store) : ""}"><button type="submit" class="act">Add</button></form>`;
  }

  /* Lines by store; a store keeps its heading while it has something removed to put back. */
  function groups(list) {
    const names = [...new Set([...list.rows, ...list.removed].map((r) => r.store))].sort((a, b) => !a - !b || a.localeCompare(b));
    return names.length ? names : [""];
  }
  function rowsHtml(list, g, checkable) {
    const info = recipeInfo(g), names = groups(list), headed = names.length > 1 || names[0] !== "";
    const done = list.rows.filter((r) => r.in_cart).length;
    let h = `<div class="ck-meta print-only"><b>Shopping list</b><span>${done} of ${list.rows.length} ticked</span></div>`;
    for (const store of names) {
      const here = list.rows.filter((r) => r.store === store);
      if (headed) h += `<h2 class="trip-store">${esc(storeName(store))}</h2>`;
      h += `<ul class="ck-list gr-items">${here.map((r) => rowHtml(r, info, checkable)).join("")}</ul>`;
      if (checkable) h += addForm(store, "trip");
      const gone = list.removed.filter((r) => r.store === store);
      if (gone.length) h += `<details class="gr-screen" data-removed="${esc(store)}"${openRemoved.has(store) ? " open" : ""}><summary>Removed (${gone.length}), tap to restore</summary>
        ${gone.map((r) => `<div class="ck-row gone"><span>${esc([r.amount, r.name].filter(Boolean).join(" "))}</span><button type="button" class="act" data-trip="restore" data-key="${esc(r.key)}" aria-label="Restore ${esc(r.name)}">Restore</button></div>`).join("")}</details>`;
    }
    return h;
  }

  function listText() {
    const list = shopping(), g = groceryNow(), info = recipeInfo(g);
    const lines = ["Grocery list", ...g.recipes.map((r) => r.name + " " + times(r.batches)), ""];
    for (const r of list.rows) {
      const notes = notesFor(r, info);
      lines.push((r.in_cart ? "[x] " : "[ ] ") + [amountOf(r), r.name].filter(Boolean).join(" ") + (notes.length ? " (" + notes.join("; ") + ")" : ""));
    }
    const notes = [...g.problems, ...g.recipes.flatMap((r) => recipeNotes(r).map((n) => r.name + ": " + n))];
    if (notes.length) lines.push("", ...notes);
    const sources = g.recipes.flatMap((r) => r.sources.map((x) => r.name + ": " + x));
    if (sources.length) lines.push("", ...sources);
    return lines.join("\n") + "\n";
  }

  function progress() {
    const rows = shopping().rows;
    return rows.length ? rows.filter((r) => r.in_cart).length + " of " + rows.length + " ticked" : "";
  }

  function emptyList(list) {
    let h = EMPTY_LIST + addForm("", "list");
    if (list.removed.length) h += rowsHtml(list, groceryNow(), false);
    /* The way back to Undo and History after a trip that bought everything. */
    if (flag("trip") && lastTrip()) h += `<div class="ck-row gr-screen"><a class="act" href="#trip">Go to Trip</a></div>`;
    return h;
  }

  function listPane() {
    const g = groceryNow(), onList = shopNow(), list = shopping();
    if (!onList.length && !list.rows.length) return emptyList(list);
    let h = onList.length ? `<ul class="ck-list gr-on">` + onList.map((l) => { const name = l.name; return `<li><span><b>${esc(name)}</b> <span class="mono">${times(l.batches)}</span></span>
      <input type="number" class="gr-screen" data-shop="${esc(l.recipe)}" min="0.25" max="100" step="any" inputmode="decimal" value="${esc(fmtNum(l.batches))}" aria-label="Batches of ${esc(name)}">
      <button type="button" class="act" data-act="gr-remove" data-id="${esc(l.recipe)}" aria-label="Take ${esc(name)} off the list">Remove</button></li>`; }).join("") + `</ul>` : "";
    h += listProblems(g) + rowsHtml(list, g, false) + addForm("", "list") + listSources(g);
    h += `<div class="ck-row"><button type="button" class="act" data-act="gr-copy">Copy list</button>
      <button type="button" class="act" data-act="gr-print">Print</button></div>`;
    if (ui.byHand) h += `<label class="field gr-screen"><span class="cap">Copy this</span><textarea class="gr-copy" id="gr-text" readonly rows="10">${esc(listText())}</textarea></label>`;
    if (flag("trip")) h += `<div class="thumb gr-screen"><a class="act primary" href="#trip">${list.rows.some((r) => r.in_cart) ? "Continue shopping" : "Start shopping"}</a></div>`;
    return h;
  }

  const lastTrip = () => HOUSE.view().trips.at(-1);
  const itemCount = (n) => n + (n === 1 ? " item" : " items");
  function finishControl(done, list) {
    if (!done) finishing = false;
    if (!finishing) return done ? `<div class="ck-row gr-screen"><button type="button" class="act" data-trip="finish">Finish trip</button></div>` : "";
    const shared = [...new Set(list.rows.filter((r) => r.in_cart).map((r) => r.store))];
    const store = drafts["finish-store"] ?? ((shared.length === 1 && shared[0]) || lastTrip()?.store || "");
    return `<form class="untick" data-finish aria-label="Finish the trip"><b>Take ${done === 1 ? "the ticked item" : "the " + done + " ticked items"} off the list?</b>
      <label class="field"><span class="cap">Store</span><input type="text" required list="finish-stores" data-draft="finish-store" value="${esc(store)}" placeholder="Where did you shop?" autocomplete="off" enterkeyhint="done"></label>
      <datalist id="finish-stores">${list.stores.map((s) => `<option value="${esc(s)}"></option>`).join("")}</datalist>
      <span class="ck-row"><button type="button" class="act" data-trip="finish-no">Cancel</button> <button type="submit" class="act primary" data-trip="finish-yes">Finish trip</button></span></form>`;
  }
  /* The trip just finished, until something new is ticked. */
  function finishedControl() {
    const t = lastTrip();
    if (!t || !t.can_undo) return "";
    return `<div class="ck-row gr-note gr-screen" id="trip-finished" role="status"><span>Finished${t.store ? " at " + esc(t.store) : ""}: ${itemCount(t.bought.length)}</span>
      <button type="button" class="act" data-trip="finish-undo" aria-label="Undo finishing the trip">Undo</button></div>`;
  }

  function tripPane() {
    const g = groceryNow(), list = shopping();
    const done = list.rows.filter((r) => r.in_cart).length;
    const waiting = flag("catch_up") ? unresolved().length : 0;
    let h = `<div class="ck-row gr-screen"><a class="act" href="#list">Edit list</a>${flag("history") ? `<button type="button" class="act" data-trip="history">History</button>` : ""}${waiting ? `<button type="button" class="act" data-trip="catchup">Catch up (${waiting})</button>` : ""}</div>`;
    if (!list.rows.length && !list.removed.length) h += `<p class="empty"><b>Your grocery list is empty.</b>Add something here, open a dish and add it to the list, or bring a list in on the More screen.</p><a class="act" href="#recipes">Go to Recipes</a>`;
    if (flag("price_entry") && list.trip_cents) h += `<p class="ck-meta"><b>This trip</b><span class="mono">${dollars(list.trip_cents)}</span></p>`;
    h += rowsHtml(list, g, true);
    if (list.rows.length) h += untickControl(done) + finishControl(done, list);
    h += finishedControl();
    h += listProblems(g) + listSources(g);
    if (flag("scanner")) h += `<div class="thumb gr-screen trip-scan"><button type="button" class="act primary" data-trip="scan">Scan</button><button type="button" class="act" data-trip="type">Type code</button></div>`;
    return h;
  }

  /* ---------- changes ---------- */
  function tick(key, on) {
    const r = rowBy(key);
    if (!r) return;
    if (on) HOUSE.emit({ type: "cart", key, had: r.amount, code: null });
    else HOUSE.emit({ type: "uncart", key });
  }
  function untickAll() { for (const r of shopping().rows) if (r.in_cart) HOUSE.emit({ type: "uncart", key: r.key }); }
  function addItem(name, store, extra) {
    const item = uid();
    HOUSE.emit({ type: "add", item, name, store: store || "", ...extra });
    lastStore = store || lastStore;
    return shopping().rows.find((r) => r.items.includes(item));
  }
  function savePrice(purchase, row, code, value) {
    const cents = value.trim() === "" ? 0 : toCents(value);
    if (cents === null) return toast("A price is a number, like 3.49.", true);
    if (cents === paidFor(purchase)) return;
    HOUSE.emit({ type: "price", purchase, key: row.key, code: code || null, cents, store: row.store || shopping().store });
  }

  /* What the record of a trip keeps of a ticked line. */
  function purchase(r) {
    const line = { key: r.key, name: r.name };
    if (amountOf(r)) line.amount = amountOf(r);
    if (r.code) line.code = r.code;
    if (r.scans.length) line.scans = r.scans;
    if (r.instead.length) line.instead = r.instead;
    if (r.paid?.cents) line.cents = r.paid.cents;
    return line;
  }
  function finish(input) {
    const store = input.value.trim();
    if (!store) { input.value = ""; delete drafts["finish-store"]; return input.reportValidity(); }
    /* Only the lines on this screen: one another phone ticks meanwhile stays. */
    const keys = [...document.querySelectorAll("#sec-trip li.done[data-item]")].map((li) => li.dataset.item);
    const rows = new Map(shopping().rows.map((r) => [r.key, r]));
    HOUSE.emit({ type: "clear_cart", keys, store, bought: keys.filter((k) => rows.has(k)).map((k) => purchase(rows.get(k))) });
    finishing = false; render();
  }
  function undoFinish() {
    const t = lastTrip();
    if (t && t.can_undo) HOUSE.emit({ type: "clear_cart", keys: [], undoes: t.id });
    render();
  }

  /* ---------- changing a line on List ---------- */
  /* The row, if it still reads as it did when the sheet opened. Otherwise the sheet closes and nothing is written. */
  function unchangedRow(key, opened) {
    const r = rowBy(key);
    if (r && !r.in_cart && r.computed === opened.computed && r.amount === opened.amount) return r;
    closeSheet(); render();
    toast("That line changed meanwhile, so nothing was saved.", true);
  }
  /* The engine keeps an edit only while `was` is what the list itself comes to. An empty `qty` goes back to that. */
  const setAmount = (key, qty, computed) => HOUSE.emit({ type: "edit", key, qty, was: qty ? computed : "" });
  function saveAmount(key, opened, typed) {
    const r = unchangedRow(key, opened);
    if (!r) return;
    const qty = typed === r.computed ? "" : typed;
    closeSheet();
    if (typed === r.amount || (!qty && !r.edited)) return render();
    const now = qty || r.computed, earlier = r.edited ? r.amount : "";
    setAmount(key, qty, r.computed);
    render();
    undoToast("Changed " + r.name, () => {
      const row = rowBy(key);
      if (row && !row.in_cart && row.computed === r.computed && row.amount === now) setAmount(key, earlier, r.computed);
    });
  }
  function removeLine(key, opened) {
    const r = unchangedRow(key, opened);
    if (!r) return;
    closeSheet();
    HOUSE.emit({ type: "remove", key });
    render();
    undoToast("Removed " + r.name, () => {
      HOUSE.emit({ type: "restore", key });
      /* Removing forgets the shopper's amount, so it is set again. */
      const row = rowBy(key);
      if (r.edited && row && !row.in_cart && !row.edited && row.computed === r.computed) setAmount(key, r.amount, r.computed);
    });
  }
  /* The sheet is outside the redrawn screen, so a change from another phone leaves what is being typed alone. */
  function editLine(key) {
    const r = rowBy(key);
    if (!r || r.in_cart) return;
    const opened = { computed: r.computed, amount: r.amount };
    sheet(`<div class="sheet-head"><h2>${esc(r.name)}</h2><button type="button" class="act" id="sh-close">Close</button></div>
      ${forLine(r) ? `<p class="note">${esc(forLine(r))}</p>` : ""}
      <form id="sh-form" class="sheet-form">
        <label class="field"><span class="cap">Amount</span><input type="text" id="sh-amount" autocomplete="off" maxlength="50" placeholder="e.g. 2 lb" value="${esc(r.amount)}"></label>
        <button type="submit" class="act wide primary">Save</button></form>
      ${r.edited ? `<button type="button" class="act wide" id="sh-original">${esc(r.computed ? "Use original amount (" + r.computed + ")" : "Clear my amount")}</button>` : ""}
      <button type="button" class="act wide" id="sh-remove">Remove from list</button>`);
    on("sh-close", closeSheet);
    on("sh-original", () => saveAmount(key, opened, ""));
    on("sh-remove", () => removeLine(key, opened));
    $("sh-form").onsubmit = (ev) => { ev.preventDefault(); saveAmount(key, opened, $("sh-amount").value.trim()); };
    dialog().addEventListener("close", () => document.querySelector(`button[data-line-edit="${CSS.escape(key)}"]`)?.focus(), { once: true });
  }

  let toastTimer = 0;
  function undoToast(text, undo) {
    const el = $("trip-toast");
    el.querySelector("span").textContent = text;
    el.querySelector("button").onclick = () => { el.hidden = true; undo(); render(); };
    el.hidden = false;
    clearTimeout(toastTimer); toastTimer = setTimeout(() => { el.hidden = true; }, 10000);
  }

  /* ---------- the sheet ---------- */
  const dialog = () => $("trip-sheet");
  function sheet(html) {
    const d = dialog();
    d.innerHTML = html;
    if (!d.open) d.showModal();
    d.scrollTop = 0;
  }
  function closeSheet() {
    turn++;
    const video = $("trip-video");
    SCAN.stop(video);
    if (dialog().open) dialog().close();
  }
  const on = (id, fn) => { const el = $(id); if (el) el.onclick = fn; };

  /* ---------- scanning ---------- */
  function openScan(withCamera) {
    turn++;
    sheet(`<div class="sheet-head"><h2>${withCamera ? "Scan" : "Type code"}</h2><button type="button" class="act" id="sh-close">Close</button></div>
      <video id="trip-video" playsinline muted hidden></video><p id="sh-status" role="status"></p>
      <form id="sh-manual" class="trip-add"><input type="text" id="sh-code" inputmode="numeric" autocomplete="off" placeholder="PLU or barcode digits" aria-label="PLU or barcode"><button type="submit" class="act primary">Look up</button></form>`);
    const say = (t) => { const el = $("sh-status"); if (el) el.textContent = t; };
    on("sh-close", closeSheet);
    $("sh-manual").onsubmit = (ev) => {
      ev.preventDefault();
      const code = SCAN.typed($("sh-code").value);
      if (!code) return say("Type a 4–5 digit PLU or the whole UPC/EAN barcode. Check the digits.");
      scanned(code);
    };
    if (withCamera) SCAN.camera($("trip-video"), say, scanned);
    else { say("Type a 4–5 digit produce PLU or a UPC/EAN barcode."); $("sh-code").focus(); }
  }

  /* The newest word on what a barcode is, among those the engine could read. Only one a person picked (`confirmed`) ticks by itself. */
  function lastLink(code) {
    const unread = HOUSE.view().unreadable;
    return HOUSE.events().filter((e) => e.body.type === "link" && e.body.code === code && !unread.includes(e.id)).pop()?.body;
  }
  /* What Undo writes to put that link back, confirmed or not, under the row's present key. */
  function linkNow(code) {
    const { instead, confirmed } = lastLink(code) || {};
    return { type: "link", code, key: shopping().links[code] ?? null, instead, confirmed };   /* `emit` leaves out what is undefined */
  }
  /* Only a signed-in phone asks anyone what a barcode is. */
  async function lookUp(code) {
    if (!HOUSE.signedIn) return { enabled: false };
    try {
      const res = await fetch("api/catalog/lookup?code=" + encodeURIComponent(code), { redirect: "manual", headers: { "X-Requested-With": "XMLHttpRequest" }, signal: AbortSignal.timeout(8000) });
      return res.ok ? await res.json() : null;
    } catch (e) { return null; }
  }

  function newScan(code, at) {
    return { id: HOUSE.emit({ type: "scan", code, at }), code, at };
  }
  function scanned(code) {
    turn++;
    SCAN.stop($("trip-video"));
    /* This grower's sticker carries a barcode that does not contain its produce number. */
    if (code === "0095829815881" && !shopping().links[code]) code = "4065";
    const scan = newScan(code, Date.now());
    const linked = shopping(code).scanned.linked, link = lastLink(code);
    if (linked && link?.confirmed === true) return assign(scan, rowBy(linked), { instead: link.instead === true });   /* works with no signal */
    if (SCAN.isPlu(code)) {
      const p = SCAN.pluProduct(code);
      if (p && !productOf(code)) HOUSE.emit({ type: "product", code, at: scan.at, source: "plu", name: p.name, categories: p.categories });
      return picker(scan, p ? "" : "This PLU is not in the built-in produce list. Add it by name or pick an item.", false);
    }
    if (productOf(code)) return picker(scan, "", false);
    if (!HOUSE.signedIn || !flag("product_lookup")) return picker(scan, "No product name found for this barcode.", false);
    /* The shopper can pick while the name is on its way. */
    scan.looking = true;
    picker(scan, "", false);
    lookUp(code).then((found) => {
      if (found?.found) HOUSE.emit({ type: "product", code, at: Date.now(), source: "openfoodfacts", name: found.name, brand: found.brand, generic: found.generic, categories: found.categories });
      else if (found?.enabled) HOUSE.emit({ type: "miss", code, at: Date.now(), source: "openfoodfacts" });
      scan.looking = false;
      scan.lookup = found === null ? "Could not look it up just now." : "No product name found for this barcode.";
      if (picking?.scan === scan && picking.el.isConnected && dialog().open) picker(scan, picking.why, picking.instead);
      if (found?.found) HOUSE.redraw();
    });
  }

  const nameFor = (code) => productOf(code)?.name || "";
  const head = (code, unnamed = "Unknown product") => { const p = productOf(code); return `<p><b>${esc(p?.name || unnamed)}</b>${p?.brand ? " · " + esc(p.brand) : ""}<span class="note mono">${esc(code)}</span></p>`; };
  const needsPhotos = (code) => { const p = productOf(code); return flag("catch_up") && (!p || p.unverified); };
  const photoButton = (code) => (needsPhotos(code) ? `<button type="button" class="act wide" id="sh-photos">📷 Front / Back photos</button><p id="sh-photonote" role="status" class="note"></p>` : "");
  function wirePhotos(code, back) { on("sh-photos", () => photos(code, back)); }
  const priceBox = (what, value) => (flag("price_entry") ? `<label class="field"><span class="cap">Price for ${esc(what)}? (optional)</span><input type="text" id="sh-price" inputmode="decimal" autocomplete="off" value="${esc(value)}"></label>` : "");

  function assign(scan, row, { instead = false, added = false, linkBefore } = {}) {
    if (!row) return picker(scan, "That line is no longer on the list.", false);
    const already = row.in_cart, previous = linkBefore !== undefined ? linkBefore : linkNow(scan.code);
    HOUSE.emit({ type: "cart", key: row.key, had: row.amount, code: scan.code, scan: scan.id, instead });
    HOUSE.emit({ type: "link", code: scan.code, key: row.key, instead, confirmed: true });
    HOUSE.emit({ type: "decide", scan: scan.id, at: Date.now(), key: row.key, item: row.name });
    lastStore = row.store || lastStore;
    if (navigator.vibrate) navigator.vibrate(80);
    resultCard(scan, row.key, { instead, added, already, previous });
    render();
  }

  function resultCard(scan, key, how) {
    const row = rowBy(key) || { key, name: "", amount: "", store: "" };
    const what = nameFor(scan.code) || "item " + scan.code;
    const title = how.added ? "✓ Added and ticked" : how.already ? "✓ Already ticked" : "✓ Ticked";
    const last = shopping(scan.code).scanned.last_cents, price = paidFor(scan.id);
    sheet(`<h2>${title}</h2><p><b>${esc([amountOf(row), row.name].filter(Boolean).join(" "))}</b>${how.instead ? `<span class="note">got ${esc(what)} instead of ${esc(row.name)}</span>` : ""}</p>
      ${head(scan.code)}${photoButton(scan.code)}${priceBox(nameFor(scan.code) || row.name, price ? (price / 100).toFixed(2) : "")}
      ${last && !price && flag("price_entry") ? `<p class="note">Paid before: ${dollars(last)}.</p>` : ""}
      <button type="button" class="act wide primary" id="sh-next">Scan next</button><button type="button" class="act wide" id="sh-done">Done</button>
      ${how.added ? "" : `<button type="button" class="act wide" id="sh-other">Not this, pick another</button><button type="button" class="act wide" id="sh-instead">Instead of…</button><button type="button" class="act wide" id="sh-add">Add to list (ticked)</button>`}
      <button type="button" class="act wide" id="sh-undo">Undo</button>`);
    const keep = () => { const el = $("sh-price"); const now = rowBy(key); if (el && now) savePrice(scan.id, now, scan.code, el.value); };
    const price_ = $("sh-price"); if (price_) price_.onchange = () => { keep(); render(); };
    /* Take this scan back: only what it alone put in the cart leaves, and the barcode means what it did before. */
    const takeBack = () => {
      HOUSE.emit({ type: "void", scan: scan.id, at: Date.now() });
      HOUSE.emit(how.previous);
      if (how.added && how.ownRow) HOUSE.emit({ type: "remove", key });
    };
    const again = (then) => { takeBack(); then(newScan(scan.code, scan.at)); render(); };
    on("sh-next", () => { keep(); render(); openScan(true); });
    on("sh-done", () => { keep(); closeSheet(); render(); });
    on("sh-undo", () => { takeBack(); closeSheet(); render(); });
    on("sh-other", () => again((s) => picker(s, "", false)));
    on("sh-instead", () => again((s) => picker(s, "", true)));
    on("sh-add", () => again((s) => addFromScan(s)));
    wirePhotos(scan.code, () => resultCard(scan, key, how));
  }

  let picking = null;   /* the picker last drawn; its `el` leaves the page when anything else is shown */
  function picker(scan, why, instead) {
    const list = shopping(scan.code), { linked, candidates } = list.scanned;
    /* An older link nobody confirmed, else what the name could mean. A confirmed one here was just turned down. */
    const old = linked ? lastLink(scan.code) : null;
    const guessed = linked ? (old?.confirmed === true ? [] : [linked]) : candidates.map((c) => c.key);
    const swapped = guessed.length > 0 && old?.instead === true;   /* confirming an older "instead of" keeps it one */
    const pick = (r, kind, lead = "") => `<button type="button" class="act wide${kind}" data-pick="${esc(r.key)}">${r.in_cart ? "✓ " : ""}${lead}${esc([amountOf(r), r.name].filter(Boolean).join(" "))}</button>`;
    const first = guessed.map((key) => list.rows.find((r) => r.key === key)).filter(Boolean).map((r) => pick(r, " primary", swapped && !instead ? "Instead of " : "")).join("");
    const rows = groups(list).map((store) => {
      const here = list.rows.filter((r) => r.store === store && !guessed.includes(r.key));
      return here.length ? (store ? `<h2>${esc(store)}</h2>` : "") + here.map((r) => pick(r, "")).join("") : "";
    }).join("");
    const note = why || (productOf(scan.code) ? "" : scan.lookup);
    sheet(`<h2>${instead ? "Got this instead of…" : "Which item is this?"}</h2>${head(scan.code, scan.looking ? "Looking up the name…" : undefined)}${note ? `<p>${esc(note)}</p>` : ""}${first}${photoButton(scan.code)}
      <button type="button" class="act wide${first ? "" : " primary"}" id="sh-add">Add to list (ticked)</button>
      <button type="button" class="act wide" id="sh-mode">${instead ? "Back to “Which item is this?”" : "Instead of…"}</button>
      <button type="button" class="act wide" id="sh-skip">Skip</button>${rows}`);
    picking = { scan, why, instead, el: $("sh-mode") };
    on("sh-add", () => addFromScan(scan));
    on("sh-mode", () => picker(scan, why, !instead));
    on("sh-skip", () => { HOUSE.emit({ type: "decide", scan: scan.id, at: Date.now(), key: null }); closeSheet(); render(); });
    for (const b of dialog().querySelectorAll("[data-pick]")) b.onclick = () => assign(scan, rowBy(b.dataset.pick), { instead: instead || (swapped && b.dataset.pick === linked) });
    wirePhotos(scan.code, () => picker(scan, why, instead));
  }

  function addFromScan(scan) {
    const list = shopping(), stores = [...new Set([...list.rows.map((r) => r.store), ...list.removed.map((r) => r.store), ...list.stores])].filter(Boolean);
    const pick = stores.includes(lastStore) ? lastStore : stores[0] || "";
    sheet(`<h2>Add to list (ticked)</h2>${head(scan.code)}
      <form id="sh-form" class="sheet-form">
        <label class="field"><span class="cap">Name</span><input type="text" id="sh-name" autocomplete="off" value="${esc(nameFor(scan.code))}" placeholder="What is it?"></label>
        <label class="field"><span class="cap">Store</span><select id="sh-store"><option value="">Anywhere</option>${stores.map((s) => `<option${s === pick ? " selected" : ""}>${esc(s)}</option>`).join("")}</select></label>
        ${priceBox(nameFor(scan.code) || "this item", "")}
        <button type="submit" class="act wide primary">Add, ticked</button></form>
      <button type="button" class="act wide" id="sh-back">Back</button>`);
    on("sh-back", () => picker(scan, "", false));
    $("sh-form").onsubmit = (ev) => {
      ev.preventDefault();
      const name = $("sh-name").value.trim(), price = $("sh-price") ? $("sh-price").value : "";
      if (!name) return $("sh-name").focus();
      if (!productOf(scan.code)) HOUSE.emit({ type: "product", code: scan.code, at: Date.now(), source: "manual", name });
      const previous = linkNow(scan.code);
      const row = addItem(name, $("sh-store").value, { scan: scan.id });
      if (!row) return toast("That could not be added.", true);
      if (price.trim()) savePrice(scan.id, row, scan.code, price);
      const ownRow = row.items.length === 1 && row.needs.length === 1;
      assign(scan, row, { added: true, linkBefore: previous });
      /* Undo takes a new line away again, not only its tick. */
      on("sh-undo", () => { HOUSE.emit({ type: "void", scan: scan.id, at: Date.now() }); HOUSE.emit(previous); if (ownRow) HOUSE.emit({ type: "remove", key: row.key }); closeSheet(); render(); });
    };
  }

  /* ---------- catch up: name the barcodes nobody knows, with photos ---------- */
  function scans() { return HOUSE.events().filter((e) => e.body.type === "scan"); }
  function unresolved() {
    const view = HOUSE.view();
    const live = new Set(view.scans.history.map((s) => s.code));
    return [...live].reverse().filter((code) => { const p = view.scans.products[code]; return (!p || p.unverified) && !view.dismissed.includes(code); });
  }
  const STEPS = [
    { kind: "front", name: "Front", prompt: "Photograph the front: the brand and product name." },
    { kind: "label", name: "Back", prompt: "Photograph the back: the barcode and the ingredients or nutrition label." },
  ];
  const previews = new Map();   /* photo id -> object URL, while it is only on this phone */
  function photoUrl(p) {
    if (previews.has(p.id)) return previews.get(p.id);
    const blob = HOUSE.photoBlob(p.id);
    if (blob) { previews.set(p.id, URL.createObjectURL(blob)); return previews.get(p.id); }
    return HOUSE.signedIn ? "api/catalog/photos/" + encodeURIComponent(p.id) : "";
  }
  async function shrink(file) {
    const img = await createImageBitmap(file, { imageOrientation: "from-image" });
    const k = Math.min(1, 2048 / Math.max(img.width, img.height));
    const c = document.createElement("canvas");
    c.width = Math.round(img.width * k); c.height = Math.round(img.height * k);
    c.getContext("2d").drawImage(img, 0, 0, c.width, c.height);
    return new Promise((ok, no) => c.toBlob((b) => (b ? ok(b) : no(new Error("could not read that picture"))), "image/jpeg", 0.85));
  }
  /* Front and back: a still from the camera where the browser can take one, else the phone's camera app. */
  function photos(code, back) {
    const mine = ++turn;
    const have = new Map(HOUSE.view().photos.filter((p) => p.code === code).map((p) => [p.kind, p]));
    const skipped = new Set();
    let stream = null, still = null, inPage = !!(window.ImageCapture && navigator.mediaDevices?.getUserMedia);
    const stop = () => { if (stream) stream.getTracks().forEach((t) => t.stop()); stream = null; still = null; };
    const missing = () => STEPS.find((s) => !have.has(s.kind) && !skipped.has(s.kind));
    const leave = () => { stop(); turn++; dialog().removeEventListener("close", stop); back(); };
    dialog().addEventListener("close", stop);
    async function keep(kind, file) {
      try {
        const blob = await shrink(file);
        if (navigator.storage?.persist) navigator.storage.persist().catch(() => {});
        const id = HOUSE.emit({ type: "photo", code, kind });
        previews.set(id, URL.createObjectURL(blob));
        await HOUSE.addPhoto(id, blob);
        have.set(kind, { id, code, kind }); skipped.delete(kind);
        draw(); render();
      } catch (e) { toast("The photo was not saved: " + e.message, true); }
    }
    async function start() {
      if (!inPage || stream || !missing()) return;
      try {
        const s = await navigator.mediaDevices.getUserMedia({ video: { facingMode: { ideal: "environment" }, width: { ideal: 4096 }, height: { ideal: 3072 } }, audio: false });
        if (mine !== turn || document.hidden) { s.getTracks().forEach((t) => t.stop()); return; }
        stream = s; still = new ImageCapture(s.getVideoTracks()[0]);
        const v = $("sh-cap-video"); v.srcObject = s; v.hidden = false; await v.play();
      } catch (e) { inPage = false; stop(); draw(); }
    }
    function draw() {
      if (mine !== turn) return;
      const step = missing();
      if (!step) stop();
      sheet(`<h2>${step ? step.name + " photo" : "Photos"}</h2><p>${esc(step ? step.prompt : "Check them, retake if needed, then tap Done.")}</p><p class="note mono">${esc(code)}</p>
        <video id="sh-cap-video" playsinline muted hidden></video>
        ${step ? `<button type="button" class="act wide primary" id="sh-shutter">Take ${step.name.toLowerCase()} photo</button><button type="button" class="act wide" id="sh-skip">Skip ${step.name.toLowerCase()}</button>` : ""}
        ${STEPS.filter((s) => have.has(s.kind)).map((s) => `<div class="ck-row"><img class="shot" src="${esc(photoUrl(have.get(s.kind)))}" alt="${s.name} photo"><button type="button" class="act" data-retake="${s.kind}">Retake ${s.name.toLowerCase()}</button></div>`).join("")}
        <button type="button" class="act wide${step ? "" : " primary"}" id="sh-done">Done</button>
        <input type="file" id="sh-file" accept="image/*" capture="environment" hidden>`);
      if (stream) { const v = $("sh-cap-video"); v.srcObject = stream; v.hidden = false; v.play().catch(() => {}); }
      on("sh-shutter", async () => {
        if (!still) return $("sh-file").click();
        try { await keep(step.kind, await still.takePhoto()); } catch (e) { inPage = false; stop(); draw(); $("sh-file")?.click(); }
      });
      on("sh-skip", () => { skipped.add(step.kind); draw(); start(); });
      on("sh-done", leave);
      const file = $("sh-file");
      file.onchange = () => { if (file.files[0]) keep((step || STEPS[0]).kind, file.files[0]); };
      for (const b of dialog().querySelectorAll("[data-retake]")) b.onclick = () => { have.delete(b.dataset.retake); skipped.delete(b.dataset.retake); draw(); start(); };
    }
    draw(); start();
  }

  function catchUp(at = 0) {
    const codes = unresolved();
    if (!codes.length) { sheet(`<h2>Catch up</h2><p>Every scanned product has a name.</p><button type="button" class="act wide primary" id="sh-done">Done</button>`); on("sh-done", () => { closeSheet(); render(); }); return; }
    const i = at % codes.length, code = codes[i], p = productOf(code);
    const shots = HOUSE.view().photos.filter((x) => x.code === code);
    sheet(`<h2>Catch up: ${i + 1} of ${codes.length}</h2><p class="note mono">${esc(code)}</p>
      ${shots.map((x) => `<img class="shot" src="${esc(photoUrl(x))}" alt="${x.kind === "front" ? "Front" : "Back"} photo">`).join("")}
      <button type="button" class="act wide" id="sh-photos">📷 Front / Back photos</button>
      <form id="sh-form" class="sheet-form">
        <label class="field"><span class="cap">Name</span><input type="text" id="sh-name" autocomplete="off" value="${esc(p?.name || "")}"></label>
        <label class="field"><span class="cap">Brand</span><input type="text" id="sh-brand" autocomplete="off" value="${esc(p?.brand || "")}"></label>
        <label class="field"><span class="cap">Size</span><input type="text" id="sh-size" autocomplete="off" value="${esc(p?.size || "")}"></label>
        <button type="submit" class="act wide primary">Confirm</button></form>
      <button type="button" class="act wide" id="sh-next">Next</button><button type="button" class="act wide" id="sh-dismiss">Dismiss</button><button type="button" class="act wide" id="sh-done">Done</button>`);
    on("sh-photos", () => photos(code, () => catchUp(i)));
    $("sh-form").onsubmit = (ev) => {
      ev.preventDefault();
      const name = $("sh-name").value.trim();
      if (!name) return $("sh-name").focus();
      HOUSE.emit({ type: "product", code, at: Date.now(), source: "manual", name, brand: $("sh-brand").value.trim(), size: $("sh-size").value.trim() });
      catchUp(i); render();
    };
    on("sh-next", () => catchUp(i + 1));
    on("sh-dismiss", () => { HOUSE.emit({ type: "dismiss", code }); catchUp(i); render(); });
    on("sh-done", () => { closeSheet(); render(); });
  }

  /* ---------- finished trips, above the scans in History ---------- */
  function boughtLine(b) {
    const swapped = (b.instead || []).map((id) => { const code = HOUSE.body(id)?.code || b.code; return "got " + (nameFor(code) || "item " + code) + " instead"; });
    const price = b.cents && flag("price_entry") ? dollars(b.cents) : "";
    return `<span class="note">${esc([[b.amount, b.name].filter(Boolean).join(" "), price, ...swapped].filter(Boolean).join(" · "))}</span>`;
  }
  function showHistory() {
    HISTORY.show();
    const trips = HOUSE.view().trips.slice().reverse(), top = dialog().querySelector(".sheet-head");
    if (!trips.length || !top) return;
    const when = (at) => new Date(at).toLocaleString([], { month: "short", day: "numeric", year: "numeric", hour: "numeric", minute: "2-digit" });
    top.insertAdjacentHTML("afterend", `<div class="sheet-form" id="trip-past"><h2>Finished trips</h2>
      ${trips.map((t, i) => `<details${i ? "" : " open"}><summary>${esc([when(t.at), t.store, itemCount(t.bought.length)].filter(Boolean).join(" · "))}</summary><div class="log">${t.bought.map(boughtLine).join("")}</div></details>`).join("")}</div>
      <h2>Scans</h2>`);
  }

  /* ---------- wiring ---------- */
  function route() { if (dialog()) closeSheet(); finishing = false; }
  function start() {
    const d = document.createElement("dialog");
    d.id = "trip-sheet"; d.setAttribute("aria-label", "Trip");
    document.body.append(d);
    d.addEventListener("close", () => { turn++; SCAN.stop($("trip-video")); render(); });
    const t = document.createElement("div");
    t.id = "trip-toast"; t.hidden = true; t.setAttribute("role", "status");
    t.innerHTML = `<span></span><button type="button" class="act">Undo</button>`;
    document.body.append(t);
    const views = $("views");
    views.addEventListener("input", (ev) => { if (ev.target.dataset.draft) drafts[ev.target.dataset.draft] = ev.target.value; });
    views.addEventListener("change", (ev) => {
      const key = ev.target.dataset.price;
      if (key === undefined) return;
      const r = rowBy(key);
      delete drafts["price:" + key];
      if (r) savePrice(r.scans[r.scans.length - 1] || r.paid?.purchase || "hand-" + uid(), r, r.code, ev.target.value);
      render();
    });
    views.addEventListener("submit", (ev) => {
      if (ev.target.matches("form[data-finish]")) { ev.preventDefault(); return finish(ev.target.querySelector("input")); }
      const form = ev.target.closest("form[data-add]");
      if (!form) return;
      ev.preventDefault();
      const input = form.querySelector("input"), name = input.value.trim(), draft = input.dataset.draft;
      if (!name) return input.focus();
      delete drafts[draft];
      addItem(name, form.dataset.add);
      render();
      document.querySelector(`[data-draft="${CSS.escape(draft)}"]`)?.focus();
    });
    views.addEventListener("click", (ev) => {
      const b = ev.target.closest("button[data-line-edit]");
      if (b) editLine(b.dataset.lineEdit);
    });
    views.addEventListener("toggle", (ev) => {
      const el = ev.target;
      if (el.dataset?.removed === undefined || !el.isConnected) return;
      if (el.open) openRemoved.add(el.dataset.removed); else openRemoved.delete(el.dataset.removed);
    }, true);
    views.addEventListener("click", (ev) => {
      const b = ev.target.closest("button[data-trip]");
      if (!b) return;
      const what = b.dataset.trip, key = b.dataset.key;
      if (what === "remove") {
        const r = rowBy(key);
        if (!r) return;
        HOUSE.emit({ type: "remove", key });
        render();
        undoToast("Removed " + r.name, () => HOUSE.emit({ type: "restore", key }));
      } else if (what === "restore") { HOUSE.emit({ type: "restore", key }); $("trip-toast").hidden = true; render(); }
      else if (what === "finish") { finishing = true; delete drafts["finish-store"]; render(); document.querySelector("form[data-finish]")?.scrollIntoView({ block: "nearest" }); }
      else if (what === "finish-no") { finishing = false; render(); }
      else if (what === "finish-undo") undoFinish();
      else if (what === "scan") openScan(true);
      else if (what === "type") openScan(false);
      else if (what === "history") showHistory();
      else if (what === "catchup") catchUp();
    });
  }

  return { start, route, listPane, tripPane, listText, progress, tick, untickAll, sheet, closeSheet, scans, photoUrl };
})();
