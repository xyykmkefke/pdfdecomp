# Manual verification checklist

CI covers Linux, Windows, and macOS standard runners, but a few environment-specific
checks still need a clean machine or real hardware.

## Clean Windows VM / Windows Sandbox

1. Confirm WebView2 is absent (or use a clean Windows image without it). CI job `windows-no-webview2` automates this on a GitHub Windows runner by invoking the runtime's `SilentUninstall` command, running `tests/installer_smoke.py`, and checking the installer bootstraps WebView2 back; a truly clean local VM remains the manual fallback.
2. Run `release/PdfDecomp_0.1.6_x64-setup.exe /S` and verify the WebView2 bootstrap or
   installer behavior, install directory `%LOCALAPPDATA%\PdfDecomp`, shortcuts, and
   `pdfdecomp://` protocol registration.
3. Launch via `pdfdecomp://open` and confirm the window opens and renders.
4. Run `uninstall.exe /S`; verify directory, shortcuts, protocol, and uninstall registry
   entry are removed.
5. If a development `pdfdecomp://` handler existed, restore it afterwards.

`tests/installer_smoke.py` automates steps 2–4 on a machine with an existing WebView2
runtime and a clean install state.

## Real GPU / browser

1. Open `http://127.0.0.1:4173/?src=/sample.pdf` in a GPU-enabled Edge/Chrome with
   `--enable-unsafe-webgpu`; confirm `window.__pdfdecomp.renderer.getBackend()` is
   `webgpu` (or graceful `canvas2d` fallback).
2. Load the Edge extension from `packages/shell-edge-ext`, open a `.pdf`, and verify
   redirect to `viewer.html`.
3. Run `python tests/run_browser_e2e.py` on the target OS and confirm editor/single/
   ONNX/OCR CJK/OCR scan (including the generated Chinese scanned PDF)/bridge suites pass.
4. Run `python tests/run_extension_e2e.py` and confirm the extension redirect,
   viewer render, options DNR toggle, and bridge config checks pass. On Chrome 137+
   branded builds use Chrome for Testing/Chromium because `--load-extension` is ignored.

## LineageFS / real projects

1. Verify `tests/test_lineagefs_bridge.py` against a running LineageFS daemon; `tests/test_lineagefs_mock.py` covers the same discovery/read/write protocol with a self-contained mock daemon when no real daemon is installed.
2. For write tests, use an isolated temporary daemon/root (as done in the fifth round);
   do not point `--write` at a user's project.
3. Confirm desktop `save_pdf` writes to Downloads with sanitized names.

## Optional ONNX model

1. Run `python scripts/fetch_doclayout_model.py --sha256 fece9af02f618b603ff7921ccec6861d13e7e1f9830e091dfb7e8ad9311e5b21`.
2. Rebuild web assets (`node build.mjs --skip-wasm`) and confirm the layout overlay uses
   the ONNX model (`layoutStatus.used=true`); remove the model to verify heuristic fallback.
3. Without a `layoutModel` query parameter, click 模型 (or 版面) and enter the model URL in
   the prompt; confirm the URL is stored in `localStorage` and reused after a reload.
4. Built-in source check: open `/?src=/sample.pdf&layoutModel=builtin` in a browser with
   network access. Both ModelScope and Hugging Face were verified on 2026-12-30 to return
   HTTP 200 with CORS `*`, download with progress, verify SHA-256, cache in
   `pdfdecomp-layout-model-v1`, and produce 23 detections. To force the Hugging Face
   fallback, pass the Hugging Face URL as `layoutModel` (it is tried first, then ModelScope).
   A missing model URL should show `ONNX 回退` with the HTTP/network reason in the status
   tooltip and keep heuristic layout. Reloading a local model URL should show
   `ONNX 模型缓存命中` in the status progress events; a malformed `.onnx` should also fall
   back with the ORT parse error in the tooltip.

## CJK OCR and missing-glyph hint

1. Run `python tests/test_ocr_cjk.py`; all eight Simplified Chinese cases (common,
   mixed digits, punctuation, extra-tier characters, 4-line page, and three degraded
   variants) should report accuracy 1.0 and the expected glyph box counts. Run
   `python tests/bench_ocr_cjk.py` for the 10-line timing baseline (36/48/60px exact).
   Run `python tests/test_ocr_layer.py` to verify searchable text extraction, qpdf
   validity, repeat replacement, offset/rotated image placement geometry, and
   pixel-identical rendering.
2. In the web viewport, open `scan_01.pdf` or the generated Chinese scan, click `OCR 扫描页`,
   and confirm the toast reports `已写入可搜索文本层`, line boxes show confidence percentages
   in the repair prompt, and low-confidence lines are amber with a toast count. Click a line
   box, replace the text, and confirm the scanned page is repaired and the text layer updated.
   Repair a second line and export the PDF; confirm `qpdf --check` passes and extracted text
   contains the repaired lines. Press `Ctrl+F`, search a repaired line, and confirm the toast
   reports the match count and current index/page, the matched text is highlighted on the
   page, and `Enter`/`Shift+Enter` cycle matches; click `复制文本` and `导出文本` and confirm toasts.
   Open a multi-page scanned PDF and confirm `OCR 全部扫描页` processes every scanned page.
   Run `python tests/test_ocr_layer.py` to verify third-party invisible text layers are
   replaced rather than duplicated.
3. Double-click a paragraph, append an emoji such as `😀`, and press `Ctrl+Enter`. The commit
   should fail, the editor should stay open with a red `缺少字形：😀 …` badge, and `Esc`
   should cancel without adding a patch.

## Windows code signing (optional)

1. Provide `WINDOWS_CERTIFICATE_BASE64` + `WINDOWS_CERTIFICATE_PASSWORD` (PFX) or
   `WINDOWS_CERTIFICATE_THUMBPRINT` as GitHub secrets; the Release workflow calls
   `scripts/sign_windows.ps1`, refreshes `SHA256SUMS.txt`, and verifies the signature.
2. Locally test the script without a real certificate by creating a temporary
   self-signed code-signing certificate, signing a copy of the installer with
   `-SkipVerify`, and checking `Get-AuthenticodeSignature` reports the signer. Without
   a trusted certificate the published installer remains unsigned and is documented as
   such; real Authenticode trust requires a certificate from a trusted CA.

## Large document and realistic scan gates

1. Run `python tests/test_large_document.py` (120 pages; parse/edit/text extraction latency and peak RSS gates).
2. Run `python tests/test_ocr_real_scan.py` (skew, sensor noise, lower DPI, skewed searchable layer).

## Release verification

1. Confirm `release/SHA256SUMS.txt` matches downloaded release assets.
2. Run `python tests/release_smoke.py` and `python tests/installer_smoke.py` (Windows).
3. Run `python tests/verify_release_assets.py --tag v0.1.6` to re-download and verify the
   published GitHub Release assets against `SHA256SUMS.txt`.
4. If a macOS CI job is cancelled while queued, run `python scripts/rerun_ci.py` (or
   `gh run rerun <id> --failed`); `ci-retry.yml` also retries cancelled-only push runs
   automatically up to 3 attempts.
