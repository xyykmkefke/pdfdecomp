#!/usr/bin/env bash
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"

echo "== core unit tests =="
cargo test -p pdfdecomp-core --release --lib

echo "== gpu geometry tests =="
cargo test -p pdfdecomp-gpu --release

echo "== release CLI + MCP =="
cargo build --release -p pdfdecomp-mcp

echo "== 31-fixture regression + performance gates =="
PYTHONIOENCODING=utf-8 python scripts/regression.py

if [ -d tests/real_pdfs ] && [ "$(ls -A tests/real_pdfs 2>/dev/null)" ]; then
  echo "== real-world PDF regression =="
  PYTHONIOENCODING=utf-8 python scripts/real_pdf_regression.py
fi

echo "== ONNX offline decode regression =="
PYTHONIOENCODING=utf-8 python scripts/test_layout_onnx.py

echo "== OCR accuracy regression =="
PYTHONIOENCODING=utf-8 python scripts/test_ocr_accuracy.py

echo "== bridge protocol + multi-edit =="
PYTHONIOENCODING=utf-8 python scripts/test_bridge.py
PYTHONIOENCODING=utf-8 python scripts/test_lineagefs_bridge.py
PYTHONIOENCODING=utf-8 python scripts/test_multi_edit.py

echo "== release smoke =="
PYTHONIOENCODING=utf-8 python scripts/release_smoke.py

echo "== done =="
