"""Build compact static fallback fonts from the Windows Noto CJK variable fonts.

The generated fonts are bundled with PdfDecomp for Level-3 font fallback when the
Local Font Access API is unavailable. They contain ASCII, Latin-1, Latin Extended-A,
Greek, Cyrillic, CJK punctuation, full-width forms, common CJK ideographs and the
rare test glyphs used by the regression fixtures.
"""
from __future__ import annotations

import argparse
import os
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

RARE = "龘靐齉爩䶮"
# A compact working set: ASCII, Latin-1, CJK punctuation, full-width forms,
# the 3500 most frequent Chinese characters (from jieba's frequency dictionary
# when available) and the rare test glyphs.
UNICODE_RANGES = [
    (0x0020, 0x007E),
    (0x00A0, 0x00FF),
    (0x0100, 0x017F),
    (0x0370, 0x03FF),
    (0x0400, 0x04FF),
    (0x2000, 0x206F),
    (0x2190, 0x21FF),
    (0x2200, 0x22FF),
    (0x3000, 0x303F),
    (0xFF00, 0xFFEF),
]
FALLBACK_COMMON = (
    "的一是不了人我在有他这为之大来以个中上们到说国和地也子时道出而要于就下得可你年生自会那后能对着事其里所去行过家十用发天如然作方成者多日都三小军二无同么经法当起与好看学进种将还分此心前面又定见只主没公从"
)


def load_common_chars(limit: int = 3500) -> str:
    try:
        import collections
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
        return FALLBACK_COMMON


def build(src: Path, dst: Path, weight: int = 400) -> None:
    font = TTFont(str(src))
    if "fvar" in font:
        font = instantiateVariableFont(font, {"wght": weight}, inplace=False)
    family = "Noto Sans SC" if "Sans" in src.name else "Noto Serif SC"
    style = "Regular"
    full = f"{family} {style}"
    ps = f"{family.replace(' ', '')}-{style}"
    name_table = font["name"]
    for name_id, value in [(1, family), (2, style), (4, full), (6, ps), (16, family), (17, style)]:
        name_table.setName(value, name_id, 3, 1, 0x409)
        name_table.setName(value, name_id, 1, 0, 0)
    if "OS/2" in font:
        font["OS/2"].usWeightClass = weight
    options = subset.Options()
    options.name_IDs = ["*"]
    options.name_legacy = True
    options.name_languages = ["*"]
    options.layout_features = ["*"]
    options.notdef_outline = True
    options.recalc_bounds = True
    options.recalc_timestamp = False
    options.drop_tables += ["DSIG"]
    subsetter = subset.Subsetter(options=options)
    unicodes = set()
    for lo, hi in UNICODE_RANGES:
        unicodes.update(range(lo, hi + 1))
    unicodes.update(ord(c) for c in load_common_chars())
    unicodes.update(ord(c) for c in RARE)
    assets = Path(__file__).resolve().parent.parent / "assets"
    for charset_name in ("ocr-cjk.txt", "ocr-cjk-extra.txt"):
        charset = assets / charset_name
        if charset.exists():
            unicodes.update(
                ord(ch) for ch in charset.read_text(encoding="utf-8") if not ch.isspace()
            )
    fixture_script = Path(__file__).with_name("generate_fixtures.py")
    if fixture_script.exists():
        for ch in fixture_script.read_text(encoding="utf-8"):
            if "\u4e00" <= ch <= "\u9fff":
                unicodes.add(ord(ch))
    subsetter.populate(unicodes=unicodes)
    subsetter.subset(font)
    dst.parent.mkdir(parents=True, exist_ok=True)
    font.save(str(dst))
    print(f"{dst}: {dst.stat().st_size / 1024 / 1024:.2f} MiB")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out-dir", default="assets")
    parser.add_argument("--windows-fonts", default=r"C:\Windows\Fonts")
    args = parser.parse_args()
    fonts = Path(args.windows_fonts)
    out = Path(args.out_dir)
    build(fonts / "NotoSansSC-VF.ttf", out / "fallback-sans.ttf")
    build(fonts / "NotoSerifSC-VF.ttf", out / "fallback-serif.ttf")


if __name__ == "__main__":
    main()
