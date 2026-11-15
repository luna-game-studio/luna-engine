//! Cutting a font to the characters a package ships: the cut font draws and shapes those
//! characters as the whole font does.
#![cfg(not(target_arch = "wasm32"))]

use luna_text::{CutError, FontDb, FontId, FontSettings, Paragraph, TextStyle, cut};

const CJK: &[u8] = include_bytes!("fonts/cjk_subset.ttf");
const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");
const INTER_WOFF: &[u8] = include_bytes!("fonts/inter_subset.woff");
const INTER_CFF: &[u8] = include_bytes!("fonts/inter_subset.otf");
const VARIABLE: &[u8] = include_bytes!("fonts/variable.ttf");
const PAIR: &[u8] = include_bytes!("fonts/pair.ttc");

fn load(bytes: &[u8]) -> (FontDb, FontId) {
    let mut db = FontDb::new();
    let id = db.load(bytes.to_vec()).unwrap()[0];
    (db, id)
}

/// Each glyph's advance and offset of `text` in `font` at 16 px with `features`.
fn shaped(db: &FontDb, font: FontId, text: &str, features: &[([u8; 4], u16)]) -> Vec<[f32; 3]> {
    let mut style = TextStyle::new(font, 16.0);
    style.features = features.to_vec();
    let mut p = Paragraph::new();
    p.add_text(text, style);
    let glyphs = &p.shape(db).glyphs;
    assert!(glyphs.iter().all(|g| g.font == Some(font)), "{glyphs:?}");
    glyphs
        .iter()
        .map(|g| [g.advance, g.offset[0], g.offset[1]])
        .collect()
}

#[test]
fn a_cut_font_keeps_the_requested_characters_and_shapes_them_as_the_whole_font() {
    let made = cut(CJK, 0, "你好").unwrap();
    assert!(made.data.len() < CJK.len(), "{} bytes", made.data.len());
    assert_eq!(made.lacking, "");
    let (whole, a) = load(CJK);
    let (part, b) = load(&made.data);
    assert_eq!(
        shaped(&part, b, "你好", &[]),
        shaped(&whole, a, "你好", &[])
    );
    assert_ne!(part.glyph_index(b, '好'), 0);
    assert_ne!(whole.glyph_index(a, '世'), 0);
    assert_eq!(part.glyph_index(b, '世'), 0, "a character not asked for");
    assert_eq!(part.info(b).family, whole.info(a).family);

    // Kerned pairs keep their kerning though every glyph is numbered anew.
    let line = "To AVAT";
    let made = cut(INTER, 0, line).unwrap();
    assert!(made.data.len() < 20_000, "{} bytes", made.data.len());
    let (whole, a) = load(INTER);
    let (part, b) = load(&made.data);
    let kerned = shaped(&whole, a, line, &[]);
    assert_eq!(shaped(&part, b, line, &[]), kerned);
    assert_ne!(kerned, shaped(&whole, a, line, &[(*b"kern", 0)]));
    assert_eq!(part.metrics(b, 16.0), whole.metrics(a, 16.0));

    // A WOFF file and the second face of a collection are cut alike.
    for (bytes, face, text) in [(INTER_WOFF, 0, "AB"), (PAIR, 1, "שלום")] {
        let made = cut(bytes, face, text).unwrap();
        assert_eq!(made.data[..4], [0, 1, 0, 0], "one face, uncompressed");
        assert_eq!(made.lacking, "");
        let mut whole = FontDb::new();
        let a = whole.load(bytes.to_vec()).unwrap()[face as usize];
        let (part, b) = load(&made.data);
        assert_eq!(shaped(&part, b, text, &[]), shaped(&whole, a, text, &[]));
    }
}

#[test]
fn a_cut_font_keeps_its_layout_features_and_variation_axes() {
    // Fractions are a feature a span turns on; the cut font still has it.
    let made = cut(INTER, 0, "1/2").unwrap();
    let (whole, a) = load(INTER);
    let (part, b) = load(&made.data);
    let frac = [(*b"frac", 1)];
    let fraction = shaped(&whole, a, "1/2", &frac);
    assert_ne!(fraction, shaped(&whole, a, "1/2", &[]));
    assert_eq!(shaped(&part, b, "1/2", &frac), fraction);

    // The test font's 'A' advance runs from 500 units at wght 400 to 900 at wght 900, of
    // 1000 to the em.
    let heavy = |db: &mut FontDb, base: FontId| {
        let id = db.derive(base);
        let variations = vec![(*b"wght", 900.0)];
        db.set_settings(
            id,
            FontSettings {
                variations,
                ..Default::default()
            },
        );
        id
    };
    let made = cut(VARIABLE, 0, "A").unwrap();
    let (mut whole, a) = load(VARIABLE);
    let (mut part, b) = load(&made.data);
    let (heavy_a, heavy_b) = (heavy(&mut whole, a), heavy(&mut part, b));
    assert_eq!(shaped(&part, b, "A", &[]), [[8.0, 0.0, 0.0]]);
    let wide = shaped(&part, heavy_b, "A", &[]);
    assert_eq!(wide, shaped(&whole, heavy_a, "A", &[]));
    assert!((wide[0][0] - 14.4).abs() < 0.001, "{wide:?}");
}

#[test]
fn cut_reports_the_characters_the_font_lacks() {
    // Each once, in code point order; a line break is no character a font draws.
    let made = cut(CJK, 0, "你渲好a渲\n").unwrap();
    assert_eq!(made.lacking, "a渲");
    let (part, b) = load(&made.data);
    assert_ne!(part.glyph_index(b, '你'), 0);
    assert_ne!(part.glyph_index(b, '好'), 0);
}

#[test]
fn a_cff_font_is_refused_with_a_message_naming_the_way_out() {
    let refused = cut(INTER_CFF, 0, "AB").unwrap_err();
    assert_eq!(refused, CutError::Cff);
    assert_eq!(
        refused.to_string(),
        "CFF outlines cannot be cut yet; use a TrueType build of the font or keep it whole \
         (full = true)"
    );
    let refused = cut(b"not a font", 0, "AB").unwrap_err();
    assert!(matches!(refused, CutError::Malformed(_)), "{refused}");
    let refused = cut(CJK, 3, "你").unwrap_err();
    assert!(matches!(refused, CutError::Malformed(_)), "{refused}");
}
