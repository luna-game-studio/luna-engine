//! SVG-in-OpenType colour glyphs, rendered with resvg.

#[macro_use]
mod golden;

use luna_text::{FontDb, FontId, FontSettings, GlyphImage, GlyphKey, ImageFormat, rasterize};
use wasm_bindgen_test::wasm_bindgen_test;

const SVG: &[u8] = include_bytes!("fonts/svg.ttf");

fn load() -> (FontDb, FontId) {
    let mut db = FontDb::new();
    let id = db.load(SVG.to_vec()).unwrap()[0];
    (db, id)
}

fn glyph(db: &FontDb, font: FontId, ch: char, size: f32) -> GlyphImage {
    rasterize(db, &GlyphKey::new(font, db.glyph_index(font, ch), size)).unwrap()
}

/// Premultiplied RGBA of the pixel whose top-left is (x, y) from the pen, y down.
fn pixel(image: &GlyphImage, x: f32, y: f32) -> [u8; 4] {
    let (col, row) = (x - image.left, y - image.top);
    if col < 0.0 || row < 0.0 || col >= image.width as f32 || row >= image.height as f32 {
        return [0; 4];
    }
    let i = (row as usize * image.width as usize + col as usize) * 4;
    image.data[i..i + 4].try_into().unwrap()
}

#[track_caller]
fn near(actual: [u8; 4], expected: [u8; 4]) {
    let close = actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) <= 2);
    assert!(close, "{actual:?} is not {expected:?}");
}

fn placement(image: &GlyphImage) -> (f32, f32, u32, u32) {
    (image.left, image.top, image.width, image.height)
}

// The documents draw in font units, y down from the baseline: 1000 units are 20 px at 20 px.

#[wasm_bindgen_test(unsupported = test)]
fn svg_glyphs_draw_their_element_of_a_shared_document_in_font_units() {
    let (db, font) = load();
    let image = glyph(&db, font, 'A', 20.0);
    assert_eq!(image.format, ImageFormat::Color);
    // A red rectangle over x 0..10 and a blue circle of radius 5 around (15, -10).
    assert_eq!(placement(&image), (0.0, -20.0, 20, 20));
    near(pixel(&image, 2.0, -18.0), [255, 0, 0, 255]);
    near(pixel(&image, 14.0, -11.0), [0, 0, 255, 255]);
    near(pixel(&image, 19.0, -19.0), [0, 0, 0, 0]);
    assert_golden!("svg_a_20", image);
}

#[wasm_bindgen_test(unsupported = test)]
fn svg_glyphs_reference_shared_definitions() {
    let (db, font) = load();
    // A red-to-blue gradient over the square, defined once for the document.
    let image = glyph(&db, font, 'B', 20.0);
    assert_eq!(placement(&image), (0.0, -20.0, 20, 20));
    let [r, _, b, a] = pixel(&image, 0.0, -10.0);
    assert!(r > 240 && b < 15 && a == 255, "{r} {b}");
    let [r, _, b, _] = pixel(&image, 19.0, -10.0);
    assert!(b > 240 && r < 15, "{r} {b}");
    assert_golden!("svg_b_20", image);
}

#[wasm_bindgen_test(unsupported = test)]
fn compressed_svg_documents_are_inflated() {
    let (db, font) = load();
    let image = glyph(&db, font, 'C', 10.0);
    assert_eq!(placement(&image), (0.0, -10.0, 10, 10));
    near(pixel(&image, 5.0, -5.0), [0, 255, 0, 255]);
}

#[wasm_bindgen_test(unsupported = test)]
fn svg_glyphs_follow_the_subpixel_bin_and_font_transform() {
    let (mut db, font) = load();
    let c = db.glyph_index(font, 'C');
    let shifted = GlyphKey {
        subpixel: 2,
        ..GlyphKey::new(font, c, 10.0)
    };
    // Half a pixel right: the first column is half covered.
    let image = rasterize(&db, &shifted).unwrap();
    assert_eq!(placement(&image), (0.0, -10.0, 11, 10));
    near(pixel(&image, 0.0, -5.0), [0, 128, 0, 128]);
    let slanted = db.derive(font);
    db.set_settings(
        slanted,
        FontSettings {
            transform: [1.0, 0.5, 0.0, 1.0],
            ..Default::default()
        },
    );
    // x += y / 2: the top edge runs from x 5 to 15.
    let image = glyph(&db, slanted, 'C', 10.0);
    assert_eq!(placement(&image), (0.0, -10.0, 15, 10));
    near(pixel(&image, 10.0, -9.0), [0, 255, 0, 255]);
}
