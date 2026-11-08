//! The glyph model: visual order, clusters, runs and flags.

use luna_text::{FontDb, GlyphFlags, InlineAlign, Paragraph, TextStyle};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/Inter_Regular.woff2");
const HEBREW: &[u8] = include_bytes!("fonts/NotoSansHebrew_Regular.woff2");
const BITMAP: &[u8] = include_bytes!("fonts/bitmap.fnt");

#[wasm_bindgen_test(unsupported = test)]
fn right_to_left_runs_are_in_visual_order() {
    let mut db = FontDb::new();
    let inter = db.load(INTER.to_vec()).unwrap()[0];
    let hebrew = db.load(HEBREW.to_vec()).unwrap()[0];
    db.set_fallbacks(inter, &[hebrew]).unwrap();

    // "ab" then shin, lamed: logical 0 1 2 3; visual a b lamed shin.
    let mut p = Paragraph::new();
    p.add_text("ab \u{05e9}\u{05dc}", TextStyle::new(inter, 16.0));
    let shaped = p.shape(&db);
    let clusters: Vec<_> = shaped.glyphs.iter().map(|g| g.cluster.start).collect();
    assert_eq!(clusters, vec![0, 1, 2, 4, 3]);

    let rtl: Vec<_> = shaped
        .glyphs
        .iter()
        .map(|g| g.flags.contains(GlyphFlags::RTL))
        .collect();
    assert_eq!(rtl, vec![false, false, false, true, true]);

    let last = shaped.runs.last().unwrap();
    assert_eq!(
        (last.level, last.script, last.chars.clone()),
        (1, *b"Hebr", 3..5)
    );
    assert_eq!(shaped.runs[0].script, *b"Latn");
    let width: f32 = shaped.glyphs.iter().map(|g| g.advance).sum();
    assert_eq!(shaped.width, width);
}

#[wasm_bindgen_test(unsupported = test)]
fn every_cluster_has_a_glyph_and_its_first_glyph_counts_them() {
    let mut db = FontDb::new();
    let inter = db.load(INTER.to_vec()).unwrap()[0];
    let mut p = Paragraph::new();
    p.add_text("a\nb", TextStyle::new(inter, 16.0));
    let shaped = p.shape(&db);
    let summary: Vec<_> = shaped
        .glyphs
        .iter()
        .map(|g| {
            (
                g.cluster.clone(),
                g.count,
                g.flags.contains(GlyphFlags::VALID),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![(0..1, 1, true), (1..2, 1, true), (2..3, 1, true)]
    );
    assert_eq!(shaped.glyphs[1].advance, 0.0, "newlines take no space");
}

#[wasm_bindgen_test(unsupported = test)]
fn spans_record_their_index_and_size() {
    let mut db = FontDb::new();
    let inter = db.load(INTER.to_vec()).unwrap()[0];
    let mut p = Paragraph::new();
    p.add_text("a", TextStyle::new(inter, 16.0));
    p.add_text("a", TextStyle::new(inter, 32.0));
    let shaped = p.shape(&db);
    assert_eq!(shaped.glyphs[0].span, 0);
    assert_eq!(shaped.glyphs[1].span, 1);
    assert!((shaped.glyphs[1].advance - 2.0 * shaped.glyphs[0].advance).abs() < 1.0);
    assert_eq!(p.text(), "aa");
}

#[wasm_bindgen_test(unsupported = test)]
fn bitmap_fonts_shape_per_character_with_kerning_and_scale() {
    let mut db = FontDb::new();
    let bitmap = db.load(BITMAP.to_vec()).unwrap()[0];
    let mut p = Paragraph::new();
    p.add_text("AB A", TextStyle::new(bitmap, 16.0));
    let shaped = p.shape(&db);
    let glyphs: Vec<_> = shaped
        .glyphs
        .iter()
        .map(|g| (g.font, g.id, g.advance))
        .collect();
    let f = Some(bitmap);
    // A kerns -2 before B.
    assert_eq!(
        glyphs,
        vec![(f, 65, 8.0), (f, 66, 9.0), (f, 32, 4.0), (f, 65, 10.0)]
    );
    assert_eq!((shaped.ascent, shaped.descent), (15.0, 5.0));

    let mut p = Paragraph::new();
    p.add_text("A", TextStyle::new(bitmap, 24.0));
    assert_eq!(p.shape(&db).glyphs[0].advance, 15.0);
}

#[wasm_bindgen_test(unsupported = test)]
fn a_mark_after_an_object_is_shaped_with_its_own_span() {
    let mut db = FontDb::new();
    let inter = db.load(INTER.to_vec()).unwrap()[0];
    let mut p = Paragraph::new();
    p.add_object([10.0, 10.0], 1, InlineAlign::default());
    p.add_text("\u{301}a", TextStyle::new(inter, 16.0));
    let shaped = p.shape(&db);
    let mut covered = [false; 3];
    for g in &shaped.glyphs {
        for c in g.cluster.clone() {
            covered[c as usize] = true;
        }
    }
    assert_eq!(covered, [true; 3]);
}
