//! Glyph rasterization: outlines into coverage (gray, LCD, strokes), colour glyphs and MSDF.

mod bitmap;
mod color;
#[cfg(feature = "msdf")]
mod msdf;
mod outline;
mod svg;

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

/// Horizontal glyph positions finer than a pixel, as Godot's font option.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum SubpixelPositioning {
    /// Whole pixels: shaped advances round, one raster bin.
    Disabled,
    /// Quarter pixels up to 16 px, half pixels up to 20 px, whole pixels above.
    #[default]
    Auto,
    OneHalf,
    OneQuarter,
}

impl SubpixelPositioning {
    /// Whether shaping keeps fractional advances at `size` pixels.
    pub(crate) fn fractional(self, size: f32) -> bool {
        match self {
            Self::Disabled => false,
            Self::Auto => size <= 20.0,
            Self::OneHalf | Self::OneQuarter => true,
        }
    }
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
    /// Aliased coverage, 0 or 255 (Godot's antialiasing off).
    Mono,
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
    /// Horizontal subpixel position, `0..subpixel_bins(font's positioning, size)`.
    pub subpixel: u8,
    pub mode: RasterMode,
    /// Outline width in physical pixels; 0 rasterizes the glyph itself.
    pub outline: u16,
    /// Turned 90 degrees clockwise about the pen, for sideways glyphs of vertical text; the
    /// subpixel bin then runs down.
    pub sideways: bool,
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
            sideways: false,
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

/// Subpixel positions per pixel at a physical size (1/64 px); automatic: 4 up to 16 px, 2 up
/// to 20 px.
pub fn subpixel_bins(positioning: SubpixelPositioning, size: u32) -> u8 {
    match (positioning, size) {
        (SubpixelPositioning::Disabled, _) => 1,
        (SubpixelPositioning::OneHalf, _) => 2,
        (SubpixelPositioning::OneQuarter, _) => 4,
        (SubpixelPositioning::Auto, 0..=1024) => 4,
        (SubpixelPositioning::Auto, 1025..=1280) => 2,
        (SubpixelPositioning::Auto, _) => 1,
    }
}

/// Splits a pen x position into the whole pixel the glyph image is placed from and the
/// subpixel bin to rasterize, rounding to the nearest bin.
pub fn subpixel_position(positioning: SubpixelPositioning, size: u32, x: f32) -> (f32, u8) {
    let bins = subpixel_bins(positioning, size) as f32;
    let x = if bins > 1.0 { x + 0.5 / bins } else { x };
    let pixel = x.floor();
    (pixel, ((x * bins).floor() - bins * pixel) as u8)
}

/// `v` rounded to FreeType's 1/64 px grid, so image bounds do not change with the last bits of
/// a float.
fn snap(v: f32) -> f32 {
    (v * 64.0).round() / 64.0
}

/// `image` turned 90 degrees clockwise about the pen.
fn turn(image: GlyphImage) -> GlyphImage {
    let (w, h) = (image.width as usize, image.height as usize);
    let bytes = image.data.len() / (w * h).max(1);
    let mut data = vec![0; image.data.len()];
    for y in 0..h {
        for x in 0..w {
            let to = (x * h + (h - 1 - y)) * bytes;
            let from = (y * w + x) * bytes;
            data[to..to + bytes].copy_from_slice(&image.data[from..from + bytes]);
        }
    }
    GlyphImage {
        width: image.height,
        height: image.width,
        data,
        left: -(image.top + h as f32 * image.scale),
        top: image.left,
        ..image
    }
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
        let gray = settings.embedded_bitmaps;
        if let Some(image) = bitmap::rasterize(&font, glyph, key.size_px(), gray) {
            return Some(if key.sideways { turn(image) } else { image });
        }
        let upem = font.head().map_or(1000, |h| h.units_per_em()).max(1);
        let s = key.size_px() / upem as f32;
        let [xx, xy, yx, yy] = settings.transform;
        let dx =
            key.subpixel as f32 / subpixel_bins(settings.subpixel_positioning, key.size) as f32;
        let device = |dx: f32| {
            let t = Transform {
                xx: s * xx,
                xy: s * xy,
                yx: -s * yx,
                yy: -s * yy,
                dx,
                dy: 0.0,
            };
            // Clockwise on screen: (x, y) becomes (-y, x).
            match key.sideways {
                false => t,
                true => Transform {
                    xx: -t.yx,
                    xy: -t.yy,
                    yx: t.xx,
                    yy: t.xy,
                    dx: -t.dy,
                    dy: t.dx,
                },
            }
        };
        // Godot shifts emboldened COLR glyphs right by the advance embolden adds.
        let colr = device(dx + settings.embolden * key.size_px() / 64.0);
        if let Some(image) = color::rasterize(&font, &location, settings, glyph, colr) {
            return Some(image);
        }
        let t = device(dx);
        if let Some(image) = svg::rasterize(&font, glyph, [t.xx, t.xy, t.yx, t.yy, t.dx, t.dy]) {
            return Some(image);
        }
    }
    if key.mode == RasterMode::Msdf {
        #[cfg(feature = "msdf")]
        {
            let size = settings.msdf_size.max(1) as f32;
            let outline =
                outline::prepare(&font, &location, settings, glyph, size, 0.0, key.sideways)?;
            let range = settings.msdf_pixel_range as f32;
            return msdf::rasterize(&outline, range, key.size_px() / size);
        }
        #[cfg(not(feature = "msdf"))]
        return None;
    }
    outline::rasterize(&font, &location, settings, glyph, key)
}
