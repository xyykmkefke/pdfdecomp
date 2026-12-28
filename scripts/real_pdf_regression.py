#!/usr/bin/env python3
"""Real-world PDF compatibility regression.

Runs inspect -> replace -> qpdf --check -> PyMuPDF open/text -> pixel stability
on every PDF in tests/real_pdfs/.
"""
from __future__ import annotations

import json
import shutil
import sys
import time
from pathlib import Path

import numpy as np
import pymupdf

sys.path.insert(0, str(Path(__file__).resolve().parent))
import regression as R  # noqa: E402

REAL_DIR = R.ROOT / "tests" / "real_pdfs"
OUT_DIR = R.ROOT / "tests" / "real_regression_out"


def pick_real_block(blocks: list[dict]) -> dict | None:
    candidates = []
    for b in blocks:
        if not b.get("is_editable"):
            continue
        text = b.get("text", "").strip()
        if len(text) < 20:
            continue
        if b.get("kind") not in ("paragraph", "heading", "list_item", "caption", "table_cell"):
            continue
        # Prefer blocks with actual letters/CJK, not only symbols or vertical single chars.
        letters = sum(1 for ch in text if ch.isalpha())
        if letters < 12:
            continue
        bbox = b.get("bbox", {})
        width = bbox.get("x1", 0) - bbox.get("x0", 0)
        height = bbox.get("y1", 0) - bbox.get("y0", 0)
        if width < 80 or height < 8:
            continue
        if text.count("\n") > len(text) / 6:
            continue
        candidates.append(b)
    if not candidates:
        return None
    candidates.sort(key=lambda b: (b.get("page_index", 0), 0 if b.get("kind") == "paragraph" else 1, -len(b.get("text", ""))))
    return candidates[0]


def main() -> int:
    if OUT_DIR.exists():
        shutil.rmtree(OUT_DIR)
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    pdfs = sorted(REAL_DIR.glob("*.pdf"))
    if not pdfs:
        print("no real PDFs found in tests/real_pdfs")
        return 2
    failures = 0
    results = []
    for src in pdfs:
        name = src.name
        out_pdf = OUT_DIR / f"{src.stem}.edited.pdf"
        t0 = time.perf_counter()
        try:
            inspected = R.cli_json("inspect", str(src), "--blocks")
            summary = inspected["summary"]
            blocks = inspected.get("blocks", [])
            target = pick_real_block(blocks)
            if target is None:
                raise RuntimeError("no suitable editable block found")
            new_text = "PdfDecomp 活体编辑验证 2026"
            marker = "活体编辑验证"
            result = R.cli_json("replace", str(src), str(target["block_id"]), new_text, "--out", str(out_pdf))
            ok_qpdf, qpdf_out = R.qpdf_check(out_pdf)
            if not ok_qpdf:
                raise RuntimeError(f"qpdf check failed: {qpdf_out[:300]}")
            doc = pymupdf.open(str(out_pdf))
            if doc.page_count != summary["page_count"]:
                raise RuntimeError(f"page count {doc.page_count} != {summary['page_count']}")
            page_text = doc[target["page_index"]].get_text()
            if marker not in page_text:
                raise RuntimeError(f"marker missing from page text: {page_text[:120]!r}")
            doc.close()
            orig_arr, orig_info = R.render_page(src, target["page_index"])
            edit_arr, edit_info = R.render_page(out_pdf, target["page_index"])
            if orig_arr.shape != edit_arr.shape:
                raise RuntimeError(f"render shape mismatch {orig_arr.shape} vs {edit_arr.shape}")
            diff = np.abs(orig_arr.astype(np.int16) - edit_arr.astype(np.int16)).sum(axis=2) > 0
            allowed = np.zeros(diff.shape, dtype=bool)
            x0, y0, x1, y1 = R.bbox_to_px(orig_info, target["bbox"], pad_pt=10.0)
            allowed[y0:y1, x0:x1] = True
            refreshed = R.cli_json("inspect", str(out_pdf), "--blocks")
            for nb in refreshed.get("blocks", []):
                if nb.get("page_index") == target["page_index"] and marker in nb.get("text", ""):
                    nx0, ny0, nx1, ny1 = R.bbox_to_px(orig_info, nb["bbox"], pad_pt=10.0)
                    allowed[ny0:ny1, nx0:nx1] = True
            block_by_id = {b["block_id"]: b for b in blocks}
            for sid in result.get("shifted_blocks", []):
                sb = block_by_id.get(sid)
                if sb:
                    sx0, sy0, sx1, sy1 = R.bbox_to_px(orig_info, sb["bbox"], pad_pt=48.0)
                    allowed[sy0:sy1, sx0:sx1] = True
            outside = int((diff & ~allowed).sum())
            inside = int((diff & allowed).sum())
            if outside != 0:
                raise RuntimeError(f"{outside} pixels changed outside target block")
            if inside == 0:
                raise RuntimeError("no pixels changed inside target block")
            ms = (time.perf_counter() - t0) * 1000
            res = {
                "file": name,
                "status": "pass",
                "pages": summary["page_count"],
                "blocks": len(blocks),
                "editable": summary["editable_block_count"],
                "block_id": target["block_id"],
                "kind": target["kind"],
                "lines": result["reflow"]["line_count"],
                "shifted": len(result.get("shifted_blocks", [])),
                "fallback": result.get("fallback_font_used", False),
                "inside_px": inside,
                "ms": round(ms),
            }
            print(
                f"[PASS] {name:22s} pages={res['pages']:3d} editable={res['editable']:4d} "
                f"block={res['block_id']:4d} {res['kind']:10s} lines={res['lines']} "
                f"shifted={res['shifted']} fallback={res['fallback']} {res['ms']}ms"
            )
        except Exception as exc:  # noqa: BLE001
            failures += 1
            res = {"file": name, "status": "fail", "reason": f"{type(exc).__name__}: {exc}"}
            print(f"[FAIL] {name:22s} {res['reason']}")
        results.append(res)
    (OUT_DIR / "report.json").write_text(json.dumps(results, ensure_ascii=False, indent=2), encoding="utf-8")
    passed = sum(1 for r in results if r["status"] == "pass")
    print(f"\n{passed} passed, {failures} failed")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
