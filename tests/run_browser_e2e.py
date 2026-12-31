#!/usr/bin/env python3
"""Run the local browser E2E smoke suite (editor, single-file, ONNX layout, bridge reconnect).

Starts a temporary HTTP server for packages/web-viewport/dist and a headless
Chromium/Edge CDP endpoint with a disposable profile, then runs the Node E2E
scripts and cleans everything up. Skips cleanly when no browser is available.
"""
from __future__ import annotations

import argparse
import functools
import http.server
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "packages" / "web-viewport" / "dist"
SINGLE_HTML = ROOT / "release" / "paper_01.pdfdecomp.html"
MODEL = DIST / "models" / "doclayout_yolo_docstructbench_imgsz1024.onnx"
REPAIRED_CJK_PDF = ROOT / "tests" / "e2e_out" / "scan_cjk_repaired.pdf"


def find_qpdf() -> Path | None:
    candidates = [os.environ.get("QPDF"), shutil.which("qpdf"), r"C:\Program Files\qpdf\bin\qpdf.exe"]
    for candidate in candidates:
        if candidate and Path(candidate).is_file():
            return Path(candidate)
    return None


def find_browser(explicit: str | None) -> Path | None:
    candidates = [explicit] if explicit else []
    if os.name == "nt":
        candidates += [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ]
    else:
        for name in ("google-chrome", "chromium", "chromium-browser", "microsoft-edge"):
            found = shutil.which(name)
            if found:
                candidates.append(found)
        candidates += [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ]
    for candidate in candidates:
        if candidate and Path(candidate).is_file():
            return Path(candidate)
    return None


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def wait_http(url: str, timeout: float = 20.0) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=2) as response:
                if response.status < 500:
                    return True
        except Exception:
            time.sleep(0.4)
    return False


def write_cjk_sample(path: Path) -> bool:
    try:
        from PIL import Image, ImageDraw, ImageFont
    except Exception:
        return False
    font = ImageFont.truetype(str(ROOT / "assets" / "fallback-sans.ttf"), 48)
    image = Image.new("RGB", (1400, 120), (248, 246, 240))
    ImageDraw.Draw(image).text((40, 30), "这是一段中文识别样例，包含标点符号。", font=font, fill=(30, 30, 35))
    path.parent.mkdir(parents=True, exist_ok=True)
    image.save(path)
    return True


def write_cjk_scan_pdf(
    path: Path,
    page_lines: tuple[tuple[str, ...], ...] = (
        ("中文扫描页面修补测试", "第二行中文识别内容", "PdfDecomp 2026"),
    ),
    blur: float = 0.0,
) -> bool:
    try:
        from PIL import Image, ImageDraw, ImageFilter, ImageFont
    except Exception:
        return False
    size = 36
    width, height = int(size * 60 * 0.707), size * 60
    font = ImageFont.truetype(str(ROOT / "assets" / "fallback-sans.ttf"), size)
    images = []
    for lines in page_lines:
        image = Image.new("RGB", (width, height), (248, 246, 240))
        draw = ImageDraw.Draw(image)
        y = int(height * 0.1)
        for line in lines:
            draw.text((int(width * 0.09), y), line, font=font, fill=(30, 30, 35))
            y += int(size * 2.4)
        images.append(image.filter(ImageFilter.GaussianBlur(blur)) if blur > 0 else image)
    path.parent.mkdir(parents=True, exist_ok=True)
    if len(images) == 1:
        images[0].save(path, "PDF", resolution=200.0)
    else:
        images[0].save(path, "PDF", resolution=200.0, save_all=True, append_images=images[1:])
    return True


def stop_process(proc: subprocess.Popen | None) -> None:
    if proc is None or proc.poll() is not None:
        return
    if os.name == "nt":
        subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"], capture_output=True)
    else:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--browser", help="path to Chromium/Edge executable")
    parser.add_argument("--cdp-port", type=int, default=0)
    parser.add_argument("--skip-editor", action="store_true")
    parser.add_argument("--skip-onnx", action="store_true")
    parser.add_argument("--skip-ocr-cjk", action="store_true")
    parser.add_argument("--skip-ocr-scan", action="store_true")
    parser.add_argument("--skip-bridge", action="store_true")
    args = parser.parse_args()

    browser = find_browser(args.browser)
    if browser is None:
        print(json.dumps({"skipped": True, "reason": "no Chromium/Edge browser found"}, ensure_ascii=False, indent=2))
        return 0
    if not (DIST / "index.html").is_file():
        print(f"missing web dist: run `node build.mjs --skip-wasm` first ({DIST})", file=sys.stderr)
        return 1

    http_port = free_port()
    bridge_port = free_port()
    cdp_port = args.cdp_port or free_port()
    profile = Path(tempfile.mkdtemp(prefix="pdfdecomp-browser-e2e-"))
    browser_log = profile / "browser.log"
    if REPAIRED_CJK_PDF.exists():
        REPAIRED_CJK_PDF.unlink()
    server = None
    server_thread = None
    browser_proc = None
    results = []
    browser_log_handle = None
    try:
        base_url = f"http://127.0.0.1:{http_port}"

        class QuietHandler(http.server.SimpleHTTPRequestHandler):
            def log_message(self, format, *args):
                pass

        class QuietServer(http.server.ThreadingHTTPServer):
            def handle_error(self, request, client_address):
                pass

        handler = functools.partial(QuietHandler, directory=str(DIST))
        server = QuietServer(("127.0.0.1", http_port), handler)
        server.daemon_threads = True
        server_thread = threading.Thread(target=server.serve_forever, daemon=True)
        server_thread.start()
        browser_log_handle = browser_log.open("wb")
        browser_proc = subprocess.Popen(
            [
                str(browser),
                "--headless=new",
                f"--remote-debugging-port={cdp_port}",
                f"--user-data-dir={profile}",
                "--no-first-run",
                "--no-default-browser-check",
                "--enable-unsafe-webgpu",
                "--window-size=1440,900",
                f"{base_url}/?src=/sample.pdf",
            ],
            stdout=subprocess.DEVNULL,
            stderr=browser_log_handle,
        )
        cdp_ready = wait_http(f"http://127.0.0.1:{cdp_port}/json/list", timeout=45)
        server_ready = wait_http(base_url, timeout=15)
        if not cdp_ready or not server_ready:
            print(f"browser CDP ready={cdp_ready} preview server ready={server_ready} browser={browser}", file=sys.stderr)
            browser_log_handle.flush()
            log_text = browser_log.read_text(encoding="utf-8", errors="replace")
            if log_text.strip():
                print("browser stderr tail:\n" + "\n".join(log_text.splitlines()[-20:]), file=sys.stderr)
            return 1

        qpdf = find_qpdf()
        encrypted_dist = DIST / "encrypted.pdf"
        if qpdf is not None:
            encrypted_out = ROOT / "tests" / "e2e_out" / "encrypted_empty.pdf"
            encrypted_out.parent.mkdir(parents=True, exist_ok=True)
            encrypt_proc = subprocess.run(
                [str(qpdf), "--encrypt", "", "owner", "256", "--", str(ROOT / "tests" / "fixtures" / "paper_01.pdf"), str(encrypted_out)],
                capture_output=True,
                text=True,
                errors="replace",
            )
            if encrypt_proc.returncode == 0:
                shutil.copyfile(encrypted_out, encrypted_dist)
            else:
                encrypted_dist.unlink(missing_ok=True)
        else:
            encrypted_dist.unlink(missing_ok=True)

        suites = []
        if not args.skip_editor:
            suites.append(("e2e-browser", ["node", "tests/e2e-browser.mjs", str(cdp_port), f"127.0.0.1:{http_port}"]))
        if SINGLE_HTML.is_file():
            suites.append(("e2e-single", ["node", "tests/e2e-single.mjs", str(cdp_port), str(SINGLE_HTML)]))
        else:
            results.append({"suite": "e2e-single", "ok": False, "reason": f"missing {SINGLE_HTML}"})
        if not args.skip_onnx and MODEL.is_file():
            suites.append(("e2e-onnx", ["node", "tests/e2e-onnx.mjs", str(cdp_port), base_url]))
        elif not args.skip_onnx:
            results.append({"suite": "e2e-onnx", "ok": True, "skipped": True, "reason": "model missing in dist"})
        if not args.skip_ocr_cjk:
            cjk_png = ROOT / "tests" / "e2e_out" / "ocr_cjk_sample.png"
            if write_cjk_sample(cjk_png):
                suites.append(("e2e-ocr-cjk", ["node", "tests/e2e-ocr-cjk.mjs", str(cdp_port), base_url, str(cjk_png)]))
            else:
                results.append({"suite": "e2e-ocr-cjk", "ok": True, "skipped": True, "reason": "Pillow unavailable"})
        if not args.skip_ocr_scan:
            scan_cmd = ["node", "tests/e2e-ocr-scan.mjs", str(cdp_port), base_url]
            cjk_pdf = ROOT / "tests" / "e2e_out" / "scan_cjk.pdf"
            batch_pdf = ROOT / "tests" / "e2e_out" / "scan_batch.pdf"
            lowconf_pdf = ROOT / "tests" / "e2e_out" / "scan_lowconf.pdf"
            if write_cjk_scan_pdf(cjk_pdf):
                shutil.copyfile(cjk_pdf, DIST / "scan_cjk.pdf")
                scan_cmd.append("/scan_cjk.pdf")
                if write_cjk_scan_pdf(
                    batch_pdf,
                    (
                        ("第一页中文批量识别", "批量 OCR 测试"),
                        ("第二页中文批量识别", "搜索文本层测试"),
                    ),
                ):
                    shutil.copyfile(batch_pdf, DIST / "scan_batch.pdf")
                    scan_cmd.append("/scan_batch.pdf")
                else:
                    scan_cmd.append("")
                if write_cjk_scan_pdf(
                    lowconf_pdf,
                    (("模糊扫描低置信度测试", "中文低置信度行提示"),),
                    blur=2.0,
                ):
                    shutil.copyfile(lowconf_pdf, DIST / "scan_lowconf.pdf")
                    scan_cmd.append("/scan_lowconf.pdf")
                else:
                    scan_cmd.append("")
            suites.append(("e2e-ocr-scan", scan_cmd))
        if not args.skip_bridge:
            suites.append(("e2e-bridge", ["node", "tests/e2e-bridge.mjs", str(cdp_port), base_url, str(bridge_port)]))

        for name, cmd in suites:
            proc = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=240)
            print(f"== {name} ==")
            print(proc.stdout.strip())
            if proc.stderr.strip():
                print(proc.stderr.strip(), file=sys.stderr)
            results.append({"suite": name, "ok": proc.returncode == 0, "returncode": proc.returncode})
        if REPAIRED_CJK_PDF.is_file():
            qpdf = find_qpdf()
            if qpdf is None:
                results.append({"suite": "ocr-scan-repaired-qpdf", "ok": True, "skipped": True, "reason": "qpdf unavailable"})
            else:
                proc = subprocess.run(
                    [str(qpdf), "--check", str(REPAIRED_CJK_PDF)],
                    capture_output=True,
                    text=True,
                    errors="replace",
                )
                results.append({"suite": "ocr-scan-repaired-qpdf", "ok": proc.returncode == 0})
    finally:
        if browser_log_handle is not None:
            browser_log_handle.close()
        stop_process(browser_proc)
        if server is not None:
            server.shutdown()
            server.server_close()
            if server_thread is not None:
                server_thread.join(timeout=5)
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
