#!/usr/bin/env bash
# Build the core, run the tests, compile to WASM and assemble the demo page.
# Needs: a Rust toolchain. If the wasm32 target isn't installed (rustup can't
# download it), this builds std from source (needs the library sources in the
# toolchain's rust-src location) via -Zbuild-std.
set -euo pipefail
cd "$(dirname "$0")"

python3 seed/build_seed.py
cargo test -q -p fondue-core

if rustup target list --installed 2>/dev/null | grep -q wasm32-unknown-unknown; then
  cargo build --release -p fondue-wasm --target wasm32-unknown-unknown
else
  RUSTC_BOOTSTRAP=1 cargo build --release -p fondue-wasm --target wasm32-unknown-unknown -Zbuild-std=std,panic_abort
fi

WASM=target/wasm32-unknown-unknown/release/fondue_wasm.wasm
node web/smoke.mjs
mkdir -p dist
python3 - "$WASM" <<'EOF'
import base64, pathlib, re, sys
wasm = pathlib.Path(sys.argv[1]).read_bytes()
tpl = pathlib.Path("web/index.template.html").read_text(encoding="utf-8")
# One source for the page and Storybook: the two style files are inlined at their markers, in order.
for mark, path in (("/* __TOKENS_CSS__ */\n", "web/styles/tokens.css"), ("/* __COMPONENTS_CSS__ */\n", "web/styles/components.css")):
    assert tpl.count(mark) == 1, "the template needs exactly one " + mark.strip()
    css = pathlib.Path(path).read_text(encoding="utf-8")
    assert "</style" not in css.lower(), path + " must not close the style element"
    tpl = tpl.replace(mark, css)
# The household app (web/app, web/sync) goes in when this checkout carries it; without it the page keeps to itself.
app = pathlib.Path("web/app")
style, script = "", ""
if app.is_dir():
    style = (app / "app.css").read_text(encoding="utf-8")
    outbox = re.sub(r"^export ", "", pathlib.Path("web/sync/outbox.js").read_text(encoding="utf-8"), flags=re.M)
    script = "const Outbox = (() => {\n" + outbox + "\nreturn { createOutbox, memoryStore, deeperThan, dated };\n})();\n"
    script += "".join((app / name).read_text(encoding="utf-8") for name in ("household.js", "scan.js", "trip.js", "history.js"))
    assert "</script" not in script.lower(), "the app code must not close the script element"
for mark, text in (("/* __APP_CSS__ */\n", style), ("/* __APP_JS__ */\n", script), ("__WASM_B64__", base64.b64encode(wasm).decode())):
    assert tpl.count(mark) == 1, "the template needs exactly one " + mark.strip()
    tpl = tpl.replace(mark, text)
out = tpl
# The page must declare UTF-8 itself (within the first 1024 bytes), or browsers fall back to windows-1252.
head = out.encode("utf-8")[:1024].decode("utf-8", "ignore").lower()
assert head.startswith("<!doctype html>"), "page must start with <!doctype html>"
assert '<meta charset="utf-8">' in head, 'page needs <meta charset="utf-8"> in its first 1024 bytes'
pathlib.Path("dist/fondue-demo.html").write_text(out, encoding="utf-8")
print(f"dist/fondue-demo.html  ({len(out)//1024} KB, wasm {len(wasm)//1024} KB)")
EOF
# The installable app: index.html, manifest, service worker and barcode reader.
if [ -d web/app ]; then
  python3 web/build_shell.py dist/fondue-demo.html dist
fi
# Workers static assets: response headers. The content security policy names the page's inline blocks by hash,
# so it is written from the page just built.
python3 - <<'PY'
import base64, hashlib, html.parser, pathlib

class Inline(html.parser.HTMLParser):
    def __init__(self):
        super().__init__()
        self.open, self.blocks = None, {"script": [], "style": []}
    def handle_starttag(self, tag, attrs):
        if tag in self.blocks:
            assert not dict(attrs), f"an inline <{tag}> with attributes is not covered by the policy"
            self.open = (tag, [])
    def handle_data(self, data):
        if self.open:
            self.open[1].append(data)
    def handle_endtag(self, tag):
        if self.open and tag == self.open[0]:
            self.blocks[tag].append("".join(self.open[1]))
            self.open = None

page = Inline()
page.feed(pathlib.Path("dist/fondue-demo.html").read_bytes().decode("utf-8"))
headers = pathlib.Path("web/_headers").read_text(encoding="utf-8")
for mark, tag in (("__SCRIPT_HASHES__", "script"), ("__STYLE_HASHES__", "style")):
    assert page.blocks[tag] and headers.count(mark) == 1, "web/_headers needs exactly one " + mark
    headers = headers.replace(mark, " ".join("'sha256-" + base64.b64encode(hashlib.sha256(b.encode("utf-8")).digest()).decode() + "'" for b in page.blocks[tag]))
assert max(map(len, headers.splitlines())) <= 2000, "a _headers line is too long for Workers static assets"
pathlib.Path("dist/_headers").write_text(headers, encoding="utf-8")
PY
# Unknown paths and /favicon.ico are static files in dist/. wrangler.jsonc serves 404.html as the 404 body.
python3 - <<'PY'
import pathlib, struct
body = """<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Not found · Fondue</title>
</head>
<body>
<p>That page is not on this site.</p>
<p><a href="/">Back to Fondue</a></p>
</body>
</html>
"""
pathlib.Path("dist/404.html").write_text(body, encoding="utf-8")
w = h = 16
pixels = bytearray()
for y in range(h):
    for x in range(w):
        edge = x in (0, w - 1) or y in (0, h - 1)
        pixels += bytes((0xF8, 0xFB, 0xFB, 0xFF) if edge else (0x1B, 0x41, 0xC8, 0xFF))
mask = bytes(h * ((w + 31) // 32) * 4)
dib = struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, len(pixels) + len(mask), 0, 0, 0, 0)
image = dib + bytes(pixels) + mask
entry = struct.pack("<BBBBHHII", w, h, 0, 0, 1, 32, len(image), 22)
pathlib.Path("dist/favicon.ico").write_bytes(struct.pack("<HHH", 0, 1, 1) + entry + image)
print("dist/404.html and dist/favicon.ico")
PY

# Browser falsifiers for the site criteria (FONDUE-SITE-5 to SITE-11, plus ENG-8's smoke half): Playwright at 390 and 1440 px against the page just built.
# web/acceptance.mjs is not in release/release.manifest, so the public build has no such file and skips this. Without Playwright the step is skipped loudly.
# Exit 1 is a refutation and fails the build. Exit 2 (indeterminate or auxiliary) is reported and does not count as a pass.
if [ -f web/acceptance.mjs ]; then
  if node -e 'try { require.resolve("playwright") } catch (e) { require.resolve("playwright-core") }' 2>/dev/null; then
    rc=0; node web/acceptance.mjs || rc=$?
    if [ "$rc" -eq 1 ]; then echo "acceptance: a falsifier refuted the page" >&2; exit 1; fi
    if [ "$rc" -ne 0 ]; then echo "acceptance: indeterminate or auxiliary result (exit $rc), NOT a pass" >&2; fi
  else
    echo "acceptance: SKIPPED, Playwright is not installed (npm i playwright-core && npx playwright install chromium)" >&2
  fi
fi
