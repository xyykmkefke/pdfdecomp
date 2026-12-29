#!/usr/bin/env python3
"""Measure parse/edit latency and peak RSS for a PDF using the release CLI."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import time
from pathlib import Path

import psutil

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / ("pdfdecomp.exe" if os.name == "nt" else "pdfdecomp")


def measure(pdf: Path, iterations: int = 1) -> dict:
    cmd = [str(CLI), "bench", str(pdf), "--iterations", str(iterations)]
    started = time.perf_counter()
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8")
    peak_rss = 0
    peak_wset = 0
    try:
        ps = psutil.Process(proc.pid)
        while proc.poll() is None:
            try:
                mem = ps.memory_info()
                peak_rss = max(peak_rss, mem.rss)
                peak_wset = max(peak_wset, getattr(mem, "peak_wset", mem.rss))
            except psutil.Error:
                break
            time.sleep(0.01)
    except psutil.Error:
        pass
    out, err = proc.communicate(timeout=120)
    elapsed_ms = (time.perf_counter() - started) * 1000.0
    if proc.returncode != 0:
        raise RuntimeError(err.strip() or f"CLI exited {proc.returncode}")
    data = json.loads(out)
    data.update({
        "file": str(pdf),
        "file_bytes": pdf.stat().st_size,
        "wall_ms": round(elapsed_ms, 1),
        "peak_rss_mb": round(peak_rss / (1024 * 1024), 1),
        "peak_wset_mb": round(peak_wset / (1024 * 1024), 1),
    })
    return data


def main() -> int:
    targets = sys.argv[1:] or ["tests/real_pdfs/arxiv_gpt4.pdf", "tests/fixtures/paper_50_pages.pdf"]
    results = []
    for target in targets:
        pdf = Path(target)
        if not pdf.is_absolute():
            pdf = ROOT / pdf
        if not pdf.exists():
            print(f"skip missing {pdf}", file=sys.stderr)
            continue
        results.append(measure(pdf))
    print(json.dumps({"results": results}, ensure_ascii=False, indent=2))
    return 0 if results else 1


if __name__ == "__main__":
    sys.exit(main())
