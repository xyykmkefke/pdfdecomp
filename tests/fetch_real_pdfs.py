#!/usr/bin/env python3
"""Download the pinned real-world PDF regression corpus into tests/real_pdfs/.

The corpus stays out of git; each source URL is pinned by SHA-256 and size so
regression results are reproducible. Use --check to verify an existing corpus
without downloading.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_DEST = ROOT / "tests" / "real_pdfs"

SOURCES = [
    {
        "name": "arxiv_attention.pdf",
        "url": "https://arxiv.org/pdf/1706.03762",
        "size": 2215244,
        "sha256": "bdfaa68d8984f0dc02beaca527b76f207d99b666d31d1da728ee0728182df697",
    },
    {
        "name": "arxiv_bert.pdf",
        "url": "https://arxiv.org/pdf/1810.04805",
        "size": 775166,
        "sha256": "5692a5514787a8c6727b4ff3b726a3385798bc68e12138d1d4af83947e2acf6e",
    },
    {
        "name": "arxiv_gpt3.pdf",
        "url": "https://arxiv.org/pdf/2005.14165",
        "size": 6768044,
        "sha256": "97fd272f1fdfc18677462d0292f5fbf26ca86b4d1b485c2dba03269b643a0e83",
    },
    {
        "name": "arxiv_gpt4.pdf",
        "url": "https://arxiv.org/pdf/2303.08774",
        "size": 5245564,
        "sha256": "c33a66dadca2388d7b172d6293b00dc32b71110c6f38fafe0d41112e61be7774",
    },
    {
        "name": "arxiv_resnet.pdf",
        "url": "https://arxiv.org/pdf/1512.03385",
        "size": 819383,
        "sha256": "1e0651b6810ecba34a3dbc5b5b0209226f889004607c1f203540a48d64e5a93a",
    },
    {
        "name": "arxiv_rnn.pdf",
        "url": "https://arxiv.org/pdf/1409.0473",
        "size": 444482,
        "sha256": "84801c8410da51b449d379d2fa4939a416123f2c93991077a680f863026022a7",
    },
    {
        "name": "irs_1040.pdf",
        "url": "https://www.irs.gov/pub/irs-pdf/f1040.pdf",
        "size": 279773,
        "sha256": "b9c7d6f6027374fdd5dc4688bd9c8b1098084fabe719910aa2607c8e897ee2ef",
    },
    {
        "name": "irs_p15.pdf",
        "url": "https://www.irs.gov/pub/irs-pdf/p15.pdf",
        "size": 1897299,
        "sha256": "e7c28836faf33d732b88f5467ac689d9a3dbf0a14f75c7470c6d96902e7c6ff8",
    },
    {
        "name": "irs_w4.pdf",
        "url": "https://www.irs.gov/pub/irs-pdf/fw4.pdf",
        "size": 230832,
        "sha256": "46313fcddfb5c3f0d842c79f9a511e1aa61f5c561f02f7f29ed8e55aa43c269f",
    },
    {
        "name": "irs_w9.pdf",
        "url": "https://www.irs.gov/pub/irs-pdf/fw9.pdf",
        "size": 140815,
        "sha256": "2d420cbb4123dcf1fb82595b2359cfbb5d81f00b9df9d359fcc7af361d093f53",
    },
]


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def matches(path: Path, entry: dict) -> bool:
    return path.is_file() and path.stat().st_size == entry["size"] and sha256_file(path) == entry["sha256"]


def download(entry: dict, dest: Path) -> None:
    part = dest.with_name(dest.name + ".part")
    request = urllib.request.Request(entry["url"], headers={"User-Agent": "PdfDecomp-regression/1.0"})
    with urllib.request.urlopen(request, timeout=180) as response, part.open("wb") as handle:
        while True:
            chunk = response.read(1 << 20)
            if not chunk:
                break
            handle.write(chunk)
    size = part.stat().st_size
    digest = sha256_file(part)
    if size != entry["size"] or digest != entry["sha256"]:
        part.unlink(missing_ok=True)
        raise RuntimeError(f"checksum mismatch for {entry['name']}: size={size} sha256={digest}")
    part.replace(dest)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--dest", type=Path, default=DEFAULT_DEST)
    parser.add_argument("--only", nargs="+", metavar="NAME", help="download/check only these file names")
    parser.add_argument("--force", action="store_true", help="re-download even when local file matches")
    parser.add_argument("--check", action="store_true", help="verify existing files only; do not download")
    args = parser.parse_args()

    selected = SOURCES
    if args.only:
        wanted = set(args.only)
        unknown = wanted - {entry["name"] for entry in SOURCES}
        if unknown:
            print(f"unknown source names: {', '.join(sorted(unknown))}", file=sys.stderr)
            return 2
        selected = [entry for entry in SOURCES if entry["name"] in wanted]

    dest = args.dest
    if not args.check:
        dest.mkdir(parents=True, exist_ok=True)
    results = []
    failures = 0
    for entry in selected:
        path = dest / entry["name"]
        try:
            if matches(path, entry):
                status = "verified"
            elif args.check:
                raise RuntimeError("missing" if not path.exists() else "size/sha256 mismatch")
            elif path.exists() and not args.force:
                raise RuntimeError("local file differs from pinned source; pass --force to replace")
            else:
                download(entry, path)
                if not matches(path, entry):
                    raise RuntimeError("downloaded file failed verification")
                status = "downloaded"
            results.append({"file": entry["name"], "url": entry["url"], "status": status})
        except Exception as exc:  # noqa: BLE001
            failures += 1
            results.append({"file": entry["name"], "url": entry["url"], "status": "fail", "reason": str(exc)})
    print(json.dumps({"ok": failures == 0, "dest": str(dest), "results": results}, ensure_ascii=False, indent=2))
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
