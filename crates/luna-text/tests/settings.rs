//! Per-font settings: variations, features, embolden, spacing, baseline offset, transform.

use luna_text::{FontDb, FontId, FontSettings, Paragraph, ShapedText, Spacing, TextStyle};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");
const VARIABLE: &[u8] = include_bytes!("fonts/variable.ttf");

fn shape(db: &FontDb, text: &str, style: TextStyle) -> ShapedText {
    let mut p = Paragraph::new();
    p.add_text(text, style);
    p.shape(db).clone()
}

fn load(bytes: &[u8]) -> (FontDb, FontId) {
    let mut db = FontDb::new();
    let id = db.load(bytes.to_vec()).unwrap()[0];
    (db, id)
}

#[wasm_bindgen_test(unsupported = test)]
fn variation_coordinates_change_advances() {
    let (mut db, font) = load(VARIABLE);
    // The test font's 'A' advance runs from 500 units at wght 400 to 900 at wght 900.
    assert_eq!(shape(&db, "A", TextStyle::new(font, 10.0)).glyphs[0].advance, 5.0);
    let heavy = db.derive(font);
    db.set_settings(heavy, FontSettings {
        variations: vec![(*b"wght", 900.0)],
        ..Default::default()
    });
    assert_eq!(shape(&db, "A", TextStyle::new(heavy, 10.0)).glyphs[0].advance, 9.0);
    assert_eq!(shape(&db, "A", TextStyle::new(font, 10.0)).glyphs[0].advance, 5.0);
}

#[wasm_bindgen_test(unsupported = test)]
fn font_features_apply_and_span_features_override_them() {
    let (mut db, font) = load(INTER);
    let plain = shape(&db, "0", TextStyle::new(font, 16.0)).glyphs[0].id;

    let slashed = db.derive(font);
    db.set_settings(slashed, FontSettings {
        features: vec![(*b"zero", 1)],
        ..Default::default()
    });
    let zero = shape(&db, "0", TextStyle::new(slashed, 16.0)).glyphs[0].id;
    assert_ne!(zero, plain, "zero feature selects the slashed zero");

    let mut style = TextStyle::new(font, 16.0);
    style.features = vec![(*b"zero", 1)];
    assert_eq!(shape(&db, "0", style).glyphs[0].id, zero);

    let mut style = TextStyle::new(slashed, 16.0);
    style.features = vec![(*b"zero", 0)];
    assert_eq!(shape(&db, "0", style).glyphs[0].id, plain);
}
