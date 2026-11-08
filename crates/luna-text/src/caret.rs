//! Carets, selection, hit testing and cursor movement on a shaped line, as Godot's text server.

use std::ops::Range;

use crate::shape::{Direction, Glyph, GlyphFlags, ShapedText};

/// A caret: a vertical bar at `x` from `y` (relative to the baseline, y down).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CaretRect {
    pub x: f32,
    pub y: f32,
    pub height: f32,
    /// Width of one character of the grapheme it touches, negative when that grapheme is to
    /// the left (for drawing a direction mark).
    pub width: f32,
    /// The grapheme it touches is right-to-left.
    pub rtl: bool,
}

/// The carets of a position: after the previous grapheme and before the next. They differ
/// where the direction changes (split caret).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Carets {
    /// After the grapheme that ends at the position.
    pub leading: Option<CaretRect>,
    /// Before the grapheme that starts at the position.
    pub trailing: Option<CaretRect>,
}

/// Width of the cluster whose first glyph is `glyphs[i]`.
fn cluster_width(glyphs: &[Glyph], i: usize) -> f32 {
    let count = glyphs[i].count as usize;
    glyphs[i..(i + count).min(glyphs.len())]
        .iter()
        .map(Glyph::width)
        .sum()
}

/// Pushes `start..end`, merging with the last range when they touch.
fn push_range(ranges: &mut Vec<Range<f32>>, start: f32, end: f32) {
    match ranges.last_mut() {
        Some(last) if (last.end - start).abs() < 1e-5 => last.end = end,
        _ => ranges.push(start..end),
    }
}

impl ShapedText {
    /// Left edge of every glyph, in visual order.
    fn offsets(&self) -> impl Iterator<Item = (usize, f32, &Glyph)> {
        let mut off = 0.0;
        self.glyphs.iter().enumerate().map(move |(i, g)| {
            let x = off;
            off += g.width();
            (i, x, g)
        })
    }

    /// The carets at character `pos`.
    pub fn carets(&self, pos: u32) -> Carets {
        let height = (self.ascent + self.descent) / 2.0;
        let mut carets = Carets::default();
        for (i, off, g) in self.offsets() {
            if g.count == 0 || g.flags.contains(GlyphFlags::VIRTUAL) {
                continue;
            }
            let advance = cluster_width(&self.glyphs, i);
            let char_adv = advance / g.cluster.len().max(1) as f32;
            let rtl = g.flags.contains(GlyphFlags::RTL);
            if pos == g.cluster.start {
                carets.trailing = Some(CaretRect {
                    x: if rtl { off + advance } else { off },
                    y: -self.ascent,
                    height: if pos == self.chars.start {
                        height * 2.0
                    } else {
                        height
                    },
                    width: if rtl { -char_adv } else { char_adv },
                    rtl,
                });
            }
            if pos == g.cluster.end {
                let end = pos == self.chars.end;
                carets.leading = Some(CaretRect {
                    x: if rtl { off } else { off + advance },
                    y: if end {
                        -self.ascent
                    } else {
                        -self.ascent + height
                    },
                    height: if end { height * 2.0 } else { height },
                    width: if rtl { char_adv } else { -char_adv },
                    rtl,
                });
            }
            if pos > g.cluster.start && pos < g.cluster.end {
                let x = if rtl {
                    off + char_adv * (g.cluster.end - pos) as f32
                } else {
                    off + char_adv * (pos - g.cluster.start) as f32
                };
                let caret = CaretRect {
                    x,
                    y: -self.ascent,
                    height: height * 2.0,
                    width: if rtl { -char_adv } else { char_adv },
                    rtl,
                };
                carets.leading = Some(caret);
                carets.trailing = Some(caret);
            }
        }
        carets
    }

    /// Direction of most graphemes of `start..end` (either order); `Auto` on a tie.
    pub fn dominant_direction(&self, start: u32, end: u32) -> Direction {
        let (start, end) = (start.min(end), start.max(end));
        if start == end {
            return Direction::Auto;
        }
        let (mut rtl, mut ltr) = (0, 0);
        for g in &self.glyphs {
            if g.count > 0 && g.cluster.end > start && g.cluster.start < end {
                if g.flags.contains(GlyphFlags::RTL) {
                    rtl += 1;
                } else {
                    ltr += 1;
                }
            }
        }
        match ltr.cmp(&rtl) {
            std::cmp::Ordering::Equal => Direction::Auto,
            std::cmp::Ordering::Greater => Direction::Ltr,
            std::cmp::Ordering::Less => Direction::Rtl,
        }
    }

    /// Horizontal ranges covering characters `start..end` (either order), left to right.
    pub fn selection(&self, start: u32, end: u32) -> Vec<Range<f32>> {
        let (start, end) = (start.min(end), start.max(end));
        let mut ranges = Vec::new();
        if start == end {
            return ranges;
        }
        let mut off = 0.0;
        for (i, g) in self.glyphs.iter().enumerate() {
            for _ in 0..g.repeat {
                let drawn = g.id != 0 || g.flags.contains(GlyphFlags::SPACE);
                let c = &g.cluster;
                if g.count > 0 && drawn && c.start < end && c.end > start {
                    let count = g.count as usize;
                    let advance: f32 = self.glyphs[i..(i + count).min(self.glyphs.len())]
                        .iter()
                        .map(|g| g.advance)
                        .sum();
                    let char_adv = advance / c.len().max(1) as f32;
                    let rtl = g.flags.contains(GlyphFlags::RTL);
                    let at = |n: u32| char_adv * n as f32;
                    let (a, b) = match (c.start >= start, c.end <= end) {
                        (true, true) => (off, off + advance),
                        (true, false) if rtl => (off + at(c.end - end), off + advance),
                        (true, false) => (off, off + at(end - c.start)),
                        (false, true) if rtl => (off, off + at(c.end - start)),
                        (false, true) => (off + at(start - c.start), off + advance),
                        (false, false) if rtl => (off + at(c.end - end), off + at(c.end - start)),
                        (false, false) => (off + at(start - c.start), off + at(end - c.start)),
                    };
                    push_range(&mut ranges, a, b);
                }
                off += g.advance;
            }
        }
        ranges
    }

    /// Index of the glyph drawn at `x`, if any.
    pub fn hit_test_grapheme(&self, x: f32) -> Option<usize> {
        let mut off = 0.0;
        for (i, g) in self.glyphs.iter().enumerate() {
            for _ in 0..g.repeat {
                if x >= off && x < off + g.advance {
                    return Some(i);
                }
                off += g.advance;
            }
        }
        None
    }

    /// The caret position (character) nearest to `x`.
    pub fn hit_test_position(&self, x: f32) -> Option<u32> {
        let rtl = |g: &Glyph| g.flags.contains(GlyphFlags::RTL);
        let (Some(first), Some(last)) = (self.glyphs.first(), self.glyphs.last()) else {
            return Some(self.chars.start);
        };
        if x.floor() <= 0.0 {
            return Some(if rtl(first) {
                first.cluster.end
            } else {
                first.cluster.start
            });
        }
        if x.ceil() >= self.width {
            return Some(if rtl(last) {
                last.cluster.start
            } else {
                last.cluster.end
            });
        }
        for (i, off, g) in self.offsets() {
            if g.count == 0 {
                continue;
            }
            let advance = cluster_width(&self.glyphs, i);
            let inside = x >= off && x < off + advance;
            let (before, after) = if rtl(g) {
                (g.cluster.end, g.cluster.start)
            } else {
                (g.cluster.start, g.cluster.end)
            };
            if inside && g.flags.contains(GlyphFlags::VIRTUAL) {
                return Some(before);
            }
            // A ligature: between its characters.
            let cnt = g.cluster.len() as u32;
            if inside && cnt > 1 {
                let char_adv = advance / cnt as f32;
                let mut sub = off;
                for j in 0..cnt {
                    if x >= sub && x < sub + char_adv / 2.0 {
                        return Some(if rtl(g) {
                            g.cluster.end - j
                        } else {
                            g.cluster.start + j
                        });
                    }
                    if x >= sub + char_adv / 2.0 && x < sub + char_adv {
                        return Some(if rtl(g) {
                            g.cluster.start + (cnt - 1) - j
                        } else {
                            g.cluster.end - (cnt - 1) + j
                        });
                    }
                    sub += char_adv;
                }
            }
            if x >= off && x < off + advance / 2.0 {
                return Some(before);
            }
            if x >= off + advance / 2.0 && x < off + advance {
                return Some(after);
            }
        }
        None
    }

    /// Horizontal extent of the grapheme containing character `pos`.
    pub fn grapheme_bounds(&self, pos: u32) -> Option<Range<f32>> {
        for (i, off, g) in self.offsets() {
            let drawn = g.id != 0 || g.flags.contains(GlyphFlags::SPACE);
            if g.count > 0 && drawn && g.cluster.start <= pos && g.cluster.end >= pos {
                let count = g.count as usize;
                let advance: f32 = self.glyphs[i..(i + count).min(self.glyphs.len())]
                    .iter()
                    .map(|g| g.advance)
                    .sum();
                return Some(off..off + advance);
            }
        }
        None
    }

    /// End of the cluster containing `pos`, or `pos`.
    pub fn next_grapheme_pos(&self, pos: u32) -> u32 {
        (self.glyphs.iter())
            .find(|g| g.cluster.contains(&pos))
            .map_or(pos, |g| g.cluster.end)
    }

    /// Start of the cluster that `pos` is inside or ends, or `pos`.
    pub fn prev_grapheme_pos(&self, pos: u32) -> u32 {
        (self.glyphs.iter())
            .find(|g| pos > g.cluster.start && pos <= g.cluster.end)
            .map_or(pos, |g| g.cluster.start)
    }

    /// The grapheme boundary before `pos`.
    pub fn prev_character_pos(&self, pos: u32) -> u32 {
        let mut prev = self.chars.start;
        for e in self.character_breaks() {
            if e >= pos {
                return prev;
            }
            prev = e;
        }
        prev
    }

    /// The grapheme boundary after `pos`.
    pub fn next_character_pos(&self, pos: u32) -> u32 {
        let mut prev = self.chars.start;
        for e in self.character_breaks() {
            if e > pos {
                return e;
            }
            prev = e;
        }
        prev
    }

    /// The grapheme boundary nearest `pos` (the earlier on a tie).
    pub fn closest_character_pos(&self, pos: u32) -> u32 {
        let mut prev = self.chars.start;
        for e in self.character_breaks() {
            if e == pos {
                return e;
            }
            if e > pos {
                return if e - pos < pos - prev { e } else { prev };
            }
            prev = e;
        }
        prev
    }

    /// Words: character ranges between graphemes with any of `separators` and none of `skip`
    /// (e.g. spaces and punctuation).
    pub fn word_breaks(&self, separators: GlyphFlags, skip: GlyphFlags) -> Vec<Range<u32>> {
        let gl = self.logical();
        let mut words = Vec::new();
        let mut word_start = self.chars.start;
        for (i, g) in gl.iter().enumerate() {
            if g.count > 0 && g.flags.any(separators) && !g.flags.any(skip) {
                let next = if i == 0 {
                    g.cluster.start
                } else {
                    gl[i - 1].cluster.end
                };
                if word_start < next {
                    words.push(word_start..next);
                }
                word_start = g.cluster.end;
            }
        }
        if !gl.is_empty() && word_start != self.chars.end {
            words.push(word_start..self.chars.end);
        }
        words
    }
}
