//! Lines of a shaped paragraph: substrings, line breaking, justification, tab stops, overrun.

use std::ops::Range;
use std::sync::Arc;

use crate::fonts::FontDb;
use crate::shape::{Glyph, GlyphFlags, ShapedText, arrange, finish, single_advance};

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
                show_hyphen(db, &self.data.spans, g);
            }
        }
        let mut glyphs = if chars.is_empty() {
            Vec::new()
        } else {
            arrange(&self.data, groups, chars.clone())
        };
        if let Some(first) = glyphs.first_mut()
            && first.offset[0] < 0.0
        {
            first.advance -= first.offset[0];
            first.offset[0] = 0.0;
        }
        finish(glyphs, Arc::clone(&self.data), chars)
    }
}

/// Gives a soft hyphen glyph the hyphen of its font, or of the first face of its span that has one.
fn show_hyphen(db: &FontDb, spans: &[crate::shape::Span], g: &mut Glyph) {
    let Some(mut font) = g.font else { return };
    let mut id = db.glyph_index(font, SOFT_HYPHEN);
    if id == 0
        && let Some(crate::shape::SpanKind::Text(style)) =
            spans.get(g.span as usize).map(|s| &s.kind)
        && let Some(f) = db
            .stack(style.font)
            .into_iter()
            .find(|&f| db.glyph_index(f, SOFT_HYPHEN) != 0)
    {
        font = f;
        id = db.glyph_index(f, SOFT_HYPHEN);
    }
    g.font = Some(font);
    g.id = id;
    g.advance = single_advance(db, font, id, g.size);
}

impl ShapedText {
    /// Glyphs in logical order: by cluster start, a cluster's first glyph before its virtual
    /// glyphs.
    fn logical(&self) -> Vec<Glyph> {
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
                            let hyphen = gl[i].font.map_or(0.0, |f| {
                                let id = db.glyph_index(f, SOFT_HYPHEN);
                                single_advance(db, f, id, gl[i].size)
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
            return vec![range.start..range.start];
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
        lines.chunks(2).map(|p| p[0]..p[1]).collect()
    }
}
