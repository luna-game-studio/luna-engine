//! Outline glyphs: load (hinted), place, embolden, transform, rasterize with zeno.

use skrifa::instance::{Location, Size};
use skrifa::outline::{DrawSettings, HintingInstance, OutlinePen, SmoothMode, Target};
use skrifa::raw::FontRef;
use skrifa::{GlyphId, MetadataProvider};
use zeno::{Command, Mask, PathBuilder, Style};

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
    let path = outline.commands();
    let (data, place) = Mask::new(&path).style(Style::default()).render();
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
