//! Multi-channel signed distance fields (MTSDF: three channels plus the true distance) with
//! fdsm, sized as Godot's msdfgen path.

use fdsm::bezier::scanline::FillRule;
use fdsm::bezier::{Point, Segment};
use fdsm::correct_error::{ErrorCorrectionConfig, correct_error_mtsdf};
use fdsm::generate::generate_mtsdf;
use fdsm::render::correct_sign_mtsdf;
use fdsm::shape::{Contour, Shape};
use image::Rgba32FImage;
use zeno::Command;

use super::outline::Outline;
use super::{GlyphImage, ImageFormat};

/// `outline` in pixels at the MSDF size, y up; `range` the encoded distance in pixels.
pub(super) fn rasterize(outline: &Outline, range: f32, scale: f32) -> Option<GlyphImage> {
    let path = outline.commands(|[x, y]| [x, -y]);
    let b = zeno::bounds(&path, zeno::Style::default(), None);
    if b.width() <= 0.0 || b.height() <= 0.0 {
        return None;
    }
    // The glyph's bounds grown by the range; pixels start at the unrounded corner.
    let (left, top) = (b.min.x - range, b.min.y - range);
    let width = (b.max.x + range - left) as u32;
    let height = (b.max.y + range - top) as u32;
    let p = |v: zeno::Vector| Point::new((v.x - left) as f64, (v.y - top) as f64);
    let mut shape = Shape::default();
    let mut contour = Contour::default();
    let mut start = Point::origin();
    let mut at = Point::origin();
    for cmd in &path {
        let segment = match *cmd {
            Command::MoveTo(to) => {
                (start, at) = (p(to), p(to));
                None
            }
            Command::LineTo(to) => Some(Segment::line(at, p(to))),
            Command::QuadTo(c, to) => Some(Segment::quad(at, p(c), p(to))),
            Command::CurveTo(c0, c1, to) => Some(Segment::cubic(at, p(c0), p(c1), p(to))),
            Command::Close => {
                if at != start {
                    contour.segments.push(Segment::line(at, start));
                }
                at = start;
                shape.contours.push(std::mem::take(&mut contour));
                None
            }
        };
        if let Some(segment) = segment {
            at = segment.end();
            contour.segments.push(segment);
        }
    }
    // msdfgen's default corner threshold of 3 radians.
    let colored = Shape::edge_coloring_simple(shape, 3.0f64.sin(), 0);
    let prepared = colored.prepare();
    let mut field = Rgba32FImage::new(width, height);
    let range = range as f64;
    generate_mtsdf(&prepared, range, &mut field);
    correct_error_mtsdf(
        &mut field,
        &colored,
        &prepared,
        range,
        &ErrorCorrectionConfig::default(),
    );
    correct_sign_mtsdf(&mut field, &prepared, FillRule::Nonzero);
    // Quantized as Godot: × 256, clamped.
    let data = field
        .into_raw()
        .into_iter()
        .map(|v| (v * 256.0).clamp(0.0, 255.0) as u8)
        .collect();
    Some(GlyphImage {
        format: ImageFormat::Msdf,
        width,
        height,
        data,
        left: left * scale,
        top: top * scale,
        scale,
    })
}
