//! BMFont bitmap fonts, text and binary descriptors.

use luna_text::{BitmapGlyph, FontDb};
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test(unsupported = test)]
fn text_and_binary_descriptors_load_the_same_font() {
    for (name, bytes) in [
        ("text", &include_bytes!("fonts/bitmap.fnt")[..]),
        ("binary", &include_bytes!("fonts/bitmap_binary.fnt")[..]),
    ] {
        let mut db = FontDb::new();
        let ids = db.load(bytes.to_vec()).expect(name);
        assert_eq!(ids.len(), 1, "{name}");
        let font = ids[0];

        assert_eq!(db.info(font).family, "Luna Bitmap", "{name}");
        assert_eq!(db.info(font).weight, 400, "{name}");

        // ascent = base, descent = lineHeight - base, at the native size 16.
        let m = db.metrics(font, 16.0);
        assert_eq!((m.ascent, m.descent, m.height), (15.0, 5.0, 20.0), "{name}");
        // Other sizes scale fractionally.
        let m = db.metrics(font, 32.0);
        assert_eq!((m.ascent, m.descent), (30.0, 10.0), "{name}");

        assert_eq!(db.glyph_index(font, 'A'), 65, "{name}");
        assert_eq!(db.glyph_index(font, 'z'), 0, "{name}");

        let bitmap = db.bitmap(font).expect(name);
        assert_eq!(bitmap.size, 16, "{name}");
        assert_eq!(bitmap.pages, vec!["bitmap_0.png".to_string()], "{name}");
        assert_eq!(
            bitmap.glyphs[&66],
            BitmapGlyph {
                page: 0,
                uv: [10.0, 0.0, 8.0, 12.0],
                // yoffset is measured from the line top; stored from the baseline.
                offset: [1.0, -12.0],
                advance: 9.0,
            },
            "{name}"
        );
        assert_eq!(bitmap.kerning[&(65, 66)], -2.0, "{name}");
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn bitmap_with_negative_advance_uses_width_plus_one() {
    let fnt = "info face=\"N\" size=10 unicode=1\ncommon lineHeight=12 base=9\nchar id=65 x=0 y=0 width=6 height=8 xoffset=0 yoffset=1 xadvance=-1 page=0\n";
    let mut db = FontDb::new();
    let font = db.load(fnt.as_bytes().to_vec()).unwrap()[0];
    assert_eq!(db.bitmap(font).unwrap().glyphs[&65].advance, 7.0);
}
