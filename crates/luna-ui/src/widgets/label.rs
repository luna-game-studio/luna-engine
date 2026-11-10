//! Labels (Godot's Label): a label's paragraphs broken into lines at its width, its content
//! minimum and desired size, the lines that fit its height, and the glyph draws of its layers
//! (shadows, stacked shadows, stacked outlines, outline, fill) inside its `normal` style box.

use luna_ecs::{Entity, Registry};
use luna_text::{BreakFlags, FontDb, FontId, GlyphFlags, JustifyFlags, OverrunFlags, ShapedText};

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

fn inset(registry: &Registry, e: Entity) -> Inset {
    let entity = value(registry, e, DATA_STYLEBOX, "normal").entity();
    let Some(b) = entity.and_then(|b| StyleBox::get(registry, b)) else {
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
    pub fn new(registry: &Registry, e: Entity, width: f32) -> Option<Lines> {
        Self::with_inset(registry, e, width, inset(registry, e))
    }

    /// `e`'s lines when it is `width` wide with the text `inset` from its edges.
    pub fn with_inset(registry: &Registry, e: Entity, width: f32, inset: Inset) -> Option<Lines> {
        let s = text::shape(registry, e)?;
        let t = crate::text::read(registry)?;
        let db = t.db();
        let label = s.label;
        let font_h = db.metrics(s.style.font, s.style.size).height;
        let max = registry.get::<UiMeasure>(e).map_or(-1.0, |m| m.max[0]);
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
            let shaped = p.shaped().expect("shape leaves its paragraphs shaped");
            let tabbed;
            let p = if s.tab_stops.is_empty() {
                shaped
            } else {
                let mut p = shaped.clone();
                p.tab_align(&s.tab_stops);
                tabbed = p;
                &tabbed
            };
            let mut lines: Vec<ShapedText> = (p.line_breaks(db, &[width], breaks).into_iter())
                .map(|r| {
                    let mut line = p.substr(db, r);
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
        let last = self
            .total()
            .min(self.max_lines(self.total()) + self.skipped());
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
            if !label.clip_text
                && label.overrun != OVERRUN_NO_TRIMMING
                && label.max_lines_visible > 0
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
pub(crate) fn measure(registry: &Registry, e: Entity, width: f32) -> [f32; 2] {
    Lines::new(registry, e, width).map_or([0.0; 2], |l| l.minimum())
}

/// Label `e`'s desired size when it has a maximum width: its text unclipped, as wide as the
/// maximum allows.
pub(crate) fn desired(registry: &Registry, e: Entity, width: f32) -> Option<[f32; 2]> {
    registry.get::<UiLabel>(e)?;
    if super::button_look::is_text_button(registry, e) {
        return None;
    }
    let max = registry.get::<UiMeasure>(e)?.max[0];
    if max < 0.0 {
        return None;
    }
    let l = Lines::new(registry, e, width)?;
    let [iw, ih] = l.inset.min;
    Some([(l.min[0] + iw).min(max.trunc()), l.min[1] + ih])
}

/// One glyph to draw: `outline` 0 fills it, more strokes its outline that wide.
#[derive(PartialEq)]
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

/// One drawing pass over a line's glyphs.
#[derive(Clone, Copy)]
struct Layer {
    color: [f32; 4],
    offset: [f32; 2],
    outline: f32,
    /// The text itself: characters no font has draw hex boxes.
    fill: bool,
}

/// The passes of every line, back to front: shadow outline, shadow, stacked shadows (last
/// first, each outline then fill), stacked outlines (outermost first, each as wide as the
/// outlines inside it), outline, fill.
fn layers(st: &LabelStyle) -> Vec<Layer> {
    let layer = |color, offset, outline| Layer {
        color,
        offset,
        outline,
        fill: false,
    };
    let mut out = vec![];
    if st.shadow_color[3] != 0.0 && st.shadow_outline_size > 0.0 {
        out.push(layer(
            st.shadow_color,
            st.shadow_offset,
            st.shadow_outline_size,
        ));
    }
    if st.shadow_color[3] > 0.0 {
        out.push(layer(st.shadow_color, st.shadow_offset, 0.0));
    }
    for s in st.stacked_shadows.iter().rev() {
        if s.outline_size > 0.0 {
            out.push(layer(s.color, s.offset, s.outline_size));
        }
        out.push(layer(s.color, s.offset, 0.0));
    }
    let sizes = st.stacked_outlines.iter().map(|o| o.size.max(0.0));
    let mut size = st.outline_size + sizes.sum::<f32>();
    for o in st.stacked_outlines.iter().rev().filter(|o| o.size > 0.0) {
        if o.color[3] != 0.0 {
            out.push(layer(o.color, [0.0; 2], size));
        }
        size -= o.size;
    }
    if st.outline_size > 0.0 && st.outline_color[3] != 0.0 {
        out.push(layer(st.outline_color, [0.0; 2], st.outline_size));
    }
    out.push(Layer {
        fill: true,
        ..layer(st.color, [0.0; 2], 0.0)
    });
    out
}

fn overrun_flags(behavior: u8) -> OverrunFlags {
    let (trim, word, dots, short) = (
        OverrunFlags::TRIM,
        OverrunFlags::TRIM_WORD_ONLY,
        OverrunFlags::ADD_ELLIPSIS,
        OverrunFlags::SHORT_STRING_ELLIPSIS,
    );
    match behavior {
        OVERRUN_TRIM_CHAR => trim,
        OVERRUN_TRIM_WORD => trim | word,
        OVERRUN_TRIM_ELLIPSIS => trim | dots,
        OVERRUN_TRIM_WORD_ELLIPSIS => trim | word | dots,
        OVERRUN_TRIM_ELLIPSIS_FORCE => trim | dots | short,
        OVERRUN_TRIM_WORD_ELLIPSIS_FORCE => trim | word | dots | short,
        _ => OverrunFlags::NONE,
    }
}

/// The lines of a paragraph that are justified: all but the skipped last ones.
fn justified(lines: &[Line], flags: JustifyFlags) -> usize {
    let n = lines.len();
    if n == 1 && flags.contains(JustifyFlags::DO_NOT_SKIP_SINGLE_LINE) {
        return n;
    }
    let mut to = n;
    if flags.contains(JustifyFlags::SKIP_LAST_LINE) {
        to = n.saturating_sub(1);
    }
    if flags.contains(JustifyFlags::SKIP_LAST_LINE_WITH_VISIBLE_CHARS)
        && let Some(i) = lines.iter().rposition(|l| l.text.has_visible_chars())
    {
        to = i;
    }
    to
}

impl Lines {
    /// Justifies and trims the lines when `shown` of them show: lines that do not wrap are
    /// trimmed to the width; wrapped text ends in an ellipsis on the last line shown when lines
    /// are hidden.
    fn fit(&mut self, db: &FontDb, shown: usize) {
        let label = self.s.label;
        let hidden = shown > 0 && shown < self.total();
        let wraps = label.autowrap != AUTOWRAP_OFF;
        let fill = label.h_align == ALIGN_FILL;
        let mut jst = JustifyFlags(label.justification);
        if !self.s.tab_stops.is_empty() {
            jst = jst | JustifyFlags::AFTER_LAST_TAB;
        }
        let ellipsis = char::from_u32(label.ellipsis_char)
            .filter(|&c| c != '\0')
            .unwrap_or('\u{2026}');
        let mut overrun = overrun_flags(label.overrun);
        if wraps && hidden {
            overrun = overrun | OverrunFlags::ENFORCE_ELLIPSIS;
        }
        let width = self.width;
        let mut at = 0;
        for p in &mut self.paras {
            let to = justified(&p.lines, jst);
            let n = p.lines.len();
            for (i, line) in p.lines.iter_mut().enumerate() {
                let text = &mut line.text;
                let last_shown = at + i + 1 == shown;
                if wraps {
                    if fill && i < to {
                        text.fit_to_width(width, jst);
                    } else if last_shown && (fill || hidden) {
                        text.overrun_trim(db, width, overrun, ellipsis);
                    }
                } else if fill && i < to {
                    text.fit_to_width(width, jst);
                    // Trimmed only when justification could not shrink it enough.
                    if text.width.floor() > width.floor() {
                        text.overrun_trim(db, width, overrun, ellipsis);
                        text.fit_to_width(width, jst);
                    }
                } else {
                    text.overrun_trim(db, width, overrun, ellipsis);
                }
            }
            at += n;
        }
    }
}

/// What label `e` draws at `size`: its text style, its glyphs back to front, and its lines when
/// they can be placed again at another size.
pub(crate) fn draws(
    registry: &Registry,
    e: Entity,
    size: [f32; 2],
) -> Option<(LabelStyle, Vec<GlyphDraw>, Option<Kept>)> {
    let l = Lines::with_inset(registry, e, size[0], inset(registry, e))?;
    draws_kept(registry, e, size, l)
}

/// What `e`'s text draws in a box of `size` with the text `inset` from its edges.
pub(crate) fn draws_with(
    registry: &Registry,
    e: Entity,
    size: [f32; 2],
    inset: Inset,
) -> Option<(LabelStyle, Vec<GlyphDraw>)> {
    draws_lines(
        registry,
        e,
        size,
        Lines::with_inset(registry, e, size[0], inset)?,
    )
}

/// What `e`'s text draws in a box of `size` from its lines `l`, broken at that width.
pub(crate) fn draws_lines(
    registry: &Registry,
    e: Entity,
    size: [f32; 2],
    l: Lines,
) -> Option<(LabelStyle, Vec<GlyphDraw>)> {
    let (style, out, _) = draws_kept(registry, e, size, l)?;
    Some((style, out))
}

/// A text's fitted lines, kept to place its glyphs at another size without shaping again: only
/// for text whose lines do not depend on the width (no wrapping, trimming or fill alignment).
pub(crate) struct Kept {
    lines: Lines,
    shown: usize,
    rtl: bool,
}

impl Kept {
    /// The glyphs in a box of `size`, unless another number of lines shows in it.
    pub fn draws(&self, size: [f32; 2]) -> Option<Vec<GlyphDraw>> {
        let same = self.lines.fitting(size[1]) == self.shown;
        same.then(|| emit(&self.lines, size, self.rtl, self.shown))
    }
}

/// [`draws_lines`], with the lines kept when the glyphs follow the box size only by where the
/// lines are placed.
pub(crate) fn draws_kept(
    registry: &Registry,
    e: Entity,
    size: [f32; 2],
    mut l: Lines,
) -> Option<(LabelStyle, Vec<GlyphDraw>, Option<Kept>)> {
    let shown = l.fitting(size[1]);
    l.fit(crate::text::read(registry)?.db(), shown);
    let rtl = registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0);
    let out = emit(&l, size, rtl, shown);
    let label = l.s.label;
    let fixed = label.autowrap == AUTOWRAP_OFF
        && label.overrun == OVERRUN_NO_TRIMMING
        && label.h_align != ALIGN_FILL;
    let style = l.s.style.clone();
    let kept = fixed.then_some(Kept {
        lines: l,
        shown,
        rtl,
    });
    Some((style, out, kept))
}

/// The glyphs of `l`'s `shown` lines in a box of `size`, back to front.
fn emit(l: &Lines, size: [f32; 2], rtl_layout: bool, shown: usize) -> Vec<GlyphDraw> {
    let label = l.s.label;
    let st = &l.s.style;
    let range = l.range(l.total().min(shown + l.skipped()));
    // The block of lines shown, placed vertically.
    let block = l.height_of(&range) + l.inset.min[1] - st.line_spacing - st.paragraph_spacing;
    let free = size[1] - block;
    let (top, gap) = match label.v_align {
        _ if shown == 0 => (0, 0),
        VALIGN_CENTER => ((free / 2.0) as i32, 0),
        VALIGN_BOTTOM => (free as i32, 0),
        VALIGN_FILL if shown > 1 => (0, (free / (shown - 1) as f32) as i32),
        _ => (0, 0),
    };
    let spacing = st.line_spacing + gap as f32;
    // Which glyphs show: the first characters, or a fraction of the glyphs from one side.
    let lines = || {
        range
            .iter()
            .flat_map(|(p, r)| &l.paras[*p].lines[r.clone()])
    };
    let total = lines().map(|line| line.text.glyphs.len()).sum::<usize>() as i32;
    let behavior = label.visible_behavior;
    let cut = l.s.visible >= 0;
    let trim_chars = cut && behavior == VC_CHARS_AFTER_SHAPING;
    let auto = behavior == VC_GLYPHS_AUTO;
    let from_left = cut && (behavior == VC_GLYPHS_LTR || auto && !rtl_layout);
    let from_right = cut && (behavior == VC_GLYPHS_RTL || auto && rtl_layout);
    let shown_glyphs = (total as f32 * l.s.ratio) as i32;
    let hides = |step: i32, char_end: u32| {
        (trim_chars && char_end as i32 > l.s.visible)
            || (from_left && step >= shown_glyphs)
            || (from_right && step < total - shown_glyphs)
    };
    let layers = layers(st);
    let mut out = Vec::new();
    let mut y = l.inset.offset[1] + top as f32;
    let mut step = 0;
    for (p, r) in &range {
        let para = &l.paras[*p];
        for line in &para.lines[r.clone()] {
            let w = line.text.width;
            let right = (size[0] - l.inset.right - w).trunc();
            let x = match label.h_align {
                ALIGN_FILL if para.rtl && label.autowrap != AUTOWRAP_OFF => right,
                ALIGN_LEFT if rtl_layout => right,
                ALIGN_H_CENTER => ((size[0] - w) as i32 / 2) as f32,
                ALIGN_RIGHT if !rtl_layout => right,
                _ => l.inset.offset[0],
            };
            y += line.ascent;
            let start = step;
            for layer in &layers {
                step = start;
                let mut pen = x + layer.offset[0];
                for g in &line.text.glyphs {
                    for _ in 0..g.repeat {
                        let drawn = layer.fill || g.font.is_some();
                        if drawn && !hides(step, g.cluster.end + para.start) {
                            out.push(GlyphDraw {
                                font: g.font,
                                id: g.id,
                                size: g.size,
                                flags: g.flags,
                                at: [pen + g.offset[0], y + layer.offset[1] + g.offset[1]],
                                color: layer.color,
                                outline: layer.outline,
                            });
                        }
                        step += 1;
                        pen += g.advance;
                    }
                }
            }
            y += line.descent + spacing;
        }
        y += st.paragraph_spacing;
    }
    out
}

/// What a label draws behind its text: its `normal` style box over its rect.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    if registry.get::<UiLabel>(e).is_none()
        || super::button_look::is_text_button(registry, e)
        || super::item_list::is_item(registry, e)
        || super::text_edit::draw::is_text(registry, e)
    {
        return vec![];
    }
    let Some(b) = inset(registry, e).entity else {
        return vec![];
    };
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let mut l = DrawList::new();
    l.style_box(b, [0.0, 0.0, size[0], size[1]]);
    l.to_bytes()
}
