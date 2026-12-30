#!/usr/bin/env python3
"""Verify build.mjs --help and deterministic single-file HTML bundling."""
from __future__ import annotations

import hashlib
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST_INDEX = ROOT / "packages" / "web-viewport" / "dist" / "index.html"
BUNDLE = ROOT / "packages" / "html-bundler" / "bundle.mjs"
FIXTURE = ROOT / "tests" / "fixtures" / "paper_01.pdf"
EPOCH = "1700000000"
EXPECTED_TIME = "2023-11-14T22:13:20.000Z"


def run(cmd: list[str], env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        cmd,
        cwd=ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=120,
        env=env,
    )


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main() -> int:
    checks: dict[str, bool] = {}
    detail: dict[str, object] = {}

    help_result = run(["node", "build.mjs", "--help"])
    checks["help_exit_zero"] = help_result.returncode == 0
    checks["help_documents_env"] = all(
        token in help_result.stdout for token in ("--skip-wasm", "--installer", "CARGO_HOME", "SOURCE_DATE_EPOCH")
    )

    if DIST_INDEX.is_file():
        with tempfile.TemporaryDirectory(prefix="pdfdecomp-bundle-repro-") as tmpdir:
            tmp = Path(tmpdir)
            first = tmp / "first.html"
            second = tmp / "second.html"
            env = {**os.environ, "SOURCE_DATE_EPOCH": EPOCH}
            for target in (first, second):
                result = run(["node", str(BUNDLE), str(FIXTURE), str(target)], env=env)
                checks[f"bundle_exit_zero:{target.name}"] = result.returncode == 0 and target.is_file()
            if first.is_file() and second.is_file():
                first_hash = sha256(first)
                second_hash = sha256(second)
                detail["sha256"] = first_hash
                checks["deterministic_hash"] = first_hash == second_hash
                checks["bundled_at_epoch"] = EXPECTED_TIME in first.read_text(encoding="utf-8", errors="ignore")
    else:
        detail["bundle_skipped"] = "packages/web-viewport/dist/index.html missing"

    ok = bool(checks) and all(checks.values())
    print(json.dumps({"ok": ok, "checks": checks, "detail": detail}, ensure_ascii=False, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
