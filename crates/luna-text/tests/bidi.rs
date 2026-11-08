//! Paragraph direction, structured-text overrides, line reordering and inline objects.

use luna_text::{
    BreakFlags, Direction, FontDb, FontId, GlyphFlags, InlineAlign, Paragraph, StructuredText,
    TextStyle, VAlign, structured_text,
};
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

/// Visual order of the characters (cluster starts of non-virtual glyphs).
fn visual(p: &mut Paragraph, db: &FontDb) -> Vec<u32> {
    (p.shape(db).glyphs.iter())
        .filter(|g| g.count > 0 && !g.flags.contains(GlyphFlags::VIRTUAL))
        .map(|g| g.cluster.start)
        .collect()
}

#[wasm_bindgen_test(unsupported = test)]
fn direction_is_explicit_or_from_the_first_strong_character() {
    let (db, font) = setup();
    let mut p = Paragraph::new();
    p.add_text("123 \u{05e9}\u{05dc} abc", TextStyle::new(font, 16.0));
    assert!(p.shape(&db).rtl, "the first strong character is Hebrew");
    p.set_direction(Direction::Ltr);
    assert!(!p.shape(&db).rtl);
    p.set_direction(Direction::Rtl);
    let s = p.shape(&db);
    assert!(s.rtl);
    // Right-to-left paragraph: "abc" is leftmost, then the Hebrew, then the number.
    assert_eq!(s.glyphs[0].cluster.start, 7);
}

#[wasm_bindgen_test(unsupported = test)]
fn structured_file_paths_keep_their_segment_order() {
    let (db, font) = setup();
    let text = "\u{05e9}\u{05dc}\u{05d5}\u{05dd}/\u{05e2}\u{05d5}\u{05dc}\u{05dd}";
    let mut p = Paragraph::new();
    p.add_text(text, TextStyle::new(font, 16.0));
    p.set_direction(Direction::Ltr);
    // One right-to-left run: the second word is on the left.
    assert_eq!(visual(&mut p, &db), [8, 7, 6, 5, 4, 3, 2, 1, 0]);

    let ranges = structured_text(&StructuredText::File, text);
    assert_eq!(
        ranges,
        vec![
            (0..4, Direction::Auto),
            (4..5, Direction::Ltr),
            (5..9, Direction::Auto)
        ]
    );
    p.set_bidi_override(ranges);
    assert_eq!(visual(&mut p, &db), [3, 2, 1, 0, 4, 8, 7, 6, 5]);
}

#[wasm_bindgen_test(unsupported = test)]
fn structured_parsers() {
    use Direction::{Auto, Inherited, Ltr};
    assert_eq!(
        structured_text(&StructuredText::Uri, "a.b/c"),
        vec![
            (0..1, Auto),
            (1..2, Ltr),
            (2..3, Auto),
            (3..4, Ltr),
            (4..5, Auto)
        ]
    );
    assert_eq!(
        structured_text(&StructuredText::Email, "me.you@x.org"),
        vec![
            (0..6, Auto),
            (6..7, Ltr),
            (7..8, Auto),
            (8..9, Ltr),
            (9..12, Auto)
        ]
    );
    assert_eq!(
        structured_text(&StructuredText::List(", ".into()), "a, bc"),
        vec![(0..1, Inherited), (1..3, Inherited), (3..5, Inherited)]
    );
    assert!(structured_text(&StructuredText::Default, "a/b").is_empty());
}

#[wasm_bindgen_test(unsupported = test)]
fn each_line_is_reordered_on_its_own() {
    let (db, font) = setup();
    let mut p = Paragraph::new();
    // Two Hebrew words in a left-to-right paragraph, broken between them.
    p.add_text(
        "\u{05e9}\u{05dc} \u{05e2}\u{05d5}",
        TextStyle::new(font, 16.0),
    );
    p.set_direction(Direction::Ltr);
    let s = p.shape(&db).clone();
    assert_eq!(visual(&mut p, &db), [4, 3, 2, 1, 0]);
    let lines = s.line_breaks(&db, &[s.width - 1.0], BreakFlags::DEFAULT);
    assert_eq!(lines, vec![0..3, 3..5]);
    let first = s.substr(&db, lines[0].clone());
    let order: Vec<u32> = first.glyphs.iter().map(|g| g.cluster.start).collect();
    // The trailing space goes to the paragraph level, after the word.
    assert_eq!(order, [1, 0, 2]);
    let width: f32 = first.glyphs.iter().map(|g| g.width()).sum();
    assert_eq!(first.width, width);
    assert_eq!(first.chars, 0..3);
}

#[wasm_bindgen_test(unsupported = test)]
fn inline_objects_align_to_the_line() {
    let (db, font) = setup();
    let object = |align| {
        let mut p = Paragraph::new();
        p.add_text("x", TextStyle::new(font, 16.0));
        p.add_object([10.0, 40.0], 1, align);
        p.shape(&db).clone()
    };
    let text = {
        let mut p = Paragraph::new();
        p.add_text("x", TextStyle::new(font, 16.0));
        p.shape(&db).clone()
    };
    let top = object(InlineAlign {
        object: VAlign::Top,
        line: VAlign::Top,
        baseline: 0.0,
    });
    let glyph = top.glyphs.iter().find(|g| g.font.is_none()).unwrap();
    assert_eq!(glyph.offset[1], -text.ascent);
    assert_eq!((top.ascent, top.descent), (text.ascent, 40.0 - text.ascent));

    let baseline = object(InlineAlign {
        object: VAlign::Baseline,
        line: VAlign::Baseline,
        baseline: 30.0,
    });
    let glyph = baseline.glyphs.iter().find(|g| g.font.is_none()).unwrap();
    assert_eq!(glyph.offset[1], -30.0);
    assert_eq!((baseline.ascent, baseline.descent), (30.0, 10.0));

    let center = object(InlineAlign::default());
    let glyph = center.glyphs.iter().find(|g| g.font.is_none()).unwrap();
    assert_eq!(glyph.offset[1], (text.descent - text.ascent) / 2.0 - 20.0);
}
