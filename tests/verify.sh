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
PYTHONIOENCODING=utf-8 python tests/regression.py

if [ -d tests/real_pdfs ] && [ "$(ls -A tests/real_pdfs 2>/dev/null)" ]; then
  echo "== real-world PDF regression =="
  PYTHONIOENCODING=utf-8 python tests/real_pdf_regression.py
fi

echo "== ONNX offline decode regression =="
PYTHONIOENCODING=utf-8 python tests/test_layout_onnx.py

echo "== OCR accuracy regression =="
PYTHONIOENCODING=utf-8 python tests/test_ocr_accuracy.py

echo "== OCR degraded-scan robustness =="
PYTHONIOENCODING=utf-8 python tests/test_ocr_degraded.py

echo "== OCR multilingual (Latin-1) =="
PYTHONIOENCODING=utf-8 python tests/test_ocr_multilingual.py

echo "== OCR CJK (Simplified Chinese) =="
PYTHONIOENCODING=utf-8 python tests/test_ocr_cjk.py

echo "== OCR searchable text layer =="
PYTHONIOENCODING=utf-8 python tests/test_ocr_layer.py

echo "== OCR realistic scan variants =="
PYTHONIOENCODING=utf-8 python tests/test_ocr_real_scan.py

echo "== large document performance and memory gate =="
PYTHONIOENCODING=utf-8 python tests/test_large_document.py

echo "== encrypted PDF handling =="
PYTHONIOENCODING=utf-8 python tests/test_encrypted_pdf.py

echo "== tooling checks =="
PYTHONIOENCODING=utf-8 python tests/test_tooling.py

echo "== bridge protocol + multi-edit =="
PYTHONIOENCODING=utf-8 python tests/test_bridge.py
PYTHONIOENCODING=utf-8 python tests/test_lineagefs_bridge.py
PYTHONIOENCODING=utf-8 python tests/test_lineagefs_mock.py
PYTHONIOENCODING=utf-8 python tests/test_multi_edit.py

echo "== release smoke =="
PYTHONIOENCODING=utf-8 python tests/release_smoke.py

echo "== build reproducibility =="
if [ -f packages/web-viewport/dist/index.html ]; then
  PYTHONIOENCODING=utf-8 python tests/test_build_repro.py
else
  echo "skip: packages/web-viewport/dist/index.html missing"
fi

echo "== done =="
