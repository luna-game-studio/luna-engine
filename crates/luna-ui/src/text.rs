//! Text in the UI: font entities, labels measured through a shaped-paragraph cache, the
//! translation catalog and the locale.
//!
//! - **Fonts** are entities with [`UiFont`] and the font file in the `font_data` blob (or a
//!   `base` font they vary); `fallbacks` lists font entities tried after it, `scripts` makes it a
//!   script fallback (a font pack: ISO 15924 tags such as `Hani`). [`sync`] loads them into the
//!   module's `FontDb`; a font entity without a file and a base is Open Sans SemiBold, which is
//!   compiled in (the default theme's font).
//! - **Labels** keep their text in the `text` blob, split into paragraphs at `\n`. Each
//!   paragraph is shaped once and kept while its text, font, size, language and direction stay;
//!   a changed text reshapes only the paragraphs that changed.
//! - **Translations** are entities with [`UiTranslation`] and a `translations` blob of
//!   `message\0translation\0` pairs. A label with `auto_translate` shows the translation of its
//!   text for `UiSettings::locale` (exact locale first, then its language), else the text.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, RwLock};

use luna_ecs::{BlobId, ChangeCursor, Component, Entity, World, component};
use luna_text::{
    BreakFlags, Direction, FontDb, FontId, FontSettings, Hinting, LineLayout, OverrunFlags,
    Paragraph, ShapedText, Spacing, SubpixelPositioning, TextStyle,
};

use crate::*;

/// A node's text, UTF-8.
pub const TEXT_BLOB: &str = "luna-ui::text";
/// A font entity's file: TTF, OTF, TTC, WOFF, WOFF2 or BMFont.
pub const FONT_DATA_BLOB: &str = "luna-ui::font_data";
/// Font entities tried, in order, for characters a font lacks: entity bits, `u64` little endian.
pub const FALLBACKS_BLOB: &str = "luna-ui::fallbacks";
/// Scripts (ISO 15924, four bytes each, e.g. `Hani`) a font entity is the fallback for when no
/// font of a span's stack has a character.
pub const SCRIPTS_BLOB: &str = "luna-ui::scripts";
/// Variation axis coordinates: (tag, `f32` little endian) records of 8 bytes.
pub const VARIATIONS_BLOB: &str = "luna-ui::variations";
/// OpenType features: (tag, `u32` value little endian) records of 8 bytes.
pub const FEATURES_BLOB: &str = "luna-ui::features";
/// A translation entity's catalog: `message\0translation\0` pairs, UTF-8.
pub const TRANSLATIONS_BLOB: &str = "luna-ui::translations";

/// `UiLabel::autowrap` values (Godot's autowrap modes).
pub const AUTOWRAP_OFF: u8 = 0;
pub const AUTOWRAP_ARBITRARY: u8 = 1;
pub const AUTOWRAP_WORD: u8 = 2;
pub const AUTOWRAP_WORD_SMART: u8 = 3;

/// `UiLabel::overrun` values (Godot's overrun behaviours).
pub const OVERRUN_NO_TRIMMING: u8 = 0;
pub const OVERRUN_TRIM_CHAR: u8 = 1;
pub const OVERRUN_TRIM_WORD: u8 = 2;
pub const OVERRUN_TRIM_ELLIPSIS: u8 = 3;
pub const OVERRUN_TRIM_WORD_ELLIPSIS: u8 = 4;
pub const OVERRUN_TRIM_ELLIPSIS_FORCE: u8 = 5;
pub const OVERRUN_TRIM_WORD_ELLIPSIS_FORCE: u8 = 6;

/// `UiLabel::h_align` values; left and right swap under a right-to-left layout.
pub const ALIGN_LEFT: u8 = 0;
pub const ALIGN_H_CENTER: u8 = 1;
pub const ALIGN_RIGHT: u8 = 2;

/// `UiLabel::text_direction` values (Godot's text directions).
pub const TEXT_DIR_AUTO: u8 = 0;
pub const TEXT_DIR_LTR: u8 = 1;
pub const TEXT_DIR_RTL: u8 = 2;
/// The node's layout direction.
pub const TEXT_DIR_INHERITED: u8 = 3;

/// `UiFont::antialiasing` values.
pub const AA_NONE: u8 = 0;
pub const AA_GRAY: u8 = 1;
pub const AA_LCD: u8 = 2;

component! {
    /// A font resource entity (Godot's FontFile and FontVariation). Its faces come from the
    /// `font_data` blob, or from `base` (another font entity) with these settings on top.
    pub struct UiFont {
        pub base: Option<Entity>,
        // Face index in a collection.
        pub face: u32,
        // Glyph raster size override; 0 uses the root's scale.
        pub oversampling: f32,
        pub embolden: f32,
        // 2×2 matrix `[xx, xy, yx, yy]` applied to glyph outlines (slant: `[1, s, 0, 1]`).
        pub transform: [f32; 4],
        // Extra spacing in pixels: glyph, space, top, bottom.
        pub spacing: [f32; 4],
        // Baseline shift as a fraction of ascent + descent.
        pub baseline_offset: f32,
        pub msdf_pixel_range: u32,
        pub msdf_size: u32,
        // `AA_*`.
        pub antialiasing: u8,
        // 0 none, 1 light, 2 normal.
        pub hinting: u8,
        // 0 disabled, 1 automatic, 2 one half, 3 one quarter.
        pub subpixel: u8,
        // Scalable distance-field glyphs.
        pub msdf: bool,
        pub force_autohinter: bool,
        pub embedded_bitmaps: bool,
    }
}

impl Default for UiFont {
    fn default() -> Self {
        UiFont {
            base: None,
            face: 0,
            oversampling: 0.0,
            embolden: 0.0,
            transform: [1.0, 0.0, 0.0, 1.0],
            spacing: [0.0; 4],
            baseline_offset: 0.0,
            msdf_pixel_range: 16,
            msdf_size: 48,
            antialiasing: AA_GRAY,
            hinting: 1,
            subpixel: 1,
            msdf: false,
            force_autohinter: false,
            embedded_bitmaps: false,
        }
    }
}

component! {
    /// A label: its text is the `text` blob.
    pub struct UiLabel {
        // A `UiLabelSettings` entity; none uses the theme's font, size, colour and spacing.
        pub settings: Option<Entity>,
        // `ALIGN_LEFT`, `ALIGN_H_CENTER`, `ALIGN_RIGHT`.
        pub h_align: u8,
        // `AUTOWRAP_*`.
        pub autowrap: u8,
        // `OVERRUN_*`.
        pub overrun: u8,
        // `TEXT_DIR_*`.
        pub text_direction: u8,
        pub clip_text: bool,
        // Shows the translation of the text for the locale.
        pub auto_translate: bool,
    }
}

impl Default for UiLabel {
    fn default() -> Self {
        UiLabel {
            settings: None,
            h_align: ALIGN_LEFT,
            autowrap: AUTOWRAP_OFF,
            overrun: OVERRUN_NO_TRIMMING,
            text_direction: TEXT_DIR_AUTO,
            clip_text: false,
            auto_translate: true,
        }
    }
}

component! {
    /// Label settings resource entity (Godot's LabelSettings).
    pub struct UiLabelSettings {
        // A font entity; none uses the theme's.
        pub font: Option<Entity>,
        pub font_color: [f32; 4],
        pub font_size: f32,
        pub line_spacing: f32,
        pub paragraph_spacing: f32,
    }
}

impl Default for UiLabelSettings {
    fn default() -> Self {
        UiLabelSettings {
            font: None,
            font_color: [1.0; 4],
            font_size: DEFAULT_FONT_SIZE,
            line_spacing: DEFAULT_LINE_SPACING,
            paragraph_spacing: 0.0,
        }
    }
}

component! {
    /// A translation catalog for one locale (an interned name); its pairs are the
    /// `translations` blob.
    pub struct UiTranslation { pub locale: u32 }
}

/// Label settings' defaults (Godot's LabelSettings).
pub const DEFAULT_FONT_SIZE: f32 = 16.0;
pub const DEFAULT_LINE_SPACING: f32 = 3.0;

const OPEN_SANS: &[u8] = include_bytes!("../assets/fonts/OpenSans_SemiBold.woff2");

pub(crate) fn register(world: &mut World) {
    world.register::<UiFont>();
    world.register::<UiLabel>();
    world.register::<UiLabelSettings>();
    world.register::<UiTranslation>();
    for name in BLOBS {
        world.register_blob(name);
    }
}

const BLOBS: [&str; 7] = [
    TEXT_BLOB,
    FONT_DATA_BLOB,
    FALLBACKS_BLOB,
    SCRIPTS_BLOB,
    VARIATIONS_BLOB,
    FEATURES_BLOB,
    TRANSLATIONS_BLOB,
];

/// Sets `e`'s text; false when `e` does not exist.
pub fn set_text(world: &mut World, e: Entity, text: &str) -> bool {
    let id = world.register_blob(TEXT_BLOB);
    world.set_blob(e, id, text.as_bytes().to_vec())
}

/// `e`'s text, empty when it has none.
pub fn text(world: &mut World, e: Entity) -> String {
    let id = world.register_blob(TEXT_BLOB);
    String::from_utf8_lossy(world.blob(e, id).unwrap_or(&[])).into_owned()
}

/// Spawns a font entity holding the font file `bytes`.
pub fn spawn_font(world: &mut World, bytes: Vec<u8>) -> Entity {
    let id = world.register_blob(FONT_DATA_BLOB);
    let e = world.spawn((UiFont::default(),));
    world.set_blob(e, id, bytes);
    e
}

/// Makes font entity `font` the fallback of `scripts` (a font pack).
pub fn set_scripts(world: &mut World, font: Entity, scripts: &[[u8; 4]]) -> bool {
    let id = world.register_blob(SCRIPTS_BLOB);
    world.set_blob(font, id, scripts.concat())
}

/// Sets the fonts tried after `font`.
pub fn set_fallbacks(world: &mut World, font: Entity, fallbacks: &[Entity]) -> bool {
    let id = world.register_blob(FALLBACKS_BLOB);
    let bytes = fallbacks.iter().flat_map(|e| e.to_bits().to_le_bytes());
    world.set_blob(font, id, bytes.collect::<Vec<u8>>())
}

/// Spawns a translation catalog for `locale` from (message, translation) pairs.
pub fn spawn_translation(world: &mut World, locale: &str, pairs: &[(&str, &str)]) -> Entity {
    let id = world.register_blob(TRANSLATIONS_BLOB);
    let locale = names(world).intern(locale);
    let e = world.spawn((UiTranslation { locale },));
    let mut bytes = Vec::new();
    for (k, v) in pairs {
        bytes.extend_from_slice(k.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(v.as_bytes());
        bytes.push(0);
    }
    world.set_blob(e, id, bytes);
    e
}

/// Sets `UiSettings::locale` (e.g. `ar`, `pt_BR`).
pub fn set_locale(world: &mut World, locale: &str) {
    let id = names(world).intern(locale);
    if let Some(s) = settings_entity(world) {
        world.get_mut::<UiSettings>(s).unwrap().locale = id;
    }
}

/// One paragraph of a node, shaped on demand.
struct Para {
    text: String,
    paragraph: Paragraph,
}

/// What a node's paragraphs were shaped with.
#[derive(Clone, PartialEq)]
struct Style {
    font: FontId,
    size: f32,
    language: String,
    direction: Direction,
}

struct NodeText {
    style: Style,
    paras: Vec<Para>,
}

/// The text module cache (a World resource): the font database, font and translation tables
/// built from the World, and each node's shaped paragraphs.
pub struct UiText {
    db: RwLock<FontDb>,
    default_font: FontId,
    fonts: HashMap<Entity, FontId>,
    /// Font entity → what its face was loaded from (its base).
    bases: HashMap<Entity, Option<Entity>>,
    /// The script fallbacks set from font packs.
    scripts: BTreeMap<[u8; 4], Vec<FontId>>,
    /// Locale → message → translation.
    catalogs: HashMap<u32, HashMap<String, String>>,
    /// `UiSettings` as of the last sync.
    locale: u32,
    language: String,
    default_entity: Option<Entity>,
    ready: bool,
    nodes: Mutex<HashMap<Entity, NodeText>>,
    /// Paragraphs shaped since the last [`UiText::take_shaped`].
    shaped: AtomicU32,
    font_logs: Vec<ChangeCursor>,
    data_log: ChangeCursor,
    translation_logs: Vec<ChangeCursor>,
    label_log: ChangeCursor,
    blobs: Blobs,
}

#[derive(Clone, Copy)]
struct Blobs {
    text: BlobId,
    data: BlobId,
    fallbacks: BlobId,
    scripts: BlobId,
    variations: BlobId,
    features: BlobId,
    translations: BlobId,
}

impl Blobs {
    fn new(world: &mut World) -> Self {
        Blobs {
            text: world.register_blob(TEXT_BLOB),
            data: world.register_blob(FONT_DATA_BLOB),
            fallbacks: world.register_blob(FALLBACKS_BLOB),
            scripts: world.register_blob(SCRIPTS_BLOB),
            variations: world.register_blob(VARIATIONS_BLOB),
            features: world.register_blob(FEATURES_BLOB),
            translations: world.register_blob(TRANSLATIONS_BLOB),
        }
    }
}

fn track<C: Component>(world: &mut World) -> ChangeCursor {
    let id = world.register::<C>();
    world.track_changes(id)
}

impl UiText {
    fn new(world: &mut World) -> Self {
        register(world);
        let b = Blobs::new(world);
        let mut db = FontDb::new();
        let default_font = db.load(OPEN_SANS.to_vec()).expect("Open Sans loads")[0];
        UiText {
            db: RwLock::new(db),
            default_font,
            fonts: HashMap::new(),
            bases: HashMap::new(),
            scripts: BTreeMap::new(),
            catalogs: HashMap::new(),
            locale: 0,
            language: String::new(),
            default_entity: None,
            ready: false,
            nodes: Mutex::new(HashMap::new()),
            shaped: AtomicU32::new(0),
            font_logs: vec![
                track::<UiFont>(world),
                world.track_blob_changes(b.fallbacks),
                world.track_blob_changes(b.scripts),
                world.track_blob_changes(b.variations),
                world.track_blob_changes(b.features),
            ],
            data_log: world.track_blob_changes(b.data),
            translation_logs: vec![
                track::<UiTranslation>(world),
                world.track_blob_changes(b.translations),
            ],
            label_log: track::<UiLabel>(world),
            blobs: b,
        }
    }

    /// Paragraphs shaped since the last call.
    pub fn take_shaped(&self) -> u32 {
        self.shaped.swap(0, Ordering::Relaxed)
    }

    /// The font database, for reading.
    pub fn db(&self) -> std::sync::RwLockReadGuard<'_, FontDb> {
        self.db.read().unwrap()
    }
}

/// Brings the text cache up to date with the World's font and translation entities. Layout
/// calls it first.
pub fn sync(world: &mut World) {
    let mut t = match world.remove_resource::<UiText>() {
        Some(t) => t,
        None => UiText::new(world),
    };
    let mut missed = false;
    let mut read =
        |world: &World, c: &mut ChangeCursor, out: &mut Vec<Entity>| match world.read_changes(c) {
            Some(v) => out.extend_from_slice(v),
            None => missed = true,
        };
    let (mut fonts, mut data) = (Vec::new(), Vec::new());
    for c in &mut t.font_logs {
        read(world, c, &mut fonts);
    }
    read(world, &mut t.data_log, &mut data);
    let mut catalogs = Vec::new();
    for c in &mut t.translation_logs {
        read(world, c, &mut catalogs);
    }
    let mut labels = Vec::new();
    read(world, &mut t.label_log, &mut labels);
    {
        let mut nodes = t.nodes.lock().unwrap();
        if missed {
            nodes.retain(|&e, _| world.get::<UiLabel>(e).is_some());
        }
        for e in labels {
            if world.get::<UiLabel>(e).is_none() {
                nodes.remove(&e);
            }
        }
    }
    let full = missed || !t.ready;
    if full || !fonts.is_empty() || !data.is_empty() {
        sync_fonts(world, &mut t, &data, full);
    }
    if full || !catalogs.is_empty() {
        t.catalogs = read_catalogs(world, t.blobs.translations);
    }
    t.ready = true;
    let s = crate::all::<UiSettings>(world).first().map(|(_, s)| *s);
    let s = s.unwrap_or(UiSettings::new(0));
    t.locale = s.locale;
    t.language = (world.resource::<UiNames>().and_then(|n| n.name(s.locale)))
        .unwrap_or("")
        .to_string();
    t.default_entity = s.default_font;
    world.insert_resource(t);
}

fn sync_fonts(world: &mut World, t: &mut UiText, data: &[Entity], all: bool) {
    let b = t.blobs;
    let entities: BTreeMap<Entity, UiFont> = crate::all::<UiFont>(world).into_iter().collect();
    t.fonts.retain(|e, _| entities.contains_key(e));
    let mut db = t.db.write().unwrap();
    // Faces: a variation after its base, so a reloaded base reloads its variations.
    let depth = |mut e: Entity| {
        let mut d = 0;
        while let Some(b) = entities.get(&e).and_then(|f| f.base)
            && d <= entities.len()
        {
            (d, e) = (d + 1, b);
        }
        d
    };
    let mut order: Vec<Entity> = entities.keys().copied().collect();
    order.sort_by_key(|&e| depth(e));
    let mut reloaded = Vec::new();
    for e in order {
        let f = entities[&e];
        let stale = all
            || data.contains(&e)
            || !t.fonts.contains_key(&e)
            || t.bases.get(&e) != Some(&f.base)
            || f.base.is_some_and(|b| reloaded.contains(&b));
        if !stale {
            continue;
        }
        let id = match f.base {
            Some(base) => match t.fonts.get(&base) {
                Some(&b) => db.derive(b),
                None => continue,
            },
            None => match world.blob(e, b.data) {
                // A font without a file is the built-in face.
                None => t.default_font,
                Some(data) => match db.load(data.to_vec()) {
                    Ok(faces) => match faces.get(f.face as usize) {
                        Some(&id) => id,
                        None => {
                            log::warn!("font {} has no face {}", e.to_bits(), f.face);
                            continue;
                        }
                    },
                    Err(err) => {
                        log::warn!("font {} does not load: {err:?}", e.to_bits());
                        continue;
                    }
                },
            },
        };
        // shortcut: replaced faces stay in the FontDb (it cannot unload them); add unloading
        // when apps stream fonts in and out.
        t.fonts.insert(e, id);
        t.bases.insert(e, f.base);
        reloaded.push(e);
    }
    for (&e, f) in &entities {
        let Some(&id) = t.fonts.get(&e) else { continue };
        let mut s = match f.base.and_then(|b| t.fonts.get(&b)) {
            Some(&base) => db.settings(base).clone(),
            None => FontSettings::default(),
        };
        apply(&mut s, f, world, e, b);
        if *db.settings(id) != s {
            db.set_settings(id, s);
        }
        let fallbacks: Vec<FontId> = entities_of(world.blob(e, b.fallbacks))
            .filter_map(|f| t.fonts.get(&f).copied())
            .collect();
        if db.fallbacks(id) != fallbacks
            && let Err(err) = db.set_fallbacks(id, &fallbacks)
        {
            log::warn!("fallbacks of font {}: {err:?}", e.to_bits());
        }
    }
    let mut scripts: BTreeMap<[u8; 4], Vec<FontId>> = BTreeMap::new();
    for &e in entities.keys() {
        if let (Some(&id), Some(tags)) = (t.fonts.get(&e), world.blob(e, b.scripts)) {
            for tag in tags.as_chunks::<4>().0 {
                scripts.entry(*tag).or_default().push(id);
            }
        }
    }
    for script in t.scripts.keys() {
        if !scripts.contains_key(script) {
            db.set_script_fallbacks(*script, &[]);
        }
    }
    for (script, fonts) in &scripts {
        if db.script_fallbacks(*script) != fonts {
            db.set_script_fallbacks(*script, fonts);
        }
    }
    t.scripts = scripts;
}

fn entities_of(bytes: Option<&[u8]>) -> impl Iterator<Item = Entity> + '_ {
    let words = bytes.unwrap_or(&[]).as_chunks::<8>().0;
    words
        .iter()
        .filter_map(|w| Entity::from_bits(u64::from_le_bytes(*w)))
}

fn apply(s: &mut FontSettings, f: &UiFont, world: &World, e: Entity, b: Blobs) {
    s.embolden = f.embolden;
    s.transform = f.transform;
    let [glyph, space, top, bottom] = f.spacing;
    s.spacing = Spacing {
        glyph,
        space,
        top,
        bottom,
    };
    s.baseline_offset = f.baseline_offset;
    s.msdf_pixel_range = f.msdf_pixel_range;
    s.msdf_size = f.msdf_size;
    s.hinting = match f.hinting {
        0 => Hinting::None,
        2 => Hinting::Normal,
        _ => Hinting::Light,
    };
    s.subpixel_positioning = match f.subpixel {
        0 => SubpixelPositioning::Disabled,
        2 => SubpixelPositioning::OneHalf,
        3 => SubpixelPositioning::OneQuarter,
        _ => SubpixelPositioning::Auto,
    };
    s.force_autohinter = f.force_autohinter;
    s.embedded_bitmaps = f.embedded_bitmaps;
    let records = |id: BlobId| world.blob(e, id).unwrap_or(&[]).as_chunks::<8>().0.to_vec();
    let tag = |r: &[u8; 8]| [r[0], r[1], r[2], r[3]];
    let word = |r: &[u8; 8]| [r[4], r[5], r[6], r[7]];
    if world.blob(e, b.variations).is_some() {
        s.variations = (records(b.variations).iter())
            .map(|r| (tag(r), f32::from_le_bytes(word(r))))
            .collect();
    }
    if world.blob(e, b.features).is_some() {
        s.features = (records(b.features).iter())
            .map(|r| {
                (
                    tag(r),
                    u32::from_le_bytes(word(r)).min(u16::MAX as u32) as u16,
                )
            })
            .collect();
    }
}

fn read_catalogs(world: &mut World, blob: BlobId) -> HashMap<u32, HashMap<String, String>> {
    let mut out: HashMap<u32, HashMap<String, String>> = HashMap::new();
    for (e, t) in crate::all::<UiTranslation>(world) {
        let bytes = world.blob(e, blob).unwrap_or(&[]);
        let text = String::from_utf8_lossy(bytes);
        let mut parts = text.split('\0');
        let catalog = out.entry(t.locale).or_default();
        while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
            if !k.is_empty() {
                catalog.insert(k.to_string(), v.to_string());
            }
        }
    }
    out
}

/// What a label draws with.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LabelStyle {
    pub font: FontId,
    pub size: f32,
    pub color: [f32; 4],
    pub line_spacing: f32,
    pub paragraph_spacing: f32,
    /// Raster oversampling set on the font; 0 follows the root.
    pub oversampling: f32,
    pub antialiasing: u8,
    pub msdf: bool,
}

fn label_style(world: &World, t: &UiText, e: Entity, label: &UiLabel) -> LabelStyle {
    let settings = label
        .settings
        .and_then(|s| world.get::<UiLabelSettings>(s).copied());
    let theme = |dt, name| style::value(world, e, dt, name);
    let loaded = |f: &Entity| t.fonts.contains_key(f);
    let entity = (settings.and_then(|s| s.font).filter(loaded))
        .or(theme(style::DATA_FONT, "font").entity().filter(loaded))
        .or(t.default_entity.filter(loaded));
    let f = entity.and_then(|e| world.get::<UiFont>(e).copied());
    let int = |dt, name| theme(dt, name).int() as f32;
    LabelStyle {
        font: entity.map_or(t.default_font, |e| t.fonts[&e]),
        size: settings.map_or_else(|| int(style::DATA_FONT_SIZE, "font_size"), |s| s.font_size),
        color: settings.map_or_else(
            || theme(style::DATA_COLOR, "font_color").color(),
            |s| s.font_color,
        ),
        line_spacing: settings.map_or_else(
            || int(style::DATA_CONSTANT, "line_spacing"),
            |s| s.line_spacing,
        ),
        paragraph_spacing: settings.map_or_else(
            || int(style::DATA_CONSTANT, "paragraph_spacing"),
            |s| s.paragraph_spacing,
        ),
        oversampling: f.map_or(0.0, |f| f.oversampling),
        antialiasing: f.map_or(AA_GRAY, |f| f.antialiasing),
        msdf: f.is_some_and(|f| f.msdf),
    }
}

/// The text a label shows: its translation when it auto-translates.
fn shown_text(world: &World, t: &UiText, e: Entity, label: &UiLabel) -> String {
    let raw = String::from_utf8_lossy(world.blob(e, t.blobs.text).unwrap_or(&[])).into_owned();
    if !label.auto_translate || t.catalogs.is_empty() {
        return raw;
    }
    let (locale, name) = (t.locale, t.language.as_str());
    let names = world.resource::<UiNames>();
    let lang = name.split(['_', '-']).next().unwrap_or("");
    let by_lang = || {
        t.catalogs.iter().find_map(|(&l, c)| {
            let other = names.and_then(|n| n.name(l)).unwrap_or("");
            (other != name && other.split(['_', '-']).next() == Some(lang)).then_some(c)
        })
    };
    let found = (t.catalogs.get(&locale).and_then(|c| c.get(&raw)))
        .or_else(|| by_lang().and_then(|c| c.get(&raw)));
    found.cloned().unwrap_or(raw)
}

/// One laid-out line of a label: the glyphs and where its baseline sits.
pub(crate) struct Line {
    pub text: ShapedText,
    /// Top of the line and its ascent after growing to the font height.
    pub top: f32,
    pub ascent: f32,
}

/// A label's lines at `width` and the size they take.
pub(crate) struct Laid {
    pub style: LabelStyle,
    pub lines: Vec<Line>,
    pub size: [f32; 2],
}

/// Shapes `e`'s paragraphs (reusing those whose text and style did not change) and lays them
/// out at `width` with the label's wrapping; `trim` applies its overrun.
pub(crate) fn lay_out(world: &World, e: Entity, width: f32, trim: bool) -> Option<Laid> {
    let t = world.resource::<UiText>()?;
    let label = world.get::<UiLabel>(e).copied()?;
    let style = label_style(world, t, e, &label);
    let text = shown_text(world, t, e, &label);
    let rtl = world
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0);
    let key = Style {
        font: style.font,
        size: style.size,
        language: t.language.clone(),
        direction: match label.text_direction {
            TEXT_DIR_LTR => Direction::Ltr,
            TEXT_DIR_RTL => Direction::Rtl,
            TEXT_DIR_INHERITED if rtl => Direction::Rtl,
            TEXT_DIR_INHERITED => Direction::Ltr,
            _ => Direction::Auto,
        },
    };
    let db = t.db();
    // Take the node's paragraphs out so other nodes shape in parallel meanwhile.
    let old = t.nodes.lock().unwrap().remove(&e);
    let mut old = old.filter(|o| o.style == key).map_or(vec![], |o| o.paras);
    let paras: Vec<Para> = text
        .split('\n')
        .map(|s| match old.iter().position(|p| p.text == s) {
            Some(i) => old.swap_remove(i),
            None => {
                let mut paragraph = Paragraph::new();
                let mut ts = TextStyle::new(key.font, key.size);
                ts.language = Some(key.language.clone()).filter(|l| !l.is_empty());
                paragraph.add_text(s, ts);
                paragraph.set_direction(key.direction);
                Para {
                    text: s.to_string(),
                    paragraph,
                }
            }
        })
        .collect();
    let mut node = NodeText { style: key, paras };
    let wraps = label.autowrap != AUTOWRAP_OFF;
    let mut breaks = BreakFlags::MANDATORY;
    breaks = match label.autowrap {
        AUTOWRAP_ARBITRARY => breaks | BreakFlags::GRAPHEME_BOUND,
        AUTOWRAP_WORD => breaks | BreakFlags::WORD_BOUND,
        AUTOWRAP_WORD_SMART => breaks | BreakFlags::WORD_BOUND | BreakFlags::ADAPTIVE,
        _ => breaks,
    };
    let overrun = match label.overrun {
        _ if !trim => OverrunFlags::NONE,
        OVERRUN_TRIM_CHAR => OverrunFlags::TRIM,
        OVERRUN_TRIM_WORD => OverrunFlags::TRIM | OverrunFlags::TRIM_WORD_ONLY,
        OVERRUN_TRIM_ELLIPSIS => OverrunFlags::TRIM | OverrunFlags::ADD_ELLIPSIS,
        OVERRUN_TRIM_WORD_ELLIPSIS => {
            OverrunFlags::TRIM | OverrunFlags::TRIM_WORD_ONLY | OverrunFlags::ADD_ELLIPSIS
        }
        OVERRUN_TRIM_ELLIPSIS_FORCE => {
            OverrunFlags::TRIM | OverrunFlags::ADD_ELLIPSIS | OverrunFlags::SHORT_STRING_ELLIPSIS
        }
        OVERRUN_TRIM_WORD_ELLIPSIS_FORCE => {
            OverrunFlags::TRIM
                | OverrunFlags::TRIM_WORD_ONLY
                | OverrunFlags::ADD_ELLIPSIS
                | OverrunFlags::SHORT_STRING_ELLIPSIS
        }
        _ => OverrunFlags::NONE,
    };
    let layout = LineLayout {
        width: if wraps || trim { width.max(1.0) } else { 0.0 },
        breaks,
        overrun,
        ..LineLayout::default()
    };
    let font_h = db.metrics(style.font, style.size).height;
    let (mut lines, mut y, mut w) = (Vec::new(), 0.0f32, 0.0f32);
    for p in &mut node.paras {
        if p.paragraph.is_stale(&db) {
            t.shaped.fetch_add(1, Ordering::Relaxed);
        }
        let shaped = p.paragraph.shape(&db);
        let laid = if p.text.is_empty() {
            vec![]
        } else {
            shaped.layout(&db, &layout)
        };
        if laid.is_empty() {
            // An empty paragraph is one empty line of the font's height.
            y += font_h + style.line_spacing;
        }
        for line in laid {
            let (mut asc, mut dsc) = (line.ascent, line.descent);
            if asc + dsc < font_h {
                let diff = font_h - (asc + dsc);
                asc += diff / 2.0;
                dsc += diff - diff / 2.0;
            }
            w = w.max(line.width);
            lines.push(Line {
                text: line,
                top: y,
                ascent: asc,
            });
            y += asc + dsc + style.line_spacing;
        }
        y += style.paragraph_spacing;
    }
    y -= style.line_spacing + style.paragraph_spacing;
    drop(db);
    t.nodes.lock().unwrap().insert(e, node);
    Some(Laid {
        style,
        lines,
        size: [w, y.max(0.0)],
    })
}

/// A label's content minimum, as Godot's label: its widest line (1 when it wraps, clips or
/// trims) by the height of its lines at `width`, at least one font height.
pub(crate) fn measure_label(world: &World, e: Entity, width: f32) -> [f32; 2] {
    let Some(label) = world.get::<UiLabel>(e).copied() else {
        return [0.0; 2];
    };
    let Some(laid) = lay_out(world, e, width, false) else {
        return [0.0; 2];
    };
    let t = world.resource::<UiText>().unwrap();
    let font_h = t.db().metrics(laid.style.font, laid.style.size).height;
    let cut = label.clip_text || label.overrun != OVERRUN_NO_TRIMMING;
    let mut size = [laid.size[0], laid.size[1].max(font_h)];
    if label.autowrap != AUTOWRAP_OFF {
        size[0] = 1.0;
        if cut {
            size[1] = 1.0;
        }
    } else if cut {
        size[0] = 1.0;
    }
    size
}
