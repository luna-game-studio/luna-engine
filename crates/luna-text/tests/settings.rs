//! Per-font settings: variations, features, embolden, spacing, baseline offset, transform.

use luna_text::{
    FontDb, FontId, FontSettings, Paragraph, ShapedText, Spacing, SubpixelPositioning, TextStyle,
};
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
    assert_eq!(
        shape(&db, "A", TextStyle::new(font, 10.0)).glyphs[0].advance,
        5.0
    );
    let heavy = db.derive(font);
    db.set_settings(
        heavy,
        FontSettings {
            variations: vec![(*b"wght", 900.0)],
            ..Default::default()
        },
    );
    assert_eq!(
        shape(&db, "A", TextStyle::new(heavy, 10.0)).glyphs[0].advance,
        9.0
    );
    assert_eq!(
        shape(&db, "A", TextStyle::new(font, 10.0)).glyphs[0].advance,
        5.0
    );
}

fn advances(shaped: &ShapedText) -> Vec<f32> {
    shaped.glyphs.iter().map(|g| g.advance).collect()
}

fn with(db: &mut FontDb, base: FontId, settings: FontSettings) -> FontId {
    let id = db.derive(base);
    db.set_settings(id, settings);
    id
}

#[wasm_bindgen_test(unsupported = test)]
fn embolden_widens_every_glyph_by_strength_times_size_over_64() {
    let (mut db, font) = load(INTER);
    let plain = advances(&shape(&db, "AB", TextStyle::new(font, 16.0)));
    let bold = with(
        &mut db,
        font,
        FontSettings {
            embolden: 1.0,
            ..Default::default()
        },
    );
    let wide = advances(&shape(&db, "AB", TextStyle::new(bold, 16.0)));
    assert_eq!(wide, vec![plain[0] + 0.25, plain[1] + 0.25]);
}

#[wasm_bindgen_test(unsupported = test)]
fn spacing_is_added_to_all_but_the_last_glyph() {
    let (mut db, font) = load(INTER);
    let plain = advances(&shape(&db, "A B", TextStyle::new(font, 16.0)));
    let spaced = with(
        &mut db,
        font,
        FontSettings {
            spacing: Spacing {
                glyph: 1.0,
                space: 5.0,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let wide = advances(&shape(&db, "A B", TextStyle::new(spaced, 16.0)));
    assert_eq!(wide, vec![plain[0] + 1.0, plain[1] + 5.0, plain[2]]);

    let glyph_only = with(
        &mut db,
        font,
        FontSettings {
            spacing: Spacing {
                glyph: 2.0,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let wide = advances(&shape(&db, "A B", TextStyle::new(glyph_only, 16.0)));
    assert_eq!(wide, vec![plain[0] + 2.0, plain[1] + 2.0, plain[2]]);
}

#[wasm_bindgen_test(unsupported = test)]
fn top_and_bottom_spacing_extend_the_line() {
    let (mut db, font) = load(INTER);
    let m = db.metrics(font, 16.0);
    let plain = shape(&db, "A", TextStyle::new(font, 16.0));
    assert_eq!((plain.ascent, plain.descent), (m.ascent, m.descent));

    let tall = with(
        &mut db,
        font,
        FontSettings {
            spacing: Spacing {
                top: 3.0,
                bottom: 2.0,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let shaped = shape(&db, "A", TextStyle::new(tall, 16.0));
    assert_eq!(
        (shaped.ascent, shaped.descent),
        (m.ascent + 3.0, m.descent + 2.0)
    );
    let tm = db.metrics(tall, 16.0);
    assert_eq!(
        (tm.ascent, tm.descent, tm.height),
        (m.ascent + 3.0, m.descent + 2.0, m.height + 5.0)
    );
}

#[wasm_bindgen_test(unsupported = test)]
fn baseline_offset_moves_glyphs_by_a_fraction_of_the_line() {
    let (mut db, font) = load(INTER);
    let m = db.metrics(font, 16.0);
    let low = with(
        &mut db,
        font,
        FontSettings {
            baseline_offset: 0.5,
            ..Default::default()
        },
    );
    let g = &shape(&db, "A", TextStyle::new(low, 16.0)).glyphs[0];
    assert_eq!(g.offset[1], 0.5 * (m.ascent + m.descent));
}

#[wasm_bindgen_test(unsupported = test)]
fn advances_round_to_whole_pixels_above_20px_keeping_the_remainder() {
    let (db, font) = load(INTER);
    let text = "Taba&Tab";
    let small = advances(&shape(&db, text, TextStyle::new(font, 12.0)));
    assert!(
        small.iter().any(|a| a.fract() != 0.0),
        "12 px keeps fractions"
    );
    let large = advances(&shape(&db, text, TextStyle::new(font, 24.0)));
    assert!(
        large.iter().all(|a| a.fract() == 0.0),
        "24 px rounds: {large:?}"
    );
    // Carrying the remainder keeps the total within half a pixel of the exact width.
    let exact: f32 = small.iter().sum::<f32>() * 2.0;
    assert!((large.iter().sum::<f32>() - exact).abs() <= 0.5);
}

#[wasm_bindgen_test(unsupported = test)]
fn subpixel_positioning_override_decides_whether_advances_round() {
    let (mut db, font) = load(INTER);
    let text = "Taba&Tab";
    let positioned = |positioning| FontSettings {
        subpixel_positioning: positioning,
        ..Default::default()
    };
    let off = with(&mut db, font, positioned(SubpixelPositioning::Disabled));
    let small = advances(&shape(&db, text, TextStyle::new(off, 12.0)));
    assert!(small.iter().all(|a| a.fract() == 0.0), "{small:?}");
    for positioning in [
        SubpixelPositioning::OneHalf,
        SubpixelPositioning::OneQuarter,
    ] {
        let on = with(&mut db, font, positioned(positioning));
        let large = advances(&shape(&db, text, TextStyle::new(on, 24.0)));
        assert!(large.iter().any(|a| a.fract() != 0.0), "{large:?}");
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn font_features_apply_and_span_features_override_them() {
    let (mut db, font) = load(INTER);
    let plain = shape(&db, "0", TextStyle::new(font, 16.0)).glyphs[0].id;

    let slashed = db.derive(font);
    db.set_settings(
        slashed,
        FontSettings {
            features: vec![(*b"zero", 1)],
            ..Default::default()
        },
    );
    let zero = shape(&db, "0", TextStyle::new(slashed, 16.0)).glyphs[0].id;
    assert_ne!(zero, plain, "zero feature selects the slashed zero");

    let mut style = TextStyle::new(font, 16.0);
    style.features = vec![(*b"zero", 1)];
    assert_eq!(shape(&db, "0", style).glyphs[0].id, zero);

    let mut style = TextStyle::new(slashed, 16.0);
    style.features = vec![(*b"zero", 0)];
    assert_eq!(shape(&db, "0", style).glyphs[0].id, plain);
}
