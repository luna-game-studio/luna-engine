//! Labels (Godot's Label): a label's paragraphs broken into lines at its width, its content
//! minimum and desired size, the lines that fit its height, and the glyph draws of its layers
//! (shadows, stacked shadows, stacked outlines, outline, fill) inside its `normal` style box.

use luna_ecs::{Entity, World};
use luna_text::{BreakFlags, FontDb, FontId, Glyph, GlyphFlags, JustifyFlags, OverrunFlags};
use luna_text::ShapedText;

use crate::draw::DrawList;
use crate::style::{DATA_STYLEBOX, SIDE_RIGHT, StyleBox, value};
use crate::text::{self, *};
use crate::*;

/// One line: its glyphs and its ascent and descent grown to the font height.
pub(crate) struct Line {
    pub text: ShapedText,
    pub ascent: f32,
    pub descent: f32,
}

/// The lines of one paragraph.
pub(crate) struct ParaLines {
    /// The paragraph's first character in the shown text.
    pub start: u32,
    pub rtl: bool,
    pub lines: Vec<Line>,
}

/// The `normal` style box around the text.
#[derive(Clone, Copy, Default)]
pub(crate) struct Inset {
    pub entity: Option<Entity>,
    pub min: [f32; 2],
    pub offset: [f32; 2],
    pub right: f32,
}

fn inset(world: &World, e: Entity) -> Inset {
    let entity = value(world, e, DATA_STYLEBOX, "normal").entity();
    let Some(b) = entity.and_then(|b| StyleBox::get(world, b)) else {
        return Inset::default();
    };
    Inset {
        entity,
        min: b.min_size(),
        offset: b.offset(),
        right: b.margin(SIDE_RIGHT),
    }
}

/// A label's text broken into lines.
pub(crate) struct Lines {
    pub s: text::Shaped,
    pub paras: Vec<ParaLines>,
    pub inset: Inset,
    /// The width the lines were broken at.
    pub width: f32,
    pub font_h: f32,
    /// The widest line (unwrapped paragraph when wrapping within a maximum width) by the height
    /// of the lines that show.
    pub min: [f32; 2],
}

impl Lines {
    /// `e`'s lines when it is `width` wide.
    pub fn new(world: &World, e: Entity, width: f32) -> Option<Lines> {
        let s = text::shape(world, e)?;
        let t = world.resource::<UiText>()?;
        let db = t.db();
        let label = s.label;
        let inset = inset(world, e);
        let font_h = db.metrics(s.style.font, s.style.size).height;
        let max = world.get::<UiMeasure>(e).map_or(-1.0, |m| m.max[0]);
        let wraps = label.autowrap != AUTOWRAP_OFF;
        let with_max = wraps && max > 0.0;
        let maximum = ((max - inset.min[0]) as i32).max(1) as f32;
        let width = match with_max {
            true => maximum,
            false => (width - inset.min[0]).trunc(),
        };
        let breaks = BreakFlags::MANDATORY
            | match label.autowrap {
                AUTOWRAP_ARBITRARY => BreakFlags::GRAPHEME_BOUND,
                AUTOWRAP_WORD => BreakFlags::WORD_BOUND,
                AUTOWRAP_WORD_SMART => BreakFlags::WORD_BOUND | BreakFlags::ADAPTIVE,
                _ => BreakFlags::NONE,
            }
            // Only the edge trimming bits.
            | BreakFlags(label.trim_flags & 0xE0);
        let mut min_w: f32 = 0.0;
        let mut paras = Vec::with_capacity(s.paras.len());
        for (start, p) in &s.paras {
            let mut p = p.clone();
            p.tab_align(&s.tab_stops);
            let mut lines: Vec<ShapedText> = (p.line_breaks(&db, &[width], breaks).into_iter())
                .map(|r| {
                    let mut line = p.substr(&db, r);
                    line.tab_align(&s.tab_stops);
                    line
                })
                .collect();
            if lines.is_empty() {
                // An empty paragraph is one empty line.
                lines.push(ShapedText::default());
            }
            if !wraps {
                min_w = lines.iter().fold(min_w, |w, l| w.max(l.width));
            } else if with_max {
                min_w = min_w.max(p.width);
            }
            let lines = lines.into_iter().map(|text| {
                let (mut ascent, mut descent) = (text.ascent, text.descent);
                if ascent + descent < font_h {
                    let diff = font_h - (ascent + descent);
                    ascent += diff / 2.0;
                    descent += diff - diff / 2.0;
                }
                Line {
                    text,
                    ascent,
                    descent,
                }
            });
            paras.push(ParaLines {
                start: *start,
                rtl: p.rtl,
                lines: lines.collect(),
            });
        }
        if with_max {
            min_w = min_w.min(maximum);
        }
        drop(db);
        let mut l = Lines {
            s,
            paras,
            inset,
            width,
            font_h,
            min: [min_w, 0.0],
        };
        l.min = match l.s.chars {
            0 => [1.0, font_h],
            _ => [min_w, l.shown_height()],
        };
        Some(l)
    }

    fn total(&self) -> usize {
        self.paras.iter().map(|p| p.lines.len()).sum()
    }

    fn skipped(&self) -> usize {
        self.s.label.lines_skipped.max(0) as usize
    }

    fn max_lines(&self, lines: usize) -> usize {
        match self.s.label.max_lines_visible {
            m if m >= 0 => lines.min(m as usize),
            _ => lines,
        }
    }

    /// Each paragraph with the range of its lines in `skipped..last`; stops at the first
    /// paragraph past `last`.
    fn range(&self, last: usize) -> Vec<(usize, std::ops::Range<usize>)> {
        let (skipped, mut at, mut out) = (self.skipped(), 0, vec![]);
        for (i, p) in self.paras.iter().enumerate() {
            let n = p.lines.len();
            if at + n <= skipped {
                at += n;
                continue;
            }
            let start = skipped.saturating_sub(at);
            let end = n.min(last.saturating_sub(at));
            if last <= at {
                break;
            }
            out.push((i, start..end));
            at += n;
        }
        out
    }

    /// The height of `range`'s lines with spacing between them.
    fn height_of(&self, range: &[(usize, std::ops::Range<usize>)]) -> f32 {
        let st = &self.s.style;
        let mut h = 0.0;
        for (p, lines) in range {
            for line in &self.paras[*p].lines[lines.clone()] {
                h += line.ascent + line.descent + st.line_spacing;
            }
            h += st.paragraph_spacing;
        }
        h
    }

    /// The height of the lines that show whatever the label's height.
    fn shown_height(&self) -> f32 {
        let st = &self.s.style;
        let last = self.total().min(self.max_lines(self.total()) + self.skipped());
        let h = self.height_of(&self.range(last));
        if h > 0.0 {
            h - st.line_spacing - st.paragraph_spacing
        } else {
            h
        }
    }

    /// The lines that fit `height` after the skipped ones, at most the label's maximum.
    pub fn fitting(&self, height: f32) -> usize {
        let st = &self.s.style;
        let limit = (height - self.inset.min[1] + st.line_spacing).ceil();
        let (mut h, mut n) = (0.0, 0);
        for (p, lines) in self.range(usize::MAX) {
            for line in &self.paras[p].lines[lines.start..] {
                h += line.ascent + line.descent + st.line_spacing;
                if h > limit {
                    break;
                }
                n += 1;
            }
            h += st.paragraph_spacing;
        }
        self.max_lines(n)
    }

    /// The content minimum (Godot's label minimum size).
    pub fn minimum(&self) -> [f32; 2] {
        let label = &self.s.label;
        let mut h = self.min[1].max(self.font_h);
        let cut = label.clip_text || label.overrun != OVERRUN_NO_TRIMMING;
        let [iw, ih] = self.inset.min;
        if label.autowrap != AUTOWRAP_OFF {
            if !label.clip_text && label.overrun != OVERRUN_NO_TRIMMING && label.max_lines_visible > 0
            {
                let line = self.font_h + self.s.style.line_spacing;
                h = h.min(line * label.max_lines_visible as f32);
            } else if cut {
                h = 1.0;
            }
            [1.0 + iw, h + ih]
        } else {
            [if cut { 1.0 } else { self.min[0] } + iw, h + ih]
        }
    }
}

/// Label `e`'s content minimum at `width`.
pub(crate) fn measure(world: &World, e: Entity, width: f32) -> [f32; 2] {
    Lines::new(world, e, width).map_or([0.0; 2], |l| l.minimum())
}

/// Label `e`'s desired size when it has a maximum width: its text unclipped, as wide as the
/// maximum allows.
pub(crate) fn desired(world: &World, e: Entity, width: f32) -> Option<[f32; 2]> {
    world.get::<UiLabel>(e)?;
    let max = world.get::<UiMeasure>(e)?.max[0];
    if max < 0.0 {
        return None;
    }
    let l = Lines::new(world, e, width)?;
    let [iw, ih] = l.inset.min;
    Some([(l.min[0] + iw).min(max.trunc()), l.min[1] + ih])
}

/// One glyph to draw: `outline` 0 fills it, more strokes its outline that wide.
pub(crate) struct GlyphDraw {
    pub font: Option<FontId>,
    pub id: u32,
    pub size: f32,
    pub flags: GlyphFlags,
    /// Pen position on the baseline plus the glyph's offset.
    pub at: [f32; 2],
    pub color: [f32; 4],
    pub outline: f32,
}

/// What label `e` draws at `size`: its text style and its glyphs back to front.
pub(crate) fn draws(
    world: &World,
    e: Entity,
    size: [f32; 2],
) -> Option<(LabelStyle, Vec<GlyphDraw>)> {
    let l = Lines::new(world, e, size[0])?;
    let rtl_layout = world
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0);
    let label = l.s.label;
    let st = &l.s.style;
    let mut out = Vec::new();
    let mut y = l.inset.offset[1];
    for (p, lines) in l.range(usize::MAX) {
        for line in &l.paras[p].lines[lines] {
            let free = size[0] - line.text.width;
            let x0 = match (label.h_align, rtl_layout) {
                (ALIGN_H_CENTER, _) => (free as i32 / 2) as f32,
                (ALIGN_RIGHT, false) | (ALIGN_LEFT, true) => (free - l.inset.right).trunc(),
                _ => l.inset.offset[0],
            };
            let baseline = y + line.ascent;
            pass(&mut out, &line.text.glyphs, [x0, baseline], st.color, 0.0);
            y = baseline + line.descent + st.line_spacing;
        }
        y += st.paragraph_spacing;
    }
    Some((l.s.style, out))
}

fn pass(out: &mut Vec<GlyphDraw>, glyphs: &[Glyph], pen: [f32; 2], color: [f32; 4], outline: f32) {
    let mut x = pen[0];
    for g in glyphs {
        for _ in 0..g.repeat {
            out.push(GlyphDraw {
                font: g.font,
                id: g.id,
                size: g.size,
                flags: g.flags,
                at: [x + g.offset[0], pen[1] + g.offset[1]],
                color,
                outline,
            });
            x += g.advance;
        }
    }
}

/// What a label draws behind its text: its `normal` style box over its rect.
pub(crate) fn drawing(world: &World, e: Entity) -> Vec<u8> {
    if world.get::<UiLabel>(e).is_none() {
        return vec![];
    }
    let Some(b) = inset(world, e).entity else {
        return vec![];
    };
    let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let mut l = DrawList::new();
    l.style_box(b, [0.0, 0.0, size[0], size[1]]);
    l.to_bytes()
}
