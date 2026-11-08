//! Colour glyphs: COLRv0 layers, COLRv1 paint graphs, sbix and CBDT bitmaps.

#[macro_use]
mod golden;

use luna_text::{
    FontDb, FontId, FontSettings, GlyphImage, GlyphKey, ImageFormat, LcdLayout, RasterMode,
    rasterize,
};
use wasm_bindgen_test::wasm_bindgen_test;

const COLR: &[u8] = include_bytes!("fonts/colr.ttf");
const SBIX: &[u8] = include_bytes!("fonts/sbix.ttf");
const CBDT: &[u8] = include_bytes!("fonts/cbdt.ttf");

fn load(bytes: &[u8]) -> (FontDb, FontId) {
    let mut db = FontDb::new();
    let id = db.load(bytes.to_vec()).unwrap()[0];
    (db, id)
}

fn glyph(db: &FontDb, font: FontId, ch: char, size: f32) -> GlyphImage {
    let key = GlyphKey::new(font, db.glyph_index(font, ch), size);
    rasterize(db, &key).unwrap()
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

// The test glyphs fill the em square: at 20 px they cover x 0..20, y -20..0.

#[wasm_bindgen_test(unsupported = test)]
fn colr_v0_layers_paint_in_order() {
    let (db, font) = load(COLR);
    let image = glyph(&db, font, 'A', 20.0);
    assert_eq!(image.format, ImageFormat::Color);
    assert_eq!(
        (image.left, image.top, image.width, image.height),
        (0.0, -20.0, 20, 20)
    );
    near(pixel(&image, 2.0, -18.0), [255, 0, 0, 255]);
    // The blue inner square spans 5..15 px.
    near(pixel(&image, 10.0, -10.0), [0, 0, 255, 255]);
    assert_golden!("colr_a_20", image);
}

#[wasm_bindgen_test(unsupported = test)]
fn colr_v1_linear_gradient_runs_from_p0_to_p1() {
    let (db, font) = load(COLR);
    let image = glyph(&db, font, 'B', 20.0);
    // Red at x 0, blue at x 1000 units; pixel centres sample t = (x + 0.5) / 20.
    near(pixel(&image, 0.0, -10.0), [249, 0, 6, 255]);
    near(pixel(&image, 10.0, -10.0), [121, 0, 134, 255]);
    near(pixel(&image, 19.0, -10.0), [6, 0, 249, 255]);
    assert_golden!("colr_b_20", image);
}

#[wasm_bindgen_test(unsupported = test)]
fn colr_v1_radial_gradient_reflects_past_its_end_circle() {
    let (db, font) = load(COLR);
    let image = glyph(&db, font, 'C', 20.0);
    // Green at the centre to red at 300 units (6 px); reflected beyond.
    let [r, g, _, a] = pixel(&image, 10.0, -10.0);
    assert!(g > 200 && r < 55 && a == 255, "{r} {g}");
    // (16.5, -9.5) px is 326 units out: t = 1.09, reflected to 0.91.
    let [r, g, ..] = pixel(&image, 16.0, -10.0);
    assert!(r > 220 && g < 35, "{r} {g}");
    // The corner pixel is 672 units out: t = 2.24, reflected to 0.24.
    let [r, g, ..] = pixel(&image, 0.0, -20.0);
    assert!(
        (185..=205).contains(&g) && (50..=70).contains(&r),
        "{r} {g}"
    );
    assert_golden!("colr_c_20", image);
}

#[wasm_bindgen_test(unsupported = test)]
fn colr_v1_sweep_gradient_turns_counter_clockwise_from_the_x_axis() {
    let (db, font) = load(COLR);
    let image = glyph(&db, font, 'D', 20.0);
    // Stops red, green, blue, red at 0, 120, 240, 360 degrees around the centre.
    let [r, g, b, _] = pixel(&image, 19.0, -10.0);
    assert!(r > 230 && g < 25 && b < 25, "right {r} {g} {b}");
    let [r, g, b, _] = pixel(&image, 10.0, -19.0);
    assert!(g > r && g > 150 && b < 10, "up {r} {g} {b}");
    let [r, g, b, _] = pixel(&image, 0.0, -10.0);
    assert!(r < 10 && g.abs_diff(b) < 25, "left {r} {g} {b}");
    let [r, g, b, _] = pixel(&image, 10.0, -1.0);
    assert!(b > r && b > 150 && g < 10, "down {r} {g} {b}");
    assert_golden!("colr_d_20", image);
}

#[wasm_bindgen_test(unsupported = test)]
fn colr_v1_composites_a_transformed_source_over_its_backdrop() {
    let (db, font) = load(COLR);
    let image = glyph(&db, font, 'E', 20.0);
    // Backdrop: red left half. Source: half-transparent blue square squeezed to x 5..15.
    near(pixel(&image, 2.0, -10.0), [255, 0, 0, 255]);
    near(pixel(&image, 7.0, -10.0), [128, 0, 128, 255]);
    near(pixel(&image, 12.0, -10.0), [0, 0, 128, 128]);
    near(pixel(&image, 17.0, -10.0), [0, 0, 0, 0]);
    assert_golden!("colr_e_20", image);
}

#[wasm_bindgen_test(unsupported = test)]
fn colour_glyphs_stay_in_colour_in_lcd_mode() {
    let (db, font) = load(COLR);
    let key = GlyphKey {
        mode: RasterMode::Lcd(LcdLayout::Rgb),
        ..GlyphKey::new(font, db.glyph_index(font, 'A'), 20.0)
    };
    assert_eq!(rasterize(&db, &key).unwrap().format, ImageFormat::Color);
}

#[wasm_bindgen_test(unsupported = test)]
fn colour_glyph_outlines_stroke_the_base_glyph() {
    let (db, font) = load(COLR);
    let key = GlyphKey {
        outline: 4,
        ..GlyphKey::new(font, db.glyph_index(font, 'A'), 20.0)
    };
    let image = rasterize(&db, &key).unwrap();
    assert_eq!(image.format, ImageFormat::Coverage);
    // A 1 px radius around the 20 px square.
    assert_eq!(
        (image.left, image.top, image.width, image.height),
        (-1.0, -21.0, 22, 22)
    );
}

fn placement(image: &GlyphImage) -> (f32, f32, u32, u32, f32) {
    (
        image.left,
        image.top,
        image.width,
        image.height,
        image.scale,
    )
}

/// The fixture PNG's quadrants, premultiplied: red, green / blue, half-transparent white.
fn assert_quadrants(image: &GlyphImage) {
    let at = |x: usize, y: usize| {
        let i = (y * 16 + x) * 4;
        <[u8; 4]>::try_from(&image.data[i..i + 4]).unwrap()
    };
    assert_eq!(at(0, 0), [255, 0, 0, 255]);
    assert_eq!(at(15, 0), [0, 255, 0, 255]);
    assert_eq!(at(0, 15), [0, 0, 255, 255]);
    assert_eq!(at(15, 15), [128, 128, 128, 128]);
}

#[wasm_bindgen_test(unsupported = test)]
fn sbix_bitmaps_sit_at_their_origin_offset_scaled_to_the_size() {
    let (db, font) = load(SBIX);
    // A 16 ppem PNG with origin offset (2, -1): its bottom edge is 1 px below the baseline.
    let image = glyph(&db, font, 'A', 16.0);
    assert_eq!(image.format, ImageFormat::Color);
    assert_eq!(placement(&image), (2.0, -15.0, 16, 16, 1.0));
    assert_quadrants(&image);
    assert_golden!("sbix_a_16", image);
    // Drawn at 32 px the strike is stretched twice.
    let image = glyph(&db, font, 'A', 32.0);
    assert_eq!(placement(&image), (4.0, -30.0, 16, 16, 2.0));
}

#[wasm_bindgen_test(unsupported = test)]
fn cbdt_bitmaps_sit_at_their_bearings_scaled_to_the_size() {
    let (db, font) = load(CBDT);
    // A 16 ppem PNG with bearing (1, 14).
    let image = glyph(&db, font, 'A', 16.0);
    assert_eq!(image.format, ImageFormat::Color);
    assert_eq!(placement(&image), (1.0, -14.0, 16, 16, 1.0));
    assert_quadrants(&image);
    assert_golden!("cbdt_a_16", image);
    let image = glyph(&db, font, 'A', 8.0);
    assert_eq!(placement(&image), (0.5, -7.0, 16, 16, 0.5));
}

fn with(db: &mut FontDb, base: FontId, settings: FontSettings) -> FontId {
    let id = db.derive(base);
    db.set_settings(id, settings);
    id
}

#[wasm_bindgen_test(unsupported = test)]
fn a_selected_palette_paints_colr_layers() {
    let (mut db, font) = load(COLR);
    let second = with(
        &mut db,
        font,
        FontSettings {
            palette: 1,
            ..Default::default()
        },
    );
    // Palette 1 is cyan, magenta, yellow: the square takes entry 0, the inner square entry 2.
    let image = glyph(&db, second, 'A', 20.0);
    near(pixel(&image, 2.0, -18.0), [0, 255, 255, 255]);
    near(pixel(&image, 10.0, -10.0), [255, 255, 0, 255]);
    // A palette the font lacks falls back to the first.
    let missing = with(
        &mut db,
        font,
        FontSettings {
            palette: 7,
            ..Default::default()
        },
    );
    near(
        pixel(&glyph(&db, missing, 'A', 20.0), 2.0, -18.0),
        [255, 0, 0, 255],
    );
}

#[wasm_bindgen_test(unsupported = test)]
fn custom_palette_colours_replace_their_entries() {
    let (mut db, font) = load(COLR);
    let custom = with(
        &mut db,
        font,
        FontSettings {
            palette_colors: vec![(2, [255, 255, 255, 128])],
            ..Default::default()
        },
    );
    let image = glyph(&db, custom, 'A', 20.0);
    near(pixel(&image, 2.0, -18.0), [255, 0, 0, 255]);
    // Half-transparent white over red, premultiplied.
    near(pixel(&image, 10.0, -10.0), [255, 128, 128, 255]);
}

#[wasm_bindgen_test(unsupported = test)]
fn emboldened_colr_glyphs_grow_in_place_and_shift_right() {
    let (mut db, font) = load(COLR);
    let bold = with(
        &mut db,
        font,
        FontSettings {
            embolden: 3.2,
            ..Default::default()
        },
    );
    // Strength 3.2 × 20 / 16 = 4 px grows the 20 px square 2 px on every side, then the glyph
    // moves right by 3.2 × 20 / 64 = 1 px.
    let image = glyph(&db, bold, 'A', 20.0);
    assert_eq!(
        (image.left, image.top, image.width, image.height),
        (-1.0, -22.0, 24, 24)
    );
    near(pixel(&image, -1.0, -21.0), [255, 0, 0, 255]);
}

#[wasm_bindgen_test(unsupported = test)]
fn ebdt_gray_bitmaps_draw_at_their_exact_size_when_enabled() {
    let (mut db, font) = load(include_bytes!("fonts/ebdt.ttf"));
    let a = db.glyph_index(font, 'A');
    // Off by default, as Godot: the empty outline draws nothing.
    assert_eq!(rasterize(&db, &GlyphKey::new(font, a, 16.0)), None);
    let enabled = with(
        &mut db,
        font,
        FontSettings {
            embedded_bitmaps: true,
            ..Default::default()
        },
    );
    let image = rasterize(&db, &GlyphKey::new(enabled, a, 16.0)).unwrap();
    assert_eq!(image.format, ImageFormat::Coverage);
    // 4 x 2 px with bearing (1, 2): the top row is 2 px above the baseline.
    assert_eq!(placement(&image), (1.0, -2.0, 4, 2, 1.0));
    assert_eq!(image.data, [0, 85, 170, 255, 255, 170, 85, 0]);
    // Mono mode keeps the gray levels; other sizes use the outline.
    let mono = GlyphKey {
        mode: RasterMode::Mono,
        ..GlyphKey::new(enabled, a, 16.0)
    };
    assert_eq!(rasterize(&db, &mono).unwrap().data, image.data);
    assert_eq!(rasterize(&db, &GlyphKey::new(enabled, a, 17.0)), None);
}
