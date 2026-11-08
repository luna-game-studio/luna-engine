//! Random mixed-script text, spans, directions, overrides, widths and flags through shaping,
//! line layout, carets and hit tests: no panic, clusters cover the text, lines are ordered.

#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use luna_text::{
    BreakFlags, Direction, FontDb, FontId, InlineAlign, JustifyFlags, LineLayout, OverrunFlags,
    Paragraph, StructuredText, TextStyle, VisibleCharacters, structured_text, visible_glyphs,
};

const FONTS: [&[u8]; 4] = [
    include_bytes!("../../tests/fonts/Inter_Regular.woff2"),
    include_bytes!("../../tests/fonts/Vazirmatn_Regular.woff2"),
    include_bytes!("../../tests/fonts/NotoSansThai_Regular.woff2"),
    include_bytes!("../../tests/fonts/NotoSansHebrew_Regular.woff2"),
];

static DB: LazyLock<(FontDb, Vec<FontId>)> = LazyLock::new(|| {
    let mut db = FontDb::new();
    let ids: Vec<FontId> = FONTS.iter().map(|f| db.load(f.to_vec()).unwrap()[0]).collect();
    db.set_fallbacks(ids[0], &ids[1..]).unwrap();
    // A second stack in another order, and a face with spacing.
    let other = db.derive(ids[1]);
    db.set_fallbacks(other, &[ids[2]]).unwrap();
    let mut settings = db.settings(ids[0]).clone();
    settings.spacing.glyph = 1.5;
    let spaced = db.derive(ids[0]);
    db.set_settings(spaced, settings);
    (db, vec![ids[0], other, spaced])
});

const ALPHABET: &[char] = &[
    'a', 'b', 'W', 'f', 'i', '1', '2', ' ', ' ', '\t', '\n', '\r', '.', ',', '-', '_', '/', '@',
    '\u{ad}', '\u{a0}', '\u{301}', '\u{200d}', '\u{200c}', '\u{fe0f}', '\u{2066}', '\u{2069}',
    '\u{2028}', 'ا', 'ل', 'ح', 'م', 'د', 'ـ', 'ب', 'ي', 'ر', 'و', 'ש', 'ל', 'ו', 'ם', 'เ', 'ป',
    '็', 'น', 'ภ', 'า', 'ษ', '中', '文', '😀', '❤', '\u{1f525}', '\u{4416}', '\u{10ffff}',
];

struct Bytes<'a>(&'a [u8]);

impl Bytes<'_> {
    fn byte(&mut self) -> u8 {
        let (&b, rest) = self.0.split_first().unwrap_or((&0, &[]));
        self.0 = rest;
        b
    }
}

fuzz_target!(|data: &[u8]| {
    let (db, fonts) = &*DB;
    let mut b = Bytes(data);
    let mut p = Paragraph::new();
    let mut text = String::new();
    for _ in 0..(b.byte() % 6 + 1) {
        let kind = b.byte();
        if kind % 7 == 0 {
            let size = [b.byte() as f32, b.byte() as f32];
            let align = InlineAlign {
                baseline: b.byte() as f32,
                ..Default::default()
            };
            p.add_object(size, (kind / 7 % 3) as u32, align);
            continue;
        }
        let len = b.byte() % 24;
        let span: String = (0..len)
            .map(|_| ALPHABET[b.byte() as usize % ALPHABET.len()])
            .collect();
        let mut style = TextStyle::new(fonts[kind as usize % fonts.len()], 8.0 + (b.byte() % 40) as f32);
        if kind & 0x80 != 0 {
            style.language = Some(["th", "ja", "ar", "en"][kind as usize % 4].into());
        }
        text.push_str(&span);
        p.add_text(&span, style);
    }
    p.set_direction([Direction::Auto, Direction::Ltr, Direction::Rtl][b.byte() as usize % 3]);
    let parser = match b.byte() % 5 {
        0 => StructuredText::Uri,
        1 => StructuredText::File,
        2 => StructuredText::Email,
        3 => StructuredText::List(",".into()),
        _ => StructuredText::Default,
    };
    p.set_bidi_override(structured_text(&parser, p.text()));

    let shaped = p.shape(db).clone();
    let len = p.text().chars().count() as u32;
    assert_eq!(shaped.chars, 0..len);
    assert!(shaped.width.is_finite());
    // Every character belongs to a glyph's cluster.
    let mut covered = vec![false; len as usize];
    for g in &shaped.glyphs {
        assert!(g.cluster.end <= len);
        for c in g.cluster.clone() {
            covered[c as usize] = true;
        }
    }
    assert!(covered.iter().all(|&c| c), "{:?}", p.text());

    let width = b.byte() as f32;
    let layout = LineLayout {
        width,
        breaks: BreakFlags(b.byte() as u16),
        justify: JustifyFlags(b.byte() as u16),
        overrun: OverrunFlags(b.byte() as u16),
        max_lines: (b.byte() % 4 != 0).then(|| b.byte() as usize % 5),
        tab_stops: vec![b.byte() as f32 + 1.0, 16.0],
        ellipsis: ALPHABET[b.byte() as usize % ALPHABET.len()],
    };
    let ranges = shaped.line_breaks(db, &[width, width / 2.0], layout.breaks);
    let mut end = 0;
    for r in &ranges {
        let why = format!("{ranges:?} {:?} {width} {:?}", p.text(), layout.breaks);
        assert!(r.start <= r.end && r.end <= len, "{why}");
        assert!(r.start >= end, "{why}");
        end = r.end;
    }
    let lines = shaped.layout(db, &layout);
    for line in &lines {
        assert!(line.width.is_finite());
        let x = b.byte() as f32 - 20.0;
        if let Some(pos) = line.hit_test_position(x) {
            assert!(pos >= line.chars.start && pos <= line.chars.end);
            line.carets(pos);
        }
        line.hit_test_grapheme(x);
        line.selection(line.chars.start, line.chars.end);
        line.word_breaks(luna_text::GlyphFlags::SPACE, luna_text::GlyphFlags::default());
        line.next_character_pos(line.chars.start);
    }
    let mode = [
        VisibleCharacters::AfterShaping,
        VisibleCharacters::GlyphsAuto,
        VisibleCharacters::GlyphsLtr,
        VisibleCharacters::GlyphsRtl,
    ][b.byte() as usize % 4];
    visible_glyphs(&lines, mode, b.byte() as u32, len);
});
