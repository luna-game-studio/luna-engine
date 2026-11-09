//! Paragraph layout of a rich-text document's root frame (Godot's `_shape_line`,
//! `_resize_line` and the drawing walk): spans with their resolved fonts, list prefixes,
//! indents, tab stops, alignment and direction; queries; the glyphs a view of it draws.

use std::collections::HashMap;

use super::doc::*;
use crate::{
    BreakFlags, Direction, FontDb, FontId, Glyph, InlineAlign, JustifyFlags, LineLayout, Paragraph,
    ShapedText, StructuredText, TextStyle, VAlign, structured_text,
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
    /// spaces trimmed, tab size 4).
    pub fn new(font: FontId, size: f32) -> Self {
        Self {
            fonts: [font; 5],
            sizes: [size; 5],
            line_separation: 0.0,
            paragraph_separation: 0.0,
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
}

/// One laid-out root paragraph.
#[derive(Clone, Debug, Default)]
pub struct LaidPara {
    paragraph: Paragraph,
    /// The item each span of the shaped paragraph came from.
    pub spans: Vec<u32>,
    /// Wrapped lines in order.
    pub lines: Vec<ShapedText>,
    /// x: indent (margin and list prefix); y: top in the frame.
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
    /// Has images sized relative to the width.
    relative: bool,
    wrap: bool,
}

/// A glyph to draw: pen position on its baseline plus its offset, and the item that styles it.
#[derive(Clone, Debug, PartialEq)]
pub struct RichGlyph {
    pub glyph: Glyph,
    pub at: [f32; 2],
    pub item: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichDraw {
    pub glyphs: Vec<RichGlyph>,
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

impl RichLayout {
    /// The width the paragraphs were last laid out at.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// Lays `doc` out at `width`; returns how many paragraphs were shaped.
    pub fn update(&mut self, doc: &mut RichDoc, db: &FontDb, env: &LayoutEnv, width: f32) -> usize {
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
                self.paras[i] = shape(doc, db, env, i, width, p.char_offset);
                shaped += 1;
            }
        }
        let mut at = self
            .paras
            .last()
            .map_or(0, |p| p.char_offset + p.char_count);
        for i in first..n {
            let p = shape(doc, db, env, i, width, at);
            at += p.char_count;
            self.paras.push(p);
            shaped += 1;
        }
        if shaped > 0 {
            self.prefixes(doc, db, env);
        }
        let mut y = 0.0;
        for p in &mut self.paras {
            if resized || p.wrap {
                wrap(p, db, env, width);
            }
            p.offset[1] = y;
            y = height(p, env);
        }
        doc.mark_valid();
        shaped
    }

    /// Shapes the list prefix of every row and indents each list's rows by its widest prefix.
    fn prefixes(&mut self, doc: &RichDoc, db: &FontDb, env: &LayoutEnv) {
        let mut widest: HashMap<u32, f32> = HashMap::new();
        let mut lists = vec![];
        for (i, p) in self.paras.iter_mut().enumerate() {
            let list = doc.list_of(i);
            lists.push(list);
            p.prefix = None;
            let (Some(list), Some(text)) = (list, doc.list_prefix(i)) else {
                continue;
            };
            let items = doc.paragraph_items(i);
            let text_item = items
                .iter()
                .copied()
                .find(|&it| matches!(doc.items()[it as usize].kind, ItemKind::Text(_)));
            p.prefix_item = text_item.or(doc.lines()[i]).unwrap_or(0);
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
        for (p, list) in self.paras.iter_mut().zip(lists) {
            let w = list.and_then(|l| widest.get(&l)).copied().unwrap_or(0.0);
            if w != p.prefix_width {
                p.prefix_width = w;
                p.wrap = true;
            }
        }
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

    /// Where line `line` of paragraph `p` starts in a text rect `width` wide.
    pub fn line_x(
        &self,
        p: usize,
        line: usize,
        width: f32,
        layout_rtl: bool,
        scroll_w: f32,
    ) -> f32 {
        let para = &self.paras[p];
        let (w, len) = (para.width, para.lines[line].width);
        let mut x = if para.rtl {
            width - para.offset[0] - w - if layout_rtl { 0.0 } else { scroll_w }
        } else {
            para.offset[0] + if layout_rtl { scroll_w } else { 0.0 }
        };
        match para.alignment {
            Align::Left | Align::Fill if para.rtl => x += w - len,
            Align::Center => x += ((w - len) / 2.0).floor(),
            Align::Right if !para.rtl => x += w - len,
            _ => {}
        }
        x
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

    /// The glyphs `view` shows, list prefixes included (Godot's draw walk).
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
        for pi in from..self.paras.len() {
            if y >= bottom {
                break;
            }
            let p = &self.paras[pi];
            let lines = self.draw_para(doc, pi, [v.offset[0], y], text[0], vsep, v, &mut out);
            out.visible_lines += lines;
            out.visible_paragraphs += (lines > 0) as u32;
            y += p.size[1]
                + p.lines.len() as f32 * (env.line_separation + vsep)
                + env.paragraph_separation;
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_para(
        &self,
        doc: &RichDoc,
        pi: usize,
        ofs: [f32; 2],
        width: f32,
        vsep: f32,
        v: &View,
        out: &mut RichDraw,
    ) -> u32 {
        if doc.lines().get(pi).copied().flatten().is_none() {
            return 0;
        }
        let p = &self.paras[pi];
        let sep = self.line_sep();
        let bottom = v.size[1] - v.margin_bottom;
        let (mut y, mut drawn) = (0.0, 0);
        let mut push = |g: &Glyph, at: [f32; 2], item: u32| {
            out.glyphs.push(RichGlyph {
                glyph: g.clone(),
                at,
                item,
            })
        };
        for (li, line) in p.lines.iter().enumerate() {
            if li > 0 {
                y += sep + vsep;
            }
            if ofs[1] + y >= bottom {
                break;
            }
            let h = line.ascent + line.descent;
            if ofs[1] + y + h <= 0.0 {
                y += h;
                continue;
            }
            let x = self.line_x(pi, li, width, v.layout_rtl, v.scroll_w);
            if li == 0
                && let Some(pre) = &p.prefix
            {
                let px = if p.rtl { x + line.width } else { x - pre.width };
                let mut pen = ofs[0] + px;
                for g in &pre.glyphs {
                    for _ in 0..g.repeat {
                        push(
                            g,
                            [pen + g.offset[0], ofs[1] + pre.ascent + g.offset[1]],
                            p.prefix_item,
                        );
                        pen += g.advance;
                    }
                }
            }
            y += line.ascent;
            let mut pen = ofs[0] + x;
            let last = p.spans.last().copied().unwrap_or(0);
            for g in &line.glyphs {
                let item = p.spans.get(g.span as usize).copied().unwrap_or(last);
                for _ in 0..g.repeat {
                    push(g, [pen + g.offset[0], ofs[1] + y + g.offset[1]], item);
                    pen += g.advance;
                }
            }
            y += line.descent;
            drawn += 1;
        }
        drawn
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
                let custom = env.custom_fonts.iter().find(|(r, _)| Some(*r) == f.font);
                if let Some((_, id)) = custom {
                    font = *id;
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

/// Shapes root paragraph `i` (Godot's `_shape_line`) starting at document character `at`.
fn shape(doc: &RichDoc, db: &FontDb, env: &LayoutEnv, i: usize, width: f32, at: u32) -> LaidPara {
    let from = doc.lines()[i];
    let pi = doc.paragraph_of(i);
    let mut p = LaidPara {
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
    for it in doc.paragraph_items(i) {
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
                p.spans.push(it);
                p.char_count += 1;
            }
            ItemKind::Table(t) => {
                // shortcut: tables lay out as empty objects covering their cells' characters
                // until cells are laid out.
                let chars = doc.subtree_chars(it);
                if chars > 0 {
                    p.paragraph
                        .add_object([0.0; 2], chars, inline(t.inline_align));
                    p.spans.push(it);
                    p.char_count += chars;
                }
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

/// Breaks paragraph `p` into lines at `width` less its indent (Godot's `_resize_line`).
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
    let shaped = p.paragraph.shape(db);
    p.natural = shaped.width;
    p.lines = if shaped.glyphs.is_empty() {
        vec![]
    } else {
        shaped.layout(db, &layout)
    };
    p.size = [
        p.lines.iter().map(|l| l.width).fold(0.0, f32::max),
        p.lines.iter().map(|l| l.ascent + l.descent).sum(),
    ];
}
