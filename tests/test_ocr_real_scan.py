#!/usr/bin/env python3
"""OCR robustness on realistic scan variants: skew, sensor noise, and lower DPI."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
import pymupdf
from PIL import Image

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
    rng = np.random.default_rng(20261231)
    variants: list[tuple[str, Image.Image, float, int]] = [
        (
            "skew_0_8",
            base.rotate(0.8, resample=Image.Resampling.BICUBIC, expand=False, fillcolor=(244, 241, 232)),
            0.98,
            320,
        ),
        (
            "skew_1_5",
            base.rotate(1.5, resample=Image.Resampling.BICUBIC, expand=False, fillcolor=(244, 241, 232)),
            0.95,
            310,
        ),
        (
            "noise_sigma8",
            Image.fromarray(np.clip(arr + rng.normal(0, 8, arr.shape), 0, 255).astype(np.uint8)),
            0.98,
            320,
        ),
        (
            "downscale_0_75",
            base.resize((int(base.width * 0.75), int(base.height * 0.75)), Image.Resampling.LANCZOS),
            0.90,
            300,
        ),
    ]
    results = []
    with tempfile.TemporaryDirectory(prefix="pdfdecomp-real-scan-") as tmpdir:
        tmp = Path(tmpdir)
        for name, image, threshold, min_boxes in variants:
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
                "min_boxes": min_boxes,
                "ok": boxes >= min_boxes and accuracy >= threshold,
            })
        skew_pdf = tmp / "skew_scan.pdf"
        variants[0][1].save(skew_pdf, "PDF", resolution=200.0)
        layer_pdf = tmp / "skew_scan_layer.pdf"
        subprocess.run(
            [str(CLI), "ocr-layer", str(skew_pdf), "0", "--out", str(layer_pdf)],
            capture_output=True,
            text=True,
            encoding="utf-8",
            check=True,
        )
        extracted = subprocess.run(
            [str(CLI), "extract-text", str(layer_pdf), "--page", "0"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            check=True,
        )
        text = json.loads(extracted.stdout).get("text", "")
        results.append({
            "name": "skew_scan_searchable_layer",
            "ok": "SCANNED DOCUMENT 01" in text and "Approved by" in text,
            "detail": f"chars={len(text)}",
        })
    ok = bool(results) and all(item["ok"] for item in results)
    print(json.dumps({"ok": ok, "results": results}, ensure_ascii=False, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
