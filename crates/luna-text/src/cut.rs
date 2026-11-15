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
    /// order; those a font need not have (controls, joiners, isolates, variation selectors) are
    /// never among them.
    pub lacking: String,
}

/// Why a font could not be cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CutError {
    /// The font's outlines are CFF or CFF2.
    Cff,
    /// The cut font would not draw as the whole one: why.
    Lossy(String),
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
            Self::Lossy(why) => write!(f, "{why}; keep the font whole (full = true)"),
            Self::Malformed(why) => write!(f, "malformed font: {why}"),
        }
    }
}

impl std::error::Error for CutError {}

/// Cuts face `face` of the font file `bytes` (TTF, TTC, WOFF or WOFF2 with TrueType outlines)
/// to the characters of `chars`: their glyphs and the glyphs layout reaches from them, the
/// layout features a shaper applies by default, the variation axes and the English names.
/// Colour bitmap strikes (`CBDT`, `sbix`) and colour layers stay; gray bitmap strikes (`EBDT`)
/// and a `kern` table beside `GPOS` are dropped. A font that would stop drawing as it does is
/// refused: one that kerns or substitutes through `kern`, `kerx`, `morx` or `mort` alone, one
/// with glyphs in an `SVG ` table, and one whose variation data the cut cannot address.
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
    let has = |table: &str| font.data_for_tag(Tag::new(table.as_bytes().try_into().unwrap()));
    let has = |table: &str| has(table).is_some();
    let layout = [
        ("kern", "GPOS", "kerning is"),
        ("kerx", "GPOS", "kerning is"),
        ("morx", "GSUB", "glyph substitutions are"),
        ("mort", "GSUB", "glyph substitutions are"),
    ];
    if let Some((table, _, what)) = layout.iter().find(|l| has(l.0) && !has(l.1)) {
        let why = format!("its {what} in a `{table}` table, which cutting drops");
        return Err(CutError::Lossy(why));
    }
    if has("SVG ") {
        let why = "it has glyphs in an `SVG ` table, which cutting drops";
        return Err(CutError::Lossy(why.into()));
    }
    let charmap = font.charmap();
    let wanted: BTreeSet<char> = chars.chars().collect();
    let lacking = wanted
        .iter()
        .filter(|c| !crate::shape::ignorable(**c) && charmap.map(**c).is_none())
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
    let gvar = FontRef::new(&data).ok().and_then(|font| {
        let records = font.table_directory().table_records();
        let record = records.iter().find(|r| r.tag() == Tag::new(b"gvar"))?;
        let at = record.offset() as usize;
        Some(at..at + record.length() as usize)
    });
    if let Some(gvar) = gvar.and_then(|range| data.get_mut(range)) {
        if short_offsets_wrap(gvar) {
            let why = "its variations are larger than the two-byte offsets the cut is written \
                       with reach, so glyphs would vary as other glyphs do";
            return Err(CutError::Lossy(why.into()));
        }
        point_at_no_shared_tuples(gvar);
    }
    Ok(CutFont { data, lacking })
}

/// Whether a `gvar` table holds more variation data than its offsets reach. The cutter chooses
/// two-byte offsets, which reach 0x1FFFE bytes, from an estimate that can come out below what
/// it then writes; the offsets past that wrap, and those glyphs vary by other glyphs' data.
fn short_offsets_wrap(gvar: &[u8]) -> bool {
    let Some(header) = gvar.get(..20) else {
        return false;
    };
    // Bit 0 of the flags at 14..16 says four-byte offsets; 16..20 is where the data starts.
    let data = u32::from_be_bytes([header[16], header[17], header[18], header[19]]) as usize;
    header[15] & 1 == 0 && gvar.len().saturating_sub(data) > 0x1FFFE
}

/// A `gvar` table without shared tuples is written with no offset to them, and the reader
/// luna-text links refuses such a table whole, so the cut font would no longer vary: the offset
/// is pointed at the glyphs' data, where a list of no tuples reads as one.
// shortcut: the file's checksums are left as written, since nothing that reads a pack checks
// them; sum them again if a cut font is ever handed to another reader.
fn point_at_no_shared_tuples(gvar: &mut [u8]) {
    // Bytes 6..8 count the shared tuples, 8..12 are their offset, 16..20 the glyph data's.
    if gvar.len() >= 20 && gvar[6..12] == [0; 6] {
        gvar.copy_within(16..20, 8);
    }
}

#[cfg(test)]
mod tests {
    use super::short_offsets_wrap;

    #[test]
    fn variation_data_past_what_two_byte_offsets_reach_is_found() {
        // One axis, no shared tuples, one glyph, the data starting after the 24-byte header.
        let header = |flags: u8| {
            let mut gvar = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 24, 0, 1, 0, flags];
            gvar.extend([0, 0, 0, 24, 0, 0, 0, 0]);
            gvar
        };
        let with = |flags: u8, data: usize| {
            let mut gvar = header(flags);
            gvar.resize(24 + data, 0);
            gvar
        };
        assert!(
            !short_offsets_wrap(&with(0, 0x1fffe)),
            "the last byte reached"
        );
        assert!(short_offsets_wrap(&with(0, 0x20000)));
        assert!(!short_offsets_wrap(&with(1, 0x20000)), "four-byte offsets");
        assert!(!short_offsets_wrap(&header(0)[..12]), "no whole header");
    }
}
