//! COLRv0 / v1 glyphs painted on the CPU: solid and gradient fills, glyph and box clips,
//! transforms and every composite mode.

use skrifa::color::{Brush, ColorPainter, ColorStop, CompositeMode, Extend, Transform};
use skrifa::instance::Location;
use skrifa::raw::types::BoundingBox;
use skrifa::raw::{FontRef, TableProvider};
use skrifa::{GlyphId, MetadataProvider};
use zeno::{Command, Mask, PathBuilder, Vector};

use super::outline::load_unscaled;
use super::{GlyphImage, ImageFormat, snap};
use crate::fonts::FontSettings;

type Rgba = [f32; 4];

/// Largest canvas painted, against malformed fonts.
const MAX_PIXELS: f32 = 4096.0 * 4096.0;

/// Paints `glyph` with `device` mapping font units to pixels, y down. `None` when the font has
/// no colour version of the glyph or it paints nothing.
pub(super) fn rasterize(
    font: &FontRef,
    location: &Location,
    settings: &FontSettings,
    glyph: GlyphId,
    device: Transform,
) -> Option<GlyphImage> {
    let color_glyph = font.color_glyphs().get(glyph)?;
    let palettes = font.color_palettes();
    let mut palette: Vec<[u8; 4]> = (palettes.get(settings.palette))
        .or_else(|| palettes.get(0))
        .map(|p| {
            p.colors()
                .iter()
                .map(|c| [c.red, c.green, c.blue, c.alpha])
                .collect()
        })
        .unwrap_or_default();
    for &(index, color) in &settings.palette_colors {
        if let Some(entry) = palette.get_mut(index as usize) {
            *entry = color;
        }
    }
    // Clip glyphs grow in place by the font's synthetic bold, as HarfBuzz's.
    let upem = font.head().map_or(1000, |h| h.units_per_em()).max(1);
    let embolden = settings.embolden * upem as f32 / 16.0;
    let mut painter = Painter {
        font,
        location,
        embolden,
        palette,
        transforms: vec![device],
        canvas: None,
        bounds: None,
    };
    // First pass: the union of every clip, in pixels.
    color_glyph.paint(location, &mut painter).ok()?;
    let [x0, y0, x1, y1] = painter.bounds?;
    let (left, top) = (snap(x0).floor(), snap(y0).floor());
    let (w, h) = (snap(x1).ceil() - left, snap(y1).ceil() - top);
    if w <= 0.0 || h <= 0.0 || w * h > MAX_PIXELS {
        return None;
    }
    painter.canvas = Some(Canvas::new(w as usize, h as usize, left, top));
    painter.transforms.truncate(1);
    color_glyph.paint(location, &mut painter).ok()?;
    let canvas = painter.canvas?;
    let data = (canvas.layers[0].iter())
        .flat_map(|p| p.map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8))
        .collect();
    Some(GlyphImage {
        format: ImageFormat::Color,
        width: w as u32,
        height: h as u32,
        data,
        left,
        top,
        scale: 1.0,
    })
}

struct Canvas {
    w: usize,
    h: usize,
    left: f32,
    top: f32,
    /// Clip coverage per pixel; the last is current.
    clips: Vec<Vec<f32>>,
    /// Premultiplied layers; the last is drawn into.
    layers: Vec<Vec<Rgba>>,
}

impl Canvas {
    fn new(w: usize, h: usize, left: f32, top: f32) -> Self {
        Self {
            w,
            h,
            left,
            top,
            clips: vec![vec![1.0; w * h]],
            layers: vec![vec![[0.0; 4]; w * h]],
        }
    }

    fn push_clip(&mut self, path: &[Command]) {
        let mask = Mask::new(path)
            .size(self.w as u32, self.h as u32)
            .offset(Vector::new(-self.left, -self.top))
            .render()
            .0;
        let current = self.clips.last().unwrap();
        let clip = (current.iter().zip(mask))
            .map(|(c, m)| c * m as f32 / 255.0)
            .collect();
        self.clips.push(clip);
    }
}

struct Painter<'a, 'f> {
    font: &'a FontRef<'f>,
    location: &'a Location,
    /// Synthetic bold strength in font units.
    embolden: f32,
    palette: Vec<[u8; 4]>,
    transforms: Vec<Transform>,
    /// `None` in the bounds pass.
    canvas: Option<Canvas>,
    bounds: Option<[f32; 4]>,
}

impl Painter<'_, '_> {
    fn transform(&self) -> Transform {
        *self.transforms.last().unwrap()
    }

    fn map(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let t = self.transform();
        [t.xx * x + t.xy * y + t.dx, t.yx * x + t.yy * y + t.dy]
    }

    /// A clip path in pixels; extends the bounds in the bounds pass.
    fn clip(&mut self, path: Vec<Command>) {
        match &mut self.canvas {
            Some(canvas) => canvas.push_clip(&path),
            None => {
                let b = zeno::bounds(&path, zeno::Style::default(), None);
                let [x0, y0, x1, y1] =
                    self.bounds
                        .unwrap_or([f32::MAX, f32::MAX, f32::MIN, f32::MIN]);
                self.bounds = Some([
                    x0.min(b.min.x),
                    y0.min(b.min.y),
                    x1.max(b.max.x),
                    y1.max(b.max.y),
                ]);
            }
        }
    }

    /// Premultiplied colour of a palette entry (0xFFFF: the foreground, white) times `alpha`.
    fn color(&self, index: u16, alpha: f32) -> Rgba {
        let [r, g, b, a] = (self.palette.get(index as usize).copied()).unwrap_or([255; 4]);
        let a = a as f32 / 255.0 * alpha;
        let c = |v: u8| v as f32 / 255.0 * a;
        [c(r), c(g), c(b), a]
    }

    fn color_line(&self, stops: &[ColorStop], extend: Extend, t: f32) -> Rgba {
        let t = match extend {
            Extend::Repeat => t - t.floor(),
            Extend::Reflect => {
                let u = t.rem_euclid(2.0);
                if u > 1.0 { 2.0 - u } else { u }
            }
            _ => t,
        };
        let stop = |s: &ColorStop| self.color(s.palette_index, s.alpha);
        let (first, last) = (stops.first().unwrap(), stops.last().unwrap());
        if t <= first.offset {
            return stop(first);
        }
        if t >= last.offset {
            return stop(last);
        }
        let i = stops.windows(2).position(|w| t <= w[1].offset).unwrap();
        let (a, b) = (&stops[i], &stops[i + 1]);
        let f = if b.offset > a.offset {
            (t - a.offset) / (b.offset - a.offset)
        } else {
            0.0
        };
        let (ca, cb) = (stop(a), stop(b));
        [0, 1, 2, 3].map(|k| ca[k] + (cb[k] - ca[k]) * f)
    }

    /// The brush colour at a point in the brush's space, if it paints there.
    fn brush_at(&self, brush: &Brush, [x, y]: [f32; 2]) -> Option<Rgba> {
        match brush {
            Brush::Solid {
                palette_index,
                alpha,
            } => Some(self.color(*palette_index, *alpha)),
            Brush::LinearGradient {
                p0,
                p1,
                color_stops,
                extend,
            } => {
                let d = [p1.x - p0.x, p1.y - p0.y];
                let len2 = d[0] * d[0] + d[1] * d[1];
                if len2 == 0.0 || color_stops.is_empty() {
                    return None;
                }
                let t = ((x - p0.x) * d[0] + (y - p0.y) * d[1]) / len2;
                Some(self.color_line(color_stops, *extend, t))
            }
            Brush::RadialGradient {
                c0,
                r0,
                c1,
                r1,
                color_stops,
                extend,
            } => {
                if color_stops.is_empty() {
                    return None;
                }
                // The largest t with |p - c(t)| = r(t) >= 0, c and r interpolated from 0 to 1.
                let cd = [c1.x - c0.x, c1.y - c0.y];
                let pd = [x - c0.x, y - c0.y];
                let dr = r1 - r0;
                let a = cd[0] * cd[0] + cd[1] * cd[1] - dr * dr;
                let b = pd[0] * cd[0] + pd[1] * cd[1] + r0 * dr;
                let c = pd[0] * pd[0] + pd[1] * pd[1] - r0 * r0;
                let r = |t: f32| r0 + t * dr;
                let t = if a.abs() < 1e-6 {
                    (b != 0.0).then(|| c / (2.0 * b)).filter(|&t| r(t) >= 0.0)?
                } else {
                    let disc = b * b - a * c;
                    if disc < 0.0 {
                        return None;
                    }
                    let (t1, t2) = ((b + disc.sqrt()) / a, (b - disc.sqrt()) / a);
                    let (hi, lo) = (t1.max(t2), t1.min(t2));
                    if r(hi) >= 0.0 {
                        hi
                    } else if r(lo) >= 0.0 {
                        lo
                    } else {
                        return None;
                    }
                };
                Some(self.color_line(color_stops, *extend, t))
            }
            Brush::SweepGradient {
                c0,
                start_angle,
                end_angle,
                color_stops,
                extend,
            } => {
                if color_stops.is_empty() || end_angle == start_angle {
                    return None;
                }
                // skrifa hands over clockwise angles.
                let angle = (c0.y - y).atan2(x - c0.x).to_degrees().rem_euclid(360.0);
                let t = (angle - start_angle) / (end_angle - start_angle);
                Some(self.color_line(color_stops, *extend, t))
            }
        }
    }
}

impl ColorPainter for Painter<'_, '_> {
    fn push_transform(&mut self, transform: Transform) {
        let t = self.transform() * transform;
        self.transforms.push(t);
    }

    fn pop_transform(&mut self) {
        self.transforms.pop();
    }

    fn push_clip_glyph(&mut self, glyph_id: GlyphId) {
        let path = match load_unscaled(self.font, self.location, glyph_id) {
            Some(mut outline) => {
                outline.embolden(self.embolden, true);
                outline.commands(|p| self.map(p))
            }
            None => Vec::new(),
        };
        self.clip(path);
    }

    fn push_clip_box(&mut self, b: BoundingBox<f32>) {
        let mut path = Vec::new();
        PathBuilder::move_to(&mut path, self.map([b.x_min, b.y_min]));
        PathBuilder::line_to(&mut path, self.map([b.x_max, b.y_min]));
        PathBuilder::line_to(&mut path, self.map([b.x_max, b.y_max]));
        PathBuilder::line_to(&mut path, self.map([b.x_min, b.y_max]));
        PathBuilder::close(&mut path);
        self.clip(path);
    }

    fn pop_clip(&mut self) {
        if let Some(canvas) = &mut self.canvas {
            canvas.clips.pop();
        }
    }

    fn fill(&mut self, brush: Brush<'_>) {
        let Some(canvas) = &self.canvas else { return };
        let t = self.transform();
        let det = t.xx * t.yy - t.xy * t.yx;
        if det == 0.0 {
            return;
        }
        // Pixel centres back into brush space.
        let inverse = |x: f32, y: f32| {
            let (x, y) = (x - t.dx, y - t.dy);
            [(t.yy * x - t.xy * y) / det, (t.xx * y - t.yx * x) / det]
        };
        let (w, left, top) = (canvas.w, canvas.left, canvas.top);
        let clip = canvas.clips.last().unwrap();
        let colors: Vec<(usize, Rgba)> = (clip.iter().enumerate())
            .filter(|(_, c)| **c > 0.0)
            .filter_map(|(i, c)| {
                let p = inverse(left + (i % w) as f32 + 0.5, top + (i / w) as f32 + 0.5);
                self.brush_at(&brush, p).map(|s| (i, s.map(|v| v * c)))
            })
            .collect();
        let layer = self.canvas.as_mut().unwrap().layers.last_mut().unwrap();
        for (i, s) in colors {
            layer[i] = composite(CompositeMode::SrcOver, s, layer[i]);
        }
    }

    fn push_layer(&mut self, _mode: CompositeMode) {
        if let Some(canvas) = &mut self.canvas {
            canvas.layers.push(vec![[0.0; 4]; canvas.w * canvas.h]);
        }
    }

    fn pop_layer_with_mode(&mut self, mode: CompositeMode) {
        if let Some(canvas) = &mut self.canvas
            && canvas.layers.len() > 1
        {
            let top = canvas.layers.pop().unwrap();
            for (d, s) in canvas.layers.last_mut().unwrap().iter_mut().zip(top) {
                *d = composite(mode, s, *d);
            }
        }
    }
}

/// `src` composited onto `dst`, both premultiplied.
fn composite(mode: CompositeMode, s: Rgba, d: Rgba) -> Rgba {
    use CompositeMode::*;
    let (sa, da) = (s[3], d[3]);
    let pd = |fs: f32, fd: f32| [0, 1, 2, 3].map(|i| s[i] * fs + d[i] * fd);
    match mode {
        Clear => [0.0; 4],
        Src => s,
        Dest => d,
        DestOver => pd(1.0 - da, 1.0),
        SrcIn => pd(da, 0.0),
        DestIn => pd(0.0, sa),
        SrcOut => pd(1.0 - da, 0.0),
        DestOut => pd(0.0, 1.0 - sa),
        SrcAtop => pd(da, 1.0 - sa),
        DestAtop => pd(1.0 - da, sa),
        Xor => pd(1.0 - da, 1.0 - sa),
        Plus => pd(1.0, 1.0).map(|v| v.min(1.0)),
        Screen | Overlay | Darken | Lighten | ColorDodge | ColorBurn | HardLight | SoftLight
        | Difference | Exclusion | Multiply | HslHue | HslSaturation | HslColor | HslLuminosity => {
            blend(mode, s, d)
        }
        _ => pd(1.0, 1.0 - sa),
    }
}

/// The separable and HSL blend modes of the W3C compositing spec.
fn blend(mode: CompositeMode, s: Rgba, d: Rgba) -> Rgba {
    use CompositeMode::*;
    let straight = |c: Rgba| {
        if c[3] > 0.0 {
            [c[0] / c[3], c[1] / c[3], c[2] / c[3]]
        } else {
            [0.0; 3]
        }
    };
    let (cs, cb) = (straight(s), straight(d));
    let hard_light = |b: f32, s: f32| {
        if s <= 0.5 {
            b * 2.0 * s
        } else {
            let s = 2.0 * s - 1.0;
            b + s - b * s
        }
    };
    let separable = |f: &dyn Fn(f32, f32) -> f32| [0, 1, 2].map(|i| f(cb[i], cs[i]));
    let mixed = match mode {
        Multiply => separable(&|b, s| b * s),
        Screen => separable(&|b, s| b + s - b * s),
        Overlay => separable(&|b, s| hard_light(s, b)),
        Darken => separable(&|b, s| b.min(s)),
        Lighten => separable(&|b, s| b.max(s)),
        ColorDodge => separable(&|b, s| {
            if b == 0.0 {
                0.0
            } else if s >= 1.0 {
                1.0
            } else {
                (b / (1.0 - s)).min(1.0)
            }
        }),
        ColorBurn => separable(&|b, s| {
            if b >= 1.0 {
                1.0
            } else if s <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - b) / s).min(1.0)
            }
        }),
        HardLight => separable(&hard_light),
        SoftLight => separable(&|b, s| {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 {
                    ((16.0 * b - 12.0) * b + 4.0) * b
                } else {
                    b.sqrt()
                };
                b + (2.0 * s - 1.0) * (d - b)
            }
        }),
        Difference => separable(&|b, s| (b - s).abs()),
        Exclusion => separable(&|b, s| b + s - 2.0 * b * s),
        HslHue => set_lum(set_sat(cs, sat(cb)), lum(cb)),
        HslSaturation => set_lum(set_sat(cb, sat(cs)), lum(cb)),
        HslColor => set_lum(cs, lum(cb)),
        _ => set_lum(cb, lum(cs)),
    };
    let (sa, da) = (s[3], d[3]);
    let rgb = [0, 1, 2].map(|i| (1.0 - da) * s[i] + (1.0 - sa) * d[i] + sa * da * mixed[i]);
    [rgb[0], rgb[1], rgb[2], sa + da - sa * da]
}

fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    let c = c.map(|v| v + d);
    let l = lum(c);
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    c.map(|v| {
        let v = if n < 0.0 {
            l + (v - l) * l / (l - n)
        } else {
            v
        };
        if x > 1.0 {
            l + (v - l) * (1.0 - l) / (x - l)
        } else {
            v
        }
    })
}

fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    if x > n {
        c.map(|v| (v - n) * s / (x - n))
    } else {
        [0.0; 3]
    }
}
