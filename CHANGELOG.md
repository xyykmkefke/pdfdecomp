# Changelog

## v0.1.7 — 2026-12-31

### Highlights
- Encrypted PDF support for standard empty-user-password encrypted files: qpdf-generated RC4-128 and AES-256 encrypted PDFs are auto-decrypted on open, can be edited with incremental write-back, and are saved as unencrypted PDFs (encryption/permission restrictions are not preserved). Summary exposes `was_encrypted` and the web viewport shows a decryption notice.
- Password-protected PDFs and MuPDF-style direct `/Encrypt<<…>>` trailer dictionaries now fail with a clear encrypted-document error instead of silently opening a blank 0-page document; the web viewport maps the error to a localized toast.
- Includes the post-v0.1.6 fixes from `145a021` and `6fcea0c`: stale preview no longer overwrites the missing-glyph warning badge, and browser E2E uses an in-process preview server plus dynamic CDP port for stable Windows/macOS runs.
- Known limitations now explicitly document encrypted-PDF scope, text-block-only editing (no image/vector/table/page/form/annotation editing), fallback font coverage, unbundled ONNX model, and the real-PDF corpus.

### Tests
- Added `tests/test_encrypted_pdf.py` (15 checks: AES-256/RC4-128 empty-user-password open, edit, unencrypted output, password rejection, direct-dictionary rejection) wired into `tests/verify.sh` and all three core CI jobs.
- Local verify 301.1s pass (core 37/37, GPU 7/7, regression 31/31 at 50-page parse 132.7ms/edit 2.7ms, real PDF 10/10, OCR all pass, real-scan 5/5, large-document 3/3 at 120-page parse 126.7ms/edit 2.5ms/text 472.7ms/RSS 165.4MB, encrypted PDF 15/15, tooling, mock LineageFS 3/3, release smoke 16/16, reproducible build); local 0.1.7 installer smoke 22/22; browser E2E 18/4/12/4/22/4 pass (including encrypted PDF decryption toast).

## v0.1.6 — 2026-12-31

### Highlights
- Includes rotation-aware text-line extraction and `extract-text --lines` from main after v0.1.5, plus the macOS-stable OCR geometry tests.
- Added a 120-page large-document performance/memory gate, realistic scan OCR variants (skew/noise/lower DPI), mock LineageFS daemon protocol coverage, and fallback-font coverage checks for the full OCR charset.
- Prepared environment-limit solutions: optional Authenticode signing script/workflow, CI job that removes WebView2 and verifies installer bootstrap, and Windows/macOS browser E2E matrix; accepted upstream unmaintained advisories documented in `.cargo/audit.toml`.
- Local verify 256.4s pass (core 37/37, GPU 7/7, regression 31/31, OCR scan 100%, real-scan variants 5/5, large-document 3/3, mock LineageFS 3/3, release smoke 16/16, reproducible build); local 0.1.6 installer smoke 22/22.

## Twentieth-round polish — 2026-12-31

### Large-document gates, scan variants, dependency/font coverage, and environment workarounds
- Added `tests/test_large_document.py` (120 pages: parse/edit/text extraction latency and peak RSS gates) wired into `verify.sh` and all three core CI jobs.
- Added `tests/test_ocr_real_scan.py` (0.8°/1.5° skew, sensor noise sigma 8, 0.75 downscale, skewed searchable text layer; 5/5) wired into `verify.sh` and CI.
- Added `tests/test_lineagefs_mock.py` (self-contained mock LineageFS daemon: discovery, read, write; 3/3); real daemon remains a manual check.
- `scripts/build_fallback_font.py` now explicitly includes `assets/ocr-cjk.txt` and `assets/ocr-cjk-extra.txt`; core test `fallback_fonts_cover_ocr_charsets` verifies all OCR characters in both fallback fonts.
- Added `.cargo/audit.toml` ignoring the two upstream unmaintained advisories with no fixed release (`paste`, `ttf-parser`); documented in `SECURITY.md`/README. `cargo audit --no-fetch` reports 0 vulnerabilities/warnings.
- Added `scripts/sign_windows.ps1` and optional Release workflow signing + SHA256SUMS refresh; local self-signed smoke verified signature creation and cleanup. Without a trusted certificate releases remain unsigned.
- Stabilized the existing 50-page parse gate to `<400ms` (local load variance observed 230–252ms; edit gate stays `<15ms`); large-document 120-page gate covers 120 pages at parse 222.6ms/edit 3.8ms, peak RSS 165.3MB, full text extraction 889.1ms.
- Added CI jobs `windows-no-webview2` (uninstall WebView2 on GitHub Windows runner, run installer smoke, verify bootstrapper restores runtime) and `browser-e2e-cross-os` (Windows/macOS browser E2E), both workflow_dispatch/schedule only.

## v0.1.5 — 2026-12-31

### Highlights
- In-app search now navigates every match (`Enter`/`Shift+Enter`), highlights all matches and the active match on the canvas, and centers the active match; backed by core `extract_page_text_lines` (UTF-16 offsets + glyph boxes) and WASM `get_page_text_lines`.
- OCR text layers now follow the actual image XObject placement transform (offset, scaled, and rotated images) instead of assuming a full-page MediaBox image; rendering remains pixel-identical.
- `tests/test_ocr_layer.py` 13/13, `e2e-ocr-scan.mjs` 22/22; local verify 402.8s pass; local 0.1.5 installer smoke 22/22.

## Nineteenth-round polish — 2026-12-31

### Search highlighting/navigation and OCR text-layer geometry
- Core `parser::extract_page_text_lines` returns reading-order lines with glyph spans (`start`/`end` UTF-16 offsets + PDF bboxes), grouping glyphs by baseline rotation so rotated text extracts as a single line; `extract_page_text` is refactored on top of it; CLI `extract-text --lines` and WASM `get_page_text_lines(page_index)` expose the spans.
- Web viewport search finds every match with a page rect, highlights all matches and the active match in both WebGPU and Canvas2D renderers, centers the active match, supports `Enter`/`Shift+Enter` next/previous navigation, and exposes `window.__pdfdecomp.searchState()`; search highlights refresh after document edits.
- `ImageRegion` records the `Do` operator's image-to-user-space transform; `add_ocr_text_layer` maps OCR line boxes through that transform (handling offset, scaled, and rotated images) with the MediaBox fallback, and writes rotated text matrices when needed.
- `tests/test_ocr_layer.py` adds offset-image and rotated-image geometry checks (13/13 total); `e2e-ocr-scan.mjs` adds multi-match search, `Enter`/`Shift+Enter` navigation, highlight counts, and miss-clearing checks (22/22 total).

## v0.1.4 — 2026-12-31

### Highlights
- In-app text search/copy/export for born-digital and OCR-layer text: `Ctrl+F` search with cross-page match count and jump, copy current page text, export full TXT; backed by core `extract_page_text`, CLI `extract-text`, and WASM `get_page_text`.
- Third-party invisible OCR layers (`Tr 3`) are stripped before appending PdfDecomp's own layer, so existing OCRmyPDF-style layers are replaced rather than duplicated; rendering stays pixel-identical.
- `tests/test_ocr_layer.py` 11/11, `e2e-ocr-scan.mjs` 19/19; local verify 272.7s pass.

## Eighteenth-round polish — 2026-12-31

### In-app text search, copy/export, and third-party OCR layer replacement
- Core `parser::extract_page_text` extracts reading-order text including invisible (`3 Tr`) OCR layers; CLI `extract-text <pdf> [--page N]`, WASM `get_page_text(page_index)`.
- Web viewport adds `搜索文本` input + `查找` (`Ctrl+F`), `复制文本` (current page) and `导出文本` (TXT download); toasts report match count/first page, copied chars, exported chars.
- `add_ocr_text_layer` now strips existing third-party invisible text operators (`Tj`/`TJ`/`'`/`"` under `Tr 3`, preserving `T*`/`Tw`/`Tc` semantics) before appending its own layer, so OCRmyPDF-style layers are replaced instead of duplicated; rendering stays pixel-identical.
- `tests/test_ocr_layer.py` extended to 11/11 (CLI extraction + third-party invisible layer replacement + qpdf/pixel checks); `e2e-ocr-scan.mjs` extended to 19/19 (in-app text extraction, search hit/miss, copy, export).

## v0.1.3 — 2026-12-31

### Highlights
- Searchable OCR text layer for scanned PDFs: invisible `3 Tr` text stream appended via incremental update with fallback font subset + ToUnicode CMap, `Tz` fitting, idempotent replacement, and pixel-identical rendering; CLI `ocr-layer`, WASM `add_ocr_text_layer`, automatic web OCR layer write/update.
- Batch OCR (`OCR 全部扫描页`) for multi-page scanned PDFs; low-confidence amber boxes/toast/repair-prompt percentages; Chinese scanned PDF two-line repair exported and verified with qpdf.
- 36px Chinese OCR benchmark now exact across 36/48/60px (conservative low-confidence context fix for `雨`→`第` before numerals/page units); core tests 36, `test_ocr_layer.py` 8/8, browser `e2e-ocr-scan.mjs` 14/14.
- CI: nightly schedule runs real-PDF, browser E2E, and Windows installer smoke; `ci-retry.yml` handles cancelled-only push runs.

## Seventeenth-round polish — 2026-12-31

### Searchable OCR text layer and batch OCR
- Added `patcher::ocr_layer`: appends an invisible (`3 Tr`) text layer to scanned pages via an incremental update, with a subset fallback font + ToUnicode CMap, horizontal `Tz` fitting, and replacement of previous PdfDecomp OCR layer streams so repeated OCR/repair does not duplicate text.
- `pdfdecomp ocr-layer <pdf> <page> --out <out.pdf>` OCRs a scanned page and writes a searchable PDF; WASM exposes `add_ocr_text_layer(page_index, boxes_json, width, height)`.
- Web viewport automatically writes/updates the searchable text layer when running `OCR 扫描页`, and adds `OCR 全部扫描页` for batch OCR across scanned pages; toasts report text-layer writes and low-confidence lines.
- Added `tests/test_ocr_layer.py` (8 checks: English/Chinese extraction, qpdf validity, repeat replacement, pixel-identical rendering) wired into `verify.sh` and all three core CI jobs; `e2e-ocr-scan.mjs` extended to 14/14 (text-layer assertions, Chinese two-line repair exported and qpdf-checked, 2-page batch OCR, blurred low-confidence scan).
- CI: added nightly schedule (`18:00 UTC`) so `real-pdfs`, `browser-e2e` (with qpdf), and `windows-installer` run on schedule in addition to `workflow_dispatch`.
- 36px Chinese benchmark is now exact across 36/48/60px: added a conservative low-confidence context correction for `雨`→`第` before numerals/page units, with a core unit test (core tests now 36).

## Sixteenth-round polish — 2026-12-31

### OCR confidence and Chinese scanned-page E2E
- OCR glyph boxes now carry a `confidence` score (0–1) from the template matcher through the native CLI and WASM JSON; line boxes average glyph confidence.
- Web viewport displays low-confidence lines (`< 0.72`) with amber boxes, reports the count in the OCR toast, and shows `置信度 XX%` in the repair prompt.
- `tests/e2e-ocr-cjk.mjs` asserts glyph confidence (min > 0.5, mean > 0.8; 4/4); `tests/e2e-ocr-scan.mjs` checks confidence in the line layer and repair prompt and now also runs a generated Chinese scanned PDF end-to-end (open PDF, OCR 3 lines with confidence, click line box, replace with Chinese text, repair; 9/9).
- `tests/run_browser_e2e.py` generates the Chinese scan PDF with Pillow and forces UTF-8 stdout/stderr so emoji output does not crash on GBK consoles.

## v0.1.2 — 2026-12-31

### Highlights
- Simplified Chinese OCR: top-2000 primary + 1500 extra CJK templates, lazy secondary matching, page-level Latin/CJK template cache, precomputed template norms, projection-span DP glyph grouping, CJK punctuation normalization; 8/8 Chinese OCR cases at 100%.
- Browser E2E coverage: new OCR CJK (WASM `ocr_png`) and scanned-page OCR line-box repair suites; ONNX E2E now covers progress, source label, cache hit, malformed model, and 404 fallback.
- ONNX source label in status pill/tooltip/toast; malformed model and cache-hit behavior verified.
- CI: cancelled-only push runs auto-retry up to 3 attempts via `ci-retry.yml`; `scripts/rerun_ci.py` manual helper; tooling tests wired into all core CI jobs.
- Core OCR unit tests (blank image, CJK punctuation normalization, rendered CJK text); 35 core tests total.

## Fifteenth-round polish — 2026-12-31

### OCR performance, coverage, and robustness
- Added a page-level OCR template cache (`OcrTemplateCache`) shared across lines by `recognize_page_ascii`; Latin and CJK templates are reused for matching line sizes, and template inverse norms are precomputed to avoid per-match normalization work.
- Split the CJK charset into a 2000-character primary set plus a 1500-character extra set (`assets/ocr-cjk.txt` + `assets/ocr-cjk-extra.txt`, regenerated by `scripts/build_ocr_charset.py`); low-confidence square glyphs retry against the extra tier lazily.
- Expanded `tests/test_ocr_cjk.py` to seven cases: common text, mixed digits, punctuated sentence, extra-tier characters (朦胧尴尬), 4-line page, and low-contrast/blur/JPEG-50 degradation; all 100%. Added `tests/bench_ocr_cjk.py` (10-line page: 48px ~1.2s, 60px ~1.4s exact; 36px one low-resolution 第→雨 confusion).

### Browser OCR and ONNX E2E
- Added `tests/e2e-ocr-cjk.mjs` (WASM `ocr_png` recognizes a Chinese sentence, 18 boxes, 3/3) and `tests/e2e-ocr-scan.mjs` (`scan_01.pdf` OCR 9 lines/343 glyphs, click a line box, edit prompt, repair, 5/5); both wired into `tests/run_browser_e2e.py`.
- ONNX layout now exposes `layoutStatus.source` and shows the source label in the status pill, tooltip, and success toast; `e2e-onnx.mjs` now covers progress, final status, source label, Cache Storage hit on reload, malformed ONNX fallback, and 404 fallback (12/12).
- Added `renderer.getOcrLayer()` / `getOcrBoxScreenRect()` and `window.__pdfdecomp.ocrLayer()` / `ocrBoxRect()` for OCR E2E and debugging.

### Tooling and CI
- Added `tests/test_tooling.py` (charset determinism/asset match, rerun helper help, `verify.sh` and E2E JS syntax), wired into `tests/verify.sh` and Linux/Windows/macOS CI.
- Added `.github/workflows/ci-retry.yml`: cancelled-only push CI runs are retried automatically up to 3 attempts; `scripts/rerun_ci.py` remains the manual fallback. `browser-e2e` installs Pillow for the OCR CJK PNG fixture.
- Added OCR unit tests (blank image, CJK punctuation normalization, rendered CJK text); core unit tests now 35.

## Fourteenth-round polish — 2026-12-30

### Simplified Chinese OCR
- Added `assets/ocr-cjk.txt` (top 2000 frequent Chinese characters from jieba's dictionary + Chinese punctuation; regenerated by `scripts/build_ocr_charset.py`).
- `ocr.rs` lazily builds 32×40 CJK templates only when a glyph scores below the Latin acceptance threshold, and uses projection-span DP grouping to merge Chinese radical components (e.g. 别/测/描) into one glyph; CJK punctuation is normalized when adjacent to ideographs.
- Added `tests/test_ocr_cjk.py` with common-character, mixed Chinese/digits, and punctuated sentence cases (3/3 at 100%), wired into `tests/verify.sh` and Linux/Windows/macOS CI; scan_01–05 remain 100%, degraded/Latin-1 multilingual gates unchanged.

### ONNX builtin sources and browser E2E
- Verified both built-in ONNX sources end-to-end in headless Edge: ModelScope (23 detections, ~35 s, cache key = ModelScope URL) and Hugging Face (23 detections, ~83 s, cache key = HF URL), both returning HTTP 200 with `Access-Control-Allow-Origin: *`.
- Extended `tests/e2e-onnx.mjs` to assert download progress events, final status pill, and 404 failure fallback (`ONNX 回退` + reason tooltip); suite now 9/9.

### Missing-glyph hint and CI closure
- Missing fallback glyphs now show a persistent editor badge + toast (`缺少字形：… · 回退字体不支持，请改用其他字符`) while keeping the editor open; `e2e-browser.mjs` covers it and is now 17/17.
- Confirmed the macOS CI rerun passed (`macos-core` success on run 52746745025); added `scripts/rerun_ci.py` to rerun failed/cancelled jobs with one command.
- Verified the idempotent release upload branch (`gh release view` → `gh release upload --clobber`) by re-uploading the published `SHA256SUMS.txt` unchanged; digest stayed `40b05bdd…1beccc` and `tests/verify_release_assets.py --tag v0.1.1` passed.

## v0.1.1 — 2026-12-30

### ONNX one-click model experience
- Added built-in model sources (`builtin` = ModelScope → HuggingFace fallback) plus custom URL/local path support; toolbar 模型 button sets/clears the URL.
- Model download now streams with progress, verifies the built-in model SHA-256, caches bytes in Cache Storage (`pdfdecomp-layout-model-v1`), reports status-pill progress/fallback reasons, and resets the ORT session on model change.

### OCR multilingual and font coverage
- OCR templates now include Latin-1 accented characters (ASCII preferred unless a non-ASCII match is clearly better) and filter oversized single-box noise lines; scan_01–05 remain 100%.
- Added `tests/test_ocr_degraded.py` (low contrast/blur/JPEG-50) and `tests/test_ocr_multilingual.py` (Café/Straße/façade/naïve/œuvre; Latin-1 sentence 100%, extended words 81–86%), wired into CI and `verify.sh`.
- Fallback fonts now include Latin Extended-A, Greek, and Cyrillic (subset from the source Noto fonts); added `fallback_font_covers_latin_greek_cyrillic` unit test.

### Release and CI hardening
- Bumped app version to 0.1.1; installer filename now derives from the workspace `Cargo.toml` version; release smoke/installer smoke discover the installer dynamically.
- `release.yml` is idempotent (reuses an existing release with `gh release upload --clobber`) and verifies published assets with `tests/verify_release_assets.py`.
- Pinned Chrome for Testing to 159.0.8154.112 in `browser-e2e`; `windows-installer` installs SHA-256-verified binaryen/wasm-opt via `scripts/install_binaryen.ps1`.

## Twelfth-round polish — 2026-12-30

### Extension E2E automation
- Added `tests/run_extension_e2e.py`: serves `tests/fixtures`, launches headless Chromium/Edge with the unpacked extension, derives the extension id from the absolute path (with options-page discovery fallback), runs `tests/e2e-extension.mjs` (7/7), and cleans up processes/profile.
- Wired the extension suite into the `browser-e2e` workflow_dispatch job after the editor/single/ONNX/bridge runner; CI installs Chrome for Testing because Chrome 137+ branded builds ignore `--load-extension`.
- Extension id is derived from the unpacked path (UTF-16LE on Windows, UTF-8 elsewhere), with a CDP options-page title/DOM fallback if the derived id does not match.

### Performance gate and dependency hygiene
- `tests/regression.py` performance gates now use the median of three benchmark runs, reducing timing-noise flakiness while keeping the <250ms parse and <15ms edit thresholds.
- `.github/dependabot.yml` ignores semver-major updates for cargo, npm, and GitHub Actions after closing the initial risky major-bump PRs.
- Added weekly/manual `.github/workflows/audit.yml` running `cargo audit` and `npm audit --audit-level=high`; local runs report 0 vulnerabilities (2 allowed unmaintained warnings: `paste`, `ttf-parser`) and 0 npm vulnerabilities.

### Product polish
- ONNX layout UX: added a 模型 button to set/clear the model URL at any time; clicking 版面 without a configured model also prompts, persists the URL in `localStorage`, and resets the cached ORT session when changed; query/extension settings still take precedence.
- Release hardening: pinned Chrome for Testing to 159.0.8154.112 in `browser-e2e`, installed the SHA-256-verified binaryen/wasm-opt in `windows-installer`, and added `tests/verify_release_assets.py` to re-download and verify published Release assets against `SHA256SUMS.txt` in the release workflow.
- OCR robustness: added `tests/test_ocr_degraded.py` covering low-contrast, Gaussian-blurred, and JPEG-50 scans (accuracy 99.13–99.42%, wired into Linux/Windows/macOS CI and `verify.sh`).

## v1.0.0 — 2026-12-29

### Public release automation and project docs
- Added `LICENSE` (MIT, matching workspace Cargo metadata) and license metadata to `package.json` / Tauri crate.
- Added `.github/workflows/release.yml`: tag-triggered (`v*`) Windows release build (WASM/Web/HTML/NSIS, deterministic `SOURCE_DATE_EPOCH` from tag commit), release smoke + installer smoke, GitHub Release assets (`PdfDecomp_0.1.0_x64-setup.exe`, `paper_01.pdfdecomp.html`, `SHA256SUMS.txt`).
- Added `SECURITY.md`, `CONTRIBUTING.md`, `.github/ISSUE_TEMPLATE/bug_report.md`, `.github/dependabot.yml`, `docs/manual-verification.md`.
- Upgraded workflow actions to current majors (`actions/checkout@v7`, `actions/setup-node@v7`, `actions/setup-python@v7`).

### Eleventh-round full browser E2E coverage
- `tests/run_browser_e2e.py` now launches headless Chromium/Edge on `/?src=/sample.pdf` and runs `e2e-browser.mjs` (15/15: edit, reflow badge, patch commit, semantic portal, zoom/pan, multi-portal, Escape, save PDF) before single (4/4), ONNX (5/5), and bridge (4/4).
- Added `--skip-editor`; updated tests/README and README; browser-e2e workflow_dispatch job now exercises all four suites.

### Tenth-round macOS CI
- Added `macos-core` job on `macos-latest` (public standard runner): qpdf + Python deps, core/GPU unit tests, release CLI/MCP build, 31-fixture regression without perf gates, OCR/ONNX/bridge/multi-edit tests.
- Repository commits now use `xyykmkefke <xyykmkefke@users.noreply.github.com>` identity (repo-local git config set).

### Public repository release
- Audited tracked files and full history for secrets/personal data: no real credentials; test `secret` tokens are local placeholders.
- Rewrote history with `git-filter-repo` + mailmap: removed historical `release/` binaries and normalized author/committer identity to `Deckard <xyykmkefke@users.noreply.github.com>`; `.git` shrank from 127 MB to 13 MB with identical tree hash.
- Recreated `xyykmkefke/pdfdecomp` as a public repository with the cleaned history (`d3571ef`); old commit objects/Actions history are no longer accessible; public standard runners restored CI.

### Ninth-round browser E2E CI and release refresh
- Added `browser-e2e` workflow_dispatch job (fetch ONNX model, full build, `tests/run_browser_e2e.py`) and `tests/test_build_repro.py` (`--help` + deterministic HTML), wired into `tests/verify.sh`.
- Rebuilt final local release artifacts with `SOURCE_DATE_EPOCH=1700000000`: NSIS 11,367,804 B SHA-256 `f2b2f069…c10ea`; single-file HTML 19,225,789 B SHA-256 `3ca5f24d…025a2`; installer smoke 22/22; release smoke 16/16.
- Final `tests/verify.sh`: exit 0 (111.3s); core 31/31, GPU 7/7, 31-fixture regression 31/31 (50-page parse 163.2ms / edit 3.3ms), real PDF 10/10, OCR 5/5, build reproducibility checks all true.
- GitHub Actions remains blocked by account Billing (run `52673880724` failed before runner start with billing annotation).

### Eighth-round corpus, reproducible build, and test coverage
- OCR accuracy gate expanded to scan_01–scan_05 (all 100%, 343 boxes; thresholds 99.5%/99.5%/99.5%/99%/99%).
- `tests/regression.py` supports `--skip-perf` / `PDFDECOMP_SKIP_PERF=1`; Windows CI runs the full 31-fixture regression without timing gates.
- Added `tests/fetch_real_pdfs.py`: pinned URLs + sizes + SHA-256 for the 10 real PDFs; `--check`, `--only`, `--force`; real PDF regression 10/10.
- Added `real-pdfs` workflow_dispatch CI job (fetch + regression); `windows-core` now also runs `regression.py --skip-perf`.
- Single-file HTML bundling supports `SOURCE_DATE_EPOCH` for deterministic `bundledAt`; verified identical SHA-256 across repeated builds.
- `build.mjs --help` documents options and environment (`CARGO_HOME`, `WASM_OPT`, `SOURCE_DATE_EPOCH`).
- Clippy project crates back to 0 warnings (type alias in OCR candidate, test simplifications in ONNX/GPU); fmt baseline recorded (169 diffs, no bulk formatting); npm audit 0 vulnerabilities.
- Added `tests/run_browser_e2e.py`: starts temporary HTTP server + headless Chromium/Edge with disposable profile, runs `e2e-single.mjs` (4/4), `e2e-onnx.mjs` (5/5), `e2e-bridge.mjs` (4/4), then cleans up processes/profile; skips cleanly when no browser is installed.
- Added `browser-e2e` workflow_dispatch CI job (fetch ONNX model, full build, headless browser E2E) and `tests/test_build_repro.py` (help/env + deterministic HTML checks, wired into `tests/verify.sh` when web dist exists).

### Seventh-round Windows CI and installer smoke
- Added `tests/installer_smoke.py`: Windows-only silent install/URI launch/uninstall smoke; backs up and restores any existing `pdfdecomp://` protocol registration, verifies install files, desktop/start-menu shortcuts and targets, protocol/uninstall registry entries, URI-launched process/window title, uninstall cleanup, and protocol restoration (22 checks).
- CI: added `windows-core` job (Windows core unit tests, release CLI build, OCR/ONNX/bridge/multi-edit tests with qpdf) and `windows-installer` workflow_dispatch job (WASM + web + Tauri NSIS build + installer smoke).

### Sixth-round build and cross-platform hardening
- `build.mjs`: resolves `cargo`/`wasm-bindgen` from `PATH` or `CARGO_HOME`/`~/.cargo/bin`, and resolves a working Windows `npm.cmd` (system Node install before PATH shim); subprocesses inherit the resolved tool path.
- Verified full `node build.mjs` (WASM → wasm-bindgen → wasm-opt → Web → shell sync → single-file HTML) and `node build.mjs --skip-wasm --skip-web --installer` (Tauri/NSIS) locally; release smoke 16/16.
- Tests resolve the release CLI as `pdfdecomp.exe` on Windows and `pdfdecomp` elsewhere; CI `core-and-regression` and `wasm-and-web` green on `d2bf24f`.
- README/CHANGELOG updated for cross-platform CLI examples, current build entrypoints, and local release artifact policy.

### Fifth-round repository standardization
- Standardized repository layout modeled on `a-room-of-ones-cipher`: tests moved from `scripts/` to `tests/`, utility generators stay in `scripts/`, both folders documented with README files.
- Added root `build.mjs`, `package.json`, `.editorconfig`; `node build.mjs --skip-wasm` verified (web build, shell sync, HTML bundle, SHA update). Windows `.cmd` invocation fixed.
- Untracked generated `release/` artifacts and ignored `__pycache__/`/`*.pyc`; local release binaries remain on disk.
- README restructured with 目录/立项信息/交付物/自打磨记录/目录 and updated test paths; CI workflow and moved scripts updated.
- LineageFS bridge write verified safely with an isolated temporary daemon/root (`pdfdecomp_bridge_test.pdf`, 57,118 B); user LineageFS data untouched.
- Performance: `reverse_cmap` in `crates/pdfdecomp-core/src/parser/fonts.rs` now builds lazily; core tests 31/31, OCR 100%, 50-page parse 141.0 ms / edit 2.8 ms.
- Full verification after restructuring: `bash tests/verify.sh` passed (exit 0, 143.3 s, release smoke 16/16).

### Third-round hardening and performance
- Performance: removed redundant glyph/line/page/region clones in layout and patcher; `detect_columns`/`group_lines_into_blocks` now move lines instead of cloning; `ParsedFont::fontdue` is parsed lazily; edit path reuses one `ttf_parser::Face` instead of parsing per character and borrows font metadata instead of cloning it.
- Measured 50-page benchmark: parse avg 204.5 ms → 127–184 ms standalone (final 127.3 ms; 135–181 ms in `regression.py`/`verify.sh`), edit avg 11.0 ms → 2.5–3.6 ms; layout phase 176 ms → 59 ms; edit path 21 ms → 3.6 ms.
- Clippy: project crates (`core`, `gpu`, `wasm`, `mcp`) report 0 warnings; only vendored `allsorts` retains 122 warnings. `cargo fmt --check` baseline recorded (167 diffs / 25 files), no bulk formatting.
- E2E scripts: `tests/e2e-onnx.mjs` (5/5, 23 boxes/overlay/PNG), `tests/e2e-single.mjs` (4/4, `file://` + state export), `tests/e2e-extension.mjs` (7/7, redirect/DNR toggle/bridge config), `tests/e2e-bridge.mjs` (4/4, reconnect).
- Regression: `tests/test_ocr_accuracy.py` (scan_01/04/05 100%, 343 boxes; thresholds 99.5%/99%/99%), `tests/verify.sh` updated, CI runs OCR accuracy.
- OCR: heuristic split acceptance for merged `re`/`ro`/`ri` pairs misread as `m`/`h`, plus filtering of huge low-confidence `?` noise boxes; scan_01/04/05 accuracy 99.13%/98.25%/98.25% → 100%/100%/100%.
- Desktop: verified `pdfdecomp://` HKCU registration and URI launch; `save_pdf` helper test passes; LineageFS bridge read-only test passes.

### Core
- Pure Rust/WASM reverse-typesetting kernel: PDF parsing, DocumentIR, R-Tree, semantic links, Parley line breaking, Cassowary constraint reflow, allsorts font subsetting, surgical redaction, incremental update write-back.
- hayro high-fidelity page rasterization (`render_page_png`, CLI `render-page`), page renderer cache, custom fallback font resolver for non-embedded standard fonts and CJK.
- DocLayout-YOLO ONNX adapter: letterbox preprocessing, YOLOv10 `[1,N,6]` and channels-first/last decoding, per-class NMS, region refinement, heuristic fallback.
- Scanned-page OCR/inpainting: Otsu threshold, per-line font size estimation, bilinear deskew, projection slope refinement, adaptive template resolution, merged-glyph splitting, i/I dot-gap heuristic.
- Tokenizer hardening: progress guarantee for unexpected delimiters in arrays/dictionaries, 256-level nesting limit, 1000-round random-byte fuzz test.
- Table detection edge tests (merged cells, borderless/tiny tables), fallback font coverage tests, invalid PDF/scale error tests.

### Web viewport
- WebGPU spatial viewport with Canvas2D fallback; hayro page textures; double-click editing, live reflow preview, Tier 1/2/3 overflow absorption, zero-copy render buffer.
- Semantic Portal: click/drag pull, wheel zoom, drag pan, up to 3 portals, ARIA labels and keyboard close.
- Local WebSocket bridge and LineageFS bridge (`lineagefs-bridge/v1`) with exponential-backoff reconnect, status toast, manual `reconnectBridge()`.
- ONNX layout overlay, status pill, `apply_layout_detections`; extension options for `layoutModel`, `bridgeUrl`, `bridgeUri`, `bridgeToken`.
- Single-file HTML export state (`pdfdecomp-state/v1`) and reset.

### Shells and tools
- Edge MV3 extension: DNR PDF redirect, context menu, options page, icons, viewer sync.
- Tauri v2 desktop shell: `pdfdecomp://` deep-link registration and `getCurrent`/`onOpenUrl` handling; `save_pdf_to_dir` helper with tests; NSIS installer.
- CLI: `inspect`, `extract`, `links`, `render-data`, `replace`, `bench`, `replace-image`, `render-page`, `ocr`, `scan-edit`, `layout-detect`, `bridge`.
- MCP stdio server: `inspect_document_structure`, `fluid_replace_text`, `extract_semantic_links`, `render_page`, `decode_layout_output`.

### Build and release
- `wasm-release` profile (`opt-level = "z"`): WASM 16.21 MB → 14.30 MB (14,302,692 B; gzip 8.02 MB).
- Release artifacts: NSIS installer 10.84 MiB (11,365,287 B, SHA-256 9aadb027…e338d), single-file HTML 18.33 MiB (19,225,081 B, SHA-256 4820375b…f2e5c), `release/SHA256SUMS.txt`, `tests/release_smoke.py`.
- CI: core/GPU tests, 31-fixture regression, bridge/multi-edit/ONNX/OCR tests, optional real PDF regression, wasm32 + web build.
- Scripts: `regression.py`, `real_pdf_regression.py`, `render_compare.py`, `test_bridge.py`, `test_lineagefs_bridge.py`, `test_multi_edit.py`, `test_layout_onnx.py`, `test_ocr_accuracy.py`, `measure_memory.py`, `release_smoke.py`, `fetch_doclayout_model.py`, `e2e-browser.mjs`, `e2e-onnx.mjs`, `e2e-single.mjs`, `e2e-extension.mjs`, `e2e-bridge.mjs`.
