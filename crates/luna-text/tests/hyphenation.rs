//! Hyphenation by Knuth-Liang patterns, beyond soft hyphens in the text.

use std::sync::Arc;

use luna_text::{BreakFlags, FontDb, FontId, GlyphFlags, Hyphenator, Paragraph, TextStyle};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");

/// The patterns of Liang's thesis that hyphenate "hy-phen-ation".
const PATTERNS: &str = "hy3ph he2n hena4 hen5at 1na n2at 1tio 2io o2n";

fn load() -> (FontDb, FontId) {
    let mut db = FontDb::new();
    let id = db.load(INTER.to_vec()).unwrap()[0];
    (db, id)
}

fn width(db: &FontDb, font: FontId, text: &str) -> f32 {
    let mut p = Paragraph::new();
    p.add_text(text, TextStyle::new(font, 16.0));
    p.shape(db).width
}

#[wasm_bindgen_test(unsupported = test)]
fn patterns_allow_breaks_at_odd_values() {
    let h = Hyphenator::new(PATTERNS, "");
    assert_eq!(h.hyphenate("hyphenation"), [2, 6]);
    assert_eq!(h.hyphenate("Hyphenation"), [2, 6]);
    // Exceptions replace the patterns for their word.
    let h = Hyphenator::new(PATTERNS, "hyphena-tion");
    assert_eq!(h.hyphenate("hyphenation"), [7]);
    // At least two characters stay before a break and three after it.
    let h = Hyphenator::new("1b 1c 1d 1e", "");
    assert_eq!(h.hyphenate("abcde"), [2]);
}

#[wasm_bindgen_test(unsupported = test)]
fn a_hyphenated_span_breaks_inside_words_and_shows_the_hyphen() {
    let (db, font) = load();
    let hyphenated = width(&db, font, "hyphen") + width(&db, font, "-");
    let fits = hyphenated + 0.25;
    let flags = BreakFlags::MANDATORY | BreakFlags::WORD_BOUND;

    let mut plain = Paragraph::new();
    plain.add_text("hyphenation", TextStyle::new(font, 16.0));
    let lines = plain.shape(&db).line_breaks(&db, &[fits], flags);
    assert_eq!((lines.len(), &lines[0]), (1, &(0..11)));

    let mut style = TextStyle::new(font, 16.0);
    style.hyphenation = Some(Arc::new(Hyphenator::new(PATTERNS, "")));
    let mut p = Paragraph::new();
    p.add_text("hyphenation", style);
    let shaped = p.shape(&db).clone();
    assert_eq!(shaped.line_breaks(&db, &[fits], flags), [0..6, 6..11]);
    // Unbroken, the hyphenation points draw nothing.
    assert_eq!(shaped.width, width(&db, font, "hyphenation"));
    let line = shaped.substr(&db, 0..6);
    let last = line.glyphs.last().unwrap();
    assert!(last.flags.contains(GlyphFlags::SOFT_HYPHEN));
    assert_ne!(last.id, 0);
    // Inter has no soft hyphen glyph: the hyphen-minus stands in.
    assert!((line.width - hyphenated).abs() < 0.01);
}
