//! Every supported font container loads into faces.

use luna_text::FontDb;
use wasm_bindgen_test::wasm_bindgen_test;

fn load_one(bytes: &[u8]) -> (FontDb, luna_text::FontId) {
    let mut db = FontDb::new();
    let ids = db.load(bytes.to_vec()).expect("font loads");
    assert_eq!(ids.len(), 1);
    (db, ids[0])
}

#[wasm_bindgen_test(unsupported = test)]
fn truetype_opentype_and_woff_load_the_same_glyphs() {
    for (name, bytes, family) in [
        (
            "ttf",
            &include_bytes!("fonts/inter_subset.ttf")[..],
            "Inter",
        ),
        (
            "otf",
            &include_bytes!("fonts/inter_subset.otf")[..],
            "Inter Subset",
        ),
        (
            "woff",
            &include_bytes!("fonts/inter_subset.woff")[..],
            "Inter",
        ),
    ] {
        let (db, font) = load_one(bytes);
        assert_eq!(db.info(font).family, family, "{name}");
        assert_ne!(db.glyph_index(font, 'A'), 0, "{name}");
        assert_eq!(db.glyph_index(font, 'z'), 0, "{name}: not in the subset");
        assert!(db.metrics(font, 16.0).ascent > 0.0, "{name}");
    }
}

#[wasm_bindgen_test(unsupported = test)]
fn collection_loads_every_face() {
    let mut db = FontDb::new();
    let ids = db.load(include_bytes!("fonts/pair.ttc").to_vec()).unwrap();
    assert_eq!(ids.len(), 2);
    assert_eq!(db.info(ids[0]).family, "Inter");
    assert_eq!(db.info(ids[1]).family, "Noto Sans Hebrew");
    assert_ne!(db.glyph_index(ids[1], '\u{05e9}'), 0);
    assert_eq!(db.glyph_index(ids[0], '\u{05e9}'), 0);
}
