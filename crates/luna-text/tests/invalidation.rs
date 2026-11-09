//! Shaped paragraphs go stale when a font of their stacks changes, and only then.

use luna_text::{FontDb, FontSettings, Paragraph, TextStyle};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");
const HEBREW: &[u8] = include_bytes!("fonts/NotoSansHebrew_Regular.woff2");

#[wasm_bindgen_test(unsupported = test)]
fn changing_a_font_reshapes_paragraphs_using_it() {
    let mut db = FontDb::new();
    let inter = db.load(INTER.to_vec()).unwrap()[0];
    let mut p = Paragraph::new();
    p.add_text("A", TextStyle::new(inter, 16.0));
    let plain = p.shape(&db).glyphs[0].advance;
    assert!(!p.is_stale(&db));

    db.set_settings(
        inter,
        FontSettings {
            embolden: 1.0,
            ..Default::default()
        },
    );
    assert!(p.is_stale(&db));
    assert_eq!(p.shape(&db).glyphs[0].advance, plain + 0.25);
    assert!(!p.is_stale(&db));
}

#[wasm_bindgen_test(unsupported = test)]
fn changing_a_fallback_reshapes_and_unrelated_fonts_do_not() {
    let mut db = FontDb::new();
    let inter = db.load(INTER.to_vec()).unwrap()[0];
    let hebrew = db.load(HEBREW.to_vec()).unwrap()[0];
    let middle = db.derive(inter);
    let unrelated = db.derive(inter);
    db.set_fallbacks(inter, &[middle]).unwrap();

    let mut p = Paragraph::new();
    p.add_text("\u{05e9}", TextStyle::new(inter, 16.0));
    assert_eq!(p.shape(&db).glyphs[0].font, None, "no face has shin yet");

    db.set_settings(unrelated, FontSettings::default());
    assert!(!p.is_stale(&db));

    // A fallback of a fallback changes the stack.
    db.set_fallbacks(middle, &[hebrew]).unwrap();
    assert!(p.is_stale(&db));
    assert_eq!(p.shape(&db).glyphs[0].font, Some(hebrew));
}

#[wasm_bindgen_test(unsupported = test)]
fn the_last_shaping_is_read_without_reshaping_even_when_stale() {
    let mut db = FontDb::new();
    let inter = db.load(INTER.to_vec()).unwrap()[0];
    let mut p = Paragraph::new();
    p.add_text("A", TextStyle::new(inter, 16.0));
    assert!(p.shaped().is_none());
    let plain = p.shape(&db).glyphs[0].advance;
    db.set_settings(
        inter,
        FontSettings {
            embolden: 1.0,
            ..Default::default()
        },
    );
    assert!(p.is_stale(&db));
    assert_eq!(p.shaped().unwrap().glyphs[0].advance, plain);
}
