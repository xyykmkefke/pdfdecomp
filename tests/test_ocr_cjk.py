#!/usr/bin/env python3
"""OCR checks for Simplified Chinese text rendered with the bundled fallback font."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / ("pdfdecomp.exe" if os.name == "nt" else "pdfdecomp")
FONT = ROOT / "assets" / "fallback-sans.ttf"


def levenshtein(a: str, b: str) -> int:
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[-1] + 1, prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]


def run_ocr(text: str, tmp: Path, name: str, size: int = 48) -> tuple[str, int]:
    font = ImageFont.truetype(str(FONT), size)
    image = Image.new("RGB", (1400, 120), (248, 246, 240))
    ImageDraw.Draw(image).text((40, 30), text, font=font, fill=(30, 30, 35))
    path = tmp / f"{name}.png"
    image.save(path)
    proc = subprocess.run(
        [str(CLI), "ocr", str(path), "--font-size", str(size)],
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
    cases = [
        ("chinese_common", "中文文档识别测试", 0.90),
        ("chinese_mixed", "2026年中文文档识别测试", 0.90),
        ("chinese_sentence", "这是一段中文识别样例，包含标点符号。", 0.85),
    ]
    results = []
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        for name, text, threshold in cases:
            expected = text.replace(" ", "")
            actual, boxes = run_ocr(text, tmp, name)
            dist = levenshtein(expected, actual)
            accuracy = 1.0 - dist / len(expected)
            results.append({
                "case": name,
                "boxes": boxes,
                "distance": dist,
                "accuracy": round(accuracy, 4),
                "threshold": threshold,
                "ok": accuracy >= threshold and boxes >= len(expected) - 2,
            })
    ok = bool(results) and all(item["ok"] for item in results)
    print(json.dumps({"ok": ok, "results": results}, ensure_ascii=False, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
