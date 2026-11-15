//! Font stacks: fallbacks, cycle rejection and per-grapheme font choice.

use luna_text::{FontDb, FontError, GlyphFlags, Paragraph, TextStyle};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");
const HEBREW: &[u8] = include_bytes!("fonts/NotoSansHebrew_Regular.woff2");

#[wasm_bindgen_test(unsupported = test)]
fn stack_is_the_font_then_its_fallbacks_depth_first() {
    let mut db = FontDb::new();
    let a = db.load(INTER.to_vec()).unwrap()[0];
    let b = db.load(HEBREW.to_vec()).unwrap()[0];
    let c = db.derive(a);
    let d = db.derive(b);
    db.set_fallbacks(b, &[d]).unwrap();
    db.set_fallbacks(a, &[b, c]).unwrap();
    assert_eq!(db.stack(a), vec![a, b, d, c]);
    assert_eq!(db.fallbacks(a), &[b, c]);
}

#[wasm_bindgen_test(unsupported = test)]
fn cyclic_fallbacks_are_rejected() {
    let mut db = FontDb::new();
    let a = db.load(INTER.to_vec()).unwrap()[0];
    let b = db.derive(a);
    let c = db.derive(a);
    assert_eq!(db.set_fallbacks(a, &[a]), Err(FontError::CyclicFallback));
    db.set_fallbacks(a, &[b]).unwrap();
    db.set_fallbacks(b, &[c]).unwrap();
    assert_eq!(db.set_fallbacks(c, &[a]), Err(FontError::CyclicFallback));
    assert!(
        db.fallbacks(c).is_empty(),
        "a rejected list leaves the old one"
    );
}

#[wasm_bindgen_test(unsupported = test)]
fn graphemes_missing_from_the_font_use_the_first_fallback_that_has_them() {
    let mut db = FontDb::new();
    let inter = db.load(INTER.to_vec()).unwrap()[0];
    let hebrew = db.load(HEBREW.to_vec()).unwrap()[0];
    db.set_fallbacks(inter, &[hebrew]).unwrap();

    let mut p = Paragraph::new();
    p.add_text("a\u{05e9}", TextStyle::new(inter, 16.0));
    let shaped = p.shape(&db);
    let fonts: Vec<_> = shaped.glyphs.iter().map(|g| g.font).collect();
    assert_eq!(fonts, vec![Some(inter), Some(hebrew)]);
    assert!(
        shaped
            .glyphs
            .iter()
            .all(|g| g.flags.contains(GlyphFlags::VALID))
    );
}

#[wasm_bindgen_test(unsupported = test)]
fn characters_no_font_has_become_hex_boxes() {
    let mut db = FontDb::new();
    let hebrew = db.load(HEBREW.to_vec()).unwrap()[0];
    let mut p = Paragraph::new();
    p.add_text("\u{4416}\u{e9}", TextStyle::new(hebrew, 30.0));
    let shaped = p.shape(&db);
    // The ideograph is followed by a virtual break glyph.
    let boxes: Vec<_> = shaped
        .glyphs
        .iter()
        .filter(|g| !g.flags.contains(GlyphFlags::VIRTUAL))
        .map(|g| (g.font, g.id, g.advance))
        .collect();
    // Box width (4 + 3w + (w - 1) + 1) × round(size / 15), w = 2 columns for 4 digits, 1 for 2.
    assert_eq!(boxes, vec![(None, 0x4416, 24.0), (None, 0xe9, 16.0)]);
    assert!(
        shaped
            .glyphs
            .iter()
            .all(|g| !g.flags.contains(GlyphFlags::VALID))
    );
    // Boxes are 15 × round(size / 15) tall: 85% above the baseline.
    assert_eq!((shaped.ascent, shaped.descent), (25.5, 4.5));
}

const THAI: &[u8] = include_bytes!("fonts/NotoSansThai_Regular.woff2");

#[wasm_bindgen_test(unsupported = test)]
fn graphemes_no_stack_face_has_use_the_fallbacks_of_their_script() {
    let mut db = FontDb::new();
    let inter = db.load(INTER.to_vec()).unwrap()[0];
    let thai = db.load(THAI.to_vec()).unwrap()[0];
    let mut p = Paragraph::new();
    p.add_text("a ภาษา", TextStyle::new(inter, 16.0));
    assert_eq!(p.shape(&db).missing_scripts(), vec![*b"Thai"]);

    db.set_script_fallbacks(*b"Thai", &[thai]);
    assert!(p.is_stale(&db), "new script fallbacks reshape");
    let shaped = p.shape(&db);
    assert!(shaped.missing_scripts().is_empty());
    let fonts: Vec<_> = (shaped.glyphs.iter())
        .filter(|g| g.count > 0 && !g.flags.contains(GlyphFlags::VIRTUAL))
        .map(|g| g.font)
        .collect();
    assert_eq!(fonts[..2], [Some(inter), Some(inter)]);
    assert!(fonts[2..].iter().all(|&f| f == Some(thai)));
}

const CJK: &[u8] = include_bytes!("fonts/cjk_subset.ttf");

/// The face that draws each character of `text`, shaped with `font`.
fn faces(db: &FontDb, font: luna_text::FontId, text: &str) -> Vec<Option<luna_text::FontId>> {
    let mut p = Paragraph::new();
    p.add_text(text, TextStyle::new(font, 16.0));
    let shaped = p.shape(db);
    (shaped.glyphs.iter())
        .filter(|g| g.count > 0 && !g.flags.contains(GlyphFlags::VIRTUAL))
        .map(|g| g.font)
        .collect()
}

#[wasm_bindgen_test(unsupported = test)]
fn language_fallbacks_are_tried_after_the_stack_and_before_script_fallbacks() {
    let mut db = FontDb::new();
    let inter = db.load(INTER.to_vec()).unwrap()[0];
    let language = db.load(CJK.to_vec()).unwrap()[0];
    let by_script = db.load(CJK.to_vec()).unwrap()[0];
    let latin = db.load(INTER.to_vec()).unwrap()[0];
    let thai = db.load(THAI.to_vec()).unwrap()[0];
    db.set_script_fallbacks(*b"Hani", &[by_script]);
    db.set_script_fallbacks(*b"Thai", &[thai]);
    let mut p = Paragraph::new();
    p.add_text("a你", TextStyle::new(inter, 16.0));
    p.shape(&db);

    db.set_language_fallbacks(&[latin, language]);
    assert_eq!(db.language_fallbacks(), &[latin, language]);
    assert!(p.is_stale(&db), "new language fallbacks reshape");
    // The stack draws what it has, a language font what the stack lacks, and a script's
    // fallback what no language font has.
    assert_eq!(
        faces(&db, inter, "a你ภ"),
        [Some(inter), Some(language), Some(thai)]
    );
    db.set_language_fallbacks(&[]);
    assert_eq!(faces(&db, inter, "你"), [Some(by_script)]);
}

#[cfg(feature = "system-fonts")]
#[test]
fn system_fonts_serve_as_script_fallbacks() {
    let mut db = FontDb::new();
    let Some(font) = db.add_system_fallback(*b"Latn", None) else {
        eprintln!("no system font for Latin");
        return;
    };
    assert_ne!(db.glyph_index(font, 'a'), 0);
    assert_eq!(db.script_fallbacks(*b"Latn"), &[font]);
}
