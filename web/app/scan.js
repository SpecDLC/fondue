/* ===== reading a product: produce numbers, typed digits and the camera ===== */
const SCAN = (() => {
  /* Produce numbers (IFPS PLU codes) this household buys. Organic is a 9 in front. */
  const PLU = {
    "4065": ["Green bell pepper", "peppers"], "4088": ["Red bell pepper", "peppers"], "3082": ["Broccoli", "broccoli"],
    "4011": ["Banana", "bananas"], "4012": ["Navel orange", "oranges"], "3107": ["Navel orange", "oranges"],
    "4664": ["Tomato on the vine", "tomatoes"], "4087": ["Roma tomato", "tomatoes"], "4062": ["Cucumber", "cucumbers"],
    "4048": ["Lime", "limes"], "4053": ["Lemon", "lemons"], "4225": ["Hass avocado", "avocados avocado"], "4608": ["Garlic", "garlic"],
    "4663": ["White onion", "white onions"], "4166": ["Sweet onion", "sweet onions"], "4093": ["Yellow onion", "yellow onions"],
    "4072": ["Russet potato", "russet potatoes"], "4562": ["Carrots", "carrots"],
  };
  const isPlu = (c) => /^(9?[34]\d{3})$/.test(c);
  function pluProduct(code) {
    const organic = code.length === 5;
    const entry = PLU[organic ? code.slice(1) : code];
    return entry ? { name: organic ? "Organic " + entry[0].toLowerCase() : entry[0], categories: [entry[1]] } : null;
  }
  /* The engine's one spelling of a barcode, or null. The camera says which symbol it saw. */
  function normal(raw, format) {
    try { return call({ op: "barcode", code: String(raw), format: format || null }); } catch (e) { return null; }
  }
  const typed = (raw) => normal(String(raw).trim().replace(/^PLU\s*/i, "").replace(/^#\s*/, ""), null);

  /* ---- the camera: opened by a tap, stopped whenever the scan view closes ---- */
  const ZXING = { EAN13: "ean_13", EAN8: "ean_8", UPCA: "upc_a", UPCE: "upc_e", DataBar: "databar", DataBarOmni: "databar", DataBarStk: "databar", DataBarStkOmni: "databar", DataBarLtd: "databar_limited", DataBarExp: "databar_expanded", DataBarExpStk: "databar_expanded" };
  let loading = null;
  /* For browsers with no BarcodeDetector (every iPhone browser), and DataBar where the built-in reader lacks it. */
  function loadZxing() {
    loading = loading || new Promise((ok, no) => {
      const script = document.createElement("script");
      script.src = "zxing-reader.js";
      script.onload = ok;
      script.onerror = () => { script.remove(); no(new Error("the barcode reader did not load")); };
      document.head.append(script);
    }).then(() => window.ZXingWASM.prepareZXingModule({
      overrides: { locateFile: (path, prefix) => (path.endsWith(".wasm") ? "zxing-reader.wasm" : prefix + path) },
      fireImmediately: true,
    })).catch((e) => { loading = null; throw e; });
    return loading;
  }
  const canvas = document.createElement("canvas");
  async function zxing(video) {
    await loadZxing();
    const k = Math.min(1, 1280 / Math.max(video.videoWidth, video.videoHeight));
    const width = Math.round(video.videoWidth * k), height = Math.round(video.videoHeight * k);
    if (!width || !height) return [];
    canvas.width = width; canvas.height = height;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    ctx.drawImage(video, 0, 0, width, height);
    const found = await window.ZXingWASM.readBarcodes(ctx.getImageData(0, 0, width, height),
      { formats: ["EAN13", "EAN8", "UPCA", "UPCE", "DataBar", "DataBarLtd", "DataBarExp", "DataBarExpStk"], tryHarder: true, maxNumberOfSymbols: 1 });
    return found.filter((r) => r.isValid && ZXING[r.format]).map((r) => ({ rawValue: r.text, format: ZXING[r.format] }));
  }

  let stream = null, timer = 0, session = 0;
  function stop(video) {
    session++; clearTimeout(timer);
    if (stream) stream.getTracks().forEach((t) => t.stop());
    stream = null;
    if (video) { video.srcObject = null; video.hidden = true; }
  }

  async function detector() {
    if ("BarcodeDetector" in window) {
      const can = await BarcodeDetector.getSupportedFormats().catch(() => []);
      if (can.includes("ean_13") && can.includes("upc_a")) {
        const native = new BarcodeDetector({ formats: ["ean_13", "ean_8", "upc_a", "upc_e", "databar", "databar_expanded", "databar_limited"].filter((f) => can.includes(f)) });
        /* Some phones' built-in reader has no DataBar: let the other one look now and then. */
        let busy = false, last = 0, later = [], useless = can.includes("databar") && can.includes("databar_expanded");
        return async (video) => {
          const found = await native.detect(video);
          if (found.length) return found;
          if (later.length) { const p = later; later = []; return p; }
          if (!useless && !busy && Date.now() - last > 900 && video.videoWidth) {
            busy = true; last = Date.now();
            const started = session;
            zxing(video).then((p) => { if (started === session) later = p; }).catch(() => { useless = true; }).finally(() => { busy = false; });
          }
          return [];
        };
      }
    }
    await loadZxing();
    return zxing;
  }

  async function camera(video, say, found) {
    stop(video);
    if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) return say("No camera is available here. Type the digits instead.");
    const mine = session;
    say("Starting the camera…");
    try {
      const s = await navigator.mediaDevices.getUserMedia({ video: { facingMode: { ideal: "environment" }, width: { ideal: 1280 }, height: { ideal: 960 } }, audio: false });
      if (mine !== session || document.hidden) { s.getTracks().forEach((t) => t.stop()); return; }
      stream = s; video.srcObject = s; video.hidden = false;
      await video.play();
      say("Loading the barcode reader…");
      const detect = await detector();
      if (mine !== session) return;
      say("Point the camera at a barcode.");
      let failures = 0;
      const look = async () => {
        try {
          for (const b of await detect(video)) {
            if (mine !== session) return;
            const code = normal(b.rawValue, b.format);
            if (code) return found(code);
          }
          failures = 0;
        } catch (e) { if (++failures === 30) say("This phone is failing to read barcodes. Type the digits instead."); }
        if (mine === session) timer = setTimeout(look, 150);
      };
      look();
    } catch (e) {
      if (mine !== session) return;
      stop(video);
      say(e.name === "NotAllowedError" ? "Camera access is blocked. Allow it in this site's settings, or type the digits." : "The camera did not start (" + e.message + "). Type the digits instead.");
    }
  }

  return { isPlu, pluProduct, typed, normal, camera, stop };
})();
