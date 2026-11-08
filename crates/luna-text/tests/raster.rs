//! Glyph rasterization: one golden image per mode, and the effect of each font setting.

#[macro_use]
mod golden;

use luna_text::{
    FontDb, FontId, FontSettings, GlyphImage, GlyphKey, Hinting, ImageFormat, LcdLayout,
    RasterMode, SubpixelPositioning, physical_size, rasterize, subpixel_bins, subpixel_position,
};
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

fn top_row_peak(image: &GlyphImage) -> u8 {
    image.data[..image.width as usize]
        .iter()
        .copied()
        .max()
        .unwrap()
}

#[wasm_bindgen_test(unsupported = test)]
fn hinting_snaps_flat_tops_to_whole_pixels() {
    let (mut db, inter) = load(INTER);
    let none = unhinted(&mut db, inter);
    let normal = with(
        &mut db,
        inter,
        FontSettings {
            hinting: Hinting::Normal,
            ..Default::default()
        },
    );
    let t = db.glyph_index(inter, 'T');
    // 'T' tops out at 11.64 px: unhinted its top row is 64 % covered, hinted it is full.
    let raw = rasterize(&db, &GlyphKey::new(none, t, 16.0)).unwrap();
    assert!(top_row_peak(&raw) < 200, "{}", top_row_peak(&raw));
    for font in [inter, normal] {
        let fitted = rasterize(&db, &GlyphKey::new(font, t, 16.0)).unwrap();
        assert!(top_row_peak(&fitted) >= 250, "{}", top_row_peak(&fitted));
    }
    let light = rasterize(&db, &GlyphKey::new(inter, t, 16.0)).unwrap();
    assert_golden!("gray_t_16_light", light);
    let normal = rasterize(&db, &GlyphKey::new(normal, t, 16.0)).unwrap();
    assert_golden!("gray_t_16_normal", normal);
}

#[wasm_bindgen_test(unsupported = test)]
fn subpixel_bins_follow_the_automatic_rule() {
    let auto = SubpixelPositioning::Auto;
    assert_eq!(subpixel_bins(auto, 16 * 64), 4);
    assert_eq!(subpixel_bins(auto, 16 * 64 + 1), 2);
    assert_eq!(subpixel_bins(auto, 20 * 64), 2);
    assert_eq!(subpixel_bins(auto, 20 * 64 + 1), 1);
    // Quarter bins round to the nearest quarter: x + 1/8, then split into pixel and bin.
    assert_eq!(subpixel_position(auto, 16 * 64, 10.0), (10.0, 0));
    assert_eq!(subpixel_position(auto, 16 * 64, 10.3), (10.0, 1));
    assert_eq!(subpixel_position(auto, 16 * 64, 10.9), (11.0, 0));
    assert_eq!(subpixel_position(auto, 16 * 64, -0.3), (-1.0, 3));
    assert_eq!(subpixel_position(auto, 18 * 64, 10.3), (10.0, 1));
    assert_eq!(subpixel_position(auto, 18 * 64, 10.2), (10.0, 0));
    // One bin: the pen snaps down to the pixel.
    assert_eq!(subpixel_position(auto, 24 * 64, 10.9), (10.0, 0));
}

#[wasm_bindgen_test(unsupported = test)]
fn a_fonts_subpixel_positioning_fixes_the_bins_at_any_size() {
    for size in [8 * 64, 18 * 64, 64 * 64] {
        assert_eq!(subpixel_bins(SubpixelPositioning::Disabled, size), 1);
        assert_eq!(subpixel_bins(SubpixelPositioning::OneHalf, size), 2);
        assert_eq!(subpixel_bins(SubpixelPositioning::OneQuarter, size), 4);
    }
    let quarter = SubpixelPositioning::OneQuarter;
    assert_eq!(subpixel_position(quarter, 64 * 64, 10.3), (10.0, 1));
    assert_eq!(
        subpixel_position(SubpixelPositioning::Disabled, 8 * 64, 10.9),
        (10.0, 0)
    );
    // The rasterizer reads the font's setting: a quarter bin at 32 px moves the outline.
    let (mut db, font) = load(INTER);
    let font = with(
        &mut db,
        font,
        FontSettings {
            hinting: Hinting::None,
            subpixel_positioning: quarter,
            ..Default::default()
        },
    );
    let t = db.glyph_index(font, 'T');
    let at = |bin| {
        let key = GlyphKey {
            subpixel: bin,
            ..GlyphKey::new(font, t, 32.0)
        };
        centroid_x(&rasterize(&db, &key).unwrap())
    };
    assert!((at(1) - at(0) - 0.25).abs() < 0.1, "{}", at(1) - at(0));
}

fn centroid_x(image: &GlyphImage) -> f32 {
    let (mut sum, mut total) = (0.0, 0.0);
    for (i, &c) in image.data.iter().enumerate() {
        let x = (i % image.width as usize) as f32 + 0.5;
        sum += x * c as f32;
        total += c as f32;
    }
    image.left + sum / total
}

#[wasm_bindgen_test(unsupported = test)]
fn subpixel_bins_shift_the_outline_by_a_fraction_of_a_pixel() {
    let (mut db, font) = load(INTER);
    let font = unhinted(&mut db, font);
    let t = db.glyph_index(font, 'T');
    let at = |bin| {
        let key = GlyphKey {
            subpixel: bin,
            ..GlyphKey::new(font, t, 16.0)
        };
        centroid_x(&rasterize(&db, &key).unwrap())
    };
    for (bin, shift) in [(1, 0.25), (2, 0.5), (3, 0.75)] {
        assert!(
            (at(bin) - at(0) - shift).abs() < 0.1,
            "bin {bin}: {}",
            at(bin) - at(0)
        );
    }
    let half = GlyphKey {
        subpixel: 1,
        ..GlyphKey::new(font, t, 18.0)
    };
    let whole = GlyphKey::new(font, t, 18.0);
    let shift =
        centroid_x(&rasterize(&db, &half).unwrap()) - centroid_x(&rasterize(&db, &whole).unwrap());
    assert!((shift - 0.5).abs() < 0.1, "{shift}");
}

#[wasm_bindgen_test(unsupported = test)]
fn oversampling_scales_the_physical_size_in_64ths() {
    assert_eq!(physical_size(16.0, 1.0), 16 * 64);
    assert_eq!(physical_size(16.0, 1.5), 24 * 64);
    // 1.3 is stored as 83 / 64.
    assert_eq!(physical_size(16.0, 1.3), 1328);
    // Clamped to 0.1 ..= 100.
    assert_eq!(physical_size(16.0, 0.01), 96);
    assert_eq!(physical_size(1.0, 1000.0), 6400);
}

fn bounds(image: &GlyphImage) -> (f32, f32, u32, u32) {
    (image.left, image.top, image.width, image.height)
}

#[wasm_bindgen_test(unsupported = test)]
fn embolden_grows_the_glyph_right_and_up_by_strength_times_size_over_16() {
    let (mut db, font) = load(INTER);
    let plain = unhinted(&mut db, font);
    let bold = with(
        &mut db,
        font,
        FontSettings {
            hinting: Hinting::None,
            embolden: 1.0,
            ..Default::default()
        },
    );
    let t = db.glyph_index(font, 'T');
    // 'T' spans x 0.77..9.56, y 0..11.64; one pixel of strength at 16 px moves the right
    // and top edges out by a pixel and keeps the left and bottom edges.
    let plain = rasterize(&db, &GlyphKey::new(plain, t, 16.0)).unwrap();
    let bold = rasterize(&db, &GlyphKey::new(bold, t, 16.0)).unwrap();
    assert_eq!(bounds(&plain), (0.0, -12.0, 10, 12));
    assert_eq!(bounds(&bold), (0.0, -13.0, 11, 13));
    assert_golden!("gray_t_16_bold", bold);
}

#[wasm_bindgen_test(unsupported = test)]
fn transform_slants_and_flips_the_outline() {
    let (mut db, font) = load(INTER);
    let settings = |transform| FontSettings {
        hinting: Hinting::None,
        transform,
        ..Default::default()
    };
    let slanted = with(&mut db, font, settings([1.0, 0.25, 0.0, 1.0]));
    let flipped = with(&mut db, font, settings([1.0, 0.0, 0.0, -1.0]));
    let t = db.glyph_index(font, 'T');
    // x += y / 4 moves the bar's left end to 3.35 and its right end to 12.47.
    let image = rasterize(&db, &GlyphKey::new(slanted, t, 16.0)).unwrap();
    assert_eq!(bounds(&image), (3.0, -12.0, 10, 12));
    assert_golden!("gray_t_16_slant", image);
    // y = -y: the glyph hangs below the baseline.
    let image = rasterize(&db, &GlyphKey::new(flipped, t, 16.0)).unwrap();
    assert_eq!(bounds(&image), (0.0, 0.0, 10, 12));
}

#[wasm_bindgen_test(unsupported = test)]
fn outline_strokes_both_sides_of_the_contour_by_a_quarter_of_its_size() {
    let (mut db, font) = load(INTER);
    let font = unhinted(&mut db, font);
    let t = db.glyph_index(font, 'T');
    let outline = |size, outline| GlyphKey {
        outline,
        ..GlyphKey::new(font, t, size)
    };
    // Outline 8 strokes 2 px each side: x -1.23..11.56, y -2..13.64.
    let image = rasterize(&db, &outline(16.0, 8)).unwrap();
    assert_eq!(image.format, ImageFormat::Coverage);
    assert_eq!(bounds(&image), (-2.0, -14.0, 14, 16));
    assert_golden!("outline_t_16_8", image);
    // At 64 px the stem spans x 17.72..23.64, so a 2 px stroke leaves its middle empty.
    let filled = rasterize(&db, &GlyphKey::new(font, t, 64.0)).unwrap();
    let ring = rasterize(&db, &outline(64.0, 8)).unwrap();
    let at = |image: &GlyphImage, x: f32| {
        let row = (-10.0 - image.top) as usize;
        image.data[row * image.width as usize + (x - image.left) as usize]
    };
    assert_eq!(at(&filled, 20.0), 255);
    assert_eq!(at(&ring, 20.0), 0);
    assert_eq!(at(&ring, 17.0), 255);
}

fn lcd(db: &FontDb, font: FontId, glyph: u32, layout: LcdLayout) -> GlyphImage {
    let key = GlyphKey {
        mode: RasterMode::Lcd(layout),
        ..GlyphKey::new(font, glyph, 16.0)
    };
    rasterize(db, &key).unwrap()
}

fn rgb(image: &GlyphImage, x: usize, y: usize) -> [u8; 3] {
    let i = (y * image.width as usize + x) * 4;
    [image.data[i], image.data[i + 1], image.data[i + 2]]
}

fn swapped(a: &GlyphImage, b: &GlyphImage) -> bool {
    (a.data.chunks(4).zip(b.data.chunks(4))).all(|(a, b)| [a[0], a[1], a[2]] == [b[2], b[1], b[0]])
}

#[wasm_bindgen_test(unsupported = test)]
fn lcd_samples_each_subpixel_a_third_of_a_pixel_apart() {
    let (mut db, font) = load(INTER);
    let font = unhinted(&mut db, font);
    let t = db.glyph_index(font, 'T');
    let gray = rasterize(&db, &GlyphKey::new(font, t, 16.0)).unwrap();
    let image = lcd(&db, font, t, LcdLayout::Rgb);
    assert_eq!(image.format, ImageFormat::Lcd);
    assert_eq!(bounds(&image), bounds(&gray));
    assert!(image.data.chunks(4).all(|p| p[3] == 255));
    // The stem's left edge (x 4.43) is in column 4: its red third lies further left, so less
    // of it is covered than of its blue third.
    let [r, g, b] = rgb(&image, 4, 8);
    assert!(r < g && g < b, "{r} {g} {b}");
    assert_golden!("lcd_t_16_rgb", image);
    assert!(swapped(&image, &lcd(&db, font, t, LcdLayout::Bgr)));

    // Vertically the bar's lower edge (y 10.33, in the second row) covers more of the red
    // top third than of the blue bottom third.
    let image = lcd(&db, font, t, LcdLayout::VerticalRgb);
    assert_eq!(image.top, -12.0);
    let [r, g, b] = rgb(&image, 1, 1);
    assert!(r > g && g > b, "{r} {g} {b}");
    assert_golden!("lcd_t_16_vrgb", image);
    assert!(swapped(&image, &lcd(&db, font, t, LcdLayout::VerticalBgr)));
}

#[wasm_bindgen_test(unsupported = test)]
fn force_autohinter_replaces_the_fonts_own_hinting_instructions() {
    // Vazirmatn carries TrueType instructions, so it is hinted by its interpreter by default.
    let (mut db, font) = load(include_bytes!("fonts/Vazirmatn_Regular.woff2"));
    let settings = |hinting, force_autohinter| FontSettings {
        hinting,
        force_autohinter,
        ..Default::default()
    };
    let interpreted = with(&mut db, font, settings(Hinting::Normal, false));
    let auto = with(&mut db, font, settings(Hinting::Normal, true));
    let plain = with(&mut db, font, settings(Hinting::None, false));
    let plain_forced = with(&mut db, font, settings(Hinting::None, true));
    let glyph = db.glyph_index(font, 'H');
    let image = |font| rasterize(&db, &GlyphKey::new(font, glyph, 13.0)).unwrap();
    assert_ne!(image(interpreted), image(auto));
    // Without hinting there is nothing to force.
    assert_eq!(image(plain), image(plain_forced));
}

#[wasm_bindgen_test(unsupported = test)]
fn mono_glyphs_are_aliased_coverage_of_the_gray_shape() {
    let (mut db, font) = load(INTER);
    let font = unhinted(&mut db, font);
    let a = db.glyph_index(font, 'A');
    let gray = rasterize(&db, &GlyphKey::new(font, a, 16.0)).unwrap();
    let key = GlyphKey {
        mode: RasterMode::Mono,
        ..GlyphKey::new(font, a, 16.0)
    };
    let mono = rasterize(&db, &key).unwrap();
    assert_eq!(mono.format, ImageFormat::Coverage);
    assert_eq!(bounds(&mono), bounds(&gray));
    for (&m, &g) in mono.data.iter().zip(&gray.data) {
        assert!(m == 0 || m == 255, "{m}");
        if g > 192 {
            assert_eq!(m, 255);
        }
        if g < 64 {
            assert_eq!(m, 0);
        }
    }
    assert_golden!("mono_a_16", mono);
}

#[cfg(feature = "msdf")]
#[wasm_bindgen_test(unsupported = test)]
fn msdf_glyphs_are_generated_once_at_the_msdf_size_with_a_range_border() {
    let (mut db, font) = load(INTER);
    let font = unhinted(&mut db, font);
    let t = db.glyph_index(font, 'T');
    let msdf = |size| {
        let key = GlyphKey {
            mode: RasterMode::Msdf,
            ..GlyphKey::new(font, t, size)
        };
        rasterize(&db, &key).unwrap()
    };
    // At 48 px 'T' spans x 2.30..28.69, y 0..34.92; 16 px of range surround it.
    let image = msdf(48.0);
    assert_eq!(image.format, ImageFormat::Msdf);
    assert_eq!(bounds(&image), (-13.703125, -50.921875, 58, 66));
    assert_eq!(image.scale, 1.0);
    let median = |col: usize, row: usize| {
        let i = (row * image.width as usize + col) * 4;
        let mut c = [image.data[i], image.data[i + 1], image.data[i + 2]];
        c.sort();
        (c[1], image.data[i + 3])
    };
    // Inside the stem (x 13.3..17.7) 10 px up, and far outside at the corner.
    let (inside, _) = median(29, 40);
    assert!(inside > 140, "{inside}");
    assert_eq!(median(0, 0), (0, 0));
    assert_golden!("msdf_t", image);
    // Any size reuses the same field, scaled.
    let small = msdf(16.0);
    assert_eq!(small.data, image.data);
    assert_eq!((small.left, small.scale), (-13.703125 / 3.0, 1.0 / 3.0));
}
