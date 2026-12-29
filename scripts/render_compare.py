#!/usr/bin/env python3
"""Compare hayro page rasterization against PyMuPDF for fixture pages."""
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
FIXTURES = ROOT / "tests" / "fixtures"
CASES = [
    ("paper_01.pdf", 0),
    ("contract_01.pdf", 0),
    ("resume_01.pdf", 0),
    ("mixed_01.pdf", 0),
    ("mixed_03.pdf", 0),
    ("scan_01.pdf", 0),
]


def render_hayro(pdf: Path, page: int, scale: float, out: Path) -> None:
    proc = subprocess.run(
        [str(CLI), "render-page", str(pdf), str(page), "--scale", str(scale), "--out", str(out)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=120,
    )
    if proc.returncode != 0:
        raise RuntimeError(proc.stderr[:400])


def render_mupdf(pdf: Path, page: int, scale: float) -> Image.Image:
    doc = pymupdf.open(str(pdf))
    pg = doc[page]
    pix = pg.get_pixmap(matrix=pymupdf.Matrix(scale, scale), alpha=False)
    return Image.frombytes("RGB", (pix.width, pix.height), pix.samples)


def main() -> int:
    results = []
    with tempfile.TemporaryDirectory() as tmp:
        for name, page in CASES:
            pdf = FIXTURES / name
            if not pdf.exists():
                continue
            out = Path(tmp) / (name + ".png")
            render_hayro(pdf, page, 1.5, out)
            hayro = Image.open(out).convert("RGB")
            mupdf = render_mupdf(pdf, page, 1.5)
            if hayro.size != mupdf.size:
                mupdf = mupdf.resize(hayro.size)
            a = np.asarray(hayro, dtype=np.float32)
            b = np.asarray(mupdf, dtype=np.float32)
            mae = float(np.abs(a - b).mean())
            diff_ratio = float((np.abs(a - b).max(axis=2) > 32).mean())
            results.append({
                "file": name,
                "page": page,
                "size": list(hayro.size),
                "mae": round(mae, 2),
                "diff_ratio": round(diff_ratio, 4),
            })
    print(json.dumps(results, ensure_ascii=False, indent=2))
    return 0 if all(r["mae"] < 30 for r in results) else 1


if __name__ == "__main__":
    sys.exit(main())
