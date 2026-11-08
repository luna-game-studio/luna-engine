//! Glyph rasterization: outlines into coverage (gray, LCD, strokes), colour glyphs and MSDF.

mod bitmap;
mod color;
#[cfg(feature = "msdf")]
mod msdf;
mod outline;

use skrifa::color::Transform;
use skrifa::raw::types::Tag;
use skrifa::raw::{FontRef, TableProvider};
use skrifa::{GlyphId, MetadataProvider};

use crate::fonts::{FontDb, FontId, Source};

/// Grid fitting of outlines before rasterization, as Godot's font hinting option.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Hinting {
    None,
    /// Vertical-only fitting (FreeType's light target).
    #[default]
    Light,
    Normal,
}

/// Order of an LCD panel's subpixels.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum LcdLayout {
    Rgb,
    Bgr,
    VerticalRgb,
    VerticalBgr,
}

/// How a glyph is turned into pixels. Colour glyphs come out in colour in any mode but MSDF.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum RasterMode {
    /// One coverage byte per pixel.
    #[default]
    Gray,
    /// Coverage per subpixel.
    Lcd(LcdLayout),
    /// Multi-channel signed distance field at the font's `msdf_size`.
    Msdf,
}

/// One rasterized glyph image. Glyph settings (variations, embolden, transform, hinting) come
/// from the font; `FontDb::revision` tells when they change.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    pub font: FontId,
    pub glyph: u32,
    /// Physical size (font size × oversampling) in 1/64 pixels.
    pub size: u32,
    /// Horizontal subpixel position, `0..subpixel_bins(size)`.
    pub subpixel: u8,
    pub mode: RasterMode,
    /// Outline width in physical pixels; 0 rasterizes the glyph itself.
    pub outline: u16,
}

impl GlyphKey {
    /// A gray glyph at `size` physical pixels, on the pixel grid, without outline.
    pub fn new(font: FontId, glyph: u32, size: f32) -> Self {
        Self {
            font,
            glyph,
            size: (size * 64.0) as u32,
            subpixel: 0,
            mode: RasterMode::Gray,
            outline: 0,
        }
    }

    pub(crate) fn size_px(&self) -> f32 {
        self.size as f32 / 64.0
    }
}

/// Pixel layout of a [`GlyphImage`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    /// One coverage byte per pixel.
    Coverage,
    /// RGBA, coverage of the red, green and blue subpixels; alpha 255.
    Lcd,
    /// RGBA with premultiplied alpha, sRGB-encoded.
    Color,
    /// RGBA: three distance channels and the true distance; 128 is the edge.
    Msdf,
}

/// A rasterized glyph.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphImage {
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    /// Rows top to bottom, `width × bytes per pixel` each.
    pub data: Vec<u8>,
    /// Offset of the image's top-left corner from the pen position in physical pixels, y down.
    pub left: f32,
    pub top: f32,
    /// Physical pixels per image pixel: 1 except for embedded bitmaps of another size and MSDF.
    pub scale: f32,
}

/// Physical size in 1/64 pixels for `size` pixels drawn at `oversampling` (root scale ×
/// content scale), which Godot clamps to 0.1–100 and quantizes to 1/64.
pub fn physical_size(size: f32, oversampling: f32) -> u32 {
    let level = (oversampling.clamp(0.1, 100.0) * 64.0) as u32;
    (size * 64.0 * level as f32 / 64.0) as u32
}

/// Subpixel positions per pixel at a physical size (1/64 px): 4 up to 16 px, 2 up to 20 px.
pub fn subpixel_bins(size: u32) -> u8 {
    match size {
        0..=1024 => 4,
        1025..=1280 => 2,
        _ => 1,
    }
}

/// Splits a pen x position into the whole pixel the glyph image is placed from and the
/// subpixel bin to rasterize, rounding to the nearest bin.
pub fn subpixel_position(size: u32, x: f32) -> (f32, u8) {
    let bins = subpixel_bins(size) as f32;
    let x = if bins > 1.0 { x + 0.5 / bins } else { x };
    let pixel = x.floor();
    (pixel, ((x * bins).floor() - bins * pixel) as u8)
}

/// Rasterizes one glyph. `None` when there is nothing to draw (glyph 0, empty outline, bitmap
/// fonts, whose pages are textures already).
pub fn rasterize(db: &FontDb, key: &GlyphKey) -> Option<GlyphImage> {
    if key.glyph == 0 || key.size == 0 {
        return None;
    }
    let face = db.face(key.font);
    let Source::Sfnt { blob, index } = &face.source else {
        return None;
    };
    let font = FontRef::from_index(blob.as_ref(), *index).ok()?;
    let settings = &face.settings;
    let location = font
        .axes()
        .location((settings.variations.iter()).map(|(tag, value)| (Tag::new(tag), *value)));
    let glyph = GlyphId::new(key.glyph);
    // Colour wins in every mode but MSDF; outlines stroke the plain glyph.
    if key.outline == 0 && key.mode != RasterMode::Msdf {
        if let Some(image) = bitmap::rasterize(&font, glyph, key.size_px()) {
            return Some(image);
        }
        let upem = font.head().map_or(1000, |h| h.units_per_em()).max(1);
        let s = key.size_px() / upem as f32;
        let [xx, xy, yx, yy] = settings.transform;
        let device = Transform {
            xx: s * xx,
            xy: s * xy,
            yx: -s * yx,
            yy: -s * yy,
            dx: key.subpixel as f32 / subpixel_bins(key.size) as f32,
            dy: 0.0,
        };
        if let Some(image) = color::rasterize(&font, &location, glyph, device) {
            return Some(image);
        }
    }
    if key.mode == RasterMode::Msdf {
        return msdf(&font, &location, settings, glyph, key);
    }
    outline::rasterize(&font, &location, settings, glyph, key)
}

#[cfg(feature = "msdf")]
fn msdf(
    font: &FontRef,
    location: &skrifa::instance::Location,
    settings: &crate::fonts::FontSettings,
    glyph: GlyphId,
    key: &GlyphKey,
) -> Option<GlyphImage> {
    let size = settings.msdf_size.max(1) as f32;
    let outline = outline::prepare(font, location, settings, glyph, size, 0.0)?;
    msdf::rasterize(
        &outline,
        settings.msdf_pixel_range as f32,
        key.size_px() / size,
    )
}

#[cfg(not(feature = "msdf"))]
fn msdf(
    _: &FontRef,
    _: &skrifa::instance::Location,
    _: &crate::fonts::FontSettings,
    _: GlyphId,
    _: &GlyphKey,
) -> Option<GlyphImage> {
    None
}
