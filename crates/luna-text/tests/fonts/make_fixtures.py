"""Regenerates the small font fixtures from the committed Inter and Noto Sans Hebrew files.

Run from anywhere: python3 make_fixtures.py  (needs fontTools and brotli)
"""

import os
import struct

# Reproducible head.modified timestamps.
os.environ.setdefault("SOURCE_DATE_EPOCH", "0")

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.t2CharStringPen import T2CharStringPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.subset import Options, Subsetter
from fontTools.ttLib import TTFont
from fontTools.ttLib.ttCollection import TTCollection

HERE = os.path.dirname(os.path.abspath(__file__))


def path(name):
    return os.path.join(HERE, name)


def subset(src, text):
    font = TTFont(path(src))
    font.flavor = None
    opts = Options()
    opts.name_IDs = ["*"]
    opts.layout_features = ["*"]
    opts.notdef_outline = True
    sub = Subsetter(opts)
    sub.populate(text=text)
    sub.subset(font)
    return font


def to_cff(tt):
    """Rebuilds a TrueType subset as a CFF-flavoured OpenType font."""
    glyph_order = tt.getGlyphOrder()
    glyph_set = tt.getGlyphSet()
    hmtx = tt["hmtx"]
    charstrings = {}
    for name in glyph_order:
        pen = T2CharStringPen(hmtx[name][0], glyph_set)
        glyph_set[name].draw(pen)
        charstrings[name] = pen.getCharString()
    fb = FontBuilder(tt["head"].unitsPerEm, isTTF=False)
    fb.setupGlyphOrder(glyph_order)
    fb.setupCharacterMap(tt.getBestCmap())
    ps_name = "InterSubset-Regular"
    fb.setupCFF(ps_name, {"FullName": "Inter Subset Regular"}, charstrings, {})
    fb.setupHorizontalMetrics({n: hmtx[n] for n in glyph_order})
    fb.setupHorizontalHeader(ascent=tt["hhea"].ascent, descent=tt["hhea"].descent)
    fb.setupNameTable({"familyName": "Inter Subset", "styleName": "Regular"})
    fb.setupOS2(usWeightClass=400, sTypoAscender=tt["OS/2"].sTypoAscender, sTypoDescender=tt["OS/2"].sTypoDescender)
    fb.setupPost(underlinePosition=tt["post"].underlinePosition, underlineThickness=tt["post"].underlineThickness)
    return fb.font


def variable_font():
    """One glyph 'A' whose advance grows from 500 to 900 along the wght axis."""
    fb = FontBuilder(1000, isTTF=True)
    order = [".notdef", "A"]
    fb.setupGlyphOrder(order)
    fb.setupCharacterMap({ord("A"): "A"})
    glyphs = {}
    for name in order:
        pen = TTGlyphPen(None)
        pen.moveTo((50, 0))
        pen.lineTo((50, 700))
        pen.lineTo((450, 700))
        pen.lineTo((450, 0))
        pen.closePath()
        glyphs[name] = pen.glyph()
    fb.setupGlyf(glyphs)
    fb.setupHorizontalMetrics({n: (500, 50) for n in order})
    fb.setupHorizontalHeader(ascent=800, descent=-200)
    fb.setupNameTable({"familyName": "Luna Var Test", "styleName": "Regular"})
    fb.setupOS2(usWeightClass=400, sTypoAscender=800, sTypoDescender=-200)
    fb.setupPost()
    fb.setupFvar([("wght", 100, 400, 900, "Weight")], [])
    from fontTools.ttLib.tables._g_l_y_f import GlyphCoordinates
    from fontTools.ttLib.tables.TupleVariation import TupleVariation

    # Four outline points plus four phantom points; only the right-side phantom point moves.
    deltas = [(0, 0)] * 4 + [(0, 0), (400, 0), (0, 0), (0, 0)]
    fb.setupGvar({"A": [TupleVariation({"wght": (0, 1.0, 1.0)}, deltas)], ".notdef": []})
    return fb.font


def placeholder_font():
    """An empty face the shaper runs over clusters it does not shape (objects, bitmap text)."""
    fb = FontBuilder(1000, isTTF=True)
    fb.setupGlyphOrder([".notdef"])
    fb.setupCharacterMap({})
    fb.setupGlyf({".notdef": TTGlyphPen(None).glyph()})
    fb.setupHorizontalMetrics({".notdef": (0, 0)})
    fb.setupHorizontalHeader(ascent=800, descent=-200)
    fb.setupNameTable({"familyName": "Luna Placeholder", "styleName": "Regular"})
    fb.setupOS2()
    fb.setupPost()
    return fb.font


def bmfont_text():
    return (
        'info face="Luna Bitmap" size=-16 bold=0 italic=0 charset="" unicode=1 stretchH=100 smooth=0 aa=1 padding=0,0,0,0 spacing=1,1\n'
        "common lineHeight=20 base=15 scaleW=64 scaleH=64 pages=1 packed=0 alphaChnl=0 redChnl=4 greenChnl=4 blueChnl=4\n"
        'page id=0 file="bitmap_0.png"\n'
        "chars count=3\n"
        "char id=65 x=0 y=0 width=9 height=12 xoffset=0 yoffset=3 xadvance=10 page=0 chnl=15\n"
        "char id=66 x=10 y=0 width=8 height=12 xoffset=1 yoffset=3 xadvance=9 page=0 chnl=15\n"
        "char id=32 x=0 y=0 width=0 height=0 xoffset=0 yoffset=0 xadvance=4 page=0 chnl=15\n"
        "kernings count=1\n"
        "kerning first=65 second=66 amount=-2\n"
    )


def bmfont_binary():
    out = bytearray(b"BMF\x03")

    def block(kind, payload):
        out.extend(struct.pack("<BI", kind, len(payload)))
        out.extend(payload)

    name = b"Luna Bitmap\x00"
    # fontSize, bitField (unicode), charSet, stretchH, aa, padding x4, spacing x2, outline
    block(1, struct.pack("<hBBHBBBBBBBB", -16, 1 << 6, 0, 100, 1, 0, 0, 0, 0, 1, 1, 0) + name)
    block(2, struct.pack("<HHHHHBBBBB", 20, 15, 64, 64, 1, 0, 0, 4, 4, 4))
    block(3, b"bitmap_0.png\x00")
    chars = [
        (65, 0, 0, 9, 12, 0, 3, 10),
        (66, 10, 0, 8, 12, 1, 3, 9),
        (32, 0, 0, 0, 0, 0, 0, 4),
    ]
    block(4, b"".join(struct.pack("<IHHHHhhhBB", *c, 0, 15) for c in chars))
    block(5, struct.pack("<IIh", 65, 66, -2))
    return bytes(out)


def main():
    latin = subset("Inter_Regular.woff2", "ABTabc &0")
    latin.save(path("inter_subset.ttf"))
    latin = TTFont(path("inter_subset.ttf"))
    latin.flavor = "woff"
    latin.save(path("inter_subset.woff"))
    to_cff(TTFont(path("inter_subset.ttf"))).save(path("inter_subset.otf"))

    hebrew = subset("NotoSansHebrew_Regular.woff2", "שלום")
    hebrew.save(path("hebrew_subset.ttf"))
    ttc = TTCollection()
    ttc.fonts = [TTFont(path("inter_subset.ttf")), TTFont(path("hebrew_subset.ttf"))]
    ttc.save(path("pair.ttc"))
    os.remove(path("hebrew_subset.ttf"))

    variable_font().save(path("variable.ttf"))
    placeholder_font().save(os.path.join(HERE, "..", "..", "src", "placeholder.ttf"))

    with open(path("bitmap.fnt"), "w") as f:
        f.write(bmfont_text())
    with open(path("bitmap_binary.fnt"), "wb") as f:
        f.write(bmfont_binary())


if __name__ == "__main__":
    main()
