#!/usr/bin/env python3
"""Makes `assets/fonts/NotoSansCJKsc-Regular-subset.woff2`, the demo's Chinese font, from the
Simplified Chinese face of the system's Noto Sans CJK collection (made from Noto CJK 2.004 in
Debian's fonts-noto-cjk 1:20240730+repack1-1build1):

    python3 examples/fps-and-replay/scripts/cut_chinese_font.py \
        /usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc

It reads the string tables when it runs, so it is run again whenever a table gains a character
GB 2312 lacks; the demo's test `every_chinese_character_of_the_tables_is_in_the_packed_font`
fails until it is.

It keeps GB 2312 (6,763 hanzi and 682 symbols), the base set a packed font keeps (ASCII, CJK
punctuation, full-width forms, quotes, dashes and the bullet) and every character of the demo,
luna-ui and luna-ui-kit's string tables, with fontTools' default layout features less those for other
regions' forms (`locl`) and vertical text. The cooker cuts fonts with TrueType outlines only, so
the face's CFF outlines are converted to quadratic curves (within one font unit) before it is
written as WOFF2. Needs fontTools with brotli (made with fontTools 4.65.0).
"""

import sys
from pathlib import Path

from fontTools import subset
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTCollection, newTable

DEMO = Path(__file__).resolve().parent.parent
REPO = DEMO.parent.parent
OUT = DEMO / "assets/fonts/NotoSansCJKsc-Regular-subset.woff2"
TABLES = [
    DEMO / "assets/strings/en.strings",
    DEMO / "assets/strings/zh-CN.strings",
    REPO / "crates/luna-ui/strings/en.strings",
    REPO / "crates/luna-ui/strings/zh-CN.strings",
    REPO / "crates/luna-ui-kit/strings/en.strings",
    REPO / "crates/luna-ui-kit/strings/zh-CN.strings",
]


def gb2312():
    chars = set()
    for hi in range(0xA1, 0xF8):
        for lo in range(0xA1, 0xFF):
            try:
                chars.add(bytes([hi, lo]).decode("gb2312"))
            except UnicodeDecodeError:
                pass
    return chars


def base_set():
    ranges = [(0x20, 0x7E), (0x3000, 0x303F), (0xFF01, 0xFF5E)]
    chars = {chr(c) for a, b in ranges for c in range(a, b + 1)}
    return chars | set("‘’“”…·—•­ـ")


def to_truetype(font):
    """Replaces the CFF outlines of `font` with TrueType ones."""
    order = font.getGlyphOrder()
    glyphs = font.getGlyphSet()
    glyf = font["glyf"] = newTable("glyf")
    font["loca"] = newTable("loca")
    glyf.glyphOrder = order
    glyf.glyphs = {}
    for name in order:
        pen = TTGlyphPen(glyphs)
        glyphs[name].draw(Cu2QuPen(pen, 1.0, reverse_direction=True))
        glyf.glyphs[name] = pen.glyph()
    del font["CFF "]
    if "VORG" in font:
        del font["VORG"]
    glyf.compile(font)
    hmtx = font["hmtx"]
    for name, g in glyf.glyphs.items():
        hmtx[name] = (hmtx[name][0], getattr(g, "xMin", 0))
    maxp = font["maxp"] = newTable("maxp")
    maxp.tableVersion = 0x00010000
    for field in (
        "maxZones maxTwilightPoints maxStorage maxFunctionDefs maxInstructionDefs "
        "maxStackElements maxSizeOfInstructions maxComponentElements"
    ).split():
        setattr(maxp, field, 0)
    maxp.maxZones = 1
    font["post"].formatType = 3.0
    font.sfntVersion = "\x00\x01\x00\x00"


def main(collection):
    faces = TTCollection(collection).fonts
    font = next(f for f in faces if f["name"].getDebugName(4) == "Noto Sans CJK SC")
    chars = gb2312() | base_set()
    for table in TABLES:
        chars |= set(table.read_text(encoding="utf-8"))
    chars = {c for c in chars if ord(c) >= 0x20}
    options = subset.Options()
    options.desubroutinize = True
    # Simplified Chinese drawn horizontally: no other region's forms, no vertical ones.
    dropped = {"locl", "vert", "vrt2", "vhal", "vpal", "vkrn", "valt", "vchw"}
    options.layout_features = [f for f in options.layout_features if f not in dropped]
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=sorted(ord(c) for c in chars))
    subsetter.subset(font)
    to_truetype(font)
    font.flavor = "woff2"
    font.save(OUT)
    print(f"{OUT}: {len(font.getGlyphOrder())} glyphs, {OUT.stat().st_size} bytes")


if __name__ == "__main__":
    main(sys.argv[1])
