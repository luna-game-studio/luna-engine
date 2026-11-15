//! Cutting a font to the characters a package ships, so a Chinese face of megabytes packs as
//! the hundred kilobytes its text needs. The cut font is a TrueType file of one face that
//! shapes the kept characters as the whole font does.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;

use skrifa::raw::collections::IntSet;
use skrifa::raw::types::{NameId, Tag};
use skrifa::raw::{FontRef, TableProvider};
use skrifa::{GlyphId, MetadataProvider};

/// A font cut by [`cut`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CutFont {
    /// The cut face as an uncompressed font file.
    pub data: Vec<u8>,
    /// The characters asked for that the font has no glyph for, each once, in code point
    /// order; control characters are never among them.
    pub lacking: String,
}

/// Why a font could not be cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CutError {
    /// The font's outlines are CFF or CFF2.
    Cff,
    /// The bytes are no font, hold no such face, or a table of it could not be cut.
    Malformed(String),
}

impl fmt::Display for CutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cff => f.write_str(
                "CFF outlines cannot be cut yet; use a TrueType build of the font or keep it \
                 whole (full = true)",
            ),
            Self::Malformed(why) => write!(f, "malformed font: {why}"),
        }
    }
}

impl std::error::Error for CutError {}

/// Cuts face `face` of the font file `bytes` (TTF, TTC, WOFF or WOFF2 with TrueType outlines)
/// to the characters of `chars`: their glyphs and the glyphs layout reaches from them, the
/// layout features a shaper applies by default, the variation axes and the English names.
/// Bitmap strikes, SVG glyphs and the legacy `kern` table are dropped.
pub fn cut(bytes: &[u8], face: u32, chars: &str) -> Result<CutFont, CutError> {
    let malformed = |e: &dyn fmt::Display| CutError::Malformed(e.to_string());
    let sfnt = match bytes.get(..4) {
        Some(b"wOF2") => Cow::Owned(wuff::decompress_woff2(bytes).map_err(|e| malformed(&e))?),
        Some(b"wOFF") => Cow::Owned(wuff::decompress_woff1(bytes).map_err(|e| malformed(&e))?),
        _ => Cow::Borrowed(bytes),
    };
    let font = FontRef::from_index(&sfnt, face).map_err(|e| malformed(&e))?;
    if font.cff().is_ok() || font.cff2().is_ok() {
        return Err(CutError::Cff);
    }
    let charmap = font.charmap();
    let wanted: BTreeSet<char> = chars.chars().collect();
    let lacking = wanted
        .iter()
        .filter(|c| !c.is_control() && charmap.map(**c).is_none())
        .collect();
    let unicodes: IntSet<u32> = wanted.iter().map(|&c| c as u32).collect();
    let tags = |list: &[Tag]| list.iter().copied().collect::<IntSet<Tag>>();
    let mut every_script = IntSet::<Tag>::empty();
    every_script.invert();
    let mut names = IntSet::<NameId>::empty();
    names.insert_range(NameId::new(0)..=NameId::new(6));
    let mut english = IntSet::<u16>::empty();
    english.insert(0x0409);
    let plan = skera::Plan::new(
        &IntSet::<GlyphId>::empty(),
        &unicodes,
        &font,
        skera::SubsetFlags::SUBSET_FLAGS_DEFAULT,
        &tags(skera::DEFAULT_DROP_TABLES),
        &every_script,
        &tags(skera::DEFAULT_LAYOUT_FEATURES),
        &names,
        &english,
    );
    let mut data = skera::subset_font(&font, &plan).map_err(|e| malformed(&e))?;
    point_at_no_shared_tuples(&mut data);
    Ok(CutFont { data, lacking })
}

/// A `gvar` table without shared tuples is written with no offset to them, and the reader
/// luna-text links refuses such a table whole, so the cut font would no longer vary: the offset
/// is pointed at the glyphs' data, where a list of no tuples reads as one.
// shortcut: the file's checksums are left as written, since nothing that reads a pack checks
// them; sum them again if a cut font is ever handed to another reader.
fn point_at_no_shared_tuples(data: &mut [u8]) {
    let gvar = FontRef::new(data).ok().and_then(|font| {
        let records = font.table_directory().table_records();
        let record = records.iter().find(|r| r.tag() == Tag::new(b"gvar"))?;
        Some(record.offset() as usize)
    });
    let Some(header) = gvar.and_then(|at| data.get_mut(at..at + 20)) else {
        return;
    };
    // Bytes 6..8 count the shared tuples, 8..12 are their offset, 16..20 the glyph data's.
    if header[6..12] == [0; 6] {
        header.copy_within(16..20, 8);
    }
}
