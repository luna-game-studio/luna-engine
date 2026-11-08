//! A loadable ICU4X segmentation pack, for builds without compiled dictionaries (the web).
//!
//! The fixture holds the segmenter rules and the Thai dictionary, exported by icu4x-datagen 2.4:
//! `icu4x-datagen --format blob --markers SegmenterBreakLineV1 SegmenterBreakWordV1
//! SegmenterBreakWordOverrideV1 SegmenterBreakGraphemeClusterV1 SegmenterDictionaryAutoV2
//! SegmenterDictionaryExtendedV2 --segmenter-models thaidict --locales und`.

use luna_text::{FontDb, GlyphFlags, Paragraph, TextStyle, load_dictionary_pack, word_breaks};
use wasm_bindgen_test::wasm_bindgen_test;

const PACK: &[u8] = include_bytes!("data/thai_dictionary.postcard");
const THAI: &[u8] = include_bytes!("fonts/NotoSansThai_Regular.woff2");

#[wasm_bindgen_test(unsupported = test)]
fn malformed_packs_are_rejected() {
    assert!(load_dictionary_pack(b"not a pack".to_vec()).is_err());
}

/// Positions of the zero-width virtual breaks between words.
fn virtual_breaks(db: &FontDb, p: &mut Paragraph) -> Vec<usize> {
    let flags = GlyphFlags::VIRTUAL | GlyphFlags::BREAK_SOFT;
    (p.shape(db).glyphs.iter().enumerate())
        .filter(|(_, g)| g.flags.contains(flags))
        .map(|(i, _)| i)
        .collect()
}

#[wasm_bindgen_test(unsupported = test)]
fn a_loaded_pack_breaks_thai_words_and_lines_by_its_dictionary() {
    let mut db = FontDb::new();
    let font = db.load(THAI.to_vec()).unwrap()[0];
    let mut p = Paragraph::new();
    p.add_text("เป็นภาษาราชการและภาษา", TextStyle::new(font, 16.0));
    let before = virtual_breaks(&db, &mut p);
    if cfg!(not(feature = "icu-dictionary")) {
        assert_eq!(before, [] as [usize; 0]);
    }

    load_dictionary_pack(PACK.to_vec()).unwrap();
    assert!(p.is_stale(&db));
    assert_eq!(virtual_breaks(&db, &mut p), [4, 9, 16, 20]);
    let words = word_breaks("เป็นภาษาราชการและภาษาประจำชาติของประเทศไทย");
    let expected = [
        0..4,
        4..8,
        8..14,
        14..17,
        17..21,
        21..26,
        26..30,
        30..33,
        33..42,
    ];
    assert_eq!(words, expected);
}
