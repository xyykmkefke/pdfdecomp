#!/usr/bin/env python3
"""Verify a published GitHub Release's assets against SHA256SUMS.txt.

Uses the authenticated GitHub CLI (`gh api`) so it works in the release workflow
and on developer machines without hitting unauthenticated API rate limits.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import sys
import time


def gh_api(endpoint: str, accept: str | None = None, timeout: int = 180) -> bytes:
    cmd = ["gh", "api", endpoint]
    if accept:
        cmd += ["-H", f"Accept: {accept}"]
    proc = subprocess.run(cmd, capture_output=True, timeout=timeout)
    if proc.returncode != 0:
        raise RuntimeError(proc.stderr.decode("utf-8", errors="replace").strip() or f"gh api failed: {endpoint}")
    return proc.stdout


def load_release(repo: str, tag: str, wait_seconds: float = 30.0) -> dict:
    deadline = time.monotonic() + wait_seconds
    last_error: Exception | None = None
    while time.monotonic() < deadline:
        try:
            release = json.loads(gh_api(f"repos/{repo}/releases/tags/{tag}").decode("utf-8"))
            if release.get("assets"):
                return release
        except Exception as err:  # noqa: BLE001
            last_error = err
        time.sleep(2)
    raise RuntimeError(f"release {repo}@{tag} not ready: {last_error}")


def parse_sums(text: str) -> dict[str, str]:
    sums: dict[str, str] = {}
    for line in text.splitlines():
        parts = line.strip().split()
        if len(parts) >= 2:
            digest = parts[0].lower()
            if len(digest) == 64 and all(c in "0123456789abcdef" for c in digest):
                sums[parts[-1]] = digest
    return sums


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY") or "xyykmkefke/pdfdecomp")
    parser.add_argument("--tag", default=os.environ.get("GITHUB_REF_NAME") or "v0.1.7")
    parser.add_argument("--wait", type=float, default=30.0)
    args = parser.parse_args()

    checks: list[dict[str, object]] = []

    def check(name: str, ok: bool, detail: str = "") -> None:
        checks.append({"name": name, "ok": ok, "detail": detail})

    try:
        release = load_release(args.repo, args.tag, args.wait)
    except Exception as err:  # noqa: BLE001
        print(json.dumps({"ok": False, "error": str(err)}, ensure_ascii=False, indent=2))
        return 1

    assets = {asset["name"]: asset for asset in release.get("assets", [])}
    check("release_has_assets", bool(assets), f"{len(assets)} assets")
    sums_asset = assets.get("SHA256SUMS.txt")
    check("has_sha256sums", sums_asset is not None)
    if sums_asset is None:
        print(json.dumps({"ok": False, "checks": checks}, ensure_ascii=False, indent=2))
        return 1

    try:
        sums_bytes = gh_api(
            f"repos/{args.repo}/releases/assets/{sums_asset['id']}",
            accept="application/octet-stream",
        )
        sums = parse_sums(sums_bytes.decode("utf-8"))
    except Exception as err:  # noqa: BLE001
        check("read_sha256sums", False, str(err))
        print(json.dumps({"ok": False, "checks": checks}, ensure_ascii=False, indent=2))
        return 1

    check("read_sha256sums", True, f"{len(sums)} entries")
    check("has_installer_entry", any(name.startswith("PdfDecomp_") and name.endswith("_x64-setup.exe") for name in sums))
    check("has_html_entry", any(name.endswith(".pdfdecomp.html") for name in sums))
    check("sums_lists_all_assets", set(sums) == set(assets) - {"SHA256SUMS.txt"}, f"sums={sorted(sums)} assets={sorted(assets)}")

    for name, expected in sorted(sums.items()):
        asset = assets.get(name)
        if asset is None:
            check(f"asset:{name}", False, "missing from release")
            continue
        api_digest = str(asset.get("digest") or "")
        if api_digest.startswith("sha256:"):
            actual = api_digest[7:].lower()
            ok = actual == expected
            check(f"asset:{name}", ok, f"size={asset.get('size')} sha256={actual} source=api-digest")
            continue
        try:
            payload = gh_api(
                f"repos/{args.repo}/releases/assets/{asset['id']}",
                accept="application/octet-stream",
            )
            actual = hashlib.sha256(payload).hexdigest()
            ok = actual == expected
            check(f"asset:{name}", ok, f"size={len(payload)} sha256={actual}")
        except Exception as err:  # noqa: BLE001
            check(f"asset:{name}", False, str(err))

    ok = all(bool(item["ok"]) for item in checks)
    print(json.dumps({"ok": ok, "repo": args.repo, "tag": args.tag, "checks": checks}, ensure_ascii=False, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
