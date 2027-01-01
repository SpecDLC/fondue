# Vendored barcode reader

The reader-only build of [zxing-wasm](https://github.com/Sec-ant/zxing-wasm) 3.1.9 (MIT,
see LICENSE), which compiles [zxing-cpp](https://github.com/zxing-cpp/zxing-cpp) (Apache-2.0)
to WebAssembly. Copied unchanged from the npm package: `dist/iife/reader/index.js` as
`reader.js`, and `dist/reader/zxing_reader.wasm`. Served from this host; nothing is
fetched from a CDN.

    sha256  456a27a109cfc6019695f19de634e8aac9e92b0b984757036de467a3c4f31057  reader.js
    sha256  98354cd653ca45dd875673c34ab4b0e995672f3eda758d6ab79a1ed8b77811f1  zxing_reader.wasm
