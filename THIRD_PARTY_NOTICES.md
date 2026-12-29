# Third-party notices

PdfDecomp is MIT-licensed. It depends on the following open-source projects;
see each project's repository for full license texts and notices.

## Rust crates

| Crate | License | Use |
| --- | --- | --- |
| `hayro` / `hayro-syntax` / `hayro-interpret` / `hayro-font` / `hayro-cmap` | Apache-2.0 / MIT | Pure-Rust PDF rasterization and embedded standard fonts/CMaps |
| `wgpu` / `wgpu-core` / `wgpu-hal` / `wgpu-types` | MIT / Apache-2.0 | Native headless GPU compositor |
| `parley` / `parley_engine` / `fontique` / `harfrust` / `skrifa` | Apache-2.0 / MIT | Text shaping, line breaking and font metrics |
| `allsorts` (vendored fork) | MIT | Font subsetting and glyph outline handling |
| `lopdf` | MIT | PDF object parsing and incremental write-back |
| `image` | MIT / Apache-2.0 | PNG/JPEG decoding and encoding |
| `vello_cpu` / `vello_common` / `peniko` / `kurbo` | Apache-2.0 / MIT | Vector rasterization used by hayro |
| `cassowary` | BSD-3-Clause | Vertical layout constraint solver |
| `rstar` | MIT / Apache-2.0 | R-tree spatial index |
| `serde` / `serde_json` | MIT / Apache-2.0 | Serialization |
| `wasm-bindgen` / `js-sys` | MIT / Apache-2.0 | WASM bindings |
| `clap` | MIT / Apache-2.0 | CLI argument parsing |
| `sha2` / `flate2` / `regex` / `bytemuck` | MIT / Apache-2.0 | Hashing, compression, parsing, POD casts |

## JavaScript / model assets

| Project | License | Use |
| --- | --- | --- |
| `onnxruntime-web` (loaded at runtime from CDN when ONNX layout is enabled) | MIT | DocLayout-YOLO inference in the browser |
| DocLayout-YOLO / DocStructBench ONNX export | Apache-2.0 | Optional layout detection model (weights not committed) |
| `vite` / `typescript` / `@webgpu/types` | MIT / Apache-2.0 | Build tooling |

## Fonts

- `assets/fallback-sans.ttf` and `assets/fallback-serif.ttf` are compact subsets
  generated for PdfDecomp's fallback font chain; see `scripts/build_fallback_font.py`.
- Hayro's embedded standard-font substitutes are distributed under their
  upstream permissive licenses (see `hayro-font` assets).
