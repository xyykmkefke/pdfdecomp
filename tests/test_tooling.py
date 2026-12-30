#!/usr/bin/env python3
"""Tooling checks for OCR charset generation, CI retry helper, and script syntax."""
from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"


def run(cmd: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace")


def main() -> int:
    results: list[dict[str, object]] = []

    def check(name: str, ok: bool, detail: str = "") -> None:
        results.append({"name": name, "ok": ok, "detail": detail})

    charset_script = ROOT / "scripts" / "build_ocr_charset.py"
    with tempfile.TemporaryDirectory(prefix="pdfdecomp-charset-") as tmpdir:
        tmp = Path(tmpdir)
        first = tmp / "first.txt"
        first_extra = tmp / "first-extra.txt"
        second = tmp / "second.txt"
        second_extra = tmp / "second-extra.txt"
        one = run([sys.executable, str(charset_script), "--out", str(first), "--extra-out", str(first_extra)])
        two = run([sys.executable, str(charset_script), "--out", str(second), "--extra-out", str(second_extra)])
        check("charset_script_runs", one.returncode == 0 and two.returncode == 0, one.stderr.strip())
        if first.is_file() and second.is_file() and first_extra.is_file() and second_extra.is_file():
            check("charset_primary_deterministic", first.read_bytes() == second.read_bytes())
            check("charset_extra_deterministic", first_extra.read_bytes() == second_extra.read_bytes())
            primary = first.read_text(encoding="utf-8")
            extra = first_extra.read_text(encoding="utf-8")
            check("charset_contains_cjk_punctuation", "，。！？" in primary)
            try:
                import jieba  # noqa: F401
                has_jieba = True
            except Exception:
                has_jieba = False
            check(
                "charset_nonempty",
                len(primary.strip()) >= 20 and (not has_jieba or len(extra.strip()) >= 10),
                f"primary={len(primary.strip())} extra={len(extra.strip())} jieba={has_jieba}",
            )
            if not has_jieba:
                check("charset_matches_assets_skipped_no_jieba", True, "jieba unavailable; determinism checked only")
            else:
                check(
                    "charset_matches_assets",
                    first.read_bytes() == (ASSETS / "ocr-cjk.txt").read_bytes()
                    and first_extra.read_bytes() == (ASSETS / "ocr-cjk-extra.txt").read_bytes(),
                )
        else:
            check("charset_outputs_exist", False)

    rerun = run([sys.executable, str(ROOT / "scripts" / "rerun_ci.py"), "--help"])
    check("rerun_ci_help", rerun.returncode == 0 and "--dry-run" in rerun.stdout and "--run-id" in rerun.stdout)

    verify = run(["bash", "-n", "tests/verify.sh"])
    check("verify_sh_syntax", verify.returncode == 0, verify.stderr.strip())

    node = shutil.which("node")
    if node:
        for script in sorted((ROOT / "tests").glob("e2e-*.mjs")):
            proc = run([node, "--check", str(script)])
            check(f"node_check:{script.name}", proc.returncode == 0, proc.stderr.strip())
    else:
        check("node_check_skipped", True, "node unavailable")

    ok = bool(results) and all(item["ok"] for item in results)
    print(json.dumps({"ok": ok, "results": results}, ensure_ascii=False, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
