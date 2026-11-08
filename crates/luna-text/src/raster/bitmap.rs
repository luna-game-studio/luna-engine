//! Embedded colour bitmaps (sbix, CBDT): decoded at their strike size and scaled when drawn.

use skrifa::GlyphId;
use skrifa::bitmap::{BitmapData, BitmapFormat, BitmapStrikes, Origin};
use skrifa::instance::Size;
use skrifa::raw::{FontRef, TableProvider};

use super::{GlyphImage, ImageFormat};

/// The colour bitmap of the strike nearest `size` (exact, else larger, else smaller).
pub(super) fn rasterize(font: &FontRef, glyph: GlyphId, size: f32) -> Option<GlyphImage> {
    let strikes = [BitmapFormat::Sbix, BitmapFormat::Cbdt]
        .into_iter()
        .find_map(|f| BitmapStrikes::with_format(font, f))?;
    let bitmap = strikes.glyph_for_size(Size::new(size), glyph)?;
    let (width, height, data) = match bitmap.data {
        BitmapData::Png(png) => decode_png(png)?,
        BitmapData::Bgra(bgra) => {
            let rgba = bgra
                .chunks_exact(4)
                .flat_map(|p| [p[2], p[1], p[0], p[3]])
                .collect();
            (bitmap.width, bitmap.height, rgba)
        }
        BitmapData::Mask(_) => return None,
    };
    let ppem = bitmap.ppem_y;
    let upem = font.head().map_or(1000, |h| h.units_per_em()).max(1) as f32;
    // Strike pixels from the pen, y up, as Skia places them.
    let x = bitmap.bearing_x * ppem / upem + bitmap.inner_bearing_x;
    let y = bitmap.bearing_y * ppem / upem + bitmap.inner_bearing_y;
    let top = match bitmap.placement_origin {
        Origin::TopLeft => y,
        Origin::BottomLeft => y + height as f32,
    };
    let scale = size / ppem;
    Some(GlyphImage {
        format: ImageFormat::Color,
        width,
        height,
        data,
        left: x * scale,
        top: -top * scale,
        scale,
    })
}

/// PNG to premultiplied RGBA8.
fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    let premultiplied = rgba
        .chunks_exact(4)
        .flat_map(|p| {
            let m = |c: u8| ((c as u32 * p[3] as u32 + 127) / 255) as u8;
            [m(p[0]), m(p[1]), m(p[2]), p[3]]
        })
        .collect();
    Some((info.width, info.height, premultiplied))
}
