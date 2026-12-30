#!/usr/bin/env python3
"""OCR robustness checks on degraded (low-contrast, blurred, JPEG) scans."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
import pymupdf
from PIL import Image, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / ("pdfdecomp.exe" if os.name == "nt" else "pdfdecomp")
FIXTURE = ROOT / "tests" / "fixtures" / "scan_01.pdf"

EXPECTED = (
    "SCANNED DOCUMENT 01"
    "PdfDecomp scanned-page inpainting benchmark"
    "This page is a raster scan with paper texture and scanner noise."
    "The local OCR pass locates each glyph box before editing."
    "Patch-based inpainting removes the old ink without diffusion."
    "Replacement text is rasterized with matched ink and metrics."
    "Invoice Number: INV-2026-0000"
    "Total Amount: 12800.00 USD"
    "Approved by: Document Runtime Lab"
).replace(" ", "")


def levenshtein(a: str, b: str) -> int:
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[-1] + 1, prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]


def render_base() -> Image.Image:
    doc = pymupdf.open(str(FIXTURE))
    page = doc[0]
    zoom = 1240.0 / page.rect.width
    pix = page.get_pixmap(matrix=pymupdf.Matrix(zoom, zoom), alpha=False)
    image = Image.frombytes("RGB", (pix.width, pix.height), pix.samples)
    doc.close()
    return image


def run_ocr(image: Image.Image, path: Path) -> tuple[str, int]:
    image.save(path)
    proc = subprocess.run(
        [str(CLI), "ocr", str(path), "--font-size", "28"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=True,
    )
    boxes = json.loads(proc.stdout)
    return "".join(b["text"] for b in boxes), len(boxes)


def main() -> int:
    if not CLI.exists():
        print(f"missing CLI: {CLI}")
        return 1
    base = render_base()
    arr = np.asarray(base).astype(np.float32)
    variants: list[tuple[str, Image.Image, float]] = [
        ("low_contrast", Image.fromarray(np.clip(arr * 0.55 + 110, 0, 255).astype(np.uint8)), 0.985),
        ("blur", base.filter(ImageFilter.GaussianBlur(1.0)), 0.98),
    ]
    results = []
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        jpeg_path = tmp / "jpeg50.jpg"
        base.save(jpeg_path, quality=50)
        variants.append(("jpeg50", Image.open(jpeg_path).convert("RGB"), 0.985))
        for name, image, threshold in variants:
            text, boxes = run_ocr(image, tmp / f"{name}.png")
            actual = text[: len(EXPECTED) + 5]
            dist = levenshtein(EXPECTED, actual)
            accuracy = 1.0 - dist / len(EXPECTED)
            results.append({
                "variant": name,
                "boxes": boxes,
                "distance": dist,
                "accuracy": round(accuracy, 4),
                "threshold": threshold,
                "ok": boxes >= 300 and accuracy >= threshold,
            })
    ok = bool(results) and all(item["ok"] for item in results)
    print(json.dumps({"ok": ok, "results": results}, ensure_ascii=False, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
