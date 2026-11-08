//! Fonts, shaping and luna's glyph model.

mod atlas;
mod bmfont;
mod fonts;
mod raster;
mod shape;
mod strings;

pub use atlas::{AtlasGlyph, AtlasKind, AtlasPage, DirtyRect, GlyphAtlas};
pub use bmfont::{BitmapFont, BitmapGlyph};
pub use fonts::{FontDb, FontError, FontId, FontInfo, FontMetrics, FontSettings, Spacing};
pub use raster::{
    GlyphImage, GlyphKey, Hinting, ImageFormat, LcdLayout, RasterMode, physical_size, rasterize,
    subpixel_bins, subpixel_position,
};
pub use shape::{Glyph, GlyphFlags, Paragraph, Run, ShapedText, TextStyle};
pub use strings::{is_valid_identifier, is_valid_letter, strip_diacritics};
