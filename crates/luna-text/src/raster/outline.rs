//! Outline glyphs: load (hinted), place, embolden, transform, rasterize with zeno.

use skrifa::instance::{Location, Size};
use skrifa::outline::{DrawSettings, HintingInstance, OutlinePen, SmoothMode, Target};
use skrifa::raw::FontRef;
use skrifa::{GlyphId, MetadataProvider};
use zeno::{Cap, Command, Join, Mask, PathBuilder, Stroke, Style};

use super::{GlyphImage, GlyphKey, Hinting, ImageFormat, subpixel_bins};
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
    /// half the strength, then right and up by half, so the glyph grows right and up.
    fn embolden(&mut self, strength: f32) {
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
                    while i != j {
                        pts[i][0] += s + shift[0];
                        pts[i][1] += s + shift[1];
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

    /// zeno path commands, y flipped to point down.
    fn commands(&self) -> Vec<Command> {
        let p = |[x, y]: [f32; 2]| [x, -y];
        let mut out = Vec::new();
        for c in &self.contours {
            let mut pts = c.points.iter().copied().map(p);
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

/// The glyph's outline at the key's size, hinted as the font asks, in pixels, y up.
pub(super) fn load(
    font: &FontRef,
    location: &Location,
    hinting: Hinting,
    glyph: GlyphId,
    size: f32,
) -> Option<Outline> {
    let outlines = font.outline_glyphs();
    let outline_glyph = outlines.get(glyph)?;
    let mut out = Outline::default();
    let size = Size::new(size);
    let mode = match hinting {
        Hinting::None => None,
        Hinting::Light => Some(SmoothMode::Light),
        Hinting::Normal => Some(SmoothMode::Normal),
    };
    let instance = mode.and_then(|m| HintingInstance::new(&outlines, size, location, Target::from(m)).ok());
    let settings = match &instance {
        Some(instance) => DrawSettings::hinted(instance, false),
        None => DrawSettings::unhinted(size, location),
    };
    outline_glyph.draw(settings, &mut out).ok()?;
    Some(out)
}

pub(super) fn rasterize(
    font: &FontRef,
    location: &Location,
    settings: &FontSettings,
    glyph: GlyphId,
    key: &GlyphKey,
) -> Option<GlyphImage> {
    let mut outline = load(font, location, settings.hinting, glyph, key.size_px())?;
    // Godot shifts the outline before emboldening and transforming it.
    let shift = key.subpixel as f32 / subpixel_bins(key.size) as f32;
    for p in outline.points_mut() {
        p[0] += shift;
    }
    if settings.embolden != 0.0 {
        outline.embolden(settings.embolden * key.size_px() / 16.0);
    }
    if settings.transform != [1.0, 0.0, 0.0, 1.0] {
        outline.transform(settings.transform);
    }
    let path = outline.commands();
    // Godot strokes outlines with a radius of a quarter of their size, butt caps, round joins.
    let style = match key.outline {
        0 => Style::default(),
        size => Style::Stroke(*Stroke::new(size as f32 / 2.0).join(Join::Round).cap(Cap::Butt)),
    };
    let (data, place) = Mask::new(&path).style(style).render();
    if place.width == 0 || place.height == 0 {
        return None;
    }
    Some(GlyphImage {
        format: ImageFormat::Coverage,
        width: place.width,
        height: place.height,
        data,
        left: place.left as f32,
        top: place.top as f32,
        scale: 1.0,
    })
}
