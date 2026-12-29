#!/usr/bin/env python3
"""Offline regression for DocLayout-YOLO output decoding (CLI layout-detect)."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / ("pdfdecomp.exe" if os.name == "nt" else "pdfdecomp")


def run_cli(payload: dict) -> dict:
    with tempfile.TemporaryDirectory() as tmp:
        inp = Path(tmp) / "input.json"
        inp.write_text(json.dumps(payload), encoding="utf-8")
        out = subprocess.run(
            [str(CLI), "layout-detect", "--input", str(inp), "--conf", "0.25", "--iou", "0.45"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            check=True,
        )
        return json.loads(out.stdout)


def main() -> int:
    if not CLI.exists():
        print(f"missing CLI: {CLI}")
        return 1
    rows = [
        [100.0, 100.0, 200.0, 200.0, 0.9, 5.0],
        [300.0, 300.0, 400.0, 400.0, 0.8, 1.0],
        [500.0, 500.0, 520.0, 520.0, 0.1, 1.0],
    ]
    flat = [v for row in rows for v in row]
    result = run_cli({
        "output": flat,
        "shape": [1, len(rows), 6],
        "width": 1024,
        "height": 1024,
        "media_box": [0, 0, 612, 792],
    })
    dets = result.get("detections", [])
    checks = {
        "count": len(dets) == 2,
        "classes": [d["class_name"] for d in dets] == ["table", "plain text"],
        "confidence": abs(dets[0]["confidence"] - 0.9) < 1e-4,
        "bbox_order": dets[0]["bbox"]["x0"] < dets[0]["bbox"]["x1"]
        and dets[0]["bbox"]["y0"] < dets[0]["bbox"]["y1"],
        "low_conf_filtered": all(d["confidence"] >= 0.25 for d in dets),
    }
    print(json.dumps({"ok": all(checks.values()), "checks": checks, "detections": dets}, ensure_ascii=False, indent=2))
    return 0 if all(checks.values()) else 1


if __name__ == "__main__":
    sys.exit(main())
