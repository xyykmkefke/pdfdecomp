#!/usr/bin/env python3
"""Run the Edge/Chromium extension E2E smoke suite.

Serves tests/fixtures over HTTP, launches a headless browser with the unpacked
extension loaded, resolves the extension id, then runs tests/e2e-extension.mjs.
Skips cleanly when no browser is available.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

from run_browser_e2e import find_browser, free_port, stop_process, wait_http

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "tests" / "fixtures"
EXTENSION = ROOT / "packages" / "shell-edge-ext"


def extension_id_for_path(path: Path) -> str:
    raw = str(path.resolve())
    data = raw.encode("utf-16-le" if os.name == "nt" else "utf-8")
    digest = hashlib.sha256(data).digest()[:16]
    return "".join(chr(ord("a") + (byte >> 4)) + chr(ord("a") + (byte & 15)) for byte in digest)


def read_targets(cdp_port: int) -> list[dict]:
    with urllib.request.urlopen(f"http://127.0.0.1:{cdp_port}/json/list", timeout=5) as response:
        return json.load(response)


def discover_extension_id(cdp_port: int, computed: str) -> str:
    targets = read_targets(cdp_port)
    candidates: set[str] = set()
    for target in targets:
        url = target.get("url", "")
        if url.startswith("chrome-extension://"):
            candidates.add(url.split("/")[2])
    if computed in candidates:
        return computed
    page = next((t for t in targets if t.get("type") == "page" and t.get("webSocketDebuggerUrl")), None)
    if not candidates or page is None:
        return computed
    try:
        from websockets.sync.client import connect
    except ImportError:
        return computed
    try:
        with connect(page["webSocketDebuggerUrl"], open_timeout=5, close_timeout=2) as ws:
            counter = 0

            def send(method: str, params: dict | None = None) -> dict:
                nonlocal counter
                counter += 1
                ws.send(json.dumps({"id": counter, "method": method, "params": params or {}}))
                while True:
                    message = json.loads(ws.recv(timeout=10))
                    if message.get("id") == counter:
                        return message

            send("Page.enable")
            send("Runtime.enable")
            for candidate in sorted(candidates):
                send("Page.navigate", {"url": f"chrome-extension://{candidate}/options.html"})
                time.sleep(0.8)
                response = send(
                    "Runtime.evaluate",
                    {"expression": "document.title + '|' + !!document.getElementById('bridgeUrl')", "returnByValue": True},
                )
                value = response.get("result", {}).get("result", {}).get("value")
                if isinstance(value, str) and "PdfDecomp" in value:
                    return candidate
    except Exception:
        pass
    return computed


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--browser", help="path to Chromium/Edge executable")
    parser.add_argument("--cdp-port", type=int, default=0, help="CDP port (0 picks a free port)")
    parser.add_argument("--extension-id", help="override computed unpacked extension id")
    args = parser.parse_args()

    browser = find_browser(args.browser or os.environ.get("CHROME_PATH"))
    if browser is None:
        print(json.dumps({"skipped": True, "reason": "no Chromium/Edge browser found"}, ensure_ascii=False, indent=2))
        return 0
    print(f"browser: {browser}")
    if not (EXTENSION / "manifest.json").is_file():
        print(f"missing extension manifest: {EXTENSION}", file=sys.stderr)
        return 1
    if not (FIXTURES / "paper_01.pdf").is_file():
        print(f"missing extension fixture: {FIXTURES / 'paper_01.pdf'}", file=sys.stderr)
        return 1

    cdp_port = args.cdp_port or free_port()
    http_port = free_port()
    profile = Path(tempfile.mkdtemp(prefix="pdfdecomp-extension-e2e-"))
    server = None
    browser_proc = None
    results = []
    try:
        base_url = f"http://127.0.0.1:{http_port}"
        server = subprocess.Popen(
            [sys.executable, "-m", "http.server", str(http_port), "--bind", "127.0.0.1", "--directory", str(FIXTURES)],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        browser_args = [
            str(browser),
            "--headless=new",
            f"--remote-debugging-port={cdp_port}",
            f"--user-data-dir={profile}",
            "--no-first-run",
            "--no-default-browser-check",
            "--window-size=1440,900",
            f"--disable-extensions-except={EXTENSION}",
            f"--load-extension={EXTENSION}",
            "about:blank",
        ]
        if os.name != "nt" and os.environ.get("CI"):
            browser_args[1:1] = ["--no-sandbox", "--disable-dev-shm-usage"]
        browser_log = profile / "browser.log"
        with browser_log.open("wb") as log_handle:
            browser_proc = subprocess.Popen(browser_args, stdout=log_handle, stderr=subprocess.STDOUT)
        if not wait_http(f"http://127.0.0.1:{cdp_port}/json/list", timeout=30) or not wait_http(base_url, timeout=15):
            print("browser CDP or fixture server did not become ready", file=sys.stderr)
            if browser_log.exists():
                print(browser_log.read_text(encoding="utf-8", errors="replace")[-2000:], file=sys.stderr)
            return 1

        extension_id = args.extension_id or discover_extension_id(cdp_port, extension_id_for_path(EXTENSION))
        print(f"extension id: {extension_id}")
        proc = subprocess.run(
            ["node", "tests/e2e-extension.mjs", str(cdp_port), str(http_port), extension_id],
            cwd=ROOT,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=240,
        )
        print(proc.stdout.strip())
        if proc.stderr.strip():
            print(proc.stderr.strip(), file=sys.stderr)
        results.append({"suite": "e2e-extension", "ok": proc.returncode == 0, "returncode": proc.returncode})
    finally:
        stop_process(browser_proc)
        stop_process(server)
        time.sleep(0.5)
        for _ in range(10):
            try:
                shutil.rmtree(profile)
                break
            except OSError:
                time.sleep(0.5)

    ok = bool(results) and all(item.get("ok") for item in results)
    print(json.dumps({"ok": ok, "results": results}, ensure_ascii=False, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
