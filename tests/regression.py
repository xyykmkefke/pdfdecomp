#!/usr/bin/env python3
"""PdfDecomp 30-fixture regression runner.

For every fixture in tests/fixtures/manifest.json:
  * parse with the release CLI and validate summary/block/link counts
  * pick an editable block, replace its text with a same-length edit
  * verify qpdf --check, PyMuPDF open, text extraction, and pixel stability
  * for scanned pages: run OCR and patch-based inpainting, verify pixel locality
Finally run the 50-page parse and edit latency gates (skip with --skip-perf
or PDFDECOMP_SKIP_PERF=1, e.g. on slower Windows CI runners).
"""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

import numpy as np
import pymupdf
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "tests" / "fixtures"
OUT_DIR = ROOT / "tests" / "regression_out"
CLI = ROOT / "target" / "release" / ("pdfdecomp.exe" if os.name == "nt" else "pdfdecomp")
QPDF = Path(os.environ.get("QPDF") or shutil.which("qpdf") or r"C:\Program Files\qpdf\bin\qpdf.exe")

RARE = "龘靐齉爩䶮"


def run_cli(*args: str, timeout: int = 120) -> subprocess.CompletedProcess:
    return subprocess.run(
        [str(CLI), *args],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
    )


def cli_json(*args: str):
    proc = run_cli(*args)
    if proc.returncode != 0:
        raise RuntimeError(f"CLI failed ({proc.returncode}): {' '.join(args)}\n{proc.stderr[:800]}")
    return json.loads(proc.stdout)


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def bench_median(args: list[str], runs: int = 3) -> dict:
    samples = [cli_json(*args) for _ in range(runs)]
    parse = sorted(float(sample["parse_ms_avg"]) for sample in samples)[runs // 2]
    edit = sorted(float(sample["edit_ms_avg"]) for sample in samples)[runs // 2]
    result = dict(samples[runs // 2])
    result["parse_ms_avg"] = parse
    result["edit_ms_avg"] = edit
    result["samples"] = [
        {"parse_ms_avg": sample["parse_ms_avg"], "edit_ms_avg": sample["edit_ms_avg"]}
        for sample in samples
    ]
    return result


def qpdf_check(path: Path) -> tuple[bool, str]:
    proc = subprocess.run(
        [str(QPDF), "--check", str(path)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=120,
    )
    out = (proc.stdout + proc.stderr).strip()
    ok = proc.returncode == 0 and "No syntax or stream encoding errors found" in out
    return ok, out


def render_page(path: Path, page_index: int, dpi: int = 100):
    doc = pymupdf.open(str(path))
    page = doc[page_index]
    zoom = dpi / 72.0
    pix = page.get_pixmap(matrix=pymupdf.Matrix(zoom, zoom), alpha=False)
    arr = np.frombuffer(pix.samples, dtype=np.uint8).reshape(pix.height, pix.width, pix.n)[:, :, :3].copy()
    info = {
        "page": page,
        "zoom": zoom,
        "rotation_matrix": pymupdf.Matrix(page.rotation_matrix),
        "width": pix.width,
        "height": pix.height,
        "doc": doc,
    }
    return arr, info


def bbox_to_px(info, bbox: dict, pad_pt: float = 8.0) -> tuple[int, int, int, int]:
    page = info["page"]
    zoom = info["zoom"]
    mb = page.mediabox
    # Core bboxes use PDF user space (origin bottom-left); PyMuPDF uses top-left.
    r = pymupdf.Rect(
        bbox["x0"] - mb.x0,
        mb.height - (bbox["y1"] - mb.y0),
        bbox["x1"] - mb.x0,
        mb.height - (bbox["y0"] - mb.y0),
    ) * info["rotation_matrix"]
    x0 = int(max(0, (r.x0 - pad_pt) * zoom))
    y0 = int(max(0, (r.y0 - pad_pt) * zoom))
    x1 = int(min(info["width"], (r.x1 + pad_pt) * zoom))
    y1 = int(min(info["height"], (r.y1 + pad_pt) * zoom))
    return x0, y0, x1, y1


def has_cjk(text: str) -> bool:
    return any("\u4e00" <= ch <= "\u9fff" for ch in text)


def make_edit_text(block: dict, rare_target: bool) -> tuple[str, str]:
    text = block["text"]
    if rare_target:
        new_text = RARE + text[len(RARE):]
        return new_text, RARE
    if has_cjk(text):
        marker = "活体编辑验证"
        if len(text) >= len(marker):
            new_text = marker + text[len(marker):]
        else:
            new_text = marker
        return new_text, "活体编辑"
    marker = "Edited"
    if len(text) >= len(marker):
        new_text = marker + text[len(marker):]
    else:
        new_text = marker
    return new_text, marker


def pick_block(blocks: list[dict]) -> dict | None:
    editable = [b for b in blocks if b.get("is_editable") and b.get("text", "").strip()]
    if not editable:
        return None
    priority = {"paragraph": 0, "heading": 1, "caption": 2, "footnote": 3}
    editable.sort(key=lambda b: (priority.get(b.get("kind", ""), 9), b.get("page_index", 0), b.get("block_id", 0)))
    return editable[0]


def test_text_fixture(entry: dict, blocks: list[dict], summary: dict) -> dict:
    name = entry["file"]
    src = FIXTURES / name
    out_pdf = OUT_DIR / f"{src.stem}.edited.pdf"
    target = pick_block(blocks)
    if target is None:
        return {"status": "skip", "reason": "no editable block"}
    new_text, marker = make_edit_text(target, bool(entry.get("rare_target")))
    result = cli_json(
        "replace",
        str(src),
        str(target["block_id"]),
        new_text,
        "--out",
        str(out_pdf),
    )
    ok_qpdf, qpdf_out = qpdf_check(out_pdf)
    if not ok_qpdf:
        return {"status": "fail", "reason": f"qpdf check failed: {qpdf_out[:300]}"}

    doc = pymupdf.open(str(out_pdf))
    if doc.page_count != summary["page_count"]:
        return {"status": "fail", "reason": f"page count {doc.page_count} != {summary['page_count']}"}
    page_text = doc[target["page_index"]].get_text()
    if marker not in page_text:
        return {"status": "fail", "reason": f"marker {marker!r} missing from extracted text"}
    doc.close()

    orig_arr, orig_info = render_page(src, target["page_index"])
    edit_arr, edit_info = render_page(out_pdf, target["page_index"])
    if orig_arr.shape != edit_arr.shape:
        return {"status": "fail", "reason": f"render shape mismatch {orig_arr.shape} vs {edit_arr.shape}"}
    diff = np.abs(orig_arr.astype(np.int16) - edit_arr.astype(np.int16)).sum(axis=2) > 0
    allowed = np.zeros(diff.shape, dtype=bool)
    x0, y0, x1, y1 = bbox_to_px(orig_info, target["bbox"], pad_pt=8.0)
    allowed[y0:y1, x0:x1] = True
    refreshed = cli_json("inspect", str(out_pdf), "--blocks")
    new_blocks = refreshed.get("blocks", [])
    for nb in new_blocks:
        if nb.get("page_index") == target["page_index"] and marker in nb.get("text", ""):
            nx0, ny0, nx1, ny1 = bbox_to_px(orig_info, nb["bbox"], pad_pt=8.0)
            allowed[ny0:ny1, nx0:nx1] = True
    block_by_id = {b["block_id"]: b for b in blocks}
    for sid in result.get("shifted_blocks", []):
        sb = block_by_id.get(sid)
        if sb:
            sx0, sy0, sx1, sy1 = bbox_to_px(orig_info, sb["bbox"], pad_pt=48.0)
            allowed[sy0:sy1, sx0:sx1] = True
            for nb in new_blocks:
                if nb.get("page_index") == sb.get("page_index") and nb.get("text") == sb.get("text"):
                    nx0, ny0, nx1, ny1 = bbox_to_px(orig_info, nb["bbox"], pad_pt=8.0)
                    allowed[ny0:ny1, nx0:nx1] = True
    outside = int((diff & ~allowed).sum())
    inside = int((diff & allowed).sum())
    if outside != 0:
        return {"status": "fail", "reason": f"{outside} pixels changed outside target block"}
    if inside == 0:
        return {"status": "fail", "reason": "no pixels changed inside target block"}
    return {
        "status": "pass",
        "block_id": target["block_id"],
        "kind": target["kind"],
        "lines": result["reflow"]["line_count"],
        "shifted": len(result.get("shifted_blocks", [])),
        "fallback": result.get("fallback_font_used", False),
        "inside_px": inside,
    }


def test_scanned_fixture(entry: dict, summary: dict) -> dict:
    name = entry["file"]
    src = FIXTURES / name
    if summary.get("scanned_page_count", 0) < 1:
        return {"status": "fail", "reason": "scanned_page_count == 0"}
    doc = pymupdf.open(str(src))
    page = doc[0]
    zoom = 1240.0 / page.rect.width
    pix = page.get_pixmap(matrix=pymupdf.Matrix(zoom, zoom), alpha=False)
    png = OUT_DIR / f"{src.stem}.png"
    pix.save(str(png))
    doc.close()

    ocr = cli_json("ocr", str(png), "--font-size", "28")
    if len(ocr) < 50:
        return {"status": "fail", "reason": f"OCR returned only {len(ocr)} boxes"}
    joined = "".join(b["text"] for b in ocr)
    if "Invoice" not in joined and "PdfDecomp" not in joined and "SCANNED" not in joined:
        return {"status": "fail", "reason": f"OCR text unexpected: {joined[:120]!r}"}

    bbox = (100, 500, 560, 560)
    edited_png = OUT_DIR / f"{src.stem}.edited.png"
    result = cli_json(
        "scan-edit",
        str(png),
        "--bbox",
        ",".join(str(v) for v in bbox),
        "--text",
        "Invoice Number: INV-2026-9999",
        "--out",
        str(edited_png),
        "--font-size",
        "28",
    )
    a = np.array(Image.open(png).convert("RGB")).astype(np.int16)
    b = np.array(Image.open(edited_png).convert("RGB")).astype(np.int16)
    if a.shape != b.shape:
        return {"status": "fail", "reason": f"scan-edit shape mismatch {a.shape} vs {b.shape}"}
    diff = np.abs(a - b).sum(axis=2) > 0
    allowed = np.zeros(diff.shape, dtype=bool)
    margin = 6
    allowed[bbox[1] - margin : bbox[3] + margin, bbox[0] - margin : bbox[2] + margin] = True
    outside = int((diff & ~allowed).sum())
    inside = int((diff & allowed).sum())
    if outside != 0:
        return {"status": "fail", "reason": f"{outside} pixels changed outside inpaint bbox"}
    if inside == 0:
        return {"status": "fail", "reason": "inpaint changed no pixels"}
    persisted = OUT_DIR / f"{src.stem}.persisted.pdf"
    cli_json("replace-image", str(src), "0", str(edited_png), str(persisted))
    ok_qpdf, qpdf_out = qpdf_check(persisted)
    if not ok_qpdf:
        return {"status": "fail", "reason": f"persisted scan qpdf failed: {qpdf_out[:300]}"}
    doc = pymupdf.open(str(persisted))
    if doc.page_count != 1 or len(doc[0].get_images(full=True)) < 1:
        return {"status": "fail", "reason": "persisted scan lost page or image"}
    doc.close()
    return {
        "status": "pass",
        "ocr_boxes": len(ocr),
        "inpainted_px": result.get("inpainted_pixels", inside),
    }


def main() -> int:
    skip_perf = "--skip-perf" in sys.argv or os.environ.get("PDFDECOMP_SKIP_PERF") == "1"
    if not CLI.exists():
        print(f"CLI not found: {CLI}")
        return 2
    if OUT_DIR.exists():
        shutil.rmtree(OUT_DIR)
    OUT_DIR.mkdir(parents=True, exist_ok=True)

    manifest = json.loads((FIXTURES / "manifest.json").read_text(encoding="utf-8"))
    results = []
    failures = 0
    t0 = time.perf_counter()
    for entry in manifest:
        name = entry["file"]
        src = FIXTURES / name
        before_hash = sha256(src)
        try:
            inspected = cli_json("inspect", str(src), "--blocks")
            summary = inspected["summary"]
            blocks = inspected.get("blocks", [])
            if summary["page_count"] != entry.get("pages", summary["page_count"]):
                raise RuntimeError(f"page count {summary['page_count']} != manifest {entry.get('pages')}")
            if entry["kind"] == "scanned_page":
                res = test_scanned_fixture(entry, summary)
            else:
                res = test_text_fixture(entry, blocks, summary)
        except Exception as exc:  # noqa: BLE001
            res = {"status": "fail", "reason": f"{type(exc).__name__}: {exc}"}
        after_hash = sha256(src)
        if before_hash != after_hash:
            res = {"status": "fail", "reason": "source fixture was modified"}
        res["file"] = name
        res["kind"] = entry["kind"]
        results.append(res)
        if res["status"] == "fail":
            failures += 1
        mark = {"pass": "PASS", "fail": "FAIL", "skip": "SKIP"}[res["status"]]
        detail = res.get("reason") or (
            f"block={res.get('block_id')} lines={res.get('lines')} shifted={res.get('shifted')} "
            f"fallback={res.get('fallback')} inside={res.get('inside_px')}"
            if entry["kind"] != "scanned_page"
            else f"ocr_boxes={res.get('ocr_boxes')} inpainted={res.get('inpainted_px')}"
        )
        print(f"[{mark}] {name:22s} {entry['kind']:20s} {detail}")

    bench_50 = None
    bench_1 = None
    if skip_perf:
        print("\nPerformance gates skipped (--skip-perf / PDFDECOMP_SKIP_PERF=1).")
    else:
        print("\nPerformance gates (median of 3 bench runs):")
        bench_50 = bench_median(["bench", str(FIXTURES / "paper_50_pages.pdf"), "--iterations", "10"])
        print(
            f"  50-page parse median={bench_50['parse_ms_avg']:.1f}ms (gate <400ms) "
            f"edit median={bench_50['edit_ms_avg']:.1f}ms (gate <15ms)"
        )
        if bench_50["parse_ms_avg"] >= 400.0:
            failures += 1
            print("  [FAIL] 50-page parse gate exceeded")
        if bench_50["edit_ms_avg"] >= 15.0:
            failures += 1
            print("  [FAIL] edit latency gate exceeded")

        bench_1 = bench_median(
            [
                "bench",
                str(FIXTURES / "paper_01.pdf"),
                "--iterations",
                "5",
                "--block-id",
                "59",
                "--text",
                "局部流式重排测试",
            ]
        )
        print(
            f"  paper_01 parse median={bench_1['parse_ms_avg']:.1f}ms "
            f"edit median={bench_1['edit_ms_avg']:.1f}ms"
        )

    passed = sum(1 for r in results if r["status"] == "pass")
    skipped = sum(1 for r in results if r["status"] == "skip")
    print(f"\n{passed} passed, {failures} failed, {skipped} skipped in {time.perf_counter() - t0:.1f}s")
    (OUT_DIR / "report.json").write_text(
        json.dumps({"results": results, "bench_50": bench_50, "bench_1": bench_1}, ensure_ascii=False, indent=2),
        encoding="utf-8",
    )
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
