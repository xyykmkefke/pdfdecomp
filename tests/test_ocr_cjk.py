#!/usr/bin/env python3
"""OCR checks for Simplified Chinese text rendered with the bundled fallback font."""
from __future__ import annotations

import io
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / ("pdfdecomp.exe" if os.name == "nt" else "pdfdecomp")
FONT = ROOT / "assets" / "fallback-sans.ttf"
SENTENCE = "这是一段中文识别样例，包含标点符号。"


def levenshtein(a: str, b: str) -> int:
    prev = list(range(len(b) + 1))
    for i, ca in enumerate(a, 1):
        cur = [i]
        for j, cb in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[-1] + 1, prev[j - 1] + (ca != cb)))
        prev = cur
    return prev[-1]


def run_ocr_image(image: Image.Image, path: Path, size: int) -> tuple[str, int]:
    image.save(path)
    proc = subprocess.run(
        [str(CLI), "ocr", str(path), "--font-size", str(size)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=True,
    )
    boxes = json.loads(proc.stdout)
    if boxes and not all(isinstance(b.get("confidence"), (int, float)) and 0.0 <= b["confidence"] <= 1.0 for b in boxes):
        raise RuntimeError(f"OCR boxes missing 0..1 confidence: {boxes[:2]}")
    return "".join(b["text"] for b in boxes), len(boxes)


def render_text(text: str, size: int = 48) -> Image.Image:
    font = ImageFont.truetype(str(FONT), size)
    image = Image.new("RGB", (1400, 120), (248, 246, 240))
    ImageDraw.Draw(image).text((40, 30), text, font=font, fill=(30, 30, 35))
    return image


def render_lines(lines: list[str], size: int = 48) -> Image.Image:
    font = ImageFont.truetype(str(FONT), size)
    step = int(size * 1.5)
    image = Image.new("RGB", (1400, 120 + len(lines) * step), (248, 246, 240))
    draw = ImageDraw.Draw(image)
    for index, line in enumerate(lines):
        draw.text((40, 30 + index * step), line, font=font, fill=(30, 30, 35))
    return image


def main() -> int:
    if not CLI.exists():
        print(f"missing CLI: {CLI}")
        return 1
    cases = [
        ("chinese_common", "中文文档识别测试", 0.90),
        ("chinese_mixed", "2026年中文文档识别测试", 0.90),
        ("chinese_sentence", SENTENCE, 0.85),
        ("chinese_extra", "中文朦胧尴尬", 0.80),
    ]
    results = []
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        for name, text, threshold in cases:
            expected = text.replace(" ", "")
            actual, boxes = run_ocr_image(render_text(text), tmp / f"{name}.png", 48)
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

        page_lines = ["中文文档识别测试", "扫描页面编辑与保存", "中国人工智能发展迅速", "北京大学中文系研究"]
        page_expected = "".join(page_lines)
        page_actual, page_boxes = run_ocr_image(render_lines(page_lines), tmp / "chinese_page.png", 48)
        page_dist = levenshtein(page_expected, page_actual)
        page_accuracy = 1.0 - page_dist / len(page_expected)
        results.append({
            "case": "chinese_page",
            "boxes": page_boxes,
            "distance": page_dist,
            "accuracy": round(page_accuracy, 4),
            "threshold": 0.95,
            "ok": page_accuracy >= 0.95 and page_boxes >= len(page_expected) - 2,
        })

        base = render_text(SENTENCE)
        arr = np.asarray(base).astype(np.float32)
        variants: list[tuple[str, Image.Image, float]] = [
            ("low_contrast", Image.fromarray(np.clip(arr * 0.55 + 110, 0, 255).astype(np.uint8)), 0.90),
            ("blur", base.filter(ImageFilter.GaussianBlur(1.0)), 0.90),
        ]
        jpeg_buf = io.BytesIO()
        base.save(jpeg_buf, format="JPEG", quality=50)
        jpeg_buf.seek(0)
        variants.append(("jpeg50", Image.open(jpeg_buf).convert("RGB"), 0.90))
        expected = SENTENCE
        for name, image, threshold in variants:
            actual, boxes = run_ocr_image(image, tmp / f"degraded_{name}.png", 48)
            dist = levenshtein(expected, actual)
            accuracy = 1.0 - dist / len(expected)
            results.append({
                "case": f"degraded_{name}",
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
