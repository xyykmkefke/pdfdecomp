# Optional DocLayout-YOLO ONNX model

PdfDecomp ships a heuristic layout parser and an optional DocLayout-YOLO
adapter. The adapter is model-agnostic: it preprocesses a rendered page to a
letterboxed `1×3×1024×1024` RGB tensor, runs the ONNX model with
`onnxruntime-web`, decodes the YOLO output (`[1, 15, N]` or `[1, N, 15]`),
applies per-class NMS, maps boxes back to PDF user space, and refines the
heuristic regions. If no model or runtime is available, the heuristic layout is
used unchanged.

## Using a model

1. Export DocLayout-YOLO (DocSynth300K, 11 classes) to ONNX with input
   `images: float32[1, 3, 1024, 1024]` and output `[1, 15, N]` or `[1, N, 15]`.
2. Serve the model next to the viewer (or any CORS-enabled URL).
3. Open the viewer with:

   ```
   http://127.0.0.1:4173/?src=sample.pdf&layoutModel=./models/doclayout-yolo.onnx
   ```

   Optional `ortUrl` overrides the `onnxruntime-web` script URL (defaults to
   the jsDelivr CDN). You can also set `window.__PDFDECOMP_LAYOUT_MODEL__`
   before the app starts.

4. From the console or automation:

   ```js
   await window.__pdfdecomp.detectLayout(0);
   window.__pdfdecomp.state().layoutDetections;
   ```

The model weights are intentionally not committed to the repository. The
fallback path is always available and is covered by the browser E2E test.

## Class order

`title`, `plain text`, `abandon`, `figure`, `figure_caption`, `table`,
`table_caption`, `table_footnote`, `isolate_formula`, `formula`,
`formula_caption`.
