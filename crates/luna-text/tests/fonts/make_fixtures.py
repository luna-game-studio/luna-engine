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


def rect(pen, x0, y0, x1, y1):
    pen.moveTo((x0, y0))
    pen.lineTo((x0, y1))
    pen.lineTo((x1, y1))
    pen.lineTo((x1, y0))
    pen.closePath()


def color_base(order, cmap, outlines, family):
    """A 1000-unit font whose glyphs are the given rectangles (or empty)."""
    fb = FontBuilder(1000, isTTF=True)
    fb.setupGlyphOrder(order)
    fb.setupCharacterMap(cmap)
    glyphs = {}
    for name in order:
        pen = TTGlyphPen(None)
        for r in outlines.get(name, []):
            rect(pen, *r)
        glyphs[name] = pen.glyph()
    fb.setupGlyf(glyphs)
    # Left side bearings match the outlines, or TrueType loading shifts them.
    fb.setupHorizontalMetrics({n: (1000, min((r[0] for r in outlines.get(n, [])), default=0)) for n in order})
    fb.setupHorizontalHeader(ascent=1000, descent=0)
    fb.setupNameTable({"familyName": family, "styleName": "Regular"})
    fb.setupOS2(sTypoAscender=1000, sTypoDescender=0)
    fb.setupPost()
    return fb


def colr_font():
    """COLRv0 'A' (two solid layers) and COLRv1 'B'..'E' (linear, radial, sweep, composite)."""
    from fontTools.colorLib.builder import buildCOLR, buildCPAL
    from fontTools.ttLib.tables.otTables import CompositeMode, PaintFormat

    order = [".notdef", "square", "inner", "left", "A", "B", "C", "D", "E"]
    cmap = {ord(c): c for c in "ABCDE"}
    outlines = {
        "square": [(0, 0, 1000, 1000)],
        "inner": [(250, 250, 750, 750)],
        "left": [(0, 0, 500, 1000)],
    }
    for c in "ABCDE":
        outlines[c] = [(0, 0, 1000, 1000)]
    fb = color_base(order, cmap, outlines, "Luna Colr Test")

    def stops(*colors):
        n = len(colors) - 1
        return [{"StopOffset": i / n, "PaletteIndex": c, "Alpha": 1.0} for i, c in enumerate(colors)]

    def glyph(name, paint):
        return {"Format": PaintFormat.PaintGlyph, "Glyph": name, "Paint": paint}

    def solid(index, alpha=1.0):
        return {"Format": PaintFormat.PaintSolid, "PaletteIndex": index, "Alpha": alpha}

    colr = {
        "A": [("square", 0), ("inner", 2)],
        "B": glyph("square", {
            "Format": PaintFormat.PaintLinearGradient,
            "ColorLine": {"Extend": "pad", "ColorStop": stops(0, 2)},
            "x0": 0, "y0": 0, "x1": 1000, "y1": 0, "x2": 0, "y2": 1000,
        }),
        "C": glyph("square", {
            "Format": PaintFormat.PaintRadialGradient,
            "ColorLine": {"Extend": "reflect", "ColorStop": stops(1, 0)},
            "x0": 500, "y0": 500, "r0": 0, "x1": 500, "y1": 500, "r1": 300,
        }),
        "D": glyph("square", {
            "Format": PaintFormat.PaintSweepGradient,
            "ColorLine": {"Extend": "pad", "ColorStop": stops(0, 1, 2, 0)},
            "centerX": 500, "centerY": 500, "startAngle": 0, "endAngle": 360,
        }),
        "E": {
            "Format": PaintFormat.PaintComposite,
            "SourcePaint": {
                "Format": PaintFormat.PaintScaleAroundCenter,
                "scaleX": 0.5, "scaleY": 1.0, "centerX": 500, "centerY": 500,
                "Paint": glyph("square", solid(2, 0.5)),
            },
            "CompositeMode": CompositeMode.SRC_OVER,
            "BackdropPaint": glyph("left", solid(0)),
        },
    }
    fb.font["COLR"] = buildCOLR(colr)
    # Palette 0: red, green, blue; palette 1: cyan, magenta, yellow.
    fb.font["CPAL"] = buildCPAL([
        [(1.0, 0.0, 0.0, 1.0), (0.0, 1.0, 0.0, 1.0), (0.0, 0.0, 1.0, 1.0)],
        [(0.0, 1.0, 1.0, 1.0), (1.0, 0.0, 1.0, 1.0), (1.0, 1.0, 0.0, 1.0)],
    ])
    return fb.font


def quadrants_png():
    """16 x 16: red, green / blue, half-transparent white quadrants."""
    import io

    from PIL import Image

    img = Image.new("RGBA", (16, 16))
    for y in range(16):
        for x in range(16):
            img.putpixel((x, y), [(255, 0, 0, 255), (0, 255, 0, 255), (0, 0, 255, 255), (255, 255, 255, 128)][(y // 8) * 2 + x // 8])
    out = io.BytesIO()
    img.save(out, "PNG")
    return out.getvalue()


def sbix_font():
    """'A' is a 16 ppem sbix PNG drawn 2 px right of and 1 px below the origin."""
    from fontTools.ttLib import newTable
    from fontTools.ttLib.tables.sbixGlyph import Glyph
    from fontTools.ttLib.tables.sbixStrike import Strike

    order = [".notdef", "A"]
    font = color_base(order, {ord("A"): "A"}, {}, "Luna Sbix Test").font
    sbix = newTable("sbix")
    strike = Strike(ppem=16, resolution=72)
    strike.glyphs["A"] = Glyph(glyphName="A", graphicType="png ", imageData=quadrants_png(), originOffsetX=2, originOffsetY=-1)
    sbix.strikes[16] = strike
    font["sbix"] = sbix
    return font


def cbdt_font():
    """'A' is a 16 ppem CBDT PNG (format 17) with bearing (1, 14)."""
    order = [".notdef", "A"]
    font = color_base(order, {ord("A"): "A"}, {}, "Luna Cbdt Test").font
    image = quadrants_png()
    # CBDT: header, then one format-17 glyph: small metrics (h, w, bearingX, bearingY, advance), length, PNG.
    glyph = struct.pack(">BBbbBI", 16, 16, 1, 14, 16, len(image)) + image
    cbdt = struct.pack(">HH", 3, 0) + glyph
    # CBLC: header, one BitmapSize, one IndexSubTableArray entry, one format-1 IndexSubTable for glyph 1.
    line = struct.pack(">bbBbbbbbbbbb", 16, 0, 16, 1, 0, 0, 0, 0, 0, 0, 0, 0)
    array_offset = 8 + 48
    subtable = struct.pack(">HHI", 1, 17, 4) + struct.pack(">II", 0, len(glyph))
    array = struct.pack(">HHI", 1, 1, 8)
    size = struct.pack(">IIII", array_offset, len(array) + len(subtable), 1, 0) + line + line
    size += struct.pack(">HHBBBb", 1, 1, 16, 16, 32, 1)
    cblc = struct.pack(">HHI", 3, 0, 1) + size + array + subtable
    from fontTools.ttLib import newTable

    for tag, data in (("CBLC", cblc), ("CBDT", cbdt)):
        table = newTable(tag)
        table.decompile(data, font)
        font[tag] = table
    return font


def svg_font():
    """OT-SVG: 'A' a red left half and a blue circle, 'B' a red-to-blue gradient square, both in
    one document; 'C' a gzip-compressed document of its own (a green square)."""
    from fontTools.ttLib import newTable
    from fontTools.ttLib.tables.S_V_G_ import SVGDocument

    order = [".notdef", "A", "B", "C"]
    font = color_base(order, {ord(c): c for c in "ABC"}, {}, "Luna Svg Test").font
    ns = 'xmlns="http://www.w3.org/2000/svg"'
    shared = (
        f'<svg {ns}><defs><linearGradient id="g" x1="0" y1="0" x2="1000" y2="0" gradientUnits="userSpaceOnUse">'
        '<stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>'
        '<g id="glyph1"><rect x="0" y="-1000" width="500" height="1000" fill="#f00"/>'
        '<circle cx="750" cy="-500" r="250" fill="#00f"/></g>'
        '<g id="glyph2"><rect x="0" y="-1000" width="1000" height="1000" fill="url(#g)"/></g></svg>'
    )
    green = f'<svg {ns}><rect id="glyph3" x="0" y="-1000" width="1000" height="1000" fill="#0f0"/></svg>'
    svg = newTable("SVG ")
    svg.docList = [SVGDocument(shared, 1, 2, False), SVGDocument(green, 3, 3, True)]
    font["SVG "] = svg
    return font


def vertical_font():
    """Kana あいう and the ideographic full stop (with a 'vert' alternate in the top right) for
    vertical text, with vmtx; 'A' is Latin, drawn sideways; an ellipsis 800 units wide. Ascent
    880, descent 120."""
    from fontTools.feaLib.builder import addOpenTypeFeaturesFromString

    order = [".notdef", "a", "i", "u", "period", "period.vert", "A", "ellipsis"]
    cmap = {0x3042: "a", 0x3044: "i", 0x3046: "u", 0x3002: "period", ord("A"): "A", 0x2026: "ellipsis"}
    outlines = {
        "a": (100, -80, 900, 720),
        "i": (100, -80, 900, 720),
        "u": (100, -80, 900, 720),
        "period": (100, -80, 300, 120),
        "period.vert": (700, 520, 900, 720),
        "A": (100, 0, 500, 700),
        "ellipsis": (100, 0, 700, 100),
    }
    fb = FontBuilder(1000, isTTF=True)
    fb.setupGlyphOrder(order)
    fb.setupCharacterMap(cmap)
    glyphs = {}
    for name in order:
        pen = TTGlyphPen(None)
        if name in outlines:
            rect(pen, *outlines[name])
        glyphs[name] = pen.glyph()
    fb.setupGlyf(glyphs)
    advance = {n: {"A": 600, "ellipsis": 800}.get(n, 1000) for n in order}
    fb.setupHorizontalMetrics({n: (advance[n], outlines.get(n, (0,))[0]) for n in order})
    fb.setupHorizontalHeader(ascent=880, descent=-120)
    # Top side bearings put every glyph's vertical origin at the ascent.
    fb.setupVerticalMetrics({n: (1000, 880 - outlines[n][3] if n in outlines else 0) for n in order})
    fb.setupVerticalHeader(ascent=500, descent=-500)
    fb.setupNameTable({"familyName": "Luna Vertical Test", "styleName": "Regular"})
    fb.setupOS2(sTypoAscender=880, sTypoDescender=-120, usWinAscent=880, usWinDescent=120)
    fb.setupPost()
    addOpenTypeFeaturesFromString(
        fb.font,
        "languagesystem DFLT dflt; languagesystem kana dflt;\n"
        "feature vert { sub period by period.vert; } vert;\n",
    )
    return fb.font


def ebdt_font():
    """'A' is a 16 ppem 8-bit gray EBDT bitmap (format 1), 4 x 2 px with bearing (1, 2)."""
    order = [".notdef", "A"]
    font = color_base(order, {ord("A"): "A"}, {}, "Luna Ebdt Test").font
    pixels = bytes([0, 85, 170, 255, 255, 170, 85, 0])
    # Format 1: small metrics (height, width, bearingX, bearingY, advance), byte-aligned rows.
    glyph = struct.pack(">BBbbB", 2, 4, 1, 2, 6) + pixels
    ebdt = struct.pack(">HH", 2, 0) + glyph
    line = struct.pack(">bbBbbbbbbbbb", 16, 0, 16, 1, 0, 0, 0, 0, 0, 0, 0, 0)
    array_offset = 8 + 48
    subtable = struct.pack(">HHI", 1, 1, 4) + struct.pack(">II", 0, len(glyph))
    array = struct.pack(">HHI", 1, 1, 8)
    size = struct.pack(">IIII", array_offset, len(array) + len(subtable), 1, 0) + line + line
    # startGlyph, endGlyph, ppemX, ppemY, bitDepth 8, flags (horizontal).
    size += struct.pack(">HHBBBb", 1, 1, 16, 16, 8, 1)
    eblc = struct.pack(">HHI", 2, 0, 1) + size + array + subtable
    from fontTools.ttLib import newTable

    for tag, data in (("EBLC", eblc), ("EBDT", ebdt)):
        table = newTable(tag)
        table.decompile(data, font)
        font[tag] = table
    return font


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


# Sources outside the repository for the CJK and emoji subsets.
GODOT_FONTS = os.environ.get("GODOT_FONTS", "/tmp/claude-1000/godot-src/thirdparty/fonts")
NOTO_EMOJI = os.environ.get("NOTO_EMOJI", "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf")
NOTO_CJK = os.environ.get("NOTO_CJK", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc")


def subset_file(src, text, number=-1):
    font = TTFont(src, fontNumber=number)
    font.flavor = None
    opts = Options()
    opts.name_IDs = ["*"]
    opts.layout_features = ["*"]
    opts.notdef_outline = True
    sub = Subsetter(opts)
    sub.populate(text=text)
    sub.subset(font)
    return font


def cjk_emoji_subsets():
    """A few ideographs of Droid Sans Fallback (Godot's CJK fallback) and two Noto Color Emoji
    bitmaps, for the UI text goldens."""
    subset_file(os.path.join(GODOT_FONTS, "DroidSansFallback.woff2"), "你好世界").save(path("cjk_subset.ttf"))
    subset_file(NOTO_EMOJI, "\U0001F600\u2764").save(path("emoji_subset.ttf"))


def cjk_name_subset():
    """A language menu's name for Simplified Chinese, from Noto Sans CJK SC (face 2 of the
    collection): CFF outlines."""
    subset_file(NOTO_CJK, "简体中文", 2).save(path("cjk_sc_subset.otf"))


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

    colr_font().save(path("colr.ttf"))
    sbix_font().save(path("sbix.ttf"))
    cbdt_font().save(path("cbdt.ttf"))
    ebdt_font().save(path("ebdt.ttf"))
    svg_font().save(path("svg.ttf"))
    vertical_font().save(path("vertical.ttf"))

    cjk_emoji_subsets()
    cjk_name_subset()

    with open(path("bitmap.fnt"), "w") as f:
        f.write(bmfont_text())
    with open(path("bitmap_binary.fnt"), "wb") as f:
        f.write(bmfont_binary())


if __name__ == "__main__":
    main()
