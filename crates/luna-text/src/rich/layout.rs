//! Paragraph layout of a rich-text document (Godot's `_shape_line`, `_resize_line`, the table
//! sizing and the drawing walk): spans with their resolved fonts, list prefixes, indents, drop
//! caps, tables, tab stops, alignment and direction; queries; what a view of it draws.

use std::collections::HashMap;
use std::ops::Range;

use super::doc::*;
use crate::{
    BreakFlags, Direction, FontDb, FontId, Glyph, GlyphFlags, InlineAlign, JustifyFlags,
    LineLayout, Paragraph, ShapedText, StructuredText, TextStyle, VAlign, structured_text,
};

/// What layout reads from the document's owner: theme fonts and separations and the owner's
/// paragraph defaults. A change reshapes every paragraph.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutEnv {
    /// Theme fonts in [`DefaultFont`] order: normal, bold, italics, bold italics, mono.
    pub fonts: [FontId; 5],
    /// Their sizes in pixels.
    pub sizes: [f32; 5],
    pub line_separation: f32,
    pub paragraph_separation: f32,
    /// Space between table columns and between rows.
    pub table_separation: [f32; 2],
    /// From the autowrap mode and trim flags.
    pub breaks: BreakFlags,
    /// Spaces per indent level and per tab without tab stops.
    pub tab_size: i32,
    pub alignment: Align,
    /// The owner's text direction; `Inherited` follows `layout_rtl`.
    pub direction: TextDir,
    pub layout_rtl: bool,
    /// `JustifyFlags` bits of paragraphs without a paragraph item.
    pub justify: u16,
    pub tab_stops: Vec<f32>,
    /// The owner's language; empty uses `locale`.
    pub language: String,
    pub locale: String,
    pub st_parser: StParser,
    /// The owner's font references and their faces.
    pub custom_fonts: Vec<(u64, FontId)>,
}

impl LayoutEnv {
    /// Every theme font `font` at `size`, Godot's other defaults (smart word wrapping with edge
    /// spaces trimmed, tab size 4, tables 3 pixels apart).
    pub fn new(font: FontId, size: f32) -> Self {
        Self {
            fonts: [font; 5],
            sizes: [size; 5],
            line_separation: 0.0,
            paragraph_separation: 0.0,
            table_separation: [3.0; 2],
            breaks: BreakFlags::MANDATORY
                | BreakFlags::WORD_BOUND
                | BreakFlags::ADAPTIVE
                | BreakFlags::TRIM_START_EDGE_SPACES
                | BreakFlags::TRIM_END_EDGE_SPACES,
            tab_size: 4,
            alignment: Align::Left,
            direction: TextDir::Auto,
            layout_rtl: false,
            justify: DEFAULT_JUSTIFY,
            tab_stops: vec![],
            language: String::new(),
            locale: String::new(),
            st_parser: StParser::Default,
            custom_fonts: vec![],
        }
    }

    fn custom(&self, font: Option<u64>) -> Option<FontId> {
        let found = self.custom_fonts.iter().find(|(r, _)| Some(*r) == font);
        found.map(|(_, id)| *id)
    }
}

/// One laid-out paragraph of the root frame or of a table cell.
#[derive(Clone, Debug, Default)]
pub struct LaidPara {
    paragraph: Paragraph,
    /// The frame (root 0, or a cell) and the paragraph's index in it.
    pub frame: u32,
    pub index: u32,
    /// The item each span of the shaped paragraph came from.
    pub spans: Vec<u32>,
    /// Wrapped lines in order.
    pub lines: Vec<ShapedText>,
    /// x: indent (margin and list prefix); y: top in its frame.
    pub offset: [f32; 2],
    /// The width lines wrap at.
    pub width: f32,
    pub alignment: Align,
    pub rtl: bool,
    justify: JustifyFlags,
    tab_stops: Vec<f32>,
    margin: f32,
    /// The list prefix drawn before the first line, and the item it is styled from.
    pub prefix: Option<ShapedText>,
    pub prefix_item: u32,
    /// The widest prefix of the paragraph's list.
    pub prefix_width: f32,
    pub char_offset: u32,
    pub char_count: u32,
    /// Widest line by the sum of line heights.
    pub size: [f32; 2],
    /// Unwrapped width.
    pub natural: f32,
    /// Inline images and their laid-out sizes.
    pub objects: Vec<(u32, [f32; 2])>,
    pub tables: Vec<LaidTable>,
    pub dropcap: Option<LaidDropcap>,
    /// Has images sized relative to the width, or tables.
    relative: bool,
    wrap: bool,
}

/// A table laid out inside its paragraph (Godot's column widths and row heights).
#[derive(Clone, Debug, Default)]
pub struct LaidTable {
    pub item: u32,
    pub columns: Vec<f32>,
    pub rows: Vec<f32>,
    /// Each row's baseline from the table's top.
    pub rows_baseline: Vec<f32>,
    pub size: [f32; 2],
    pub cells: Vec<LaidCell>,
}

/// A table cell: its place in the table and its paragraphs.
#[derive(Clone, Debug, Default)]
pub struct LaidCell {
    /// The cell's frame item.
    pub item: u32,
    pub col: u32,
    pub row: u32,
    /// The cell's corner in the table, before its padding.
    pub origin: [f32; 2],
    pub paras: Vec<LaidPara>,
}

/// A paragraph's drop cap: its shaped text and the lines that flow beside it.
#[derive(Clone, Debug)]
pub struct LaidDropcap {
    pub item: u32,
    pub text: ShapedText,
    /// Left, top, right, bottom.
    pub margins: [f32; 4],
    /// Lines from 0 through `lines` are shortened by the drop cap's width.
    pub lines: usize,
}

impl LaidDropcap {
    /// The space it takes beside the lines and its height, margins included.
    pub fn size(&self) -> [f32; 2] {
        let m = self.margins;
        [
            self.text.width + m[0] + m[2],
            self.text.ascent + self.text.descent + m[1] + m[3],
        ]
    }
}

/// A glyph to draw: pen position on its baseline plus its offset, the item that styles it, the
/// drawn line it is on (none for drop caps) and its first document character.
#[derive(Clone, Debug, PartialEq)]
pub struct RichGlyph {
    pub glyph: Glyph,
    pub at: [f32; 2],
    pub item: u32,
    pub line: u32,
    pub char: u32,
}

/// A drawn line: its rect (x and width of its glyphs, top and height), baseline, document
/// characters and the frame it is in.
#[derive(Clone, Debug, PartialEq)]
pub struct RichLine {
    pub rect: [f32; 4],
    pub baseline: f32,
    pub chars: Range<u32>,
    pub frame: u32,
}

/// A drawn image: its item and rect.
#[derive(Clone, Debug, PartialEq)]
pub struct RichObject {
    pub item: u32,
    pub rect: [f32; 4],
}

/// A drawn table cell: its frame item, table, row and the rect its background fills.
#[derive(Clone, Debug, PartialEq)]
pub struct RichCell {
    pub item: u32,
    pub table: u32,
    pub row: u32,
    pub rect: [f32; 4],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichDraw {
    pub glyphs: Vec<RichGlyph>,
    pub lines: Vec<RichLine>,
    pub objects: Vec<RichObject>,
    pub cells: Vec<RichCell>,
    pub visible_lines: u32,
    pub visible_paragraphs: u32,
}

/// Where and how a layout is shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// The control's size.
    pub size: [f32; 2],
    /// The text rect: `offset` from the top-left corner, `inset` smaller than the control
    /// (the `normal` style box).
    pub offset: [f32; 2],
    pub inset: [f32; 2],
    pub margin_bottom: f32,
    /// Pixels scrolled down.
    pub scroll: f32,
    /// Top 0, centre 1, bottom 2, fill 3.
    pub v_align: u8,
    pub layout_rtl: bool,
    /// The scroll bar's width while shown.
    pub scroll_w: f32,
}

impl View {
    pub fn new(size: [f32; 2]) -> Self {
        Self {
            size,
            ..Self::default()
        }
    }
}

/// The root paragraphs of a [`RichDoc`] laid out at a width, kept between calls: only
/// paragraphs from the document's invalid mark, and those whose fonts changed, are shaped
/// again; a new width wraps without shaping.
#[derive(Clone, Debug, Default)]
pub struct RichLayout {
    pub paras: Vec<LaidPara>,
    width: f32,
    env: Option<LayoutEnv>,
}

fn space(db: &FontDb, font: FontId, size: f32) -> f32 {
    let mut p = Paragraph::new();
    p.add_text(" ", TextStyle::new(font, size));
    p.shape(db).width + db.settings(font).spacing.space
}

fn direction(d: TextDir) -> Direction {
    match d {
        TextDir::Ltr => Direction::Ltr,
        TextDir::Rtl => Direction::Rtl,
        _ => Direction::Auto,
    }
}

fn inline(align: u8) -> InlineAlign {
    let point = |bits: u8| match bits {
        1 => VAlign::Center,
        3 => VAlign::Baseline,
        2 => VAlign::Bottom,
        _ => VAlign::Top,
    };
    InlineAlign {
        object: point(align & 3),
        line: point((align >> 2) & 3),
        baseline: 0.0,
    }
}

impl LaidPara {
    /// The language its first text is shaped in.
    pub fn language(&self) -> Option<&str> {
        self.paragraph.language()
    }
}

impl RichLayout {
    /// The width the paragraphs were last laid out at.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// Lays `doc` out at `width`; returns how many paragraphs were shaped.
    pub fn update(&mut self, doc: &mut RichDoc, db: &FontDb, env: &LayoutEnv, width: f32) -> usize {
        self.update_some(doc, db, env, width, u32::MAX).0
    }

    /// [`Self::update`], stopping once more than `budget` characters were shaped (at least one
    /// paragraph is); the rest stays invalid for the next call. Returns how many paragraphs
    /// were shaped and whether every one is laid out.
    pub fn update_some(
        &mut self,
        doc: &mut RichDoc,
        db: &FontDb,
        env: &LayoutEnv,
        width: f32,
        budget: u32,
    ) -> (usize, bool) {
        let n = doc.paragraph_count();
        let mut first = (doc.first_invalid_line() as usize)
            .min(self.paras.len())
            .min(n);
        if self.env.as_ref() != Some(env) {
            first = 0;
            self.env = Some(env.clone());
        }
        let resized = self.width != width;
        self.width = width;
        self.paras.truncate(first);
        let mut shaped = 0;
        for i in 0..first {
            let p = &self.paras[i];
            if p.paragraph.is_stale(db) || (resized && p.relative) {
                self.paras[i] = shape(doc, db, env, 0, i, width, p.char_offset);
                shaped += 1;
            }
        }
        let mut at = self
            .paras
            .last()
            .map_or(0, |p| p.char_offset + p.char_count);
        let mut spent = 0u32;
        let mut done = true;
        for i in first..n {
            if spent > budget {
                done = false;
                break;
            }
            let p = shape(doc, db, env, 0, i, width, at);
            at += p.char_count;
            spent = spent.saturating_add(p.char_count.max(1));
            self.paras.push(p);
            shaped += 1;
        }
        if shaped > 0 {
            prefixes(&mut self.paras, doc, db, env);
        }
        let mut y = 0.0;
        for p in &mut self.paras {
            if resized || p.wrap {
                wrap(p, db, env, width);
            }
            p.offset[1] = y;
            y = height(p, env);
        }
        doc.mark_valid_to(self.paras.len());
        (shaped, done)
    }

    fn env(&self) -> Option<&LayoutEnv> {
        self.env.as_ref()
    }

    fn line_sep(&self) -> f32 {
        self.env().map_or(0.0, |e| e.line_separation)
    }

    /// Wrapped lines of every paragraph.
    pub fn line_count(&self) -> usize {
        self.paras.iter().map(|p| p.lines.len()).sum()
    }

    /// The bottom of the last paragraph (Godot's `get_content_height`, whole pixels).
    pub fn content_height(&self) -> f32 {
        let (Some(p), Some(env)) = (self.paras.last(), self.env()) else {
            return 0.0;
        };
        let lines = p.lines.len() as f32;
        let h = if env.line_separation < 0.0 {
            p.offset[1] + p.size[1] + (lines - 1.0) * env.line_separation
        } else {
            p.offset[1] + p.size[1] + lines * env.line_separation + env.paragraph_separation
        };
        h.trunc()
    }

    /// The widest paragraph with its indent (Godot's `get_content_width`, whole pixels).
    pub fn content_width(&self) -> f32 {
        (self.paras.iter())
            .map(|p| p.offset[0] + p.size[0])
            .fold(0.0, f32::max)
            .trunc()
    }

    /// The widest paragraph unwrapped, with its indent, rounded up.
    pub fn natural_width(&self) -> f32 {
        (self.paras.iter())
            .map(|p| (p.offset[0] + p.natural).ceil())
            .fold(0.0, f32::max)
    }

    pub fn paragraph_offset(&self, p: usize) -> f32 {
        self.paras.get(p).map_or(0.0, |p| p.offset[1])
    }

    /// The paragraph and its line of global line `line`.
    fn locate(&self, line: usize) -> Option<(usize, usize)> {
        let mut count = 0;
        for (i, p) in self.paras.iter().enumerate() {
            if line < count + p.lines.len() {
                return Some((i, line - count));
            }
            count += p.lines.len();
        }
        None
    }

    /// Document characters of line `line`; (0, 0) past the end.
    pub fn line_range(&self, line: usize) -> (u32, u32) {
        self.locate(line).map_or((0, 0), |(p, l)| {
            let (o, r) = (self.paras[p].char_offset, &self.paras[p].lines[l].chars);
            (o + r.start, o + r.end)
        })
    }

    pub fn line_height(&self, line: usize) -> f32 {
        self.locate(line).map_or(0.0, |(p, l)| {
            let l = &self.paras[p].lines[l];
            l.ascent + l.descent + self.line_sep()
        })
    }

    pub fn line_width(&self, line: usize) -> f32 {
        self.locate(line)
            .map_or(0.0, |(p, l)| self.paras[p].lines[l].width)
    }

    /// The top of line `line` (Godot's `get_line_offset`, also for the line just past a
    /// paragraph); 0 past the end.
    pub fn line_offset(&self, line: usize) -> f32 {
        let mut count = 0;
        for p in &self.paras {
            let lc = p.lines.len();
            if count <= line && line <= count + lc {
                let above = &p.lines[..(line - count).min(lc)];
                let h: f32 = above
                    .iter()
                    .map(|l| l.ascent + l.descent + self.line_sep())
                    .sum();
                return p.offset[1] + h;
            }
            count += lc;
        }
        0.0
    }

    /// The paragraph holding document character `c`; -1 for none.
    pub fn character_paragraph(&self, c: u32) -> i32 {
        (self.paras.iter())
            .position(|p| p.char_offset <= c && c < p.char_offset + p.char_count)
            .map_or(-1, |i| i as i32)
    }

    /// The line holding document character `c` (one between lines counts for the line before);
    /// -1 for none.
    pub fn character_line(&self, c: u32) -> i32 {
        let mut count = 0i32;
        for p in &self.paras {
            if p.char_offset <= c && c < p.char_offset + p.char_count {
                let lc = p.lines.len();
                for (j, l) in p.lines.iter().enumerate() {
                    let (from, to) = (p.char_offset + l.chars.start, p.char_offset + l.chars.end);
                    if from <= c && c < to {
                        break;
                    }
                    if from > c && count > 0 {
                        count -= 1;
                        break;
                    }
                    if j != lc - 1 {
                        count += 1;
                    }
                }
                return count;
            }
            count += p.lines.len() as i32;
        }
        -1
    }

    /// Every laid-out paragraph, those of table cells after their table's paragraph.
    pub fn all_paragraphs(&self) -> Vec<&LaidPara> {
        fn walk<'a>(paras: &'a [LaidPara], out: &mut Vec<&'a LaidPara>) {
            for p in paras {
                out.push(p);
                for t in &p.tables {
                    for c in &t.cells {
                        walk(&c.paras, out);
                    }
                }
            }
        }
        let mut out = vec![];
        walk(&self.paras, &mut out);
        out
    }

    /// The innermost paragraph holding document character `c`.
    fn paragraph_at(&self, c: u32) -> Option<&LaidPara> {
        (self.all_paragraphs().into_iter())
            .rfind(|p| p.char_offset <= c && c < p.char_offset + p.char_count)
    }

    /// Document characters of the paragraph holding `c` (Godot's triple click).
    pub fn paragraph_range(&self, c: u32) -> Option<Range<u32>> {
        self.paragraph_at(c)
            .map(|p| p.char_offset..p.char_offset + p.char_count)
    }

    /// The word holding document character `c` (Godot's double click), else none.
    pub fn word_at(&self, c: u32) -> Option<Range<u32>> {
        let p = self.paragraph_at(c)?;
        let local = c - p.char_offset;
        let words = crate::word_breaks(p.paragraph.text());
        let w = words
            .into_iter()
            .find(|w| w.start <= local && local < w.end)?;
        Some(p.char_offset + w.start..p.char_offset + w.end)
    }

    /// Where line `line` of paragraph `p` starts in a text rect `width` wide.
    pub fn line_x(
        &self,
        p: usize,
        line: usize,
        width: f32,
        layout_rtl: bool,
        scroll_w: f32,
    ) -> f32 {
        line_x(&self.paras[p], line, width, layout_rtl, scroll_w)
    }

    /// The first paragraph whose bottom is at or below `scroll`.
    fn first_shown(&self, scroll: f32) -> usize {
        let env = self.env().unwrap();
        let (mut l, mut r) = (0, self.paras.len());
        while l < r {
            let m = (l + r) / 2;
            if height(&self.paras[m], env) < scroll {
                l = m + 1;
            } else {
                r = m;
            }
        }
        l.min(self.paras.len() - 1)
    }

    /// What `view` shows (Godot's draw walk): glyphs with list prefixes and drop caps, the
    /// lines they are on, images and table cells.
    pub fn draws(&self, doc: &RichDoc, v: &View) -> RichDraw {
        let mut out = RichDraw::default();
        let Some(env) = self.env().filter(|_| !self.paras.is_empty()) else {
            return out;
        };
        let text = [v.size[0] - v.inset[0], v.size[1] - v.inset[1]];
        let from = self.first_shown(v.scroll);
        let total = self.content_height();
        let (mut vbegin, mut vsep) = (0.0, 0.0);
        if v.v_align != 0 && text[1] > total {
            match v.v_align {
                1 => vbegin = (text[1] - total) / 2.0,
                2 => vbegin = text[1] - total,
                _ => {
                    let lines: usize = self.paras[from..].iter().map(|p| p.lines.len()).sum();
                    if lines > 1 {
                        vsep = (text[1] - total) / (lines - 1) as f32;
                    }
                }
            }
        }
        let bottom = v.size[1] - v.margin_bottom;
        let mut y = v.offset[1] + vbegin + self.paras[from].offset[1] - v.scroll;
        let mut walk = Walk {
            doc,
            env,
            v,
            bottom,
            out: &mut out,
        };
        for pi in from..self.paras.len() {
            if y >= bottom {
                break;
            }
            let p = &self.paras[pi];
            let lines = walk.para(p, [v.offset[0], y], text[0], vsep, true);
            walk.out.visible_lines += lines;
            walk.out.visible_paragraphs += (lines > 0) as u32;
            y += p.size[1]
                + p.lines.len() as f32 * (env.line_separation + vsep)
                + env.paragraph_separation;
        }
        out
    }
}

/// Where line `line` of `p` starts in a frame `width` wide; the scroll bar's width only counts
/// for the root frame.
fn line_x(p: &LaidPara, line: usize, width: f32, layout_rtl: bool, scroll_w: f32) -> f32 {
    let (w, len) = (p.width, p.lines[line].width);
    let mut x = if p.rtl {
        width - p.offset[0] - w - if layout_rtl { 0.0 } else { scroll_w }
    } else {
        p.offset[0] + if layout_rtl { scroll_w } else { 0.0 }
    };
    match p.alignment {
        Align::Left | Align::Fill if p.rtl => x += w - len,
        Align::Center => x += ((w - len) / 2.0).floor(),
        Align::Right if !p.rtl => x += w - len,
        _ => {}
    }
    x
}

/// The drawing walk over paragraphs, recursing into table cells.
struct Walk<'a> {
    doc: &'a RichDoc,
    env: &'a LayoutEnv,
    v: &'a View,
    bottom: f32,
    out: &'a mut RichDraw,
}

impl Walk<'_> {
    fn glyph(&mut self, g: &Glyph, at: [f32; 2], item: u32, line: u32, char: u32) {
        self.out.glyphs.push(RichGlyph {
            glyph: g.clone(),
            at,
            item,
            line,
            char,
        });
    }

    /// Draws paragraph `p` with its frame's corner at `ofs`, its frame `width` wide; returns
    /// the lines drawn.
    fn para(&mut self, p: &LaidPara, ofs: [f32; 2], width: f32, vsep: f32, main: bool) -> u32 {
        if (self.doc.frame_lines(p.frame).get(p.index as usize))
            .copied()
            .flatten()
            .is_none()
        {
            return 0;
        }
        let sep = self.env.line_separation;
        let scroll_w = if main { self.v.scroll_w } else { 0.0 };
        let (mut y, mut drawn) = (0.0, 0);
        let h_off = p.dropcap.as_ref().map_or(0.0, |d| d.size()[0]);
        if let Some(dc) = &p.dropcap
            && ofs[1] < self.bottom
        {
            let x = ofs[0] + if p.rtl { 0.0 } else { p.offset[0] };
            let base = ofs[1] + dc.text.ascent + dc.margins[3] + dc.margins[1] / 2.0;
            let mut pen = x;
            for g in &dc.text.glyphs {
                for _ in 0..g.repeat {
                    let at = [pen + g.offset[0], base + g.offset[1]];
                    self.glyph(g, at, dc.item, u32::MAX, p.char_offset);
                    pen += g.advance;
                }
            }
        }
        for (li, line) in p.lines.iter().enumerate() {
            if li > 0 {
                y += sep + vsep;
            }
            if ofs[1] + y >= self.bottom {
                break;
            }
            let h = line.ascent + line.descent;
            if ofs[1] + y + h <= 0.0 {
                y += h;
                continue;
            }
            let mut x = line_x(p, li, width, self.v.layout_rtl, scroll_w);
            let index = self.out.lines.len() as u32;
            if li == 0
                && let Some(pre) = &p.prefix
            {
                let px = if p.rtl { x + line.width } else { x - pre.width };
                let mut pen = ofs[0] + px;
                for g in &pre.glyphs {
                    for _ in 0..g.repeat {
                        let at = [pen + g.offset[0], ofs[1] + pre.ascent + g.offset[1]];
                        self.glyph(g, at, p.prefix_item, u32::MAX, p.char_offset);
                        pen += g.advance;
                    }
                }
            }
            if p.dropcap.as_ref().is_some_and(|d| li <= d.lines) {
                x += if p.rtl { -h_off } else { h_off };
            }
            let top = ofs[1] + y;
            y += line.ascent;
            let baseline = ofs[1] + y;
            self.out.lines.push(RichLine {
                rect: [ofs[0] + x, top, line.width, h],
                baseline,
                chars: p.char_offset + line.chars.start..p.char_offset + line.chars.end,
                frame: p.frame,
            });
            let mut pen = ofs[0] + x;
            let last = p.spans.last().copied().unwrap_or(0);
            for g in &line.glyphs {
                let item = p.spans.get(g.span as usize).copied().unwrap_or(last);
                let char = p.char_offset + g.cluster.start;
                for _ in 0..g.repeat {
                    if g.flags.contains(GlyphFlags::EMBEDDED_OBJECT) {
                        self.object(p, item, [pen, baseline + g.offset[1]], g.advance);
                    }
                    self.glyph(
                        g,
                        [pen + g.offset[0], baseline + g.offset[1]],
                        item,
                        index,
                        char,
                    );
                    pen += g.advance;
                }
            }
            y += line.descent;
            drawn += 1;
        }
        drawn
    }

    /// An inline object of `p` at `at` (its top left): an image, or a table and its cells.
    fn object(&mut self, p: &LaidPara, item: u32, at: [f32; 2], advance: f32) {
        if let Some((_, size)) = p.objects.iter().find(|(i, _)| *i == item) {
            let rect = [at[0], at[1], advance.max(size[0]), size[1]];
            self.out.objects.push(RichObject { item, rect });
            return;
        }
        let Some(t) = p.tables.iter().find(|t| t.item == item) else {
            return;
        };
        let [hs, vs] = self.env.table_separation;
        let corner = [at[0] - (hs / 2.0).floor(), at[1] - (vs / 2.0).floor()];
        for c in &t.cells {
            let (Some(&w), Some(&h)) = (t.columns.get(c.col as usize), t.rows.get(c.row as usize))
            else {
                continue;
            };
            if c.paras.is_empty() {
                continue;
            }
            self.out.cells.push(RichCell {
                item: c.item,
                table: t.item,
                row: c.row,
                rect: [corner[0] + c.origin[0], corner[1] + c.origin[1], w + hs, h],
            });
            let pad = cell_padding(self.doc, c.item);
            for cp in &c.paras {
                let ofs = [
                    at[0] + c.origin[0] + pad[0],
                    at[1] + c.origin[1] + pad[1] + cp.offset[1],
                ];
                self.para(cp, ofs, cp.width + cp.offset[0], 0.0, false);
            }
        }
    }
}

fn cell_padding(doc: &RichDoc, cell: u32) -> [f32; 4] {
    match &doc.items()[cell as usize].kind {
        ItemKind::Frame(f) => f.padding,
        _ => [0.0; 4],
    }
}

/// Shapes the list prefix of every row of `paras` (one frame's) and indents each list's rows
/// by its widest prefix.
fn prefixes(paras: &mut [LaidPara], doc: &RichDoc, db: &FontDb, env: &LayoutEnv) {
    let mut widest: HashMap<u32, f32> = HashMap::new();
    let mut lists = vec![];
    for p in paras.iter_mut() {
        let (f, i) = (p.frame, p.index as usize);
        let list = doc.frame_list_of(f, i);
        lists.push(list);
        p.prefix = None;
        let (Some(list), Some(text)) = (list, doc.frame_list_prefix(f, i)) else {
            continue;
        };
        let items = doc.frame_paragraph_items(f, i);
        let text_item = items
            .iter()
            .copied()
            .find(|&it| matches!(doc.items()[it as usize].kind, ItemKind::Text(_)));
        p.prefix_item = text_item.or(doc.frame_lines(f)[i]).unwrap_or(0);
        let (font, size) = font_of(doc, env, p.prefix_item);
        let mut line = Paragraph::new();
        line.add_text(&text, TextStyle::new(font, size));
        line.set_direction(if p.rtl {
            Direction::Rtl
        } else {
            Direction::Ltr
        });
        let s = line.shape(db).clone();
        let w = widest.entry(list).or_default();
        *w = w.max(s.width);
        p.prefix = Some(s);
    }
    for (p, list) in paras.iter_mut().zip(lists) {
        let w = list.and_then(|l| widest.get(&l)).copied().unwrap_or(0.0);
        if w != p.prefix_width {
            p.prefix_width = w;
            p.wrap = true;
        }
    }
}

/// The y of the paragraph after `p` (Godot's `Line::get_height`).
fn height(p: &LaidPara, env: &LayoutEnv) -> f32 {
    p.offset[1] + p.size[1] + p.lines.len() as f32 * env.line_separation + env.paragraph_separation
}

/// The font and size of item `i`: its nearest font item's (a theme font follows the theme's
/// size unless sized), then its nearest positive font size.
fn font_of(doc: &RichDoc, env: &LayoutEnv, i: u32) -> (FontId, f32) {
    let (mut font, mut size) = (env.fonts[0], env.sizes[0]);
    if let Some(f) = doc.find_font(i) {
        match f.kind {
            DefaultFont::Custom => {
                if let Some(id) = env.custom(f.font) {
                    font = id;
                }
            }
            k => {
                font = env.fonts[k as usize];
                if f.def_size {
                    size = env.sizes[k as usize];
                }
            }
        }
        if f.size > 0 {
            size = f.size as f32;
        }
    }
    let sized = doc.find(i, |k| match k {
        ItemKind::FontSize(s) => Some(*s),
        _ => None,
    });
    if let Some(s) = sized.filter(|&s| s > 0) {
        size = s as f32;
    }
    (font, size)
}

fn language(doc: &RichDoc, env: &LayoutEnv, i: u32) -> Option<String> {
    let found = doc.find(i, |k| match k {
        ItemKind::Language(l) => Some(l.as_str()),
        ItemKind::Paragraph(p) => Some(p.language.as_str()),
        _ => None,
    });
    let lang = found.unwrap_or(&env.language);
    let lang = if lang.is_empty() { &env.locale } else { lang };
    Some(lang.to_string()).filter(|l| !l.is_empty())
}

/// The indent of a paragraph starting at `from` (Godot's `_find_margin`): every indent or
/// list enclosing it adds its level in tab sizes of its font's space.
fn margin(doc: &RichDoc, db: &FontDb, env: &LayoutEnv, from: u32) -> f32 {
    let items = doc.items();
    let mut item = from;
    loop {
        let next = item + 1;
        let first = next < items[item as usize].end && items[next as usize].parent == Some(item);
        let indents = first
            && matches!(
                items[next as usize].kind,
                ItemKind::Indent(_) | ItemKind::List(_)
            );
        if !indents {
            break;
        }
        item = next;
    }
    let mut m = 0.0;
    for c in doc.chain(item) {
        let level = match &items[c as usize].kind {
            ItemKind::Frame(_) => break,
            ItemKind::Indent(l) => *l,
            ItemKind::List(l) => l.level,
            _ => continue,
        };
        if env.tab_size > 0 {
            let (font, size) = font_of(doc, env, c);
            m += (level as f32 * env.tab_size as f32 * space(db, font, size)).max(1.0);
        }
    }
    m
}

/// Shapes paragraph `i` of frame `frame` (Godot's `_shape_line`) starting at document
/// character `at`; `width` sizes relative images and tables.
fn shape(
    doc: &RichDoc,
    db: &FontDb,
    env: &LayoutEnv,
    frame: u32,
    i: usize,
    width: f32,
    at: u32,
) -> LaidPara {
    let from = doc.frame_lines(frame)[i];
    let pi = doc.frame_paragraph_of(frame, i);
    let mut p = LaidPara {
        frame,
        index: i as u32,
        alignment: pi.map_or(env.alignment, |p| p.alignment),
        justify: JustifyFlags(pi.map_or(env.justify, |p| p.justify)),
        char_offset: at,
        wrap: true,
        ..LaidPara::default()
    };
    let mut stops = pi.map_or(env.tab_stops.clone(), |p| p.tab_stops.clone());
    if stops.is_empty() && env.tab_size > 0 {
        let s = space(db, env.fonts[0], env.sizes[0]);
        stops.push((env.tab_size as f32 * s).max(1.0));
    }
    p.tab_stops = stops;
    let dir = (from.into_iter()).flat_map(|f| doc.chain(f)).find_map(|c| {
        match &doc.items()[c as usize].kind {
            ItemKind::Paragraph(p) if p.direction != TextDir::Inherited => Some(p.direction),
            _ => None,
        }
    });
    let dir = match dir.unwrap_or(env.direction) {
        TextDir::Inherited if env.layout_rtl => Direction::Rtl,
        TextDir::Inherited => Direction::Ltr,
        d => direction(d),
    };
    p.margin = from.map_or(0.0, |f| margin(doc, db, env, f));
    let style = |it: u32| {
        let (font, size) = font_of(doc, env, it);
        let mut s = TextStyle::new(font, size);
        s.language = language(doc, env, it);
        s
    };
    let mut prev = from;
    for it in doc.frame_paragraph_items(frame, i) {
        prev = Some(it);
        match &doc.items()[it as usize].kind {
            ItemKind::Newline => {
                p.paragraph.add_text("\u{200b}", style(it));
                p.spans.push(it);
                p.char_count += 1;
                prev = None;
            }
            ItemKind::Text(t) => {
                p.paragraph.add_text(t, style(it));
                p.spans.push(it);
                p.char_count += t.chars().count() as u32;
            }
            ItemKind::Image(img) => {
                let size = image_final_size(doc, env, it, img, width);
                p.relative |= img.width_unit == UNIT_PERCENT || img.height_unit == UNIT_PERCENT;
                p.paragraph.add_object(size, 1, inline(img.inline_align));
                p.objects.push((it, size));
                p.spans.push(it);
                p.char_count += 1;
            }
            ItemKind::Table(t) => {
                let start = at + p.char_count;
                let (table, chars) = table(doc, db, env, it, t, width - p.margin, start);
                if chars > 0 {
                    let row = match t.align_to_row {
                        r if r < 0 => table.rows_baseline.len().saturating_sub(1),
                        r => r as usize,
                    };
                    let mut align = inline(t.inline_align);
                    if let Some(b) = table.rows_baseline.get(row) {
                        align.baseline = b.round();
                    }
                    p.paragraph.add_object(table.size, chars, align);
                    p.spans.push(it);
                    p.char_count += chars;
                    p.relative = true;
                    p.tables.push(table);
                }
            }
            ItemKind::Dropcap(dc) => {
                let font = env.custom(dc.font).unwrap_or(env.fonts[0]);
                let mut s = TextStyle::new(font, dc.size as f32);
                s.language = language(doc, env, it);
                let mut text = Paragraph::new();
                text.add_text(&dc.text, s);
                text.set_direction(dir);
                p.dropcap = Some(LaidDropcap {
                    item: it,
                    text: text.shape(db).clone(),
                    margins: dc.margins,
                    lines: 0,
                });
            }
            _ => {}
        }
    }
    // A paragraph not ending in a newline ends in a zero-width space, so its lines keep the
    // height of the last font.
    if let Some(last) = prev {
        p.paragraph.add_text("\u{200b}", style(last));
        p.spans.push(last);
    }
    p.paragraph.set_direction(dir);
    let st = pi.map_or(env.st_parser, |p| p.st_parser);
    let kind = match st {
        StParser::Uri => StructuredText::Uri,
        StParser::File => StructuredText::File,
        StParser::Email => StructuredText::Email,
        StParser::List => StructuredText::List(",".into()),
        _ => StructuredText::Default,
    };
    let overrides = structured_text(&kind, p.paragraph.text());
    p.paragraph.set_bidi_override(overrides);
    p.rtl = p.paragraph.shape(db).rtl;
    p
}

/// Lays out table `item` (Godot's table branch of `_shape_line`, `_update_table_column_width`
/// and `_update_table_size`) for a paragraph `width` wide, its cells' characters from `at`;
/// returns it and how many characters its cells hold.
fn table(
    doc: &RichDoc,
    db: &FontDb,
    env: &LayoutEnv,
    item: u32,
    t: &TableItem,
    width: f32,
    at: u32,
) -> (LaidTable, u32) {
    let cols = t.columns.len().max(1);
    let [hs, vs] = env.table_separation;
    let mut min_w = vec![0.0f32; cols];
    let mut max_w = vec![0.0f32; cols];
    let mut cells = vec![];
    let mut chars = 0;
    for (idx, c) in doc.table_cells(item).into_iter().enumerate() {
        let col = idx % cols;
        let pad = cell_padding(doc, c);
        let pad_x = pad[0] + pad[2];
        let mut paras: Vec<LaidPara> = (0..doc.frame_lines(c).len())
            .map(|li| {
                let cp = shape(doc, db, env, c, li, width, at + chars);
                chars += cp.char_count;
                cp
            })
            .collect();
        prefixes(&mut paras, doc, db, env);
        for cp in &mut paras {
            // At the indent plus one pixel every break is taken: the narrowest the cell gets.
            wrap(cp, db, env, cp.margin + cp.prefix_width + 1.0);
            let indent = (pad_x + cp.offset[0]).ceil();
            min_w[col] = min_w[col].max(indent + cp.size[0].ceil());
            max_w[col] = max_w[col].max(cp.natural.ceil() + indent);
        }
        cells.push(LaidCell {
            item: c,
            col: col as u32,
            row: (idx / cols) as u32,
            origin: [0.0; 2],
            paras,
        });
    }
    let columns = column_widths(t, &min_w, &max_w, width - hs * cols as f32);
    let mut out = LaidTable {
        item,
        size: [hs * cols as f32 + columns.iter().sum::<f32>(), 0.0],
        columns,
        ..LaidTable::default()
    };
    let mut offset = [(hs / 2.0).floor(), (vs / 2.0).floor()];
    let mut row_height = 0.0f32;
    let n = cells.len();
    for (idx, cell) in cells.iter_mut().enumerate() {
        let col = idx % cols;
        let ItemKind::Frame(frame) = &doc.items()[cell.item as usize].kind else {
            continue;
        };
        let pad = frame.padding;
        cell.origin = offset;
        let (mut yofs, mut prev_h, mut baseline) = (0.0f32, 0.0f32, 0.0f32);
        for (i, cp) in cell.paras.iter_mut().enumerate() {
            let w = (out.columns[col] - (pad[0] + pad[2]).ceil()).max(cp.margin + 1.0);
            wrap(cp, db, env, w);
            cp.offset[1] = prev_h;
            let lines = cp.lines.len() as f32;
            let mut h = cp.size[1] + (lines - 1.0).max(0.0) * env.line_separation;
            if i > 0 {
                h += env.paragraph_separation + env.line_separation;
            }
            if frame.min_size[1] > 0.0 {
                h = h.max(frame.min_size[1]);
            }
            if frame.max_size[1] > 0.0 {
                h = h.min(frame.max_size[1]);
            }
            yofs += h;
            prev_h = height(cp, env);
            baseline = baseline.max(cp.lines.last().map_or(0.0, |l| l.ascent));
        }
        offset[0] += out.columns[col] + hs;
        row_height = row_height.max(yofs + pad[1] + pad[3]);
        if col == cols - 1 || idx + 1 == n {
            offset[0] = (hs / 2.0).floor();
            row_height += vs;
            out.rows.push(row_height);
            out.rows_baseline
                .push(out.size[1] + baseline + (vs / 2.0).floor());
            out.size[1] += row_height;
            offset[1] += row_height;
            row_height = 0.0;
        }
    }
    out.cells = cells;
    (out, chars)
}

/// Column widths (Godot's `_update_table_column_width`): each column takes its minimum, and
/// the columns that stretch (those asking to, and any wider unwrapped) share what is left of
/// `available` by ratio, a shrinking one at most its unwrapped width.
fn column_widths(t: &TableItem, min_w: &[f32], max_w: &[f32], available: f32) -> Vec<f32> {
    let n = min_w.len();
    let mut width = min_w.to_vec();
    let mut stretch: Vec<bool> = (0..n)
        .map(|i| t.columns[i].expand || max_w[i] > min_w[i])
        .collect();
    let ratio = |i: usize| t.columns[i].ratio as f32;
    let mut total_ratio: f32 = (0..n).filter(|&i| stretch[i]).map(ratio).sum();
    let mut remaining: f32 = (0..n).filter(|&i| stretch[i]).map(|i| min_w[i]).sum();
    remaining += (available - min_w.iter().sum::<f32>()).max(0.0);
    let mut fit = true;
    while fit {
        fit = false;
        let mut error = 0.0f32;
        for i in 0..n {
            if !stretch[i] {
                continue;
            }
            let w = remaining * ratio(i) / total_ratio;
            error += w.fract();
            let fixed = if t.columns[i].shrink && w > max_w[i] {
                Some(max_w[i])
            } else if w < min_w[i] {
                Some(min_w[i])
            } else {
                None
            };
            if let Some(f) = fixed {
                stretch[i] = false;
                total_ratio -= ratio(i);
                remaining -= f;
                width[i] = f;
                fit = true;
                break;
            }
            width[i] = w.trunc();
            if error >= 1.0 {
                width[i] += 1.0;
                error -= 1.0;
            }
        }
    }
    width
}

/// An image's size with percent units of the layout width and em units of its font size.
fn image_final_size(
    doc: &RichDoc,
    env: &LayoutEnv,
    it: u32,
    img: &ImageItem,
    width: f32,
) -> [f32; 2] {
    let em = doc
        .find(it, |k| match k {
            ItemKind::FontSize(s) => Some(*s as f32),
            _ => None,
        })
        .unwrap_or(env.sizes[0]);
    let unit = |v: f32, u: u8| match u {
        UNIT_PERCENT => width * v / 100.0,
        UNIT_EM => em * v,
        _ => v,
    };
    let (w, h) = (
        unit(img.width, img.width_unit),
        unit(img.height, img.height_unit),
    );
    if img.width_unit == UNIT_PIXEL && img.height_unit == UNIT_PIXEL {
        return img.size;
    }
    image_size(img.texture_size, w, h, img.region)
}

/// Breaks paragraph `p` into lines at `width` less its indent (Godot's `_resize_line`); the
/// first lines flow beside its drop cap while it is taller than they are.
fn wrap(p: &mut LaidPara, db: &FontDb, env: &LayoutEnv, width: f32) {
    p.wrap = false;
    p.offset[0] = p.margin + p.prefix_width;
    p.width = width - p.offset[0];
    let justify = match p.alignment {
        Align::Fill => p.justify,
        _ => JustifyFlags::NONE,
    };
    let layout = LineLayout {
        width: p.width,
        breaks: env.breaks,
        justify,
        tab_stops: p.tab_stops.clone(),
        ..LineLayout::default()
    };
    let shaped = p.paragraph.shape(db).clone();
    p.natural = shaped.width;
    let [h_off, mut v_off] = p.dropcap.as_ref().map_or([0.0; 2], LaidDropcap::size);
    let mut lines = vec![];
    let mut rest = Some(shaped.chars.clone());
    if h_off > 0.0 && !shaped.glyphs.is_empty() {
        let narrow = LineLayout {
            width: p.width - h_off,
            ..layout.clone()
        };
        let mut beside = 0;
        rest = None;
        let all = shaped.layout(db, &narrow);
        let n = all.len();
        for (i, l) in all.into_iter().enumerate() {
            let h = l.ascent + l.descent + env.line_separation;
            let next = l.chars.end;
            lines.push(l);
            if v_off < h {
                rest = (i + 1 < n).then_some(next..shaped.chars.end);
                break;
            }
            beside += 1;
            v_off -= h;
        }
        if let Some(d) = &mut p.dropcap {
            d.lines = beside;
        }
    }
    if let Some(r) = rest.filter(|r| !r.is_empty() && !shaped.glyphs.is_empty()) {
        let tail = if r == shaped.chars {
            shaped
        } else {
            shaped.substr(db, r)
        };
        lines.extend(tail.layout(db, &layout));
    }
    p.lines = lines;
    let dc = p.dropcap.as_ref().map_or(0, |d| d.lines + 1);
    p.size = [
        (p.lines.iter().enumerate())
            .map(|(i, l)| l.width + if i < dc { h_off } else { 0.0 })
            .fold(0.0, f32::max),
        p.lines.iter().map(|l| l.ascent + l.descent).sum(),
    ];
}
