//! Line breaking oracles (Godot `test_text_server.cpp`: break line, break line and trim
//! spaces, line breaking).

use std::ops::Range;

use luna_text::{BreakFlags, FontDb, FontId, Paragraph, ShapedText, TextStyle};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");
const THAI: &[u8] = include_bytes!("fonts/NotoSansThai_Regular.woff2");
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

/// Flat start / end pairs, as the oracles list them.
fn pairs(lines: &[Range<u32>]) -> Vec<u32> {
    lines.iter().flat_map(|l| [l.start, l.end]).collect()
}

#[cfg(feature = "icu-dictionary")]
#[wasm_bindgen_test(unsupported = test)]
fn break_line() {
    let (db, font) = stack(&[INTER, THAI, VAZIRMATN]);
    let cases: [(&str, &[u32]); 12] = [
        ("            เมาส์ตัวนี้", &[0, 17, 17, 23]),
        ("              กู้ไฟล์", &[0, 17, 17, 21]),
        ("             ไม่มีคำ", &[0, 18, 18, 20]),
        ("             ไม่มีคำพูด", &[0, 18, 18, 23]),
        ("            ไม่มีคำ", &[0, 17, 17, 19]),
        ("         มีอุปกรณ์\nนี้", &[0, 11, 11, 19, 19, 22]),
        ("الحمدا لحمدا لحمـــد", &[0, 13, 13, 20]),
        ("         الحمد test", &[0, 15, 15, 19]),
        ("الحمـد الرياضي العربي", &[0, 7, 7, 15, 15, 21]),
        ("test \rtest", &[0, 6, 6, 10]),
        ("test\r test", &[0, 5, 5, 10]),
        ("test\r test \r test", &[0, 5, 5, 12, 12, 17]),
    ];
    for (text, expected) in cases {
        let s = shaped(&db, font, text);
        let lines = s.line_breaks(&db, &[90.0], BreakFlags::DEFAULT);
        assert_eq!(pairs(&lines), expected, "{text:?}");
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn break_line_and_trim_spaces() {
    let (db, font) = stack(&[INTER, THAI, VAZIRMATN]);
    let base = BreakFlags::MANDATORY | BreakFlags::WORD_BOUND;
    let start = BreakFlags::TRIM_START_EDGE_SPACES;
    let end = BreakFlags::TRIM_END_EDGE_SPACES;
    let cases: [(&str, &[u32], BreakFlags); 8] = [
        ("test \rtest", &[0, 4, 6, 10], base | start | end),
        ("test \rtest", &[0, 6, 6, 10], base | start),
        ("test\r test", &[0, 4, 6, 10], base | start | end),
        ("test\r test", &[0, 4, 5, 10], base | end),
        (
            "test\r test \r test",
            &[0, 4, 6, 10, 13, 17],
            base | start | end,
        ),
        ("test\r test \r test", &[0, 5, 6, 12, 13, 17], base | start),
        ("test\r test \r test", &[0, 4, 5, 10, 12, 17], base | end),
        ("test\r test \r test", &[0, 5, 5, 12, 12, 17], base),
    ];
    for (text, expected, flags) in cases {
        let s = shaped(&db, font, text);
        let lines = s.line_breaks(&db, &[90.0], flags);
        assert_eq!(pairs(&lines), expected, "{text:?} {flags:?}");
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn line_breaking() {
    let (db, font) = stack(&[INTER, THAI]);
    let trim = BreakFlags::WORD_BOUND
        | BreakFlags::MANDATORY
        | BreakFlags::TRIM_START_EDGE_SPACES
        | BreakFlags::TRIM_END_EDGE_SPACES;

    let s = shaped(&db, font, "test test test");
    let lines = s.line_breaks(&db, &[1.0], BreakFlags::DEFAULT);
    assert_eq!(pairs(&lines), [0, 5, 5, 10, 10, 14]);
    let lines = s.line_breaks(&db, &[35.0], trim);
    assert_eq!(pairs(&lines), [0, 4, 5, 9, 10, 14]);

    let s = shaped(&db, font, "Word Wrap");
    let lines = s.line_breaks(&db, &[43.0], BreakFlags::DEFAULT);
    assert_eq!(pairs(&lines), [0, 5, 5, 9]);
    let lines = s.line_breaks(&db, &[43.0], trim);
    assert_eq!(pairs(&lines), [0, 4, 5, 9]);
    let lines = s.line_breaks(&db, &[43.0], trim | BreakFlags::ADAPTIVE);
    assert_eq!(pairs(&lines), [0, 4, 5, 9]);
    let flags = BreakFlags::WORD_BOUND | BreakFlags::ADAPTIVE | BreakFlags::MANDATORY;
    let lines = s.line_breaks(&db, &[43.0], flags);
    assert_eq!(pairs(&lines), [0, 4, 4, 5, 5, 9]);
}

#[wasm_bindgen_test(unsupported = test)]
fn lines_trimmed_to_nothing_are_empty_not_reversed() {
    let (db, font) = stack(&[INTER]);
    let text = "iaib\u{301}a\u{2028}\u{ad}\u{2028}\u{2028}😀\u{2028}\u{2028}\u{ad}\u{2028}ـa";
    let flags = BreakFlags::MANDATORY
        | BreakFlags::WORD_BOUND
        | BreakFlags::GRAPHEME_BOUND
        | BreakFlags::ADAPTIVE
        | BreakFlags::TRIM_END_EDGE_SPACES;
    let lines = shaped(&db, font, text).line_breaks(&db, &[16.0, 8.0], flags);
    let mut end = 0;
    for line in &lines {
        assert!(line.start <= line.end && line.start >= end, "{lines:?}");
        end = line.end;
    }
}
