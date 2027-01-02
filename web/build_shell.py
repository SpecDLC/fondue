"""Turn the built page into the installable app.

usage: build_shell.py <built page> <out dir>

Adds the install marks to the page and writes it as index.html, with the web app
manifest, the service worker and the barcode reader. The built page itself is
rewritten too, so a deploy that copies it over index.html changes nothing.
The app lives at the root of its host (start_url and scope "./").
Colours come from web/styles/tokens.css; the icon is a barcode on a tile.
Needs only the standard library.
"""

import base64
import hashlib
import json
import pathlib
import re
import struct
import sys
import zlib

WEB = pathlib.Path(__file__).resolve().parent


def tokens():
    """(light, dark) values of the design tokens the app uses: the first (default) theme in tokens.css."""
    css = (WEB / "styles" / "tokens.css").read_text(encoding="utf-8")
    light, dark = {}, {}
    for name in ("bg", "attend"):
        found = re.search(rf"--{name}:\s*light-dark\(\s*(#[0-9A-Fa-f]{{3,6}})\s*,\s*(#[0-9A-Fa-f]{{3,6}})\s*\)", css)
        if not found:
            raise SystemExit(f"tokens.css: --{name} is not a light-dark() pair of hex colours")
        light[name], dark[name] = (c if len(c) == 7 else "#" + "".join(x * 2 for x in c[1:]) for c in found.groups())
    return light, dark


def rgb(colour):
    return bytes.fromhex(colour[1:])


def png(size, pixels):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    rows = b"".join(b"\0" + bytes(pixels[y * size * 3:(y + 1) * size * 3]) for y in range(size))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def icon(size, maskable, paper, tile):
    """A maskable icon is tile to the edges, with the bars inside the central safe circle."""
    pixels = bytearray(rgb(tile if maskable else paper) * (size * size))

    def box(x0, y0, x1, y1, colour):
        left, right = round(x0 * size), round(x1 * size)
        for y in range(round(y0 * size), round(y1 * size)):
            pixels[(y * size + left) * 3:(y * size + right) * 3] = rgb(colour) * (right - left)

    if not maskable:
        box(1 / 16, 1 / 16, 15 / 16, 15 / 16, tile)
    widths = (2, 1, 1, 1, 3, 1, 1, 2, 1, 1, 2)  # bar, space, bar, ... ; 16 modules
    half_w, half_h = (0.26, 0.19) if maskable else (0.30, 0.22)
    x, unit = 0.5 - half_w, 2 * half_w / sum(widths)
    for i, width in enumerate(widths):
        if i % 2 == 0:
            box(x, 0.5 - half_h, x + width * unit, 0.5 + half_h, paper)
        x += width * unit
    return png(size, pixels)


def data_uri(png_bytes):
    return "data:image/png;base64," + base64.b64encode(png_bytes).decode()


def manifest(light, dark):
    # Inline, so installing needs no icon request: behind a sign-in wall Android fetches
    # icons without the session and gets the login page instead.
    icons = [{"src": data_uri(icon(size, maskable, light["bg"], light["attend"])), "sizes": f"{size}x{size}", "type": "image/png",
              "purpose": "maskable" if maskable else "any"} for maskable in (False, True) for size in (192, 512)]
    return {
        "name": "Fondue", "short_name": "Fondue", "lang": "en",
        "description": "Recipes, the grocery list and the trip to the store.",
        "id": "./", "start_url": "./", "scope": "./",
        "display": "standalone", "orientation": "any",
        "background_color": light["bg"], "theme_color": light["bg"],
        "categories": ["food", "shopping"], "icons": icons,
        "shortcuts": [{"name": "Trip at the store", "short_name": "Trip", "url": "./#trip"}],
    }


def build(page_path, out):
    out = pathlib.Path(out)
    out.mkdir(parents=True, exist_ok=True)
    light, dark = tokens()
    page = pathlib.Path(page_path).read_text(encoding="utf-8")
    marks = "\n".join([
        '<meta name="fondue-app" content="shell">',
        '<link rel="manifest" href="manifest.webmanifest">',
        f'<meta name="theme-color" content="{light["bg"]}" media="(prefers-color-scheme: light)">',
        f'<meta name="theme-color" content="{dark["bg"]}" media="(prefers-color-scheme: dark)">',
        f'<link rel="icon" href="{data_uri(icon(192, False, light["bg"], light["attend"]))}">',
        f'<link rel="apple-touch-icon" href="{data_uri(icon(180, True, light["bg"], light["attend"]))}">',
    ])
    charset = '<meta charset="utf-8">'
    assert page.count(charset) == 1, "the page needs one charset mark"
    page = page.replace(charset, charset + "\n" + marks)
    shell = {
        "./": page.encode("utf-8"),
        "manifest.webmanifest": (json.dumps(manifest(light, dark), indent=2) + "\n").encode(),
        "zxing-reader.js": (WEB / "vendor/zxing-wasm/reader.js").read_bytes(),
        "zxing_reader.wasm": (WEB / "vendor/zxing-wasm/zxing_reader.wasm").read_bytes(),
    }
    shell["zxing-reader.wasm"] = shell.pop("zxing_reader.wasm")
    for name, data in shell.items():
        (out / ("index.html" if name == "./" else name)).write_bytes(data)
    pathlib.Path(page_path).write_bytes(shell["./"])
    # The version changes with any file the worker keeps, which is what makes phones take the update.
    worker = (WEB / "app" / "sw.js").read_text(encoding="utf-8")
    digest = hashlib.sha256(worker.encode() + (WEB / "_headers").read_bytes())
    for name in sorted(shell):
        digest.update(name.encode() + shell[name])
    worker = worker.replace("__VERSION__", digest.hexdigest()[:12]).replace("__SHELL__", json.dumps(sorted(shell)))
    (out / "sw.js").write_text(worker, encoding="utf-8")


if __name__ == "__main__":
    build(sys.argv[1], sys.argv[2])
    print(f"{sys.argv[2]}/index.html (installable app)")
