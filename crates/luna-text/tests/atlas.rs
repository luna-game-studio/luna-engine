//! Glyph atlases: packing, dirty rectangles, whole-page LRU eviction that spares live glyphs.

use luna_text::{
    AtlasGlyph, AtlasKind, FontDb, FontId, FontSettings, GlyphAtlas, GlyphKey, ImageFormat,
    LcdLayout, RasterMode, rasterize,
};
use wasm_bindgen_test::wasm_bindgen_test;

const INTER: &[u8] = include_bytes!("fonts/inter_subset.ttf");
const COLR: &[u8] = include_bytes!("fonts/colr.ttf");

fn load(db: &mut FontDb, bytes: &[u8]) -> FontId {
    db.load(bytes.to_vec()).unwrap()[0]
}

fn key(db: &FontDb, font: FontId, ch: char, size: f32) -> GlyphKey {
    GlyphKey::new(font, db.glyph_index(font, ch), size)
}

/// The glyph's pixels as stored in its page, without the border.
fn stored(atlas: &GlyphAtlas, g: &AtlasGlyph) -> Vec<u8> {
    let page = &atlas.pages(g.kind)[g.page];
    let bpp = page.bytes_per_pixel();
    let [x, y, w, h] = g.uv.map(|v| v as usize);
    let mut out = Vec::new();
    for row in y + 1..y + h - 1 {
        let start = (row * page.size as usize + x + 1) * bpp;
        out.extend_from_slice(&page.data[start..start + (w - 2) * bpp]);
    }
    out
}

#[wasm_bindgen_test(unsupported = test)]
fn glyphs_are_packed_with_a_clear_border_and_reported_dirty_once() {
    let mut db = FontDb::new();
    let font = load(&mut db, INTER);
    let mut atlas = GlyphAtlas::new(256, 4);
    let a = key(&db, font, 'A', 16.0);
    let image = rasterize(&db, &a).unwrap();
    let g = atlas.glyph(&db, a).unwrap();
    assert_eq!(
        (g.kind, g.page, g.format),
        (AtlasKind::Coverage, 0, ImageFormat::Coverage)
    );
    // One transparent pixel around the image, in the page and in the drawn rectangle.
    assert_eq!(
        [g.uv[2], g.uv[3]],
        [image.width as u16 + 2, image.height as u16 + 2]
    );
    assert_eq!(
        g.rect,
        [
            image.left - 1.0,
            image.top - 1.0,
            image.width as f32 + 2.0,
            image.height as f32 + 2.0
        ]
    );
    assert_eq!(stored(&atlas, &g), image.data);
    let dirty = atlas.take_dirty();
    assert_eq!(dirty.len(), 1);
    assert_eq!((dirty[0].kind, dirty[0].page), (AtlasKind::Coverage, 0));
    let [x, y, w, h] = dirty[0].rect;
    assert!(x <= g.uv[0] as u32 && y <= g.uv[1] as u32);
    assert!(x + w >= (g.uv[0] + g.uv[2]) as u32 && y + h >= (g.uv[1] + g.uv[3]) as u32);
    // A cached glyph uploads nothing.
    assert_eq!(atlas.glyph(&db, a), Some(g));
    assert!(atlas.take_dirty().is_empty());
    // A space has nothing to draw.
    assert_eq!(atlas.glyph(&db, key(&db, font, ' ', 16.0)), None);
}

#[wasm_bindgen_test(unsupported = test)]
fn glyphs_go_to_pages_of_their_format() {
    let mut db = FontDb::new();
    let inter = load(&mut db, INTER);
    let colr = load(&mut db, COLR);
    let mut atlas = GlyphAtlas::new(256, 4);
    let lcd = GlyphKey {
        mode: RasterMode::Lcd(LcdLayout::Rgb),
        ..key(&db, inter, 'A', 16.0)
    };
    let g = atlas.glyph(&db, lcd).unwrap();
    assert_eq!((g.kind, g.format), (AtlasKind::Color, ImageFormat::Lcd));
    let g = atlas.glyph(&db, key(&db, colr, 'A', 16.0)).unwrap();
    assert_eq!((g.kind, g.format), (AtlasKind::Color, ImageFormat::Color));
    assert_eq!(atlas.pages(AtlasKind::Color)[0].bytes_per_pixel(), 4);
    assert_eq!(atlas.pages(AtlasKind::Coverage).len(), 0);
}

#[cfg(feature = "msdf")]
#[wasm_bindgen_test(unsupported = test)]
fn msdf_glyphs_share_one_image_across_sizes() {
    let mut db = FontDb::new();
    let font = load(&mut db, INTER);
    let mut atlas = GlyphAtlas::new(256, 4);
    let msdf = |size| GlyphKey {
        mode: RasterMode::Msdf,
        ..key(&db, font, 'T', size)
    };
    let big = atlas.glyph(&db, msdf(48.0)).unwrap();
    assert_eq!(big.kind, AtlasKind::Msdf);
    atlas.take_dirty();
    let small = atlas.glyph(&db, msdf(16.0)).unwrap();
    assert_eq!((small.page, small.uv), (big.page, big.uv));
    assert_eq!(small.rect, big.rect.map(|v| v / 3.0));
    assert!(atlas.take_dirty().is_empty());
}

#[wasm_bindgen_test(unsupported = test)]
fn changed_font_settings_rasterize_the_glyph_again() {
    let mut db = FontDb::new();
    let font = load(&mut db, INTER);
    let mut atlas = GlyphAtlas::new(256, 4);
    let t = key(&db, font, 'T', 16.0);
    let plain = atlas.glyph(&db, t).unwrap();
    db.set_settings(
        font,
        FontSettings {
            embolden: 1.0,
            ..Default::default()
        },
    );
    let bold = atlas.glyph(&db, t).unwrap();
    assert_eq!(bold.uv[2], plain.uv[2] + 1);
}

#[wasm_bindgen_test(unsupported = test)]
fn eviction_drops_the_least_recently_used_page_and_never_a_live_one() {
    let mut db = FontDb::new();
    let font = load(&mut db, INTER);
    // A 56 px capital fills most of a 64 px page, so each page holds one.
    let mut atlas = GlyphAtlas::new(64, 1);
    let [t, a, b] = ['T', 'A', 'B'].map(|c| key(&db, font, c, 56.0));

    let first_t = atlas.glyph(&db, t).unwrap();
    assert_eq!(first_t.page, 0);

    atlas.next_frame();
    assert_eq!(atlas.glyph(&db, t), Some(first_t));
    // Page 0 is live, so the over-full atlas grows past its page limit.
    let first_a = atlas.glyph(&db, a).unwrap();
    assert_eq!(first_a.page, 1);
    assert_eq!(stored(&atlas, &first_t), rasterize(&db, &t).unwrap().data);

    atlas.next_frame();
    // Reading 'A' does not use its page; touching it does.
    assert_eq!(atlas.cached(&db, a), Some(Some(first_a)));
    atlas.touch(AtlasKind::Coverage, 1);
    // 'T' (page 0) was last used a frame ago; 'A' (page 1) is live: page 0 goes.
    assert_eq!(atlas.cleared(), 0);
    let first_b = atlas.glyph(&db, b).unwrap();
    assert_eq!(first_b.page, 0);
    assert_eq!(atlas.cleared(), 1);
    assert_eq!(atlas.cached(&db, t), None, "gone with its page");
    assert_eq!(stored(&atlas, &first_a), rasterize(&db, &a).unwrap().data);
    let dirty = atlas.take_dirty();
    assert!(
        dirty
            .iter()
            .any(|d| d.page == 0 && d.rect == [0, 0, 64, 64])
    );

    // Both pages are live now: 'T' needs a third page.
    let second_t = atlas.glyph(&db, t).unwrap();
    assert_eq!(second_t.page, 2);
    assert_eq!(atlas.pages(AtlasKind::Coverage).len(), 3);
    assert_eq!(atlas.glyph(&db, a), Some(first_a));
    assert_eq!(atlas.glyph(&db, b), Some(first_b));
}

#[wasm_bindgen_test(unsupported = test)]
fn glyphs_larger_than_a_page_are_not_stored() {
    let mut db = FontDb::new();
    let font = load(&mut db, INTER);
    let mut atlas = GlyphAtlas::new(32, 1);
    assert_eq!(atlas.glyph(&db, key(&db, font, 'T', 64.0)), None);
    assert!(atlas.pages(AtlasKind::Coverage).is_empty());
}

#[wasm_bindgen_test(unsupported = test)]
fn a_cached_glyph_is_read_without_rasterizing_and_a_new_one_is_not() {
    let mut db = FontDb::new();
    let font = load(&mut db, INTER);
    let mut atlas = GlyphAtlas::new(256, 4);
    let (a, space) = (key(&db, font, 'A', 16.0), key(&db, font, ' ', 16.0));
    assert_eq!(atlas.cached(&db, a), None);
    let g = atlas.glyph(&db, a).unwrap();
    atlas.glyph(&db, space);
    assert_eq!(atlas.cached(&db, a), Some(Some(g)));
    assert_eq!(atlas.cached(&db, space), Some(None));
    let msdf = |size| GlyphKey {
        mode: RasterMode::Msdf,
        ..key(&db, font, 'A', size)
    };
    let small = atlas.glyph(&db, msdf(32.0));
    assert_eq!(atlas.cached(&db, msdf(32.0)), Some(small));
    let big = atlas.cached(&db, msdf(64.0));
    assert_eq!(big, Some(atlas.glyph(&db, msdf(64.0))));
}

#[wasm_bindgen_test(unsupported = test)]
fn a_glyph_rasterized_ahead_is_placed_as_glyph_places_it() {
    let mut db = FontDb::new();
    let font = load(&mut db, INTER);
    let (mut here, mut ahead) = (GlyphAtlas::new(256, 4), GlyphAtlas::new(256, 4));
    let msdf = GlyphKey {
        mode: RasterMode::Msdf,
        ..key(&db, font, 'B', 40.0)
    };
    for k in [key(&db, font, 'A', 16.0), key(&db, font, ' ', 16.0), msdf] {
        let at = here.stored_key(&db, k);
        let image = rasterize(&db, &at);
        let g = here.glyph(&db, k);
        assert_eq!(ahead.glyph_rasterized(&db, k, image), g);
        if let Some(g) = g {
            assert_eq!(stored(&here, &g), stored(&ahead, &g));
        }
    }
    // Cached: the image given is not needed.
    let a = key(&db, font, 'A', 16.0);
    assert_eq!(ahead.glyph_rasterized(&db, a, None), here.glyph(&db, a));
}
