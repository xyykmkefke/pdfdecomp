#!/usr/bin/env python3
"""OCR character-accuracy regression for scanned fixtures."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import pymupdf

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / ("pdfdecomp.exe" if os.name == "nt" else "pdfdecomp")
FIXTURES = ROOT / "tests" / "fixtures"

EXPECTED = (
    "SCANNED DOCUMENT {n}"
    "PdfDecomp scanned-page inpainting benchmark"
    "This page is a raster scan with paper texture and scanner noise."
    "The local OCR pass locates each glyph box before editing."
    "Patch-based inpainting removes the old ink without diffusion."
    "Replacement text is rasterized with matched ink and metrics."
    "Invoice Number: INV-2026-0000"
    "Total Amount: 12800.00 USD"
    "Approved by: Document Runtime Lab"
)


def levenshtein(a: str, b: str) -> int:
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[-1] + 1, prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]


def run_ocr(pdf: Path, tmp: Path) -> tuple[str, int]:
    doc = pymupdf.open(str(pdf))
    page = doc[0]
    zoom = 1240.0 / page.rect.width
    pix = page.get_pixmap(matrix=pymupdf.Matrix(zoom, zoom), alpha=False)
    png = tmp / f"{pdf.stem}.png"
    pix.save(str(png))
    doc.close()
    out = subprocess.run(
        [str(CLI), "ocr", str(png), "--font-size", "28"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=True,
    )
    boxes = json.loads(out.stdout)
    return "".join(b["text"] for b in boxes), len(boxes)


def main() -> int:
    if not CLI.exists():
        print(f"missing CLI: {CLI}")
        return 1
    thresholds = {"scan_01": 0.995, "scan_02": 0.995, "scan_03": 0.995, "scan_04": 0.99, "scan_05": 0.99}
    results = []
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        for name, threshold in thresholds.items():
            pdf = FIXTURES / f"{name}.pdf"
            if not pdf.exists():
                print(f"skip missing {pdf}", file=sys.stderr)
                continue
            text, boxes = run_ocr(pdf, tmp)
            expected = EXPECTED.format(n=name.split("_")[1]).replace(" ", "")
            actual = text[: len(expected) + 5]
            dist = levenshtein(expected, actual)
            accuracy = 1.0 - dist / len(expected)
            results.append({
                "file": pdf.name,
                "boxes": boxes,
                "distance": dist,
                "accuracy": round(accuracy, 4),
                "threshold": threshold,
                "ok": boxes >= 300 and accuracy >= threshold,
            })
    ok = bool(results) and all(r["ok"] for r in results)
    print(json.dumps({"ok": ok, "results": results}, ensure_ascii=False, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
