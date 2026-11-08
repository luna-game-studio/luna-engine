//! Lines of a shaped paragraph: substrings, line breaking, justification, tab stops, overrun.

use std::ops::Range;
use std::sync::Arc;

use crate::fonts::{FontDb, FontId};
use crate::shape::{
    Glyph, GlyphFlags, ShapedText, SpanKind, TextData, arrange, finish, place_inserted,
};

const SOFT_HYPHEN: char = '\u{ad}';

macro_rules! flags {
    ($(#[$doc:meta])* $name:ident { $($(#[$fdoc:meta])* $flag:ident = $bit:expr,)* }) => {
        $(#[$doc])*
        #[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
        pub struct $name(pub u16);

        impl $name {
            pub const NONE: Self = Self(0);
            $($(#[$fdoc])* pub const $flag: Self = Self(1 << $bit);)*

            pub fn contains(self, other: Self) -> bool {
                self.0 & other.0 == other.0
            }
        }

        impl std::ops::BitOr for $name {
            type Output = Self;
            fn bitor(self, rhs: Self) -> Self {
                Self(self.0 | rhs.0)
            }
        }
    };
}

flags! {
    /// Where lines may break, as Godot's line break flags.
    BreakFlags {
        /// At hard breaks (`\n`, `\r`, U+2028 …).
        MANDATORY = 0,
        /// At soft breaks between words.
        WORD_BOUND = 1,
        /// Between any graphemes.
        GRAPHEME_BOUND = 2,
        /// With `WORD_BOUND`: between graphemes of a word wider than the line.
        ADAPTIVE = 3,
        /// Lines after the first lose the width of the paragraph's leading whitespace.
        TRIM_INDENT = 5,
        /// Leading spaces of wrapped lines are left out.
        TRIM_START_EDGE_SPACES = 6,
        /// Trailing spaces of lines are left out.
        TRIM_END_EDGE_SPACES = 7,
    }
}

impl BreakFlags {
    pub const DEFAULT: Self = Self(Self::MANDATORY.0 | Self::WORD_BOUND.0);
}

/// Spaces, hard and soft breaks: what edge trimming removes.
const EDGE: GlyphFlags =
    GlyphFlags(GlyphFlags::SPACE.0 | GlyphFlags::BREAK_HARD.0 | GlyphFlags::BREAK_SOFT.0);

/// Glyphs split into clusters: runs of consecutive glyphs with one cluster range.
pub(crate) fn clusters(glyphs: &[Glyph]) -> impl Iterator<Item = &[Glyph]> {
    glyphs.chunk_by(|a, b| a.cluster == b.cluster)
}

impl ShapedText {
    /// Scripts (ISO 15924) of characters no face has, in order of appearance: what fallback
    /// fonts to fetch.
    pub fn missing_scripts(&self) -> Vec<[u8; 4]> {
        let mut out = Vec::new();
        for g in &self.glyphs {
            let missing = g.font.is_none()
                && g.count > 0
                && !g
                    .flags
                    .any(GlyphFlags::EMBEDDED_OBJECT | GlyphFlags::VIRTUAL);
            let script = self.data.scripts[g.cluster.start as usize];
            if missing && !out.contains(&script) {
                out.push(script);
            }
        }
        out
    }

    /// The end of every grapheme cluster in [`Self::chars`].
    pub fn character_breaks(&self) -> Vec<u32> {
        (self.data.graphemes.iter().copied())
            .filter(|&e| e > self.chars.start && e <= self.chars.end)
            .collect()
    }

    /// The characters `chars` of this text laid out as one line, without reshaping: bidi runs
    /// are reordered for the line, and a soft hyphen ending it becomes visible.
    pub fn substr(&self, db: &FontDb, chars: Range<u32>) -> ShapedText {
        let chars = chars.start.max(self.chars.start)..chars.end.min(self.chars.end);
        let mut groups: Vec<Vec<Glyph>> = clusters(&self.glyphs)
            .filter(|g| {
                let c = &g[0].cluster;
                c.start >= chars.start && c.end <= chars.end && !c.is_empty()
            })
            .map(<[Glyph]>::to_vec)
            .collect();
        groups.sort_by_key(|g| g[0].cluster.start);
        for g in groups.iter_mut().flatten() {
            if g.cluster.end == chars.end && g.flags.contains(GlyphFlags::SOFT_HYPHEN) {
                show_hyphen(db, &self.data, g);
            }
        }
        let mut glyphs = if chars.is_empty() {
            Vec::new()
        } else {
            arrange(&self.data, groups, chars.clone())
        };
        if !self.data.vertical
            && let Some(first) = glyphs.first_mut()
            && first.offset[0] < 0.0
        {
            first.advance -= first.offset[0];
            first.offset[0] = 0.0;
        }
        finish(glyphs, Arc::clone(&self.data), chars)
    }
}

/// The glyph drawn for a soft hyphen glyph ending a line: the soft hyphen of its font or of
/// the first face of its span's stack that has one, else their hyphen-minus.
fn hyphen_glyph(
    db: &FontDb,
    spans: &[crate::shape::Span],
    g: &Glyph,
) -> Option<(FontId, u32, char)> {
    let font = g.font?;
    let mut faces = vec![font];
    if let Some(crate::shape::SpanKind::Text(style)) = spans.get(g.span as usize).map(|s| &s.kind) {
        faces.extend(db.stack(style.font));
    }
    [SOFT_HYPHEN, '-'].into_iter().find_map(|c| {
        (faces.iter())
            .map(|&f| (f, db.glyph_index(f, c), c))
            .find(|&(_, id, _)| id != 0)
    })
}

/// Gives a soft hyphen glyph its hyphen.
fn show_hyphen(db: &FontDb, data: &TextData, g: &mut Glyph) {
    if let Some((font, id, c)) = hyphen_glyph(db, &data.spans, g) {
        let (advance, offset, flags) = place_inserted(db, font, id, c, g.size, data.vertical);
        g.font = Some(font);
        g.id = id;
        g.advance = advance;
        g.offset = offset;
        g.flags |= flags;
    }
}

impl ShapedText {
    /// Glyphs in logical order: by cluster start, a cluster's first glyph before its virtual
    /// glyphs.
    pub(crate) fn logical(&self) -> Vec<Glyph> {
        let mut glyphs = self.glyphs.clone();
        glyphs.sort_by(|l, r| {
            let virt = |g: &Glyph| g.flags.contains(GlyphFlags::VIRTUAL);
            (l.cluster.start.cmp(&r.cluster.start))
                .then(r.count.cmp(&l.count))
                .then(virt(l).cmp(&virt(r)))
        });
        glyphs
    }

    /// Character ranges of the lines this text breaks into at `widths` (one per line, cycled;
    /// back to the first after each hard break). A width of 0 or less never wraps.
    pub fn line_breaks(&self, db: &FontDb, widths: &[f32], flags: BreakFlags) -> Vec<Range<u32>> {
        let has = |f: BreakFlags| flags.contains(f);
        let trim = has(BreakFlags::TRIM_START_EDGE_SPACES) || has(BreakFlags::TRIM_END_EDGE_SPACES);
        let width_of = |chunk: usize| {
            if widths.is_empty() {
                0.0
            } else {
                widths[chunk % widths.len()]
            }
        };
        let range = self.chars.clone();
        let gl = self.logical();
        let size = gl.len();
        let count = |i: usize| (gl[i].count as usize).max(1);
        // Soft hyphens stay at the edge of a wrapped line.
        let edge = |i: usize, shy: bool| {
            gl[i].flags.any(EDGE) && !(shy && gl[i].flags.contains(GlyphFlags::SOFT_HYPHEN))
        };

        let mut indent_end = 0u32;
        let mut indent = 0.0;
        if has(BreakFlags::TRIM_INDENT) {
            for g in &gl {
                if !g.flags.any(GlyphFlags::TAB | GlyphFlags::SPACE) {
                    break;
                }
                if indent + g.width() > width_of(0) {
                    indent = 0.0;
                }
                indent += g.width();
                indent_end = g.cluster.end;
            }
            indent = f32::min(indent, 0.6 * width_of(0));
        }

        let mut lines: Vec<u32> = Vec::new();
        let mut width = 0.0;
        let mut line_start = range.start;
        let mut last_end = line_start;
        let mut prev_safe_break = 0;
        let mut last_safe_break: Option<usize> = None;
        let mut word_count = 0;
        let mut trim_next = false;
        let mut chunk = 0;
        let mut l_width = width_of(0);
        let mut i = 0;
        while i < size {
            if gl[i].count > 0 {
                let adv: f32 = (gl[i..].iter())
                    .take_while(|g| g.cluster == gl[i].cluster)
                    .map(Glyph::width)
                    .sum();
                let hard =
                    has(BreakFlags::MANDATORY) && gl[i].flags.contains(GlyphFlags::BREAK_HARD);
                let wrap = l_width > 0.0 && width + adv > l_width && last_safe_break.is_some();
                if wrap || hard {
                    let brk = if wrap { last_safe_break.unwrap() } else { i };
                    let mut pushed = false;
                    if trim {
                        let mut start_pos = prev_safe_break;
                        let mut end_pos = brk;
                        while has(BreakFlags::TRIM_START_EDGE_SPACES)
                            && trim_next
                            && start_pos < end_pos
                            && edge(start_pos, wrap)
                        {
                            start_pos += count(start_pos);
                        }
                        while has(BreakFlags::TRIM_END_EDGE_SPACES)
                            && start_pos <= end_pos
                            && end_pos > 0
                            && edge(end_pos, wrap)
                        {
                            end_pos = end_pos.saturating_sub(count(end_pos));
                        }
                        trim_next = true;
                        if last_end <= gl[start_pos].cluster.start
                            && gl[start_pos].cluster.start != gl[end_pos].cluster.end
                        {
                            lines.extend([gl[start_pos].cluster.start, gl[end_pos].cluster.end]);
                            last_end = gl[if wrap { end_pos } else { i }].cluster.end;
                            pushed = true;
                        }
                    } else if last_end <= line_start {
                        lines.extend([line_start, gl[brk].cluster.end]);
                        last_end = gl[brk].cluster.end;
                        pushed = true;
                    }
                    chunk = if wrap { chunk + 1 } else { 0 };
                    if pushed {
                        l_width = width_of(chunk);
                        if l_width > indent && i as u32 > indent_end {
                            l_width -= indent;
                        }
                    }
                    line_start = gl[brk].cluster.end;
                    prev_safe_break = brk + 1;
                    while prev_safe_break < size && gl[prev_safe_break].cluster.end == line_start {
                        prev_safe_break += 1;
                    }
                    if wrap {
                        i = brk;
                        word_count = 0;
                    }
                    last_safe_break = None;
                    width = 0.0;
                    i += 1;
                    continue;
                }
                if has(BreakFlags::WORD_BOUND) {
                    if gl[i].flags.contains(GlyphFlags::BREAK_SOFT) {
                        if gl[i].flags.contains(GlyphFlags::SOFT_HYPHEN) {
                            let vertical = self.data.vertical;
                            let hyphen = hyphen_glyph(db, &self.data.spans, &gl[i])
                                .map_or(0.0, |(f, id, c)| {
                                    place_inserted(db, f, id, c, gl[i].size, vertical).0
                                });
                            if width + adv + hyphen <= l_width || hyphen >= l_width {
                                last_safe_break = Some(i);
                                word_count += 1;
                            }
                        } else if i as u32 >= indent_end {
                            last_safe_break = Some(i);
                            word_count += 1;
                        }
                    }
                    if has(BreakFlags::ADAPTIVE) && word_count == 0 {
                        last_safe_break = Some(i);
                    }
                }
                if has(BreakFlags::GRAPHEME_BOUND) {
                    last_safe_break = Some(i);
                }
            }
            width += gl[i].width();
            i += 1;
        }

        if size == 0 {
            return std::iter::once(range.start..range.start).collect();
        }
        if lines.is_empty() || (*lines.last().unwrap() < range.end && prev_safe_break < size) {
            if has(BreakFlags::TRIM_START_EDGE_SPACES) {
                let mut start_pos = prev_safe_break.min(size - 1);
                if last_end <= gl[start_pos].cluster.start {
                    while trim_next && start_pos < size - 1 && edge(start_pos, false) {
                        start_pos = (start_pos + count(start_pos)).min(size - 1);
                    }
                    lines.push(gl[start_pos].cluster.start);
                } else {
                    lines.push(last_end);
                }
            } else {
                lines.push(last_end.max(line_start));
            }
            lines.push(range.end);
        }
        // End trimming can pass the start of a line of only breaks: that line is empty.
        lines.chunks(2).map(|p| p[0]..p[1].max(p[0])).collect()
    }
}

flags! {
    /// How a line stretches to its width, as Godot's justification flags.
    JustifyFlags {
        /// Repeat tatweels at kashida points of Arabic words.
        KASHIDA = 0,
        /// Widen spaces between words.
        WORD_BOUND = 1,
        /// Leading and trailing spaces take no width.
        TRIM_EDGE_SPACES = 2,
        /// Only the text after the last tab stretches.
        AFTER_LAST_TAB = 3,
        /// Line layout: the last line keeps its natural width.
        SKIP_LAST_LINE = 5,
        /// Line layout: the last line with visible characters keeps its natural width.
        SKIP_LAST_LINE_WITH_VISIBLE_CHARS = 6,
        /// Line layout: a single line is justified even when the last is skipped.
        DO_NOT_SKIP_SINGLE_LINE = 7,
    }
}

flags! {
    /// What happens to a line wider than its box, as Godot's overrun flags.
    OverrunFlags {
        /// Cut glyphs off the end.
        TRIM = 0,
        /// Cut only at word boundaries (from the seventh character on).
        TRIM_WORD_ONLY = 1,
        /// End the cut line in an ellipsis.
        ADD_ELLIPSIS = 2,
        /// Add the ellipsis even when the line fits.
        ENFORCE_ELLIPSIS = 3,
        /// Add the ellipsis to lines shorter than seven characters too.
        SHORT_STRING_ELLIPSIS = 5,
    }
}

/// Lines of at least this many glyphs keep them before an ellipsis.
const ELLIPSIS_MIN_CHARACTERS: usize = 6;

impl ShapedText {
    /// Stretches (or shrinks) spaces and kashidas so the line is `width` wide; returns the new
    /// width rounded up. An ellipsis keeps its width.
    pub fn fit_to_width(&mut self, width: f32, flags: JustifyFlags) -> f32 {
        let n = self.glyphs.len();
        if n == 0 {
            return 0.0;
        }
        let rtl = self.rtl;
        let mut start_pos = 0usize;
        let mut end_pos = n - 1;
        if flags.contains(JustifyFlags::AFTER_LAST_TAB) {
            let is_tab = |g: &Glyph| g.flags.contains(GlyphFlags::TAB);
            if rtl {
                if let Some(i) = self.glyphs.iter().position(is_tab) {
                    end_pos = i;
                }
            } else if let Some(i) = self.glyphs.iter().rposition(is_tab) {
                start_pos = i;
            }
        }
        if !self.ellipsis.is_empty() {
            if rtl {
                start_pos = start_pos.max(self.ellipsis.end as usize);
            } else {
                end_pos = end_pos.min((self.ellipsis.start as usize).saturating_sub(1));
            }
        }
        let mut jw = self.width;
        let gl = &mut self.glyphs;
        let count = |g: &Glyph| (g.count as usize).max(1);
        let trim = flags.contains(JustifyFlags::TRIM_EDGE_SPACES);
        let edge = if trim {
            EDGE
        } else {
            GlyphFlags(GlyphFlags::BREAK_HARD.0 | GlyphFlags::BREAK_SOFT.0)
        };
        let at_edge = |g: &Glyph| !g.flags.contains(GlyphFlags::SOFT_HYPHEN) && g.flags.any(edge);
        while start_pos < end_pos && at_edge(&gl[start_pos]) {
            if trim {
                jw -= gl[start_pos].width();
                gl[start_pos].advance = 0.0;
            }
            start_pos += count(&gl[start_pos]);
        }
        while start_pos < end_pos && at_edge(&gl[end_pos]) {
            if trim {
                jw -= gl[end_pos].width();
                gl[end_pos].advance = 0.0;
            }
            end_pos = end_pos.saturating_sub(count(&gl[end_pos]));
        }
        let stretchable = |g: &Glyph| {
            !g.flags.contains(GlyphFlags::SOFT_HYPHEN)
                && g.flags.contains(GlyphFlags::SPACE)
                && !g.flags.contains(GlyphFlags::PUNCTUATION)
        };
        let range = start_pos..(end_pos + 1).min(n);
        // Elongations stretch once per sequence.
        let first_elongation = |gl: &[Glyph], i: usize| {
            gl[i].count > 0
                && gl[i].flags.contains(GlyphFlags::ELONGATION)
                && i > 0
                && !gl[i - 1].flags.contains(GlyphFlags::ELONGATION)
        };
        let elongations = range.clone().filter(|&i| first_elongation(gl, i)).count();
        let spaces = (range.clone())
            .filter(|&i| gl[i].count > 0 && stretchable(&gl[i]))
            .count();
        if elongations > 0 && flags.contains(JustifyFlags::KASHIDA) {
            let delta = (width - jw) / elongations as f32;
            for i in range.clone() {
                if first_elongation(gl, i) && gl[i].advance > 0.0 {
                    let g = &mut gl[i];
                    let count = (delta / g.advance) as i32;
                    let prev = g.repeat as i32;
                    g.repeat = if g.flags.contains(GlyphFlags::VIRTUAL) {
                        count.clamp(0, 255)
                    } else {
                        (count + 1).clamp(1, 255)
                    } as u8;
                    jw += (g.repeat as i32 - prev) as f32 * g.advance;
                }
            }
        }
        if spaces > 0 && flags.contains(JustifyFlags::WORD_BOUND) {
            let delta = (width - jw) / spaces as f32;
            for g in &mut gl[range] {
                if g.count > 0 && stretchable(g) {
                    let old = g.advance;
                    let min = if g.flags.contains(GlyphFlags::VIRTUAL) {
                        0.0
                    } else {
                        0.1 * g.size
                    };
                    g.advance = (g.advance + delta).max(min);
                    jw += g.advance - old;
                }
            }
        }
        self.width = jw;
        jw.ceil()
    }

    /// Widens every tab to reach the next stop; `stops` are the distances between stops,
    /// cycled. Stops of 0 or less leave the text as it is.
    pub fn tab_align(&mut self, stops: &[f32]) {
        if stops.is_empty() || stops.iter().any(|&s| s <= 0.0) {
            return;
        }
        let mut index = 0;
        let mut off = 0.0;
        let n = self.glyphs.len();
        for k in 0..n {
            let i = if self.rtl { n - 1 - k } else { k };
            let g = &mut self.glyphs[i];
            if g.flags.contains(GlyphFlags::TAB) {
                let mut tab_off = 0.0;
                while tab_off <= off {
                    tab_off += stops[index];
                    index = (index + 1) % stops.len();
                }
                let old = g.advance;
                g.advance = tab_off - off;
                self.width += g.advance - old;
                off = 0.0;
                continue;
            }
            off += g.width();
        }
    }

    /// Cuts the line to `width`, from the end (the left for right-to-left text), and adds an
    /// ellipsis (`ellipsis`, or three periods when no face of the last span has it).
    pub fn overrun_trim(&mut self, db: &FontDb, width: f32, flags: OverrunFlags, ellipsis: char) {
        let add = flags.contains(OverrunFlags::ADD_ELLIPSIS);
        let per_word = flags.contains(OverrunFlags::TRIM_WORD_ONLY);
        let enforce = flags.contains(OverrunFlags::ENFORCE_ELLIPSIS);
        let short = flags.contains(OverrunFlags::SHORT_STRING_ELLIPSIS);
        let n = self.glyphs.len();
        if !flags.contains(OverrunFlags::TRIM)
            || n == 0
            || width <= 0.0
            || !(self.width > width || enforce)
        {
            return;
        }
        let last = self.glyphs[n - 1].clone();
        let size = last.size;
        let stack: Vec<FontId> = (self.data.spans.iter().rev())
            .find_map(|s| match &s.kind {
                SpanKind::Text(style) => Some(db.stack(style.font)),
                SpanKind::Object { .. } => None,
            })
            .unwrap_or_default();
        let has = |f: FontId, c: char| db.glyph_index(f, c) != 0;
        let font_for = |c: char| {
            (last.font.filter(|&f| has(f, c)))
                .or_else(|| stack.iter().copied().find(|&f| has(f, c)))
        };
        let (dot_char, dot_font) = match font_for(ellipsis) {
            Some(f) => (ellipsis, Some(f)),
            None => ('.', font_for('.').or(last.font)),
        };
        let dots = if dot_char == ellipsis { 1 } else { 3 };
        let space_font = font_for(' ');
        let vertical = self.data.vertical;
        let glyph_of = |font: Option<FontId>, c: char| {
            font.map_or((0, 0.0, [0.0; 2], GlyphFlags::default()), |f| {
                let id = db.glyph_index(f, c);
                let (advance, offset, flags) = place_inserted(db, f, id, c, size, vertical);
                (id, advance, offset, flags)
            })
        };
        let (dot_id, dot_adv, dot_offset, dot_flags) = if add || enforce || short {
            glyph_of(dot_font, dot_char)
        } else {
            (0, 0.0, [0.0; 2], GlyphFlags::default())
        };
        let (space_id, space_adv, space_offset, space_flags) = glyph_of(space_font, ' ');
        let mut ellipsis_width = 0.0;
        if add && space_font.is_some() {
            let spacing = dot_font.map_or(0.0, |f| db.settings(f).spacing.glyph);
            let w = dots as f32 * dot_adv + spacing + if per_word { space_adv } else { 0.0 };
            ellipsis_width = w.trunc();
        }

        let rtl = self.rtl;
        let gl = &self.glyphs;
        let mut w = self.width;
        let mut width_without_el = w;
        let mut trim_pos: Option<usize> = Some(if rtl { n } else { 0 });
        let mut ellipsis_pos: Option<usize> = (enforce || short).then_some(0);
        let mut last_valid_cut = None;
        let mut last_valid_cut_without_el = None;
        if (enforce || short) && w + ellipsis_width <= width {
            trim_pos = None;
            ellipsis_pos = Some(if rtl { 0 } else { n });
        } else {
            // Right-to-left walks forward and stops before the last glyph, as Godot.
            let order: Box<dyn Iterator<Item = usize>> = if rtl {
                Box::new(0..n - 1)
            } else {
                Box::new((0..n).rev())
            };
            for i in order {
                if !rtl {
                    w -= gl[i].width();
                }
                if gl[i].count > 0 {
                    let above = (if rtl { n - 1 - i } else { i }) >= ELLIPSIS_MIN_CHARACTERS;
                    if !above && let Some(cut) = last_valid_cut_without_el {
                        trim_pos = Some(cut);
                        ellipsis_pos = None;
                        w = width_without_el;
                        break;
                    }
                    let soft = gl[i].flags.contains(GlyphFlags::BREAK_SOFT);
                    let cut_here = !(per_word && above) || soft;
                    if !(enforce || short)
                        && w <= width
                        && last_valid_cut_without_el.is_none()
                        && cut_here
                    {
                        last_valid_cut_without_el = Some(i);
                        width_without_el = w;
                    }
                    let needs = (above && add) || enforce || short;
                    if w + if needs { ellipsis_width } else { 0.0 } <= width {
                        if cut_here {
                            last_valid_cut = Some(i);
                        }
                        if let Some(cut) = last_valid_cut {
                            trim_pos = Some(cut);
                            if add && (above || enforce || short) && w - ellipsis_width <= width {
                                ellipsis_pos = Some(cut);
                            }
                            break;
                        }
                    }
                }
                if rtl {
                    w -= gl[i].width();
                }
            }
        }
        if trim_pos == Some(0) && (enforce || short) && add {
            ellipsis_pos = Some(0);
        }
        if !(trim_pos.is_some() && self.width > width || enforce || short) {
            return;
        }

        let mut dots_glyphs = Vec::new();
        let at = trim_pos
            .and_then(|p| gl.get(p))
            .map_or(self.chars.end, |g| g.cluster.start);
        let rtl_flag = if rtl {
            GlyphFlags::RTL
        } else {
            GlyphFlags::default()
        };
        let virt = |font, id, advance, offset, flags: GlyphFlags| Glyph {
            cluster: at..at,
            span: last.span,
            font,
            id,
            size,
            advance,
            offset,
            count: 1,
            repeat: 1,
            flags: flags | GlyphFlags::VIRTUAL | rtl_flag,
        };
        if add && (ellipsis_pos.is_some_and(|p| p > 0) || enforce || short) {
            if per_word && ellipsis_pos.is_some_and(|p| p > 0) {
                dots_glyphs.push(virt(
                    space_font,
                    space_id,
                    space_adv,
                    space_offset,
                    GlyphFlags::SPACE | GlyphFlags::BREAK_SOFT | space_flags,
                ));
            }
            if dot_id != 0 {
                let flags = GlyphFlags::PUNCTUATION | dot_flags;
                let mut g = virt(dot_font, dot_id, dot_adv, dot_offset, flags);
                g.repeat = dots;
                dots_glyphs.push(g);
            }
        }
        let mut glyphs = std::mem::take(&mut self.glyphs);
        if let Some(p) = trim_pos {
            if rtl {
                glyphs.drain(..p.min(glyphs.len()));
            } else {
                glyphs.truncate(p);
            }
        }
        if ellipsis_pos.is_some() && !dots_glyphs.is_empty() {
            let len = dots_glyphs.len() as u32;
            if rtl {
                dots_glyphs.reverse();
                glyphs.splice(0..0, dots_glyphs);
                self.ellipsis = 0..len;
            } else {
                self.ellipsis = glyphs.len() as u32..glyphs.len() as u32 + len;
                glyphs.extend(dots_glyphs);
            }
        }
        self.glyphs = glyphs;
        self.width = w + if ellipsis_pos.is_some() {
            ellipsis_width
        } else {
            0.0
        };
    }

    /// Whether any glyph draws something.
    pub fn has_visible_chars(&self) -> bool {
        self.glyphs
            .iter()
            .any(|g| g.repeat > 0 && !g.flags.any(GlyphFlags::SPACE | GlyphFlags::VIRTUAL))
    }

    /// Breaks this paragraph into lines and fits each, as Godot's text paragraph does: tab
    /// stops, then breaking, then justification of every line but the skipped last, overrun of
    /// lines that do not wrap and of the last of `max_lines`, which drops the rest.
    pub fn layout(&self, db: &FontDb, layout: &LineLayout) -> Vec<ShapedText> {
        let mut para = self.clone();
        para.tab_align(&layout.tab_stops);
        let mut lines: Vec<ShapedText> = (para.line_breaks(db, &[layout.width], layout.breaks))
            .into_iter()
            .map(|r| {
                let mut line = para.substr(db, r);
                line.tab_align(&layout.tab_stops);
                line
            })
            .collect();
        let width = layout.width;
        let justify = layout.justify;
        let mut overrun = layout.overrun;
        let ellipsis = layout.ellipsis;
        let wraps = layout.breaks.contains(BreakFlags::WORD_BOUND)
            || layout.breaks.contains(BreakFlags::GRAPHEME_BOUND);
        let fill =
            justify.contains(JustifyFlags::KASHIDA) || justify.contains(JustifyFlags::WORD_BOUND);
        let visible = layout.max_lines.map_or(lines.len(), |m| m.min(lines.len()));
        let justified = |visible: usize, lines: &[ShapedText]| {
            if lines.len() == 1 && justify.contains(JustifyFlags::DO_NOT_SKIP_SINGLE_LINE) {
                return lines.len();
            }
            let mut to = visible;
            if justify.contains(JustifyFlags::SKIP_LAST_LINE) {
                to = visible.saturating_sub(1);
            }
            if justify.contains(JustifyFlags::SKIP_LAST_LINE_WITH_VISIBLE_CHARS)
                && let Some(i) = lines[..visible]
                    .iter()
                    .rposition(ShapedText::has_visible_chars)
            {
                to = i;
            }
            to
        };
        if wraps {
            let hidden = visible > 0 && visible < lines.len();
            if hidden {
                overrun = overrun | OverrunFlags::ENFORCE_ELLIPSIS;
            }
            let to = if fill { justified(visible, &lines) } else { 0 };
            for (i, line) in lines.iter_mut().enumerate().take(visible) {
                if i < to {
                    line.fit_to_width(width, justify);
                } else if i + 1 == visible && (fill || hidden) {
                    line.overrun_trim(db, width, overrun, ellipsis);
                }
            }
        } else {
            let to = justified(lines.len(), &lines);
            for (i, line) in lines.iter_mut().enumerate() {
                if fill && i < to {
                    line.fit_to_width(width, justify);
                    // Trimmed only when justification could not shrink it enough.
                    if line.width.floor() > width.floor() {
                        line.overrun_trim(db, width, overrun, ellipsis);
                        line.fit_to_width(width, justify);
                    }
                } else {
                    line.overrun_trim(db, width, overrun, ellipsis);
                }
            }
        }
        lines.truncate(visible);
        lines
    }
}

/// Options of [`ShapedText::layout`].
#[derive(Clone, Debug, PartialEq)]
pub struct LineLayout {
    /// Line width in pixels; 0 or less never wraps.
    pub width: f32,
    pub breaks: BreakFlags,
    /// `KASHIDA` or `WORD_BOUND` justify lines to `width` (fill alignment).
    pub justify: JustifyFlags,
    pub overrun: OverrunFlags,
    /// Drawn where text is cut.
    pub ellipsis: char,
    /// Lines past this are dropped and the last kept ends in an ellipsis.
    pub max_lines: Option<usize>,
    /// Distances between tab stops, cycled.
    pub tab_stops: Vec<f32>,
}

impl Default for LineLayout {
    fn default() -> Self {
        Self {
            width: 0.0,
            breaks: BreakFlags::DEFAULT,
            justify: JustifyFlags::NONE,
            overrun: OverrunFlags::NONE,
            ellipsis: '\u{2026}',
            max_lines: None,
            tab_stops: Vec::new(),
        }
    }
}

/// Which part of laid-out text shows when only some characters are visible.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum VisibleCharacters {
    /// The text is cut before shaping (by its owner); the shaped glyphs all show.
    BeforeShaping,
    /// Glyphs of the first characters show.
    #[default]
    AfterShaping,
    /// The first glyph draws in reading order of the paragraph direction.
    GlyphsAuto,
    /// The leftmost glyph draws show.
    GlyphsLtr,
    /// The rightmost glyph draws show.
    GlyphsRtl,
}

/// For every glyph of `lines`, the repeats that are drawn when `visible` of `total` characters
/// show (glyph modes show the same fraction of glyph draws).
pub fn visible_glyphs(
    lines: &[ShapedText],
    mode: VisibleCharacters,
    visible: u32,
    total: u32,
) -> Vec<Vec<Range<u8>>> {
    let rtl = lines.first().is_some_and(|l| l.rtl);
    let ltr =
        mode == VisibleCharacters::GlyphsLtr || (mode == VisibleCharacters::GlyphsAuto && !rtl);
    let rtl =
        mode == VisibleCharacters::GlyphsRtl || (mode == VisibleCharacters::GlyphsAuto && rtl);
    let draws: usize = lines
        .iter()
        .flat_map(|l| &l.glyphs)
        .map(|g| g.repeat as usize)
        .sum();
    let ratio = if total == 0 {
        1.0
    } else {
        (visible as f32 / total as f32).min(1.0)
    };
    let shown = (draws as f32 * ratio) as usize;
    let mut step = 0;
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let mut flags = Vec::with_capacity(line.glyphs.len());
        for g in &line.glyphs {
            let mut first = None;
            let mut end = 0;
            for k in 0..g.repeat {
                let hidden = (mode == VisibleCharacters::AfterShaping && g.cluster.end > visible)
                    || (ltr && step >= shown)
                    || (rtl && step < draws - shown);
                if !hidden {
                    first.get_or_insert(k);
                    end = k + 1;
                }
                step += 1;
            }
            flags.push(first.map_or(0..0, |f| f..end));
        }
        out.push(flags);
    }
    out
}
