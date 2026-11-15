//! Fonts, shaping, segmentation, line layout, carets and text editing on luna's glyph model.

mod atlas;
mod bmfont;
mod buffer;
mod caret;
#[cfg(not(target_arch = "wasm32"))]
mod cut;
mod dictionary;
mod fonts;
mod hyphenation;
mod line;
mod multiline;
mod raster;
pub mod rich;
mod shape;
mod strings;
mod structured;
mod unicode;
#[cfg(target_arch = "wasm32")]
mod web;

pub use atlas::{AtlasGlyph, AtlasKind, AtlasPage, DirtyRect, GlyphAtlas};
pub use bmfont::{BitmapFont, BitmapGlyph};
pub use buffer::TextBuffer;
pub use caret::{CaretRect, Carets};
#[cfg(not(target_arch = "wasm32"))]
pub use cut::{CutError, CutFont, cut};
pub use dictionary::{DictionaryPackError, load_dictionary_pack};
pub use fonts::{FontDb, FontError, FontId, FontInfo, FontMetrics, FontSettings, Spacing};
pub use hyphenation::Hyphenator;
pub use line::{
    BreakFlags, JustifyFlags, LineLayout, OverrunFlags, VisibleCharacters, visible_glyphs,
};
pub use multiline::{
    COMPLETION_KIND_CLASS, COMPLETION_KIND_CONSTANT, COMPLETION_KIND_ENUM,
    COMPLETION_KIND_FILE_PATH, COMPLETION_KIND_FUNCTION, COMPLETION_KIND_KEYWORD,
    COMPLETION_KIND_MEMBER, COMPLETION_KIND_NODE_PATH, COMPLETION_KIND_PLAIN_TEXT,
    COMPLETION_KIND_SIGNAL, COMPLETION_KIND_VARIABLE, COMPLETION_LOCATION_LOCAL,
    COMPLETION_LOCATION_OTHER, COMPLETION_LOCATION_OTHER_USER_CODE,
    COMPLETION_LOCATION_PARENT_MASK, Caret, CodeOptions, ColumnMetrics, Completion,
    CompletionOption, Delimiter, DelimiterKind, EditAction, LineCache, LineMetrics,
    MultilineBuffer, MultilineEdit, NEW_CODE_REGION, SEARCH_BACKWARDS, SEARCH_MATCH_CASE,
    SEARCH_WHOLE_WORDS, SelectionMode, ShapedMetrics, TextEvent, Wrap, row_of,
};
pub use raster::{
    GlyphImage, GlyphKey, Hinting, ImageFormat, LcdLayout, RasterMode, SubpixelPositioning,
    physical_size, rasterize, subpixel_bins, subpixel_position,
};
pub use shape::{
    Direction, Glyph, GlyphFlags, InlineAlign, Orientation, Paragraph, Run, ShapedText, TextStyle,
    VAlign,
};
pub use strings::{
    is_valid_identifier, is_valid_letter, strip_diacritics, to_lower, to_title, to_upper,
};
pub use structured::{StructuredText, structured_text};
pub use unicode::{character_breaks, word_breaks};
#[cfg(target_arch = "wasm32")]
pub use web::query_local_font;
