//! Shaping oracles (Godot `test_text_server.cpp`, font loading and buffer invalidation).

use luna_text::{FontDb, Glyph, GlyphFlags, InlineAlign, Paragraph, ShapedText, TextStyle};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");

#[wasm_bindgen_test(unsupported = test)]
fn loading_fonts() {
    let mut db = FontDb::new();
    let ids = db.load(INTER.to_vec()).expect("loading font failed");
    assert_eq!(ids.len(), 1);
}

/// Glyphs from the text, without the zero-width break and justification points layout adds.
fn real(shaped: &ShapedText) -> Vec<&Glyph> {
    (shaped.glyphs.iter())
        .filter(|g| !g.flags.contains(GlyphFlags::VIRTUAL))
        .collect()
}

#[wasm_bindgen_test(unsupported = test)]
fn buffer_invalidation() {
    let mut db = FontDb::new();
    let font = db.load(INTER.to_vec()).unwrap()[0];

    let mut p = Paragraph::new();
    p.add_text("T", TextStyle::new(font, 16.0));
    assert_eq!(real(p.shape(&db)).len(), 1, "invalid glyph count");

    p.add_object([20.0, 20.0], 1, InlineAlign::default());
    let shaped = p.shape(&db);
    assert_eq!(real(shaped).len(), 2, "invalid glyph count");
    let object = real(shaped)[1];
    assert!(object.flags.contains(GlyphFlags::EMBEDDED_OBJECT));
    assert_eq!(
        (
            object.advance,
            object.font,
            object.cluster.clone(),
            object.span
        ),
        (20.0, None, 1..2, 1)
    );

    p.add_text("B", TextStyle::new(font, 16.0));
    assert_eq!(real(p.shape(&db)).len(), 3, "invalid glyph count");
}
