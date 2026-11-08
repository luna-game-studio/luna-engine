//! Carets, selection, hit testing and cursor movement on shaped text.

use luna_text::{Direction, FontDb, FontId, GlyphFlags, Paragraph, ShapedText, TextStyle};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");
const HEBREW: &[u8] = include_bytes!("fonts/NotoSansHebrew_Regular.woff2");

fn setup() -> (FontDb, FontId) {
    let mut db = FontDb::new();
    let inter = db.load(INTER.to_vec()).unwrap()[0];
    let hebrew = db.load(HEBREW.to_vec()).unwrap()[0];
    db.set_fallbacks(inter, &[hebrew]).unwrap();
    (db, inter)
}

fn shaped(db: &FontDb, font: FontId, text: &str) -> ShapedText {
    let mut p = Paragraph::new();
    p.add_text(text, TextStyle::new(font, 16.0));
    p.shape(db).clone()
}

/// Left edge of every glyph, in visual order.
fn edges(s: &ShapedText) -> Vec<f32> {
    let mut x = 0.0;
    s.glyphs
        .iter()
        .map(|g| {
            let left = x;
            x += g.width();
            left
        })
        .collect()
}

#[wasm_bindgen_test(unsupported = test)]
fn carets_sit_between_graphemes() {
    let (db, font) = setup();
    let s = shaped(&db, font, "abc");
    let x = edges(&s);
    let c = s.carets(1);
    let (lead, trail) = (c.leading.unwrap(), c.trailing.unwrap());
    assert_eq!((lead.x, trail.x), (x[1], x[1]));
    assert!(!lead.rtl && !trail.rtl);
    // A caret inside the text is half the line high on each side, full height at the ends.
    let full = s.ascent + s.descent;
    assert_eq!((lead.height, trail.height), (full / 2.0, full / 2.0));
    assert_eq!(s.carets(0).trailing.unwrap().height, full);
    assert!(s.carets(0).leading.is_none());
    assert_eq!(s.carets(3).leading.unwrap().x, s.width);
}

#[wasm_bindgen_test(unsupported = test)]
fn split_carets_at_a_direction_change() {
    let (db, font) = setup();
    // "ab" then shin, lamed: visual a b lamed shin.
    let s = shaped(&db, font, "ab\u{05e9}\u{05dc}");
    let x = edges(&s);
    let c = s.carets(2);
    let (lead, trail) = (c.leading.unwrap(), c.trailing.unwrap());
    assert_eq!(lead.x, x[2], "after b");
    assert!(!lead.rtl);
    assert_eq!(trail.x, s.width, "before shin, at its right edge");
    assert!(trail.rtl);
}

#[wasm_bindgen_test(unsupported = test)]
fn selection_covers_the_selected_graphemes() {
    let (db, font) = setup();
    let s = shaped(&db, font, "abcd");
    let x = edges(&s);
    assert_eq!(s.selection(1, 3), vec![x[1]..x[3]]);
    assert_eq!(s.selection(3, 1), vec![x[1]..x[3]]);
    assert!(s.selection(2, 2).is_empty());

    // Mixed directions select a range per visual piece.
    let s = shaped(&db, font, "ab\u{05e9}\u{05dc}");
    let x = edges(&s);
    assert_eq!(s.selection(1, 3), vec![x[1]..x[2], x[3]..s.width]);
}

#[wasm_bindgen_test(unsupported = test)]
fn hit_tests_place_the_caret_at_the_nearer_edge() {
    let (db, font) = setup();
    let s = shaped(&db, font, "abc");
    let x = edges(&s);
    assert_eq!(s.hit_test_position(-5.0), Some(0));
    assert_eq!(s.hit_test_position(s.width + 5.0), Some(3));
    assert_eq!(s.hit_test_position(x[1] + 1.0), Some(1));
    assert_eq!(s.hit_test_position(x[2] - 1.0), Some(2));
    assert_eq!(s.hit_test_grapheme(x[1] + 1.0), Some(1));
    assert_eq!(s.hit_test_grapheme(s.width + 1.0), None);

    let s = shaped(&db, font, "\u{05e9}\u{05dc}");
    // Right-to-left: the left edge is the end.
    assert_eq!(s.hit_test_position(-5.0), Some(2));
    assert_eq!(s.hit_test_position(s.width - 1.0), Some(0));
}

#[wasm_bindgen_test(unsupported = test)]
fn cursor_moves_by_grapheme() {
    let (db, font) = setup();
    let s = shaped(&db, font, "e\u{301}x");
    assert_eq!(s.next_grapheme_pos(0), 2);
    assert_eq!(s.prev_grapheme_pos(2), 0);
    assert_eq!(s.next_character_pos(0), 2);
    assert_eq!(s.prev_character_pos(3), 2);
    assert_eq!(s.closest_character_pos(1), 0, "ties go to the previous");
    let x = s.glyphs.iter().position(|g| g.cluster.start == 2).unwrap();
    assert_eq!(s.grapheme_bounds(0), Some(0.0..edges(&s)[x]));
}

#[wasm_bindgen_test(unsupported = test)]
fn words_and_dominant_direction() {
    let (db, font) = setup();
    let s = shaped(&db, font, "one, two \u{05e9}\u{05dc}");
    assert_eq!(
        s.word_breaks(
            GlyphFlags::SPACE | GlyphFlags::PUNCTUATION,
            GlyphFlags::default()
        ),
        vec![0..3, 5..8, 9..11]
    );
    assert_eq!(s.dominant_direction(9, 11), Direction::Rtl);
    assert_eq!(s.dominant_direction(0, 5), Direction::Ltr);
    assert_eq!(s.dominant_direction(2, 2), Direction::Auto);
}
