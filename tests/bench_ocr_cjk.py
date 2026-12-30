#!/usr/bin/env python3
"""Informational benchmark for multi-line Simplified Chinese OCR."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / ("pdfdecomp.exe" if os.name == "nt" else "pdfdecomp")
FONT = ROOT / "assets" / "fallback-sans.ttf"
LINES = [
    "中文文档识别测试",
    "扫描页面编辑与保存",
    "中国人工智能发展迅速",
    "北京大学中文系研究",
    "自然语言处理与机器学习",
    "2026年中文文档识别测试",
    "第12页共30页",
    "文档扫描识别系统支持中文",
    "这是一个测试句子",
    "一二三四五六七八九十",
]


def main() -> int:
    if not CLI.exists():
        print(f"missing CLI: {CLI}")
        return 1
    results = []
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        for size in (36, 48, 60):
            font = ImageFont.truetype(str(FONT), size)
            step = int(size * 1.5)
            image = Image.new("RGB", (1400, 120 + len(LINES) * step), (248, 246, 240))
            draw = ImageDraw.Draw(image)
            for index, line in enumerate(LINES):
                draw.text((40, 30 + index * step), line, font=font, fill=(30, 30, 35))
            path = tmp / f"page_{size}.png"
            image.save(path)
            t0 = time.perf_counter()
            proc = subprocess.run(
                [str(CLI), "ocr", str(path), "--font-size", str(size)],
                capture_output=True,
                text=True,
                encoding="utf-8",
                check=True,
            )
            elapsed = time.perf_counter() - t0
            boxes = json.loads(proc.stdout)
            actual = "".join(box["text"] for box in boxes)
            expected = "".join(LINES)
            results.append({
                "size": size,
                "seconds": round(elapsed, 3),
                "boxes": len(boxes),
                "exact": actual == expected,
            })
    print(json.dumps({"lines": len(LINES), "results": results}, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
