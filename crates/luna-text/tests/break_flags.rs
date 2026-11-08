//! Text layout oracles (Godot `test_text_server.cpp`): font fallback, BiDi, character breaks of
//! substrings and the break and justification flags of shaped glyphs.

use luna_text::{FontDb, FontId, GlyphFlags, Paragraph, ShapedText, TextStyle};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");
const THAI: &[u8] = include_bytes!("fonts/NotoSansThai_Regular.woff2");
const VAZIRMATN: &[u8] = include_bytes!("fonts/Vazirmatn_Regular.woff2");

/// Loads `fonts` and makes the first a stack of all of them.
fn stack(fonts: &[&[u8]]) -> (FontDb, Vec<FontId>) {
    let mut db = FontDb::new();
    let ids: Vec<_> = fonts
        .iter()
        .map(|f| db.load(f.to_vec()).unwrap()[0])
        .collect();
    db.set_fallbacks(ids[0], &ids[1..]).unwrap();
    (db, ids)
}

fn shaped(db: &FontDb, font: FontId, text: &str) -> ShapedText {
    let mut p = Paragraph::new();
    p.add_text(text, TextStyle::new(font, 16.0));
    p.shape(db).clone()
}

#[wasm_bindgen_test(unsupported = test)]
fn font_fallback() {
    let (db, f) = stack(&[INTER, THAI]);
    let text = "คนอ้วน khon uan ראה";
    let chars: Vec<char> = text.chars().collect();
    let shaped = shaped(&db, f[0], text);
    assert!(!shaped.glyphs.is_empty());
    for g in &shaped.glyphs {
        let start = g.cluster.start;
        if start < 6 {
            assert_eq!(g.font, Some(f[1]), "incorrect font selected");
        }
        if start > 6 && start < 16 {
            assert_eq!(g.font, Some(f[0]), "incorrect font selected");
        }
        if start > 16 {
            assert_eq!(g.font, None, "incorrect font selected");
            assert_eq!(g.id, chars[start as usize] as u32, "incorrect glyph index");
        }
        assert!(
            g.cluster.end as usize <= chars.len(),
            "incorrect glyph range"
        );
        assert_eq!(g.size, 16.0, "incorrect glyph font size");
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn bidi() {
    let (db, f) = stack(&[INTER, VAZIRMATN]);
    let shaped = shaped(&db, f[0], "Arabic (اَلْعَرَبِيَّةُ, al-ʿarabiyyah)");
    assert!(!shaped.glyphs.is_empty());
    for g in shaped.glyphs.iter().filter(|g| g.count > 0) {
        let start = g.cluster.start;
        let rtl = g.flags.contains(GlyphFlags::RTL);
        if !(7..=26).contains(&start) {
            assert!(!rtl, "incorrect direction at {start}");
        }
        if start > 8 && start < 23 {
            assert!(rtl, "incorrect direction at {start}");
        }
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn character_breaks_of_a_substring() {
    let (db, f) = stack(&[INTER, THAI, VAZIRMATN]);
    let mut p = Paragraph::new();
    p.add_text("Xtest", TextStyle::new(f[0], 10.0));
    p.add_text("xs", TextStyle::new(f[0], 10.0));
    let full = p.shape(&db).clone();
    assert_eq!(full.character_breaks(), vec![1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(
        full.substr(&db, 1..6).character_breaks(),
        vec![2, 3, 4, 5, 6]
    );

    let mut p = Paragraph::new();
    p.add_text("X❤️‍🔥", TextStyle::new(f[0], 10.0));
    p.add_text("xs", TextStyle::new(f[0], 10.0));
    let full = p.shape(&db).clone();
    assert_eq!(full.character_breaks(), vec![1, 5, 6, 7]);
    assert_eq!(full.substr(&db, 1..6).character_breaks(), vec![5, 6]);
}

/// (soft, space, hard, virtual, elongation) of every glyph.
fn flags(shaped: &ShapedText) -> Vec<(bool, bool, bool, bool, bool)> {
    let f = |g: &luna_text::Glyph, flag| g.flags.contains(flag);
    shaped
        .glyphs
        .iter()
        .map(|g| {
            (
                f(g, GlyphFlags::BREAK_SOFT),
                f(g, GlyphFlags::SPACE),
                f(g, GlyphFlags::BREAK_HARD),
                f(g, GlyphFlags::VIRTUAL),
                f(g, GlyphFlags::ELONGATION),
            )
        })
        .collect()
}

const NONE: (bool, bool, bool, bool, bool) = (false, false, false, false, false);
const SOFT_SPACE: (bool, bool, bool, bool, bool) = (true, true, false, false, false);
#[cfg(feature = "icu-dictionary")]
const VIRTUAL_BREAK: (bool, bool, bool, bool, bool) = (true, true, false, true, false);
const KASHIDA: (bool, bool, bool, bool, bool) = (false, false, false, true, true);
const TATWEEL: (bool, bool, bool, bool, bool) = (false, false, false, false, true);

#[wasm_bindgen_test(unsupported = test)]
fn spaces_are_soft_breaks_and_a_newline_is_hard() {
    let (db, f) = stack(&[INTER, THAI, VAZIRMATN]);
    let shaped = shaped(&db, f[0], "Test test long text long text\n");
    let flags = flags(&shaped);
    assert_eq!(flags.len(), 30, "invalid glyph count");
    for (j, flag) in flags.iter().enumerate() {
        let expected = match j {
            4 | 9 | 14 | 19 | 24 => SOFT_SPACE,
            29 => (false, true, true, false, false),
            _ => NONE,
        };
        assert_eq!(*flag, expected, "glyph {j}");
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn an_existing_tatweel_is_an_elongation() {
    let (db, f) = stack(&[INTER, THAI, VAZIRMATN]);
    let flags = flags(&shaped(&db, f[0], "الحمـد"));
    assert_eq!(flags.len(), 6, "invalid glyph count");
    for (j, flag) in flags.iter().enumerate() {
        assert_eq!(*flag, if j == 1 { TATWEEL } else { NONE }, "glyph {j}");
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn a_kashida_point_is_a_virtual_elongation() {
    let (db, f) = stack(&[INTER, THAI, VAZIRMATN]);
    let shaped = shaped(&db, f[0], "الحمد");
    let flags = flags(&shaped);
    assert_eq!(flags.len(), 6, "invalid glyph count");
    for (j, flag) in flags.iter().enumerate() {
        assert_eq!(*flag, if j == 1 { KASHIDA } else { NONE }, "glyph {j}");
    }
    assert_eq!(shaped.glyphs[1].repeat, 0, "a kashida point takes no space");
}

#[wasm_bindgen_test(unsupported = test)]
fn arabic_words_get_kashida_points_and_soft_breaks() {
    let (db, f) = stack(&[INTER, THAI, VAZIRMATN]);
    let flags = flags(&shaped(&db, f[0], "الحمـد الرياضي العربي"));
    assert_eq!(flags.len(), 23, "invalid glyph count");
    for (j, flag) in flags.iter().enumerate() {
        let expected = match j {
            7 | 16 => SOFT_SPACE,
            3 | 9 => KASHIDA,
            18 => TATWEEL,
            _ => NONE,
        };
        assert_eq!(*flag, expected, "glyph {j}");
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn thai_spaces_are_soft_breaks() {
    let (db, f) = stack(&[INTER, THAI, VAZIRMATN]);
    let flags = flags(&shaped(&db, f[0], "เป็น ภาษา ราชการ และ ภาษา"));
    assert_eq!(flags.len(), 25, "invalid glyph count");
    for (j, flag) in flags.iter().enumerate() {
        let expected = if [4, 9, 16, 20].contains(&j) {
            SOFT_SPACE
        } else {
            NONE
        };
        assert_eq!(*flag, expected, "glyph {j}");
    }
}

#[cfg(feature = "icu-dictionary")]
#[wasm_bindgen_test(unsupported = test)]
fn thai_words_get_virtual_soft_breaks() {
    let (db, f) = stack(&[INTER, THAI, VAZIRMATN]);
    let flags = flags(&shaped(&db, f[0], "เป็นภาษาราชการและภาษา"));
    assert_eq!(flags.len(), 25, "invalid glyph count");
    for (j, flag) in flags.iter().enumerate() {
        let expected = if [4, 9, 16, 20].contains(&j) {
            VIRTUAL_BREAK
        } else {
            NONE
        };
        assert_eq!(*flag, expected, "glyph {j}");
    }
}
