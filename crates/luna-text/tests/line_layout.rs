//! Justification oracle (Godot `test_text_server.cpp`), tab stops, overrun, max lines and
//! visible characters.

use luna_text::{
    BreakFlags, FontDb, FontId, GlyphFlags, JustifyFlags, LineLayout, OverrunFlags, Paragraph,
    ShapedText, TextStyle, VisibleCharacters, visible_glyphs,
};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");
const VAZIRMATN: &[u8] = include_bytes!("fonts/Vazirmatn_Regular.woff2");

fn stack(fonts: &[&[u8]]) -> (FontDb, FontId) {
    let mut db = FontDb::new();
    let ids: Vec<_> = fonts
        .iter()
        .map(|f| db.load(f.to_vec()).unwrap()[0])
        .collect();
    db.set_fallbacks(ids[0], &ids[1..]).unwrap();
    (db, ids[0])
}

fn shaped(db: &FontDb, font: FontId, text: &str) -> ShapedText {
    let mut p = Paragraph::new();
    p.add_text(text, TextStyle::new(font, 16.0));
    p.shape(db).clone()
}

#[wasm_bindgen_test(unsupported = test)]
fn justification() {
    let (db, font) = stack(&[INTER, VAZIRMATN]);
    let word = JustifyFlags::WORD_BOUND;
    let kashida = JustifyFlags::WORD_BOUND | JustifyFlags::KASHIDA;

    let mut s = shaped(&db, font, "الحمد");
    let old = s.width;
    assert_eq!(
        s.fit_to_width(100.0, word),
        old.ceil(),
        "no spaces to stretch"
    );
    let width = s.fit_to_width(100.0, kashida);
    assert!(width > old && width <= 100.0, "{old} → {width}");

    let mut s = shaped(&db, font, "الحمد test");
    let old = s.width;
    let width = s.fit_to_width(100.0, word);
    assert!(width > old && width <= 100.0, "{old} → {width}");
    let width = s.fit_to_width(100.0, kashida);
    assert!(width > old && width <= 100.0, "{old} → {width}");

    let mut s = shaped(&db, font, "test test");
    let old = s.width;
    let width = s.fit_to_width(100.0, word);
    assert!(width > old && width <= 100.0, "{old} → {width}");
}

#[wasm_bindgen_test(unsupported = test)]
fn a_stretched_kashida_repeats_its_tatweel() {
    let (db, font) = stack(&[INTER, VAZIRMATN]);
    let mut s = shaped(&db, font, "الحمد");
    let tatweel = s.glyphs[1].advance;
    s.fit_to_width(s.width + 3.5 * tatweel, JustifyFlags::KASHIDA);
    assert_eq!(s.glyphs[1].repeat, 3);
    let sum: f32 = s.glyphs.iter().map(|g| g.width()).sum();
    assert_eq!(s.width, sum);
}

/// Left edge of the glyph of character `c`.
fn x_of(s: &ShapedText, c: u32) -> f32 {
    let i = s.glyphs.iter().position(|g| g.cluster.start == c).unwrap();
    s.glyphs[..i].iter().map(|g| g.width()).sum()
}

#[wasm_bindgen_test(unsupported = test)]
fn tabs_advance_to_the_next_stop() {
    let (db, font) = stack(&[INTER]);
    let mut s = shaped(&db, font, "a\tb\tc");
    s.tab_align(&[50.0, 30.0]);
    assert_eq!(x_of(&s, 2), 50.0);
    assert_eq!(x_of(&s, 4), 80.0, "stops cycle");
    assert!(s.glyphs[1].flags.contains(GlyphFlags::TAB));
}

fn ellipsis_id(db: &FontDb, font: FontId) -> u32 {
    db.glyph_index(font, '…')
}

#[wasm_bindgen_test(unsupported = test)]
fn overrun_trims_characters_and_adds_an_ellipsis() {
    let (db, font) = stack(&[INTER]);
    let mut s = shaped(&db, font, "Hello wonderful world");
    s.overrun_trim(
        &db,
        80.0,
        OverrunFlags::TRIM | OverrunFlags::ADD_ELLIPSIS,
        '…',
    );
    assert!(s.width <= 80.0, "{}", s.width);
    let last = s.glyphs.last().unwrap();
    assert_eq!(last.id, ellipsis_id(&db, font));
    assert!(last.flags.contains(GlyphFlags::VIRTUAL));
    assert_eq!(s.ellipsis, s.glyphs.len() as u32 - 1..s.glyphs.len() as u32);
    // Lines keep six characters before an ellipsis.
    assert!(
        s.glyphs
            .iter()
            .filter(|g| !g.flags.contains(GlyphFlags::VIRTUAL))
            .count()
            >= 6
    );
}

#[wasm_bindgen_test(unsupported = test)]
fn word_overrun_cuts_at_a_space() {
    let (db, font) = stack(&[INTER]);
    let mut s = shaped(&db, font, "Wonderful world forever");
    let flags = OverrunFlags::TRIM | OverrunFlags::TRIM_WORD_ONLY | OverrunFlags::ADD_ELLIPSIS;
    s.overrun_trim(&db, 110.0, flags, '…');
    let real: Vec<u32> = (s.glyphs.iter())
        .filter(|g| !g.flags.contains(GlyphFlags::VIRTUAL))
        .map(|g| g.cluster.start)
        .collect();
    assert_eq!(real, (0..9).collect::<Vec<_>>(), "\"Wonderful\" stays");
    assert!(s.width <= 110.0);
    // A space goes before the ellipsis.
    assert!(
        s.glyphs[s.ellipsis.start as usize]
            .flags
            .contains(GlyphFlags::SPACE)
    );
    assert_eq!(s.ellipsis.len(), 2);
}

#[wasm_bindgen_test(unsupported = test)]
fn a_fitting_line_is_not_trimmed_unless_enforced() {
    let (db, font) = stack(&[INTER]);
    let mut s = shaped(&db, font, "Hi");
    let before = s.clone();
    s.overrun_trim(
        &db,
        100.0,
        OverrunFlags::TRIM | OverrunFlags::ADD_ELLIPSIS,
        '…',
    );
    assert_eq!(s, before);
    let flags = OverrunFlags::TRIM | OverrunFlags::ADD_ELLIPSIS | OverrunFlags::ENFORCE_ELLIPSIS;
    s.overrun_trim(&db, 100.0, flags, '…');
    assert_eq!(s.glyphs.len(), before.glyphs.len() + 1);
    assert_eq!(s.glyphs.last().unwrap().id, ellipsis_id(&db, font));
}

#[wasm_bindgen_test(unsupported = test)]
fn without_the_ellipsis_character_three_dots_are_drawn() {
    let (db, font) = stack(&[INTER]);
    let mut s = shaped(&db, font, "Hello wonderful world");
    // U+2BD1 is not in Inter: fall back to three periods.
    s.overrun_trim(
        &db,
        80.0,
        OverrunFlags::TRIM | OverrunFlags::ADD_ELLIPSIS,
        '\u{2bd1}',
    );
    let last = s.glyphs.last().unwrap();
    assert_eq!((last.id, last.repeat), (db.glyph_index(font, '.'), 3));
}

#[wasm_bindgen_test(unsupported = test)]
fn layout_wraps_justifies_and_ellipsizes_the_last_visible_line() {
    let (db, font) = stack(&[INTER]);
    let s = shaped(
        &db,
        font,
        "one two three four five six seven eight nine ten",
    );
    let layout = LineLayout {
        width: 100.0,
        breaks: BreakFlags::DEFAULT
            | BreakFlags::TRIM_START_EDGE_SPACES
            | BreakFlags::TRIM_END_EDGE_SPACES,
        justify: JustifyFlags::WORD_BOUND | JustifyFlags::SKIP_LAST_LINE,
        overrun: OverrunFlags::TRIM | OverrunFlags::ADD_ELLIPSIS,
        max_lines: Some(2),
        ..Default::default()
    };
    let lines = s.layout(&db, &layout);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].chars.start, 0);
    assert_eq!(lines[0].width.ceil(), 100.0, "the first line is justified");
    let last = lines[1].glyphs.last().unwrap();
    assert_eq!(
        last.id,
        ellipsis_id(&db, font),
        "hidden lines end the last in an ellipsis"
    );
    assert!(lines[1].width <= 100.0);
}

#[wasm_bindgen_test(unsupported = test)]
fn visible_characters() {
    let (db, font) = stack(&[INTER, VAZIRMATN]);
    let s = shaped(&db, font, "abc def");
    let lines = s.layout(&db, &LineLayout::default());
    let shown = |mode, n| -> Vec<bool> {
        visible_glyphs(&lines, mode, n, 7)[0]
            .iter()
            .map(|r| !r.is_empty())
            .collect()
    };
    let t = true;
    let f = false;
    assert_eq!(
        shown(VisibleCharacters::AfterShaping, 2),
        [t, t, f, f, f, f, f]
    );
    assert_eq!(
        shown(VisibleCharacters::GlyphsLtr, 3),
        [t, t, t, f, f, f, f]
    );
    assert_eq!(
        shown(VisibleCharacters::GlyphsRtl, 3),
        [f, f, f, f, t, t, t]
    );
    assert_eq!(
        shown(VisibleCharacters::GlyphsAuto, 3),
        [t, t, t, f, f, f, f]
    );
    assert_eq!(
        shown(VisibleCharacters::GlyphsRtl, 9),
        [t; 7],
        "more than all shows all"
    );

    let rtl = shaped(&db, font, "الحمد");
    let lines = rtl.layout(&db, &LineLayout::default());
    let auto = visible_glyphs(&lines, VisibleCharacters::GlyphsAuto, 2, 5);
    let drawn: Vec<bool> = (auto[0].iter())
        .zip(&lines[0].glyphs)
        .filter(|(_, g)| g.repeat > 0)
        .map(|(r, _)| !r.is_empty())
        .collect();
    assert_eq!(
        drawn,
        [false, false, false, true, true],
        "right-to-left text shows from the right"
    );
}
