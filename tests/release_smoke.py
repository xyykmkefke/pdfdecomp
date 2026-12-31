#!/usr/bin/env python3
"""Release artifact smoke checks for PdfDecomp.

Verifies that the release directory, single-file HTML, WASM, Edge extension
viewer and desktop UI are present, consistent with SHA256SUMS, and within the
WASM size gate.
"""
from __future__ import annotations

import hashlib
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RELEASE = ROOT / "release"
WASM = ROOT / "packages" / "web-viewport" / "dist" / "assets" / "pdfdecomp_wasm_bg.wasm"
HTML = RELEASE / "paper_01.pdfdecomp.html"
_INSTALLERS = sorted(RELEASE.glob("PdfDecomp_*_x64-setup.exe"))
INSTALLER = _INSTALLERS[-1] if _INSTALLERS else RELEASE / "PdfDecomp_0.1.6_x64-setup.exe"
SUMS = RELEASE / "SHA256SUMS.txt"
EDGE_VIEWER = ROOT / "packages" / "shell-edge-ext" / "viewer.html"
EDGE_ASSETS = ROOT / "packages" / "shell-edge-ext" / "assets"
DESKTOP_UI = ROOT / "packages" / "shell-desktop" / "ui" / "index.html"

WASM_MIN_BYTES = 1_000_000
WASM_MAX_BYTES = 18_000_000
HTML_MIN_BYTES = 15_000_000


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    checks: list[dict[str, object]] = []

    def check(name: str, ok: bool, detail: str = "") -> None:
        checks.append({"name": name, "ok": ok, "detail": detail})

    for path in (INSTALLER, HTML, SUMS, WASM, EDGE_VIEWER, DESKTOP_UI):
        check(f"exists:{path.name}", path.exists(), str(path))
    if not all(c["ok"] for c in checks):
        print(json.dumps({"ok": False, "checks": checks}, ensure_ascii=False, indent=2))
        return 1

    wasm_size = WASM.stat().st_size
    html_size = HTML.stat().st_size
    installer_size = INSTALLER.stat().st_size
    check("wasm_size_gate", WASM_MIN_BYTES <= wasm_size <= WASM_MAX_BYTES, f"{wasm_size} bytes")
    check("html_size_gate", html_size >= HTML_MIN_BYTES, f"{html_size} bytes")
    check("installer_nonempty", installer_size > 1_000_000, f"{installer_size} bytes")

    sums: dict[str, str] = {}
    for line in SUMS.read_text(encoding="utf-8").splitlines():
        parts = line.strip().split()
        if len(parts) >= 2:
            sums[parts[-1]] = parts[0]
    for name, path in ((INSTALLER.name, INSTALLER), ("paper_01.pdfdecomp.html", HTML)):
        expected = sums.get(name)
        actual = sha256(path)
        check(f"sha256:{name}", expected == actual, f"expected={expected} actual={actual}")

    html = HTML.read_text(encoding="utf-8", errors="ignore")
    check("html_has_bundle_state", "__PDFDECOMP_BUNDLE_STATE__" in html)
    check("html_has_wasm_base64", "__PDFDECOMP_WASM_BASE64__" in html or "pdfdecomp_wasm" in html)
    check("html_has_hayro_api", "render_page_png" in html or "pdfdecomp_wasm_bg" in html)
    check("edge_assets_present", any(EDGE_ASSETS.glob("*.wasm")) and any(EDGE_ASSETS.glob("*.js")))
    check("desktop_ui_present", DESKTOP_UI.exists())

    ok = all(c["ok"] for c in checks)
    print(json.dumps({
        "ok": ok,
        "sizes": {
            "installer": installer_size,
            "html": html_size,
            "wasm": wasm_size,
        },
        "checks": checks,
    }, ensure_ascii=False, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
