//! Shaping oracles (Godot `test_text_server.cpp`, font loading and buffer invalidation).

use luna_text::{FontDb, GlyphFlags, Paragraph, TextStyle};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");

#[wasm_bindgen_test(unsupported = test)]
fn loading_fonts() {
    let mut db = FontDb::new();
    let ids = db.load(INTER.to_vec()).expect("loading font failed");
    assert_eq!(ids.len(), 1);
}

#[wasm_bindgen_test(unsupported = test)]
fn buffer_invalidation() {
    let mut db = FontDb::new();
    let font = db.load(INTER.to_vec()).unwrap()[0];

    let mut p = Paragraph::new();
    p.add_text("T", TextStyle::new(font, 16.0));
    assert_eq!(p.shape(&db).glyphs.len(), 1, "invalid glyph count");

    p.add_object([20.0, 20.0], 1);
    let shaped = p.shape(&db);
    assert_eq!(shaped.glyphs.len(), 2, "invalid glyph count");
    let object = &shaped.glyphs[1];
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
    assert_eq!(p.shape(&db).glyphs.len(), 3, "invalid glyph count");
}
