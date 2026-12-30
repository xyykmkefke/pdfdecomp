# Optional DocLayout-YOLO ONNX model

PdfDecomp ships a heuristic layout parser and an optional DocLayout-YOLO
adapter. The adapter is model-agnostic: it preprocesses a rendered page to a
letterboxed `1×3×1024×1024` RGB tensor, runs the ONNX model with
`onnxruntime-web`, decodes the YOLO output (`[1, 15, N]` or `[1, N, 15]`),
applies per-class NMS, maps boxes back to PDF user space, and refines the
heuristic regions. If no model or runtime is available, the heuristic layout is
used unchanged.

## Using a model

1. Fetch the DocStructBench ONNX export (75,324,598 bytes, SHA-256
   `fece9af02f618b603ff7921ccec6861d13e7e1f9830e091dfb7e8ad9311e5b21`):

   ```bash
   python scripts/fetch_doclayout_model.py
   ```

   The script tries the ModelScope mirror first and falls back to Hugging Face.
   The model is ignored by git (`models/*.onnx`).

2. The adapter accepts both YOLOv8/v10 raw output `[1, 15, N]` / `[1, N, 15]`
   and YOLOv10 end-to-end output `[1, N, 6]` (`x0, y0, x1, y1, score, class_id`).
   Input is `images: float32[1, 3, 1024, 1024]`.
3. Serve the model next to the viewer (or any CORS-enabled URL). For the local
   preview, copy it to `packages/web-viewport/dist/models/`.
4. Open the viewer with:

   ```
   http://127.0.0.1:4173/?src=sample.pdf&layoutModel=./models/doclayout_yolo_docstructbench_imgsz1024.onnx
   ```

   Optional `ortUrl` overrides the `onnxruntime-web` script URL (defaults to
   the jsDelivr CDN). You can also set `window.__PDFDECOMP_LAYOUT_MODEL__`
   before the app starts.

5. From the console or automation:

   ```js
   await window.__pdfdecomp.detectLayout(0);
   window.__pdfdecomp.state().layoutDetections;
   window.__pdfdecomp.toggleLayoutOverlay();
   ```

The model weights are intentionally not committed to the repository. The
fallback path is always available and is covered by the browser E2E test.
When detections are found, the viewer draws colored boxes and refines the
session's layout region kinds/reading order through `apply_layout_detections`.

## Built-in sources and cache

`layoutModel=builtin` (also `auto`/`default`) tries the ModelScope mirror first
and falls back to Hugging Face. Both URLs returned HTTP 200 with
`Access-Control-Allow-Origin: *` on 2026-12-30, and both were verified
end-to-end in headless Edge from a localhost page:

- ModelScope: 23 detections in ~35 s; progress `加载运行时 → 模型下载 0–89% → 初始化会话 → 23 区域`.
- Hugging Face: 23 detections in ~83 s; progress `加载运行时 → 模型下载 0–99% → 初始化会话 → 23 区域`.

Built-in downloads verify the SHA-256 above before use, cache bytes in Cache
Storage (`pdfdecomp-layout-model-v1`), and report download progress in the status
pill. Missing/invalid models fall back to heuristic layout with the reason shown
in the status tooltip (`ONNX 回退`); `tests/e2e-onnx.mjs` covers progress,
success, source label, cache hit, malformed-model fallback, and a 404 failure.
The status pill/toast/tooltip show the source label (`ModelScope`/`HuggingFace`
or the local filename). The runtime (`onnxruntime-web`) still loads from the
jsDelivr CDN by default unless `ortUrl` is provided.

## Class order

`title`, `plain text`, `abandon`, `figure`, `figure_caption`, `table`,
`table_caption`, `table_footnote`, `isolate_formula`, `formula`,
`formula_caption`.
