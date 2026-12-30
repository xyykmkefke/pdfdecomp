"""Build the CJK OCR template character sets from jieba's frequency dictionary."""
from __future__ import annotations

import argparse
import collections
from pathlib import Path

CJK_PUNCTUATION = "，。！？；：、“”‘’（）《》【】"
FALLBACK_COMMON = (
    "的一是不了人我在有他这为之大来以个中上们到说国和地也子时道出而要于就下得可你年生自会那后能对着事其里所去行过家十用发天如然作方成者多日都三小军二无同么经法当起与好看学进种将还分此心前面又定见只主没公从"
)


def load_common_chars(limit: int = 2000) -> str:
    try:
        import jieba

        path = Path(jieba.__file__).parent / "dict.txt"
        freq = collections.Counter()
        with open(path, encoding="utf-8") as f:
            for line in f:
                parts = line.split()
                if len(parts) < 2:
                    continue
                word, count = parts[0], int(parts[1])
                for ch in word:
                    if "\u4e00" <= ch <= "\u9fff":
                        freq[ch] += count
        return "".join(ch for ch, _ in freq.most_common(limit))
    except Exception:
        return FALLBACK_COMMON[:limit]


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", default="assets/ocr-cjk.txt")
    parser.add_argument("--extra-out", default="assets/ocr-cjk-extra.txt")
    parser.add_argument("--limit", type=int, default=2000)
    parser.add_argument("--extra-limit", type=int, default=3500)
    args = parser.parse_args()
    common = load_common_chars(max(args.limit, args.extra_limit))
    primary = common[: args.limit] + CJK_PUNCTUATION
    extra = common[args.limit : args.extra_limit]
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(primary + "\n", encoding="utf-8")
    print(f"{out}: {len(primary)} chars")
    if args.extra_out:
        extra_out = Path(args.extra_out)
        extra_out.parent.mkdir(parents=True, exist_ok=True)
        extra_out.write_text(extra + "\n", encoding="utf-8")
        print(f"{extra_out}: {len(extra)} chars")


if __name__ == "__main__":
    main()
