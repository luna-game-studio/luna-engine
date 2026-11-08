//! Vertical text: upright and sideways orientation (UAX #50) in shaping, line layout, carets
//! and rasterization.

use luna_text::{
    BreakFlags, FontDb, FontId, FontSettings, Glyph, GlyphFlags, GlyphImage, GlyphKey, Hinting,
    Orientation, OverrunFlags, Paragraph, ShapedText, TextStyle, rasterize,
};
use wasm_bindgen_test::wasm_bindgen_test;

// Ascent 880, descent 120 units; kana advance 1000 units both ways, 'A' 600 across.
const VERTICAL: &[u8] = include_bytes!("fonts/vertical.ttf");

fn load() -> (FontDb, FontId) {
    let mut db = FontDb::new();
    let id = db.load(VERTICAL.to_vec()).unwrap()[0];
    (db, id)
}

fn shape(db: &FontDb, font: FontId, text: &str, orientation: Orientation) -> ShapedText {
    let mut p = Paragraph::new();
    p.add_text(text, TextStyle::new(font, 20.0));
    p.set_orientation(orientation);
    p.shape(db).clone()
}

/// Glyphs from the text, without the zero-width break points between words.
fn drawn(text: &ShapedText) -> Vec<&Glyph> {
    (text.glyphs.iter())
        .filter(|g| !g.flags.contains(GlyphFlags::VIRTUAL))
        .collect()
}

#[wasm_bindgen_test(unsupported = test)]
fn upright_glyphs_advance_down_by_their_vertical_advance() {
    let (db, font) = load();
    let text = shape(&db, font, "あいう", Orientation::Vertical);
    assert_eq!(text.orientation, Orientation::Vertical);
    assert_eq!(text.width, 60.0);
    for g in drawn(&text) {
        assert!(!g.flags.contains(GlyphFlags::SIDEWAYS));
        assert_eq!(g.advance, 20.0);
        // Centred on the line's axis, the glyph origin 17.6 px (the vertical origin) below the
        // pen, rounded as Godot rounds vertical offsets.
        assert_eq!(g.offset, [-10.0, 18.0]);
    }
    // Half the horizontal advance on each side of the axis.
    assert_eq!((text.ascent, text.descent), (10.0, 10.0));
}

#[wasm_bindgen_test(unsupported = test)]
fn upright_glyphs_take_their_vertical_alternates() {
    let (db, font) = load();
    let horizontal = shape(&db, font, "あ。", Orientation::Horizontal);
    let vertical = shape(&db, font, "あ。", Orientation::Vertical);
    assert_eq!(drawn(&horizontal)[1].id, 4);
    assert_eq!(drawn(&vertical)[1].id, 5);
}

#[wasm_bindgen_test(unsupported = test)]
fn latin_in_vertical_text_lies_sideways() {
    let (db, font) = load();
    let text = shape(&db, font, "あA", Orientation::Vertical);
    let a = drawn(&text)[1];
    assert!(a.flags.contains(GlyphFlags::SIDEWAYS));
    // The horizontal advance runs down the line; the baseline sits so that the em box (ascent
    // 18 px, descent 3 px) is centred on the axis.
    assert_eq!(a.advance, 12.0);
    assert_eq!(a.offset, [-7.5, 0.0]);
    assert_eq!(text.width, 32.0);
    assert_eq!((text.ascent, text.descent), (10.5, 10.5));
}

#[wasm_bindgen_test(unsupported = test)]
fn vertical_carets_selection_and_hit_tests_run_down_the_line() {
    let (db, font) = load();
    let text = shape(&db, font, "あいう", Orientation::Vertical);
    // Positions along the line are in x, extents across it in y.
    let caret = text.carets(1).trailing.unwrap();
    assert_eq!((caret.x, caret.y), (20.0, -10.0));
    assert_eq!(text.carets(3).leading.unwrap().x, 60.0);
    let selection = text.selection(0, 2);
    assert_eq!((selection.len(), &selection[0]), (1, &(0.0..40.0)));
    assert_eq!(text.hit_test_position(25.0), Some(1));
    assert_eq!(text.hit_test_position(35.0), Some(2));
    let third = text.hit_test_grapheme(45.0).unwrap();
    assert_eq!(text.glyphs[third].cluster, 2..3);
    let flags = BreakFlags::MANDATORY | BreakFlags::WORD_BOUND;
    assert_eq!(text.line_breaks(&db, &[45.0], flags), [0..2, 2..3]);
    let line = text.substr(&db, 0..2);
    assert_eq!(line.orientation, Orientation::Vertical);
    assert_eq!(drawn(&line)[0].offset, [-10.0, 18.0]);
}

#[wasm_bindgen_test(unsupported = test)]
fn an_ellipsis_ending_a_vertical_line_is_placed_as_shaping_places_it() {
    let (db, font) = load();
    let mut text = shape(&db, font, "あいうあいうあいう", Orientation::Vertical);
    text.overrun_trim(
        &db,
        150.0,
        OverrunFlags::TRIM | OverrunFlags::ADD_ELLIPSIS,
        '…',
    );
    assert!(text.width <= 150.0, "{}", text.width);
    let ellipsis = &text.glyphs[text.ellipsis.start as usize];
    assert_eq!(ellipsis.id, db.glyph_index(font, '…'));
    // UAX #50 turns the horizontal ellipsis sideways, as Latin.
    assert!(ellipsis.flags.contains(GlyphFlags::SIDEWAYS));
    assert!(
        (ellipsis.advance - 16.0).abs() < 1e-3,
        "{}",
        ellipsis.advance
    );
    assert_eq!(ellipsis.offset, [-7.5, 0.0]);
}

fn bounds(image: &GlyphImage) -> (f32, f32, u32, u32) {
    (image.left, image.top, image.width, image.height)
}

#[wasm_bindgen_test(unsupported = test)]
fn sideways_glyphs_rasterize_turned_clockwise() {
    let (mut db, font) = load();
    let plain = db.derive(font);
    db.set_settings(
        plain,
        FontSettings {
            hinting: Hinting::None,
            ..Default::default()
        },
    );
    let a = db.glyph_index(plain, 'A');
    // 'A' covers x 2..10 and y 0..14 px; turned clockwise its top faces right.
    let upright = rasterize(&db, &GlyphKey::new(plain, a, 20.0)).unwrap();
    assert_eq!(bounds(&upright), (2.0, -14.0, 8, 14));
    let key = GlyphKey {
        sideways: true,
        ..GlyphKey::new(plain, a, 20.0)
    };
    let turned = rasterize(&db, &key).unwrap();
    assert_eq!(bounds(&turned), (0.0, 2.0, 14, 8));
    assert!(turned.data.iter().all(|&c| c == 255));
}

#[wasm_bindgen_test(unsupported = test)]
fn sideways_colour_bitmaps_turn_clockwise() {
    let mut db = FontDb::new();
    let font = db.load(include_bytes!("fonts/sbix.ttf").to_vec()).unwrap()[0];
    let key = GlyphKey {
        sideways: true,
        ..GlyphKey::new(font, db.glyph_index(font, 'A'), 16.0)
    };
    // Upright it spans x 2..18, y -15..1.
    let image = rasterize(&db, &key).unwrap();
    assert_eq!(bounds(&image), (-1.0, 2.0, 16, 16));
    let at =
        |x: usize, y: usize| <[u8; 4]>::try_from(&image.data[(y * 16 + x) * 4..][..4]).unwrap();
    // The red top-left quadrant ends top right, green top right ends bottom right.
    assert_eq!(at(15, 0), [255, 0, 0, 255]);
    assert_eq!(at(15, 15), [0, 255, 0, 255]);
    assert_eq!(at(0, 0), [0, 0, 255, 255]);
}
