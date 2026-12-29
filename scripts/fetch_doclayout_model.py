#!/usr/bin/env python3
"""Download the optional DocLayout-YOLO ONNX model for PdfDecomp.

Default source: ModelScope mirror (accessible in mainland China), fallback to
Hugging Face. The model is not committed to git; place it under models/.
"""
from __future__ import annotations

import argparse
import hashlib
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT = ROOT / "models" / "doclayout_yolo_docstructbench_imgsz1024.onnx"
URLS = [
    "https://www.modelscope.cn/models/AI-ModelScope/DocLayout-YOLO-DocStructBench-onnx/resolve/master/doclayout_yolo_docstructbench_imgsz1024.onnx",
    "https://huggingface.co/wybxc/DocLayout-YOLO-DocStructBench-onnx/resolve/main/doclayout_yolo_docstructbench_imgsz1024.onnx",
]


def download(url: str, out: Path) -> None:
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_suffix(out.suffix + ".part")
    req = urllib.request.Request(url, headers={"User-Agent": "PdfDecomp-model-fetch/1.0"})
    with urllib.request.urlopen(req, timeout=60) as resp, tmp.open("wb") as fh:
        total = int(resp.headers.get("Content-Length") or 0)
        done = 0
        while True:
            chunk = resp.read(1 << 20)
            if not chunk:
                break
            fh.write(chunk)
            done += len(chunk)
            if total:
                pct = done * 100 / total
                print(f"\r  {done / 1e6:.1f}/{total / 1e6:.1f} MB ({pct:.0f}%)", end="", flush=True)
            else:
                print(f"\r  {done / 1e6:.1f} MB", end="", flush=True)
    print()
    tmp.replace(out)


def main() -> int:
    parser = argparse.ArgumentParser(description="Fetch DocLayout-YOLO ONNX model")
    parser.add_argument("--url", default="", help="override model URL")
    parser.add_argument("--out", default=str(DEFAULT_OUT))
    parser.add_argument("--sha256", default="", help="expected SHA-256 (optional)")
    parser.add_argument("--force", action="store_true")
    args = parser.parse_args()
    out = Path(args.out)
    if out.exists() and not args.force:
        print(f"already exists: {out} ({out.stat().st_size} bytes)")
        return 0
    urls = [args.url] if args.url else URLS
    last_err: Exception | None = None
    for url in urls:
        try:
            print(f"downloading {url}")
            download(url, out)
            break
        except Exception as err:  # noqa: BLE001
            last_err = err
            print(f"  failed: {err}")
    else:
        print(f"all sources failed: {last_err}", file=sys.stderr)
        return 1
    size = out.stat().st_size
    if size < 10_000_000:
        print(f"downloaded file too small: {size} bytes", file=sys.stderr)
        return 1
    digest = hashlib.sha256(out.read_bytes()).hexdigest()
    print(f"saved {out} ({size} bytes)")
    print(f"sha256 {digest}")
    if args.sha256 and digest.lower() != args.sha256.lower():
        print("sha256 mismatch", file=sys.stderr)
        return 1
    out.with_suffix(out.suffix + ".sha256").write_text(f"{digest}  {out.name}\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
