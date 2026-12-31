#!/usr/bin/env python3
"""Searchable OCR text layer checks: extraction, qpdf validity, idempotence, pixel stability."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import pymupdf
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / ("pdfdecomp.exe" if os.name == "nt" else "pdfdecomp")
QPDF = Path(os.environ.get("QPDF") or shutil.which("qpdf") or r"C:\Program Files\qpdf\bin\qpdf.exe")
SCAN = ROOT / "tests" / "fixtures" / "scan_01.pdf"
FONT = ROOT / "assets" / "fallback-sans.ttf"

EXPECTED_LINES = [
    "SCANNED DOCUMENT 01",
    "PdfDecomp scanned-page inpainting benchmark",
    "This page is a raster scan with paper texture and scanner noise.",
    "The local OCR pass locates each glyph box before editing.",
    "Patch-based inpainting removes the old ink without diffusion.",
    "Replacement text is rasterized with matched ink and metrics.",
    "Invoice Number: INV-2026-0000",
    "Total Amount: 12800.00 USD",
    "Approved by: Document Runtime Lab",
]
CJK_LINES = ["中文扫描页面修补测试", "第二行中文识别内容", "PdfDecomp 2026"]


def qpdf_check(path: Path) -> bool:
    if not QPDF.exists():
        return False
    proc = subprocess.run([str(QPDF), "--check", str(path)], capture_output=True, text=True)
    return proc.returncode == 0


def extract_text(pdf: Path, page: int = 0) -> str:
    proc = subprocess.run(
        [str(CLI), "extract-text", str(pdf), "--page", str(page)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=True,
    )
    return json.loads(proc.stdout)["text"]


def run_layer(pdf: Path, out: Path, page: int = 0) -> dict:
    proc = subprocess.run(
        [str(CLI), "ocr-layer", str(pdf), str(page), "--out", str(out)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=True,
    )
    return json.loads(proc.stdout)


def page_text(path: Path) -> str:
    with pymupdf.open(path) as doc:
        return doc[0].get_text()


def render_pixels(path: Path) -> bytes:
    with pymupdf.open(path) as doc:
        return doc[0].get_pixmap(dpi=72).samples


def write_cjk_scan(path: Path) -> None:
    size = 36
    width, height = int(size * 60 * 0.707), size * 60
    font = ImageFont.truetype(str(FONT), size)
    image = Image.new("RGB", (width, height), (248, 246, 240))
    draw = ImageDraw.Draw(image)
    y = int(height * 0.1)
    for line in CJK_LINES:
        draw.text((int(width * 0.09), y), line, font=font, fill=(30, 30, 35))
        y += int(size * 2.4)
    image.save(path, "PDF", resolution=200.0)


def write_placed_scan(path: Path, matrix: str) -> None:
    size = 36
    width, height = 900, 500
    font = ImageFont.truetype(str(FONT), size)
    image = Image.new("RGB", (width, height), (248, 246, 240))
    draw = ImageDraw.Draw(image)
    draw.text((60, 80), "OFFSET IMAGE OCR TEST", font=font, fill=(30, 30, 35))
    base = path.with_suffix(".base.pdf")
    image.save(base, "PDF", resolution=200.0)
    doc = pymupdf.open(base)
    page = doc[0]
    xref = page.get_contents()[0]
    content = page.read_contents().decode("latin1")
    content = content.replace("324.000000 0 0 180.000000 0 0 cm", matrix)
    doc.update_stream(xref, content.encode("latin1"))
    page.set_mediabox(pymupdf.Rect(0, 0, 612, 792))
    doc.save(path)
    doc.close()
    base.unlink()


def span_bbox_in_pdf(path: Path) -> list[float]:
    proc = subprocess.run(
        [str(CLI), "extract-text", str(path), "--page", "0", "--lines"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=True,
    )
    data = json.loads(proc.stdout)
    boxes = []
    for line in data.get("lines", []):
        bbox = line.get("bbox")
        if bbox:
            boxes.append([bbox["x0"], bbox["y0"], bbox["x1"], bbox["y1"]])
    if not boxes:
        return []
    return [
        min(b[0] for b in boxes),
        min(b[1] for b in boxes),
        max(b[2] for b in boxes),
        max(b[3] for b in boxes),
    ]


def main() -> int:
    if not CLI.exists():
        print(f"missing CLI: {CLI}")
        return 1
    results = []
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        original_text = page_text(SCAN)
        results.append({"name": "scan_has_no_text_layer", "ok": original_text.strip() == ""})
        original_pixels = render_pixels(SCAN)
        out = tmp / "scan_layer.pdf"
        info = run_layer(SCAN, out)
        text = page_text(out)
        missing = [line for line in EXPECTED_LINES if line not in text]
        results.append({
            "name": "extracts_all_english_lines",
            "ok": not missing and info["lines"] == 9 and info["glyph_boxes"] == 343,
            "detail": f"lines={info['lines']} boxes={info['glyph_boxes']} missing={missing}",
        })
        results.append({"name": "english_qpdf_valid", "ok": qpdf_check(out)})
        results.append({"name": "english_rendering_unchanged", "ok": render_pixels(out) == original_pixels})
        extracted = extract_text(out, 0)
        results.append({
            "name": "cli_extracts_layer_text",
            "ok": all(line in extracted for line in EXPECTED_LINES),
            "detail": f"chars={len(extracted)}",
        })

        third_party = tmp / "scan_third_party.pdf"
        with pymupdf.open(SCAN) as src_doc:
            src_doc[0].insert_text((50, 50), "THIRD PARTY HIDDEN", fontsize=12, render_mode=3)
            src_doc.save(third_party)
        initial_third = page_text(third_party)
        third_out = tmp / "scan_third_party_replaced.pdf"
        run_layer(third_party, third_out)
        replaced_text = page_text(third_out)
        results.append({
            "name": "third_party_invisible_layer_replaced",
            "ok": "THIRD PARTY HIDDEN" in initial_third
            and "THIRD PARTY HIDDEN" not in replaced_text
            and all(line in replaced_text for line in EXPECTED_LINES),
            "detail": f"before={initial_third.strip()!r} after_chars={len(replaced_text)}",
        })
        results.append({
            "name": "third_party_replacement_qpdf_and_pixels",
            "ok": qpdf_check(third_out) and render_pixels(third_out) == original_pixels,
        })

        out2 = tmp / "scan_layer2.pdf"
        run_layer(out, out2)
        text2 = page_text(out2)
        results.append({
            "name": "repeat_ocr_replaces_layer",
            "ok": text2 == text and text2.count("SCANNED DOCUMENT 01") == 1 and qpdf_check(out2),
            "detail": f"count={text2.count('SCANNED DOCUMENT 01')}",
        })

        cjk_pdf = tmp / "scan_cjk.pdf"
        write_cjk_scan(cjk_pdf)
        cjk_out = tmp / "scan_cjk_layer.pdf"
        cjk_info = run_layer(cjk_pdf, cjk_out)
        cjk_text = page_text(cjk_out)
        results.append({
            "name": "extracts_chinese_lines",
            "ok": all(line in cjk_text for line in CJK_LINES) and cjk_info["lines"] == 3,
            "detail": f"lines={cjk_info['lines']} text={cjk_text!r}",
        })
        results.append({"name": "chinese_qpdf_valid", "ok": qpdf_check(cjk_out)})
        results.append({
            "name": "chinese_rendering_unchanged",
            "ok": render_pixels(cjk_out) == render_pixels(cjk_pdf),
        })

        placed_cases = [
            ("offset_image", "300 0 0 166.6667 100 200 cm", (100.0, 200.0, 400.0, 366.67)),
            ("rotated_image", "0 300 -166.6667 0 500 200 cm", (333.33, 200.0, 500.0, 500.0)),
        ]
        for case_name, matrix, expected in placed_cases:
            placed_pdf = tmp / f"{case_name}.pdf"
            write_placed_scan(placed_pdf, matrix)
            placed_out = tmp / f"{case_name}_layer.pdf"
            run_layer(placed_pdf, placed_out)
            span = span_bbox_in_pdf(placed_out)
            cx = (span[0] + span[2]) / 2 if span else -1.0
            cy = (span[1] + span[3]) / 2 if span else -1.0
            inside = (
                bool(span)
                and expected[0] <= cx <= expected[2]
                and expected[1] <= cy <= expected[3]
                and "OFFSET IMAGE OCR TEST" in page_text(placed_out)
                and qpdf_check(placed_out)
            )
            results.append({
                "name": f"{case_name}_text_layer_geometry",
                "ok": inside,
                "detail": f"span={span} center=({cx:.1f},{cy:.1f}) expected={expected}",
            })

    ok = all(item["ok"] for item in results)
    print(json.dumps({"ok": ok, "results": results}, ensure_ascii=False, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
