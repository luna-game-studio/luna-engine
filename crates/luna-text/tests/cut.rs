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
const EMOJI: &[u8] = include_bytes!("fonts/emoji_subset.ttf");
const SVG: &[u8] = include_bytes!("fonts/svg.ttf");
const INTER_TTF: &[u8] = include_bytes!("fonts/inter_subset.ttf");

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

/// The outline of `c` in font file `data` at `wght`, as the pen calls that draw it.
fn outline(data: &[u8], c: char, wght: f32) -> Vec<i32> {
    use skrifa::outline::{DrawSettings, OutlinePen};
    use skrifa::{FontRef, MetadataProvider};
    #[derive(Default)]
    struct Pen(Vec<i32>);
    impl OutlinePen for Pen {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.extend([0, x as i32, y as i32]);
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.extend([1, x as i32, y as i32]);
        }
        fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
            self.0.extend([2, a as i32, b as i32, x as i32, y as i32]);
        }
        fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
            self.0.extend([
                3, a as i32, b as i32, c as i32, d as i32, x as i32, y as i32,
            ]);
        }
        fn close(&mut self) {
            self.0.push(9);
        }
    }
    let data = match data.get(..4) {
        Some(b"wOF2") => wuff::decompress_woff2(data).unwrap(),
        _ => data.to_vec(),
    };
    let font = FontRef::new(&data).unwrap();
    let location = font.axes().location([("wght", wght)]);
    let glyph = font.charmap().map(c).unwrap();
    let glyph = font.outline_glyphs().get(glyph).unwrap();
    let mut pen = Pen::default();
    let unscaled = skrifa::instance::Size::unscaled();
    glyph
        .draw(DrawSettings::unhinted(unscaled, &location), &mut pen)
        .unwrap();
    pen.0
}

#[test]
fn a_cut_font_draws_composite_glyphs_and_characters_beyond_the_basic_plane_as_the_whole_font() {
    // `Ä` and `é` are a letter and a mark put together; U+1F130 is a squared `A`.
    let line = "Äé\u{1f130}";
    let made = cut(INTER, 0, line).unwrap();
    assert_eq!(made.lacking, "");
    for c in line.chars() {
        let drawn = outline(&made.data, c, 400.0);
        assert!(drawn.len() > 20, "{c}: {drawn:?}");
        assert_eq!(drawn, outline(INTER, c, 400.0), "{c}");
    }
    let (whole, a) = load(INTER);
    let (part, b) = load(&made.data);
    assert_eq!(shaped(&part, b, line, &[]), shaped(&whole, a, line, &[]));

    // The Chinese test font builds `你` and `好` from parts.
    let made = cut(CJK, 0, "你好").unwrap();
    for c in ['你', '好'] {
        assert_eq!(outline(&made.data, c, 400.0), outline(CJK, c, 400.0), "{c}");
    }
    // A colour bitmap glyph beyond the basic plane stays with its strike.
    let made = cut(EMOJI, 0, "\u{1f600}").unwrap();
    assert_eq!(made.lacking, "");
    let (part, b) = load(&made.data);
    assert_ne!(part.glyph_index(b, '\u{1f600}'), 0);
    use skrifa::raw::TableProvider;
    let font = skrifa::FontRef::new(&made.data).unwrap();
    assert!(font.cblc().is_ok() && font.cbdt().is_ok());
}

#[test]
fn characters_a_font_need_not_have_are_never_lacking() {
    // A joiner, a variation selector, an isolate and a line break beside a character it has.
    let made = cut(CJK, 0, "你\u{200d}\u{fe0f}\u{2068}\u{2069}\n\u{e0100}").unwrap();
    assert_eq!(made.lacking, "");
}

/// `font` with table `from` named `to` in its directory, which stays sorted by tag.
fn renamed(font: &[u8], from: &[u8; 4], to: &[u8; 4]) -> Vec<u8> {
    let mut out = font.to_vec();
    let tables = u16::from_be_bytes([font[4], font[5]]) as usize;
    let mut records: Vec<[u8; 16]> = (0..tables)
        .map(|i| font[12 + 16 * i..28 + 16 * i].try_into().unwrap())
        .collect();
    let record = records.iter_mut().find(|r| &r[..4] == from).unwrap();
    record[..4].copy_from_slice(to);
    records.sort();
    out[12..12 + 16 * tables].copy_from_slice(&records.concat());
    out
}

#[test]
fn a_font_that_would_lose_what_it_draws_with_is_refused_with_the_way_out() {
    // Kerning in a `kern` table alone is not cut, so the font would stop kerning.
    let kerned = renamed(INTER_TTF, b"GPOS", b"kern");
    let refused = cut(&kerned, 0, "AB").unwrap_err();
    assert_eq!(
        refused.to_string(),
        "its kerning is in a `kern` table, which cutting drops; keep the font whole \
         (full = true)"
    );
    // The same table beside GPOS is not what a shaper kerns with.
    let both = renamed(INTER_TTF, b"GDEF", b"kern");
    assert!(cut(&both, 0, "AB").is_ok());
    let aat = renamed(INTER_TTF, b"GSUB", b"morx");
    let refused = cut(&aat, 0, "AB").unwrap_err();
    assert_eq!(
        refused.to_string(),
        "its glyph substitutions are in a `morx` table, which cutting drops; keep the font \
         whole (full = true)"
    );
    let refused = cut(SVG, 0, "A").unwrap_err();
    assert_eq!(
        refused.to_string(),
        "it has glyphs in an `SVG ` table, which cutting drops; keep the font whole \
         (full = true)"
    );
    assert!(matches!(refused, CutError::Lossy(_)), "{refused:?}");
}
