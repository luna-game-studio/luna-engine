//! The font database: faces, their metadata, metrics and settings.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, OnceLock};

use fontique::Blob;

use crate::bmfont::{self, BitmapFont};
use crate::raster::{Hinting, SubpixelPositioning};
use skrifa::raw::{FileRef, FontRef, TableProvider};
use skrifa::{MetadataProvider, string::StringId};

/// A face in a [`FontDb`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontId(pub(crate) u32);

/// Why a font could not be loaded or configured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontError {
    /// The bytes are not a font in a supported format.
    Malformed(String),
    /// The fallback list would make a font its own fallback.
    CyclicFallback,
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(why) => write!(f, "malformed font: {why}"),
            Self::CyclicFallback => f.write_str("cyclic font fallback"),
        }
    }
}

impl std::error::Error for FontError {}

/// Naming and style read from a font file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontInfo {
    /// Family name (name ID 1, English when present).
    pub family: String,
    /// Style name (name ID 2).
    pub style: String,
    /// Weight, 100–900.
    pub weight: u16,
    /// Stretch in percent, 100 is normal width.
    pub stretch: u16,
    /// Italic or oblique.
    pub italic: bool,
    /// Every name-table string: BCP-47 language → key (`family_name`, `license`, …) → value.
    pub names: BTreeMap<String, BTreeMap<String, String>>,
}

/// Vertical metrics in pixels at a size, y down.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub height: f32,
    /// Distance from the baseline down to the underline centre.
    pub underline_position: f32,
    pub underline_thickness: f32,
}

/// Per-face settings, as Godot's font variation resource.
#[derive(Clone, Debug, PartialEq)]
pub struct FontSettings {
    /// Variation axis coordinates in user units, e.g. `(*b"wght", 700.0)`.
    pub variations: Vec<([u8; 4], f32)>,
    /// OpenType features applied before a span's own features, e.g. `(*b"zero", 1)`.
    pub features: Vec<([u8; 4], u16)>,
    /// Synthetic bold strength; widens every glyph advance by `embolden × size / 64`.
    pub embolden: f32,
    /// 2×2 matrix `[xx, xy, yx, yy]` applied to glyph outlines when rasterized.
    pub transform: [f32; 4],
    pub spacing: Spacing,
    /// Baseline shift as a fraction of ascent + descent, positive moves glyphs down.
    pub baseline_offset: f32,
    /// CPAL palette of colour glyphs; the first when the font has no such palette.
    pub palette: u16,
    /// Colours replacing palette entries: (entry, sRGB RGBA).
    pub palette_colors: Vec<(u16, [u8; 4])>,
    /// Draw EBDT gray and mono bitmap strikes at their exact sizes instead of outlines (off by
    /// default, as Godot's `disable_embedded_bitmaps`); colour bitmaps are always drawn.
    pub embedded_bitmaps: bool,
    /// Grid fitting of rasterized outlines.
    pub hinting: Hinting,
    /// Fractional advances when shaping and subpixel raster bins.
    pub subpixel_positioning: SubpixelPositioning,
    /// Hint with the automatic hinter even when the font has its own instructions.
    pub force_autohinter: bool,
    /// Size in pixels at which MSDF glyphs are generated.
    pub msdf_size: u32,
    /// Distance range in pixels encoded by MSDF glyphs.
    pub msdf_pixel_range: u32,
}

impl Default for FontSettings {
    fn default() -> Self {
        Self {
            variations: Vec::new(),
            features: Vec::new(),
            embolden: 0.0,
            transform: [1.0, 0.0, 0.0, 1.0],
            spacing: Spacing::default(),
            baseline_offset: 0.0,
            palette: 0,
            palette_colors: Vec::new(),
            embedded_bitmaps: false,
            hinting: Hinting::Light,
            force_autohinter: false,
            subpixel_positioning: SubpixelPositioning::Auto,
            msdf_size: 48,
            msdf_pixel_range: 16,
        }
    }
}

/// Extra spacing in pixels.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Spacing {
    /// Added to every glyph advance except the last of a paragraph.
    pub glyph: f32,
    /// Added instead of `glyph` to whitespace advances when non-zero.
    pub space: f32,
    /// Added to the ascent.
    pub top: f32,
    /// Added to the descent.
    pub bottom: f32,
}

#[derive(Clone)]
pub(crate) enum Source {
    Sfnt { blob: Blob<u8>, index: u32 },
    Bitmap(Arc<BitmapFont>),
}

pub(crate) struct Face {
    pub(crate) source: Source,
    pub(crate) info: FontInfo,
    pub(crate) settings: FontSettings,
    fallbacks: Vec<FontId>,
    revision: u64,
    /// Character → glyph pairs sorted by character, read from the cmap on first use.
    charmap: OnceLock<Vec<(u32, u32)>>,
}

impl Face {
    fn new(source: Source, info: FontInfo) -> Self {
        Self {
            source,
            info,
            settings: FontSettings::default(),
            fallbacks: Vec::new(),
            revision: 0,
            charmap: OnceLock::new(),
        }
    }
}

/// Loaded faces. `luna-ui` keeps it behind a lock; reads are `&self`.
#[derive(Default)]
pub struct FontDb {
    faces: Vec<Face>,
    /// Faces tried, per ISO 15924 script, for graphemes no face of a stack has.
    script_fallbacks: BTreeMap<[u8; 4], Vec<FontId>>,
    /// Faces tried for graphemes no face of a stack has, before the script fallbacks.
    language_fallbacks: Vec<FontId>,
    fallback_revision: u64,
    #[cfg(feature = "system-fonts")]
    system: Option<(fontique::Collection, fontique::SourceCache)>,
}

impl FontDb {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the faces tried, in order, for graphemes of `script` (ISO 15924, e.g. `*b"Thai"`)
    /// that no face of a span's stack has: fallback packs, system fonts. Every paragraph
    /// reshapes.
    pub fn set_script_fallbacks(&mut self, script: [u8; 4], fonts: &[FontId]) {
        self.script_fallbacks.insert(script, fonts.to_vec());
        self.fallback_revision += 1;
    }

    pub fn script_fallbacks(&self, script: [u8; 4]) -> &[FontId] {
        self.script_fallbacks
            .get(&script)
            .map_or(&[], Vec::as_slice)
    }

    /// Sets the faces tried, in order, for graphemes no face of a span's stack has, before
    /// the fallbacks of their script: the fonts of the active language, then of the others a
    /// game lists. Every paragraph reshapes.
    pub fn set_language_fallbacks(&mut self, fonts: &[FontId]) {
        self.language_fallbacks = fonts.to_vec();
        self.fallback_revision += 1;
    }

    pub fn language_fallbacks(&self) -> &[FontId] {
        &self.language_fallbacks
    }

    /// Counts changes to the language and script fallbacks.
    pub(crate) fn fallback_revision(&self) -> u64 {
        self.fallback_revision
    }

    /// The system font collection, opened on first use.
    #[cfg(feature = "system-fonts")]
    fn system(&mut self) -> &mut (fontique::Collection, fontique::SourceCache) {
        self.system.get_or_insert_with(|| {
            let options = fontique::CollectionOptions {
                shared: false,
                system_fonts: true,
            };
            (
                fontique::Collection::new(options),
                fontique::SourceCache::default(),
            )
        })
    }

    /// Loads the file of an installed face and returns that face.
    #[cfg(feature = "system-fonts")]
    fn load_installed(&mut self, font: &fontique::FontInfo) -> Option<FontId> {
        let blob = font.load(Some(&mut self.system().1))?;
        let ids = self.load(blob.as_ref().to_vec()).ok()?;
        ids.get(font.index() as usize).copied()
    }

    /// Loads the system's fallback font for `script` (and BCP-47 `language`) and appends it to
    /// the script's fallbacks.
    #[cfg(feature = "system-fonts")]
    pub fn add_system_fallback(
        &mut self,
        script: [u8; 4],
        language: Option<&str>,
    ) -> Option<FontId> {
        let language = language.and_then(|l| fontique::Language::parse(l).ok());
        let key =
            fontique::FallbackKey::new(fontique::Script::from_bytes(script), language.as_ref());
        let collection = &mut self.system().0;
        let family = collection.fallback_families(key).next()?;
        let font = collection.family(family)?.default_font()?.clone();
        let id = self.load_installed(&font)?;
        let mut fonts = self.script_fallbacks(script).to_vec();
        fonts.push(id);
        self.set_script_fallbacks(script, &fonts);
        Some(id)
    }

    /// Loads the installed face that best matches, as Godot's system font: the first of `names`
    /// (family names, or CSS generic families such as `sans-serif`) that is installed, and its
    /// face scored by family name, `weight` (100–900), `stretch` (percent) and `italic`. A
    /// variable face that does not match exactly gets the requested weight, width and italic
    /// axes. `None` when no name is installed (the owner falls back to its bundled fonts).
    #[cfg(feature = "system-fonts")]
    pub fn load_system_font(
        &mut self,
        names: &[&str],
        weight: u16,
        stretch: u16,
        italic: bool,
    ) -> Option<FontId> {
        for name in names {
            let collection = &mut self.system().0;
            let family = match fontique::GenericFamily::parse(name) {
                Some(generic) => {
                    let id = collection.generic_families(generic).next();
                    id.and_then(|id| collection.family(id))
                }
                None => collection.family_by_name(name),
            };
            let Some(family) = family else { continue };
            let score = |f: &fontique::FontInfo| {
                let style = FontStyle {
                    weight: f.weight().value() as u16,
                    stretch: (f.width().ratio() * 100.0).round() as u16,
                    italic: f.style() != fontique::FontStyle::Normal,
                };
                let wanted = FontStyle {
                    weight,
                    stretch,
                    italic,
                };
                style_score(family.name().eq_ignore_ascii_case(name), style, wanted)
            };
            // The first face with the best score.
            let Some((best, font)) = (family.fonts().iter()).map(|f| (score(f), f)).fold(
                None,
                |acc: Option<(i32, &fontique::FontInfo)>, (s, f)| match acc {
                    Some((b, _)) if b >= s => acc,
                    _ => Some((s, f)),
                },
            ) else {
                continue;
            };
            let font = font.clone();
            let Some(id) = self.load_installed(&font) else {
                continue;
            };
            if best != 150 {
                let mut settings = self.settings(id).clone();
                if font.has_weight_axis() {
                    settings.variations.push((*b"wght", weight as f32));
                }
                if font.has_width_axis() {
                    settings.variations.push((*b"wdth", stretch as f32));
                }
                if italic && font.has_italic_axis() {
                    settings.variations.push((*b"ital", 1.0));
                }
                self.set_settings(id, settings);
            }
            return Some(id);
        }
        None
    }

    /// Loads every face in `bytes` (TTF, OTF, TTC/OTC, WOFF, WOFF2, BMFont text or binary).
    pub fn load(&mut self, bytes: Vec<u8>) -> Result<Vec<FontId>, FontError> {
        if bmfont::is_bmfont(&bytes) {
            let font = bmfont::parse(&bytes)?;
            let info = FontInfo {
                family: font.face.clone(),
                weight: if font.bold { 700 } else { 400 },
                stretch: 100,
                italic: font.italic,
                ..Default::default()
            };
            return Ok(vec![
                self.push(Face::new(Source::Bitmap(Arc::new(font)), info)),
            ]);
        }
        let sfnt = match bytes.get(..4) {
            Some(b"wOF2") => wuff::decompress_woff2(&bytes).map_err(woff_error)?,
            Some(b"wOFF") => wuff::decompress_woff1(&bytes).map_err(woff_error)?,
            _ => bytes,
        };
        let blob = Blob::new(Arc::new(sfnt));
        let mut faces = Vec::new();
        let file = FileRef::new(blob.as_ref()).map_err(read_error)?;
        for (index, font) in file.fonts().enumerate() {
            let font = font.map_err(read_error)?;
            let info = read_info(&font);
            let source = Source::Sfnt {
                blob: blob.clone(),
                index: index as u32,
            };
            faces.push(Face::new(source, info));
        }
        Ok(faces.into_iter().map(|f| self.push(f)).collect())
    }

    fn push(&mut self, face: Face) -> FontId {
        self.faces.push(face);
        FontId(self.faces.len() as u32 - 1)
    }

    /// Drops face `id`'s font data: it keeps its id (no other face gets it), names, settings
    /// and fallbacks, and has no glyphs and no metrics. Text shaped with it is shaped again.
    pub fn unload(&mut self, id: FontId) {
        let face = &mut self.faces[id.0 as usize];
        let blob = Blob::new(Arc::new(Vec::<u8>::new()));
        face.source = Source::Sfnt { blob, index: 0 };
        face.charmap = OnceLock::new();
        face.revision += 1;
    }

    /// Bytes of the font files the faces hold, each file once: a WOFF or WOFF2 file
    /// decompressed. Bitmap fonts' tables are not counted.
    pub fn data_bytes(&self) -> usize {
        let mut seen = std::collections::BTreeSet::new();
        let files = self.faces.iter().filter_map(|f| match &f.source {
            Source::Sfnt { blob, .. } if seen.insert(blob.id()) => Some(blob.len()),
            _ => None,
        });
        files.sum()
    }

    /// A new face sharing `base`'s data, starting with a copy of its settings and no fallbacks.
    pub fn derive(&mut self, base: FontId) -> FontId {
        let base = self.face(base);
        let mut face = Face::new(base.source.clone(), base.info.clone());
        face.settings = base.settings.clone();
        face.charmap = base.charmap.clone();
        self.push(face)
    }

    pub fn fallbacks(&self, id: FontId) -> &[FontId] {
        &self.face(id).fallbacks
    }

    /// Sets the fonts tried, in order, for characters `id` lacks.
    pub fn set_fallbacks(&mut self, id: FontId, fallbacks: &[FontId]) -> Result<(), FontError> {
        if fallbacks.iter().any(|&f| self.stack(f).contains(&id)) {
            return Err(FontError::CyclicFallback);
        }
        let face = &mut self.faces[id.0 as usize];
        face.fallbacks = fallbacks.to_vec();
        face.revision += 1;
        Ok(())
    }

    /// `id` followed by its fallbacks, depth first, each face once.
    pub fn stack(&self, id: FontId) -> Vec<FontId> {
        fn walk(db: &FontDb, id: FontId, out: &mut Vec<FontId>) {
            if !out.contains(&id) {
                out.push(id);
                for &f in &db.face(id).fallbacks {
                    walk(db, f, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, id, &mut out);
        out
    }

    /// The bitmap font behind `id`, if it is one.
    pub fn bitmap(&self, id: FontId) -> Option<&BitmapFont> {
        match &self.face(id).source {
            Source::Bitmap(b) => Some(b),
            Source::Sfnt { .. } => None,
        }
    }

    pub fn info(&self, id: FontId) -> &FontInfo {
        &self.face(id).info
    }

    pub fn settings(&self, id: FontId) -> &FontSettings {
        &self.face(id).settings
    }

    pub fn set_settings(&mut self, id: FontId, settings: FontSettings) {
        let face = &mut self.faces[id.0 as usize];
        face.settings = settings;
        face.revision += 1;
    }

    /// Counts changes to the face's settings and fallbacks; shaped text records it to go stale.
    pub fn revision(&self, id: FontId) -> u64 {
        self.face(id).revision
    }

    /// Metrics of the whole stack at `size` pixels (the largest of each), plus this font's
    /// top and bottom spacing. Faces round to whole pixels as FreeType's scaled metrics.
    pub fn metrics(&self, id: FontId, size: f32) -> FontMetrics {
        let mut m = FontMetrics::default();
        for f in self.stack(id) {
            let fm = face_metrics(self.face(f), size);
            m.ascent = m.ascent.max(fm.ascent);
            m.descent = m.descent.max(fm.descent);
            m.height = m.height.max(fm.height);
            m.underline_position = m.underline_position.max(fm.underline_position);
            m.underline_thickness = m.underline_thickness.max(fm.underline_thickness);
        }
        let spacing = self.face(id).settings.spacing;
        m.ascent += spacing.top;
        m.descent += spacing.bottom;
        m.height += spacing.top + spacing.bottom;
        m.underline_position += spacing.top;
        m
    }

    /// Metrics of one face, without fallbacks or spacing.
    pub(crate) fn face_metrics(&self, id: FontId, size: f32) -> FontMetrics {
        face_metrics(self.face(id), size)
    }

    /// Glyph for `ch` in this face alone (no fallbacks); 0 when missing.
    pub fn glyph_index(&self, id: FontId, ch: char) -> u32 {
        let face = self.face(id);
        match &face.source {
            Source::Sfnt { blob, index } => {
                let map = face.charmap.get_or_init(|| {
                    let Ok(font) = FontRef::from_index(blob.as_ref(), *index) else {
                        return Vec::new();
                    };
                    let mut map: Vec<_> = (font.charmap().mappings())
                        .map(|(c, g)| (c, g.to_u32()))
                        .collect();
                    map.sort_unstable();
                    map
                });
                map.binary_search_by_key(&(ch as u32), |&(c, _)| c)
                    .map_or(0, |i| map[i].1)
            }
            Source::Bitmap(b) => {
                if b.glyphs.contains_key(&(ch as u32)) {
                    ch as u32
                } else {
                    0
                }
            }
        }
    }

    /// Horizontal advance of glyph `glyph` at `size` pixels, at the face's variation coordinates.
    pub(crate) fn glyph_advance(&self, id: FontId, glyph: u32, size: f32) -> f32 {
        let face = self.face(id);
        match &face.source {
            Source::Sfnt { blob, index } => {
                let Ok(font) = FontRef::from_index(blob.as_ref(), *index) else {
                    return 0.0;
                };
                let coords = face.settings.variations.iter();
                let location = font
                    .axes()
                    .location(coords.map(|(tag, v)| (skrifa::Tag::new(tag), *v)));
                font.glyph_metrics(skrifa::instance::Size::new(size), &location)
                    .advance_width(skrifa::GlyphId::new(glyph))
                    .unwrap_or(0.0)
            }
            Source::Bitmap(b) => b
                .glyphs
                .get(&glyph)
                .map_or(0.0, |g| g.advance * size / b.size as f32),
        }
    }

    /// Vertical advance of glyph `glyph` at `size` pixels and the distance from its vertical
    /// origin down to its horizontal origin, as HarfBuzz: from `vmtx` and `VORG` (top side
    /// bearing plus the glyph's top), else the em and the ascent.
    pub(crate) fn vertical_metrics(&self, id: FontId, glyph: u32, size: f32) -> (f32, f32) {
        let face = self.face(id);
        let font = match &face.source {
            Source::Sfnt { blob, index } => FontRef::from_index(blob.as_ref(), *index).ok(),
            Source::Bitmap(_) => None,
        };
        let Some(font) = font else {
            let m = face_metrics(face, size);
            return (m.ascent + m.descent, m.ascent);
        };
        let upem = font.head().map_or(1000, |h| h.units_per_em()).max(1) as f32;
        let scale = size / upem;
        let gid = skrifa::GlyphId::new(glyph);
        let vmtx = font.vmtx().ok();
        let advance = (vmtx.as_ref().and_then(|v| v.advance(gid))).map_or(upem, f32::from);
        let location = (font.axes()).location(
            (face.settings.variations.iter()).map(|(tag, v)| (skrifa::Tag::new(tag), *v)),
        );
        let metrics = font.glyph_metrics(skrifa::instance::Size::unscaled(), &location);
        let origin = match (font.vorg(), &vmtx) {
            (Ok(vorg), _) => Some(vorg.vertical_origin_y(gid) as f32),
            (_, Some(vmtx)) => (vmtx.side_bearing(gid))
                .zip(metrics.bounds(gid))
                .map(|(tsb, b)| tsb as f32 + b.y_max),
            _ => None,
        };
        let origin =
            origin.unwrap_or_else(|| font.hhea().map_or(upem, |h| h.ascender().to_i16() as f32));
        (advance * scale, origin * scale)
    }

    /// Number of faces loaded.
    pub fn len(&self) -> usize {
        self.faces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    pub(crate) fn face(&self, id: FontId) -> &Face {
        &self.faces[id.0 as usize]
    }
}

/// Weight, stretch and slant of a face.
#[cfg(any(feature = "system-fonts", target_arch = "wasm32"))]
#[derive(Copy, Clone)]
pub(crate) struct FontStyle {
    pub(crate) weight: u16,
    pub(crate) stretch: u16,
    pub(crate) italic: bool,
}

/// Godot's system font score of a face against the requested style: 80 for the family name,
/// up to 20 each for weight and stretch, 30 for the slant; 150 is an exact match.
#[cfg(any(feature = "system-fonts", target_arch = "wasm32"))]
pub(crate) fn style_score(named: bool, face: FontStyle, wanted: FontStyle) -> i32 {
    let diff = |a: u16, b: u16| (a as i32 - b as i32).abs();
    (if named { 80 } else { 0 })
        + (20 - diff(face.weight, wanted.weight) / 50)
        + (20 - diff(face.stretch, wanted.stretch) / 10)
        + if face.italic == wanted.italic { 30 } else { 0 }
}

fn woff_error(e: wuff::WuffErr) -> FontError {
    FontError::Malformed(format!("{e:?}"))
}

fn read_error(e: skrifa::raw::ReadError) -> FontError {
    FontError::Malformed(e.to_string())
}

fn name_key(id: StringId) -> String {
    let key = match id.to_u16() {
        0 => "copyright",
        1 => "family_name",
        2 => "subfamily_name",
        3 => "unique_identifier",
        4 => "full_name",
        5 => "version",
        6 => "postscript_name",
        7 => "trademark",
        8 => "manufacturer",
        9 => "designer",
        10 => "description",
        11 => "vendor_url",
        12 => "designer_url",
        13 => "license",
        14 => "license_url",
        16 => "typographic_family_name",
        17 => "typographic_subfamily_name",
        18 => "full_name_macos",
        19 => "sample_text",
        20 => "cid_findfont_name",
        21 => "weight_width_slope_family_name",
        22 => "weight_width_slope_subfamily_name",
        23 => "light_background_palette",
        24 => "dark_background_palette",
        25 => "postscript_name_prefix",
        n => return format!("unknown_{n}"),
    };
    key.to_string()
}

fn read_info(font: &FontRef) -> FontInfo {
    let mut names: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    if let Ok(name) = font.name() {
        for record in name.name_record() {
            // Unicode and Windows records only, as HarfBuzz lists them.
            if !matches!(record.platform_id(), 0 | 3) {
                continue;
            }
            let s = skrifa::string::LocalizedString::new(&name, record);
            let Some(lang) = s.language() else { continue };
            let value = s.to_string();
            if !value.is_empty() {
                names
                    .entry(lang.to_string())
                    .or_default()
                    .insert(name_key(record.name_id()), value);
            }
        }
    }
    let english = |id: StringId| {
        font.localized_strings(id)
            .english_or_first()
            .map(|s| s.to_string())
            .unwrap_or_default()
    };
    let attrs = font.attributes();
    FontInfo {
        family: english(StringId::FAMILY_NAME),
        style: english(StringId::SUBFAMILY_NAME),
        weight: attrs.weight.value().round() as u16,
        stretch: attrs.stretch.percentage().round() as u16,
        italic: attrs.style != skrifa::attribute::Style::Normal,
        names,
    }
}

/// FreeType's 16.16 fixed-point multiply, rounding half away from zero.
fn mul_fix(a: i64, b: i64) -> i64 {
    let p = a * b;
    p.signum() * ((p.abs() + 0x8000) >> 16)
}

/// FreeType's 16.16 fixed-point divide, rounding half away from zero.
fn div_fix(a: i64, b: i64) -> i64 {
    let sign = a.signum() * b.signum();
    sign * (((a.abs() << 16) + b.abs() / 2) / b.abs())
}

fn face_metrics(face: &Face, size: f32) -> FontMetrics {
    match &face.source {
        Source::Sfnt { blob, index } => {
            let Ok(font) = FontRef::from_index(blob.as_ref(), *index) else {
                return FontMetrics::default();
            };
            sfnt_metrics(&font, size)
        }
        Source::Bitmap(b) => {
            let scale = size / b.size as f32;
            FontMetrics {
                ascent: b.ascent * scale,
                descent: b.descent * scale,
                height: (b.ascent + b.descent) * scale,
                ..Default::default()
            }
        }
    }
}

fn sfnt_metrics(font: &FontRef, size: f32) -> FontMetrics {
    let upem = font.head().map(|h| h.units_per_em()).unwrap_or(1000).max(1) as i64;
    let (mut asc, mut desc) = font
        .hhea()
        .map(|h| (h.ascender().to_i16(), h.descender().to_i16()))
        .unwrap_or((0, 0));
    // FreeType falls back to the OS/2 typographic, then Windows metrics.
    if asc == 0
        && desc == 0
        && let Ok(os2) = font.os2()
    {
        (asc, desc) = (os2.s_typo_ascender(), os2.s_typo_descender());
        if asc == 0 && desc == 0 {
            (asc, desc) = (os2.us_win_ascent() as i16, -(os2.us_win_descent() as i16));
        }
    }
    let (ul_pos, ul_thick) = font
        .post()
        .map(|p| {
            let t = p.underline_thickness().to_i16();
            (p.underline_position().to_i16() - t / 2, t)
        })
        .unwrap_or((0, 0));

    let y_scale = div_fix((size * 64.0).round() as i64, upem);
    let ceil = |v: i64| (v + 63) & !63;
    let floor = |v: i64| v & !63;
    let ascent = ceil(mul_fix(asc as i64, y_scale)) as f32 / 64.0;
    let descent = -(floor(mul_fix(desc as i64, y_scale)) as f32) / 64.0;
    FontMetrics {
        ascent,
        descent,
        height: ascent + descent,
        underline_position: -(mul_fix(ul_pos as i64, y_scale) as f32) / 64.0,
        underline_thickness: mul_fix(ul_thick as i64, y_scale) as f32 / 64.0,
    }
}
