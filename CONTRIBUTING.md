# Contributing

Thanks for improving PdfDecomp.

## Development setup

Requirements: Rust stable (with `wasm32-unknown-unknown` for WASM builds), Node.js 22+,
Python 3.12+, and `qpdf` for PDF validation.

```bash
cargo test -p pdfdecomp-core --release --lib
cargo test -p pdfdecomp-gpu --release
cargo build --release -p pdfdecomp-mcp
python tests/fetch_real_pdfs.py --check
bash tests/verify.sh
```

For web/desktop work:

```bash
npm install --prefix packages/web-viewport
node build.mjs --skip-wasm
python tests/run_browser_e2e.py
```

## Pull requests

- Keep changes focused and update `CHANGELOG.md` / relevant docs.
- Add or update tests for behavior changes; run `bash tests/verify.sh` when possible.
- Do not commit build outputs (`release/`, `dist/`, `target/`), downloaded ONNX weights,
  or the ignored real-PDF corpus.
- Do not include secrets, tokens, private PDFs, or personal paths in commits.
- CI runs on Linux, Windows, and macOS; new platform-specific behavior should keep all
  three jobs green.

## Commit identity

Repository commits use `xyykmkefke <xyykmkefke@users.noreply.github.com>`.
