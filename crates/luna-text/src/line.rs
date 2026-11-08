//! Lines of a shaped paragraph: substrings, line breaking, justification, tab stops, overrun.

use std::ops::Range;
use std::sync::Arc;

use crate::fonts::FontDb;
use crate::shape::{Glyph, GlyphFlags, ShapedText, arrange, finish, single_advance};

const SOFT_HYPHEN: char = '\u{ad}';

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
