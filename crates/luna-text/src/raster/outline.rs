//! Outline glyphs: load (hinted), place, embolden, transform, rasterize with zeno.

use skrifa::instance::{Location, Size};
use skrifa::outline::{
    DrawSettings, Engine, HintingInstance, HintingOptions, OutlinePen, SmoothMode, Target,
};
use skrifa::raw::FontRef;
use skrifa::{GlyphId, MetadataProvider};
use zeno::{Cap, Command, Join, Mask, PathBuilder, Stroke, Style, Vector};

use super::{
    GlyphImage, GlyphKey, Hinting, ImageFormat, LcdLayout, RasterMode, snap, subpixel_bins,
};
use crate::fonts::FontSettings;

#[derive(Copy, Clone, PartialEq)]
enum Verb {
    Line,
    Quad,
    Cubic,
}

/// One closed contour: a start point, then each segment's control and end points.
#[derive(Default)]
struct Contour {
    points: Vec<[f32; 2]>,
    verbs: Vec<Verb>,
}

/// Outline in pixels, y up, as the font draws it.
#[derive(Default)]
pub(super) struct Outline {
    contours: Vec<Contour>,
}

impl OutlinePen for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(Contour {
            points: vec![[x, y]],
            verbs: Vec::new(),
        });
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push(Verb::Line, &[[x, y]]);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.push(Verb::Quad, &[[cx0, cy0], [x, y]]);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.push(Verb::Cubic, &[[cx0, cy0], [cx1, cy1], [x, y]]);
    }

    fn close(&mut self) {}
}

impl Outline {
    fn push(&mut self, verb: Verb, points: &[[f32; 2]]) {
        if let Some(c) = self.contours.last_mut() {
            c.verbs.push(verb);
            c.points.extend_from_slice(points);
        }
    }

    fn points_mut(&mut self) -> impl Iterator<Item = &mut [f32; 2]> {
        self.contours.iter_mut().flat_map(|c| c.points.iter_mut())
    }

    /// FreeType's `FT_Outline_EmboldenXY`: every point moves out along its corner bisector by
    /// half the strength, then right and up by half, so the glyph grows right and up. In place
    /// (HarfBuzz's synthetic bold) skips the second move, so it grows evenly.
    pub(super) fn embolden(&mut self, strength: f32, in_place: bool) {
        let s = strength / 2.0;
        // FreeType's orientation test: twice the signed area, positive counter-clockwise.
        let mut area = 0.0;
        for c in &self.contours {
            let mut prev = *c.points.last().unwrap_or(&[0.0; 2]);
            for &p in &c.points {
                area += (p[1] - prev[1]) * (p[0] + prev[0]);
                prev = p;
            }
        }
        if s == 0.0 || area == 0.0 {
            return;
        }
        let clockwise = area < 0.0;
        for c in &mut self.contours {
            let pts = &mut c.points;
            let last = pts.len() - 1;
            let next = |x: usize| if x < last { x + 1 } else { 0 };
            let (mut inv, mut l_in) = ([0.0f32; 2], 0.0f32);
            let (mut anchor, mut l_anchor) = ([0.0f32; 2], 0.0f32);
            let (mut i, mut j, mut k) = (last, 0, None);
            while j != i && Some(i) != k {
                let (out, l_out) = if Some(j) != k {
                    let d = [pts[j][0] - pts[i][0], pts[j][1] - pts[i][1]];
                    let l = d[0].hypot(d[1]);
                    if l == 0.0 {
                        j = next(j);
                        continue;
                    }
                    ([d[0] / l, d[1] / l], l)
                } else {
                    (anchor, l_anchor)
                };
                if l_in != 0.0 {
                    if k.is_none() {
                        (k, anchor, l_anchor) = (Some(i), inv, l_in);
                    }
                    let d = inv[0] * out[0] + inv[1] * out[1];
                    let mut shift = [0.0, 0.0];
                    // Shift only where the contour turns by less than about 160 degrees.
                    if d > -0.9375 {
                        let d = d + 1.0;
                        shift = [inv[1] + out[1], inv[0] + out[0]];
                        let mut q = out[0] * inv[1] - out[1] * inv[0];
                        if clockwise {
                            shift[0] = -shift[0];
                            q = -q;
                        } else {
                            shift[1] = -shift[1];
                        }
                        // Collapsing segments limit the shift.
                        let l = l_in.min(l_out);
                        for v in &mut shift {
                            *v *= if s * q <= l * d { s / d } else { l / q };
                        }
                    }
                    let grow = if in_place { 0.0 } else { s };
                    while i != j {
                        pts[i][0] += grow + shift[0];
                        pts[i][1] += grow + shift[1];
                        i = next(i);
                    }
                } else {
                    i = j;
                }
                (inv, l_in) = (out, l_out);
                j = next(j);
            }
        }
    }

    /// Applies `[xx, xy, yx, yy]`: x' = xx·x + xy·y, y' = yx·x + yy·y.
    fn transform(&mut self, [xx, xy, yx, yy]: [f32; 4]) {
        for p in self.points_mut() {
            *p = [xx * p[0] + xy * p[1], yx * p[0] + yy * p[1]];
        }
    }

    /// zeno path commands with every point mapped by `p`.
    pub(super) fn commands(&self, p: impl Fn([f32; 2]) -> [f32; 2]) -> Vec<Command> {
        let mut out = Vec::new();
        for c in &self.contours {
            let mut pts = c.points.iter().copied().map(&p);
            let Some(start) = pts.next() else { continue };
            PathBuilder::move_to(&mut out, start);
            for verb in &c.verbs {
                match verb {
                    Verb::Line => PathBuilder::line_to(&mut out, pts.next().unwrap()),
                    Verb::Quad => {
                        PathBuilder::quad_to(&mut out, pts.next().unwrap(), pts.next().unwrap())
                    }
                    Verb::Cubic => PathBuilder::curve_to(
                        &mut out,
                        pts.next().unwrap(),
                        pts.next().unwrap(),
                        pts.next().unwrap(),
                    ),
                };
            }
            PathBuilder::close(&mut out);
        }
        out
    }
}

/// The glyph's outline at the key's size, hinted as the font settings ask, in pixels, y up.
fn load(
    font: &FontRef,
    location: &Location,
    settings: &FontSettings,
    glyph: GlyphId,
    size: f32,
) -> Option<Outline> {
    let outlines = font.outline_glyphs();
    let outline_glyph = outlines.get(glyph)?;
    let mut out = Outline::default();
    let size = Size::new(size);
    let mode = match settings.hinting {
        Hinting::None => None,
        Hinting::Light => Some(SmoothMode::Light),
        Hinting::Normal => Some(SmoothMode::Normal),
    };
    let engine = if settings.force_autohinter {
        Engine::Auto(None)
    } else {
        Engine::AutoFallback
    };
    let instance = mode.and_then(|m| {
        let options = HintingOptions {
            engine,
            target: Target::from(m),
        };
        HintingInstance::new(&outlines, size, location, options).ok()
    });
    let settings = match &instance {
        Some(instance) => DrawSettings::hinted(instance, false),
        None => DrawSettings::unhinted(size, location),
    };
    outline_glyph.draw(settings, &mut out).ok()?;
    Some(out)
}

/// The glyph's outline in font units, y up.
pub(super) fn load_unscaled(
    font: &FontRef,
    location: &Location,
    glyph: GlyphId,
) -> Option<Outline> {
    let mut out = Outline::default();
    let settings = DrawSettings::unhinted(Size::unscaled(), location);
    font.outline_glyphs()
        .get(glyph)?
        .draw(settings, &mut out)
        .ok()?;
    Some(out)
}

/// The outline as Godot rasterizes it: hinted, shifted to its subpixel bin, emboldened and
/// transformed by the font's settings.
pub(super) fn prepare(
    font: &FontRef,
    location: &Location,
    settings: &FontSettings,
    glyph: GlyphId,
    size: f32,
    shift: f32,
    sideways: bool,
) -> Option<Outline> {
    let mut outline = load(font, location, settings, glyph, size)?;
    for p in outline.points_mut() {
        p[0] += shift;
    }
    if settings.embolden != 0.0 {
        outline.embolden(settings.embolden * size / 16.0, false);
    }
    if settings.transform != [1.0, 0.0, 0.0, 1.0] {
        outline.transform(settings.transform);
    }
    if sideways {
        // Clockwise on screen, y up: (x, y) becomes (y, -x).
        outline.transform([0.0, 1.0, -1.0, 0.0]);
    }
    Some(outline)
}

/// FreeType's LCD subpixel offset (21/64 px): each colour samples the outline moved by it.
const LCD_SHIFT: f32 = 21.0 / 64.0;

pub(super) fn rasterize(
    font: &FontRef,
    location: &Location,
    settings: &FontSettings,
    glyph: GlyphId,
    key: &GlyphKey,
) -> Option<GlyphImage> {
    let bins = subpixel_bins(settings.subpixel_positioning, key.size);
    let shift = key.subpixel as f32 / bins as f32;
    let outline = prepare(
        font,
        location,
        settings,
        glyph,
        key.size_px(),
        shift,
        key.sideways,
    )?;
    let path = outline.commands(|[x, y]| [x, -y]);
    // Godot strokes outlines with a radius of a quarter of their size, butt caps, round joins.
    let style = match key.outline {
        0 => Style::default(),
        size => Style::Stroke(
            *Stroke::new(size as f32 / 2.0)
                .join(Join::Round)
                .cap(Cap::Butt),
        ),
    };
    let lcd = match key.mode {
        RasterMode::Lcd(layout) => Some(layout),
        _ => None,
    };
    let (pad_x, pad_y) = match lcd {
        Some(LcdLayout::Rgb | LcdLayout::Bgr) => (LCD_SHIFT, 0.0),
        Some(_) => (0.0, LCD_SHIFT),
        None => (0.0, 0.0),
    };
    let b = zeno::bounds(&path, style, None);
    let (left, top) = (snap(b.min.x - pad_x).floor(), snap(b.min.y - pad_y).floor());
    let width = (snap(b.max.x + pad_x).ceil() - left).max(0.0) as u32;
    let height = (snap(b.max.y + pad_y).ceil() - top).max(0.0) as u32;
    if width == 0 || height == 0 {
        return None;
    }
    let render = |dx: f32, dy: f32| {
        Mask::new(&path)
            .style(style)
            .size(width, height)
            .offset(Vector::new(dx - left, dy - top))
            .render()
            .0
    };
    let (format, data) = match lcd {
        None if key.mode == RasterMode::Mono => {
            let aliased = render(0.0, 0.0).into_iter();
            let aliased = aliased.map(|c| if c >= 128 { 255 } else { 0 });
            (ImageFormat::Coverage, aliased.collect())
        }
        None => (ImageFormat::Coverage, render(0.0, 0.0)),
        Some(layout) => {
            // Red samples the outline moved right (down when vertical), blue the other way.
            let (dx, dy) = (pad_x, pad_y);
            let mut channels = [render(dx, dy), render(0.0, 0.0), render(-dx, -dy)];
            if matches!(layout, LcdLayout::Bgr | LcdLayout::VerticalBgr) {
                channels.swap(0, 2);
            }
            let rgba = (0..channels[0].len())
                .flat_map(|i| [channels[0][i], channels[1][i], channels[2][i], 255])
                .collect();
            (ImageFormat::Lcd, rgba)
        }
    };
    Some(GlyphImage {
        format,
        width,
        height,
        data,
        left,
        top,
        scale: 1.0,
    })
}
