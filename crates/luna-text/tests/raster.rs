//! Glyph rasterization: one golden image per mode, and the effect of each font setting.

#[macro_use]
mod golden;

use luna_text::{FontDb, FontId, FontSettings, GlyphKey, Hinting, ImageFormat, rasterize};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/inter_subset.ttf");

fn load(bytes: &[u8]) -> (FontDb, FontId) {
    let mut db = FontDb::new();
    let id = db.load(bytes.to_vec()).unwrap()[0];
    (db, id)
}

fn with(db: &mut FontDb, base: FontId, settings: FontSettings) -> FontId {
    let id = db.derive(base);
    db.set_settings(id, settings);
    id
}

fn unhinted(db: &mut FontDb, base: FontId) -> FontId {
    with(
        db,
        base,
        FontSettings {
            hinting: Hinting::None,
            ..Default::default()
        },
    )
}

#[wasm_bindgen_test(unsupported = test)]
fn gray_glyph_covers_its_outline_box() {
    let (mut db, font) = load(INTER);
    let font = unhinted(&mut db, font);
    let a = db.glyph_index(font, 'A');
    let image = rasterize(&db, &GlyphKey::new(font, a, 16.0)).unwrap();
    assert_eq!(image.format, ImageFormat::Coverage);
    // 'A' spans x 0.41..10.63 and y 0..11.64 px at 16 px.
    assert_eq!((image.left, image.top), (0.0, -12.0));
    assert_eq!((image.width, image.height), (11, 12));
    assert_eq!(image.scale, 1.0);
    assert_golden!("gray_a_16", image);
}
