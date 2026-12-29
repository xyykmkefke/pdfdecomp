#!/usr/bin/env python3
"""Stress-test repeated incremental edits and xref updates."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / ("pdfdecomp.exe" if os.name == "nt" else "pdfdecomp")
QPDF = Path(os.environ.get("QPDF") or shutil.which("qpdf") or r"C:\Program Files\qpdf\bin\qpdf.exe")


def run(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        [str(CLI), *args],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=120,
    )


def main() -> int:
    with tempfile.TemporaryDirectory() as tmp:
        tmp_path = Path(tmp)
        current = tmp_path / "step0.pdf"
        shutil.copyfile(ROOT / "tests" / "fixtures" / "paper_01.pdf", current)
        rounds = []
        for i in range(1, 6):
            inspected = run("inspect", str(current), "--blocks")
            if inspected.returncode != 0:
                print("inspect failed", inspected.stderr[:400])
                return 1
            data = json.loads(inspected.stdout)
            blocks = [b for b in data.get("blocks", []) if b.get("is_editable")]
            if not blocks:
                print("no editable block at round", i)
                return 1
            block = blocks[0]
            out = tmp_path / f"step{i}.pdf"
            text = f"增量更新第 {i} 轮：龘靐齉爩䶮。"
            replaced = run("replace", str(current), str(block["block_id"]), text, "--out", str(out))
            if replaced.returncode != 0:
                print("replace failed", replaced.stderr[:400])
                return 1
            check = subprocess.run(
                [str(QPDF), "--check", str(out)],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=120,
            )
            ok = check.returncode == 0 and "No syntax or stream encoding errors found" in (check.stdout + check.stderr)
            rounds.append({"round": i, "block": block["block_id"], "bytes": out.stat().st_size, "qpdf": ok})
            if not ok:
                print(json.dumps(rounds, ensure_ascii=False, indent=2))
                return 1
            current = out
        print(json.dumps({"ok": True, "rounds": rounds}, ensure_ascii=False, indent=2))
        return 0


if __name__ == "__main__":
    sys.exit(main())
