//! Embedded bitmaps: colour (sbix, CBDT) decoded at their strike size and scaled when drawn;
//! gray or mono (EBDT) at their exact size only, as FreeType.

use skrifa::GlyphId;
use skrifa::bitmap::{BitmapData, BitmapFormat, BitmapStrikes, Origin};
use skrifa::instance::Size;
use skrifa::raw::{FontRef, TableProvider};

use super::{GlyphImage, ImageFormat};

/// The colour bitmap of the strike nearest `size` (exact, else larger, else smaller), else with
/// `gray`, the EBDT bitmap of a strike of exactly `size`.
pub(super) fn rasterize(
    font: &FontRef,
    glyph: GlyphId,
    size: f32,
    gray: bool,
) -> Option<GlyphImage> {
    let colour = [BitmapFormat::Sbix, BitmapFormat::Cbdt]
        .into_iter()
        .find_map(|f| BitmapStrikes::with_format(font, f));
    let bitmap = match colour {
        Some(strikes) => strikes.glyph_for_size(Size::new(size), glyph)?,
        None if gray => {
            let strikes = BitmapStrikes::with_format(font, BitmapFormat::Ebdt)?;
            let strike = strikes.iter().find(|s| s.ppem() == size)?;
            strike.get(glyph)?
        }
        None => return None,
    };
    let mut format = ImageFormat::Color;
    let (width, height, data) = match bitmap.data {
        BitmapData::Png(png) => decode_png(png)?,
        BitmapData::Bgra(bgra) => {
            let pixels = bgra.as_chunks::<4>().0.iter();
            let rgba = pixels.flat_map(|&[b, g, r, a]| [r, g, b, a]).collect();
            (bitmap.width, bitmap.height, rgba)
        }
        BitmapData::Mask(mask) => {
            format = ImageFormat::Coverage;
            let data = mask.decode(bitmap.width, bitmap.height).ok()?;
            (bitmap.width, bitmap.height, data)
        }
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
        format,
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
        png::ColorType::Rgb => (buf.as_chunks::<3>().0.iter())
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => (buf.as_chunks::<2>().0.iter())
            .flat_map(|&[g, a]| [g, g, g, a])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    let premultiplied = (rgba.as_chunks::<4>().0.iter())
        .flat_map(|&[r, g, b, a]| {
            let m = |c: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
            [m(r), m(g), m(b), a]
        })
        .collect();
    Some((info.width, info.height, premultiplied))
}
