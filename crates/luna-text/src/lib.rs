//! Fonts, shaping and luna's glyph model.

mod bmfont;
mod caret;
mod fonts;
mod line;
mod shape;
mod unicode;

pub use bmfont::{BitmapFont, BitmapGlyph};
pub use caret::{CaretRect, Carets};
pub use fonts::{FontDb, FontError, FontId, FontInfo, FontMetrics, FontSettings, Spacing};
pub use line::{
    BreakFlags, JustifyFlags, LineLayout, OverrunFlags, VisibleCharacters, visible_glyphs,
};
pub use shape::{
    Direction, Glyph, GlyphFlags, InlineAlign, Paragraph, Run, ShapedText, TextStyle, VAlign,
};
pub use unicode::{
    character_breaks, is_valid_identifier, is_valid_letter, strip_diacritics, word_breaks,
};
