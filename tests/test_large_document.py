#!/usr/bin/env python3
"""Large-document performance and memory gate (120 pages)."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import pymupdf

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))
from measure_memory import measure  # noqa: E402

CLI = ROOT / "target" / "release" / ("pdfdecomp.exe" if os.name == "nt" else "pdfdecomp")
PAGES = 120
PARSE_GATE_MS = 1500.0
EDIT_GATE_MS = 100.0
TEXT_GATE_MS = 3000.0
RSS_GATE_MB = 400.0


def build_large_pdf(path: Path) -> None:
    doc = pymupdf.open()
    for index in range(PAGES):
        page = doc.new_page(width=612, height=792)
        for paragraph in range(6):
            top = 72 + paragraph * 110
            text = (
                f"Page {index + 1} paragraph {paragraph + 1}. "
                "PdfDecomp large-document performance and memory gate sample text "
                "with mixed words, digits 2026, and punctuation. "
                "The parser builds regions, blocks, and a spatial index for every page."
            )
            page.insert_textbox(
                pymupdf.Rect(72, top, 540, top + 100),
                text,
                fontsize=10,
            )
    doc.save(path)
    doc.close()


def main() -> int:
    if not CLI.exists():
        print(json.dumps({"ok": False, "error": f"missing CLI: {CLI}"}))
        return 1
    results: list[dict[str, object]] = []
    with tempfile.TemporaryDirectory(prefix="pdfdecomp-large-") as tmpdir:
        pdf = Path(tmpdir) / "large_120_pages.pdf"
        build_large_pdf(pdf)
        bench = measure(pdf, iterations=3)
        parse_ms = float(bench.get("parse_ms_avg", 0.0))
        edit_ms = float(bench.get("edit_ms_avg", 0.0))
        peak_rss = float(bench.get("peak_rss_mb", 0.0))
        results.append({
            "name": "parse_and_edit_latency",
            "ok": int(bench.get("pages", 0)) == PAGES
            and parse_ms < PARSE_GATE_MS
            and edit_ms < EDIT_GATE_MS,
            "detail": f"pages={bench.get('pages')} parse={parse_ms:.1f}ms edit={edit_ms:.1f}ms "
            f"gates=<{PARSE_GATE_MS:.0f}ms/<{EDIT_GATE_MS:.0f}ms",
        })
        results.append({
            "name": "peak_memory",
            "ok": peak_rss < RSS_GATE_MB,
            "detail": f"peak_rss={peak_rss:.1f}MB gate<{RSS_GATE_MB:.0f}MB",
        })
        started = time.perf_counter()
        proc = subprocess.run(
            [str(CLI), "extract-text", str(pdf)],
            capture_output=True,
            text=True,
            encoding="utf-8",
            check=True,
        )
        text_ms = (time.perf_counter() - started) * 1000.0
        data = json.loads(proc.stdout)
        pages = data.get("pages", [])
        last_text = pages[-1].get("text", "") if pages else ""
        results.append({
            "name": "full_text_extraction",
            "ok": len(pages) == PAGES
            and "Page 120 paragraph 6" in last_text
            and text_ms < TEXT_GATE_MS,
            "detail": f"pages={len(pages)} elapsed={text_ms:.1f}ms gate<{TEXT_GATE_MS:.0f}ms",
        })
    ok = all(bool(item["ok"]) for item in results)
    print(json.dumps({"ok": ok, "results": results}, ensure_ascii=False, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
