//! Text in the UI: font entities, labels measured through a shaped-paragraph cache, and text
//! bound to messages of `luna.i18n`.
//!
//! - **Fonts** are entities with [`UiFont`] and the font file in the `font_data` blob (or a
//!   `base` font they vary); `fallbacks` lists font entities tried after it, `scripts` makes it a
//!   script fallback (a font pack: ISO 15924 tags such as `Hani`). [`sync`] loads them into the
//!   module's `FontDb`; a font entity without a file and a base is Open Sans SemiBold, which is
//!   compiled in (the default theme's font). The fonts `luna.i18n` names per language serve
//!   every text after its own fonts, the active language's first; those named per script are
//!   tried for it before its packs.
//! - **Labels** keep their text in the `text` blob, split into paragraphs at `\n`. Each
//!   paragraph is shaped once and kept while its text, font, size, language and direction stay;
//!   a changed text reshapes only the paragraphs that changed.
//! - **Bound text**: [`UiText`] names an element's messages by id, with the arguments in the
//!   `text_args` blob; a tree item's or a tree's columns bind through the `text_keys` blob. The
//!   text cache resolves them in the active language when they change and on every
//!   `LanguageChanged`; a different result is measured and painted again. Paragraphs are
//!   shaped in the active language.
//! - **Built-in text**: luna-ui's own words are messages of its tables (`strings/`), ids
//!   `ui.*`, bound or resolved by [`message`] like any other; without `luna.i18n` they read in
//!   English.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use luna_ecs::{BlobId, ChangeCursor, Component, Entity, EventCursor, Registry, component};
use luna_i18n::{Arg, Args, LanguageChanged, Text};
use luna_text::{
    Direction, FontDb, FontId, FontSettings, Hinting, Paragraph, Spacing, SubpixelPositioning,
    TextStyle,
};

use crate::*;

/// A node's text, UTF-8.
pub const TEXT_BLOB: &str = "luna-ui::text";
/// The arguments of a [`UiText`]'s messages and of `text_keys`, a JSON object: the key's at the
/// top level (`{"count": 3}`, `{"title": {"key": "demo.layout.physics"}}`), each other binding's
/// under its slot, `@tooltip`, `@name` or `@<column>` (`{"@tooltip": {"count": 1}}`).
pub const TEXT_ARGS_BLOB: &str = "luna-ui::text_args";
/// A tree item's message per column of its cells, or a tree's per column title, separated by
/// NUL; an empty key leaves that column as written.
pub const TEXT_KEYS_BLOB: &str = "luna-ui::text_keys";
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
/// A bitmap (BMFont) font entity's page textures, in page order: texture entity bits, `u64`
/// little endian.
pub const FONT_PAGES_BLOB: &str = "luna-ui::font_pages";
/// A label's tab stops: distances between stops in pixels, cycled; `f32` little endian.
pub const TAB_STOPS_BLOB: &str = "luna-ui::tab_stops";
/// A label settings entity's stacked outlines, innermost first: (size, colour RGBA) as five
/// `f32` little endian.
pub const STACKED_OUTLINES_BLOB: &str = "luna-ui::stacked_outlines";
/// A label settings entity's stacked shadows, front first: (offset x, y, colour RGBA, outline
/// size) as seven `f32` little endian.
pub const STACKED_SHADOWS_BLOB: &str = "luna-ui::stacked_shadows";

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
/// Lines are justified to the width (`UiLabel::justification`).
pub const ALIGN_FILL: u8 = 3;

/// `UiLabel::v_align` values.
pub const VALIGN_TOP: u8 = 0;
pub const VALIGN_CENTER: u8 = 1;
pub const VALIGN_BOTTOM: u8 = 2;
/// The lines spread over the height.
pub const VALIGN_FILL: u8 = 3;

/// `UiLabel::visible_behavior` values (Godot's visible characters behaviours).
/// The text is cut to the visible characters before it is shaped and laid out.
pub const VC_CHARS_BEFORE_SHAPING: u8 = 0;
/// Glyphs of the visible characters draw; the layout is the full text's.
pub const VC_CHARS_AFTER_SHAPING: u8 = 1;
/// The visible fraction of glyphs draws, left to right under a left-to-right layout.
pub const VC_GLYPHS_AUTO: u8 = 2;
pub const VC_GLYPHS_LTR: u8 = 3;
pub const VC_GLYPHS_RTL: u8 = 4;

/// `UiLabel::justification` default: kashidas, word gaps, the last line skipped unless it is
/// the only one.
pub const DEFAULT_JUSTIFICATION: u16 = 163;
/// `UiLabel::trim_flags` default: spaces at the edges of wrapped lines take no room.
pub const DEFAULT_TRIM_FLAGS: u16 = 192;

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
    /// The messages an element shows, by id (symbols of `luna.i18n` message ids); 0 leaves that
    /// text as written. The arguments are the `text_args` blob. The element's blobs keep what
    /// code wrote and are not shown while a key is set.
    #[derive(Default)]
    pub struct UiText {
        // What the element shows; a text field's placeholder, a tab container page's tab title.
        #[symbol] pub key: u32,
        // Over the `tooltip` blob.
        #[symbol] pub tooltip: u32,
        // Over the `a11y_name` blob.
        #[symbol] pub name: u32,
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
        // `VALIGN_*`.
        pub v_align: u8,
        pub uppercase: bool,
        // `luna_text::JustifyFlags` bits used by `ALIGN_FILL`.
        pub justification: u16,
        // Edge trimming bits of `luna_text::BreakFlags` (indent, start and end spaces).
        pub trim_flags: u16,
        // Lines hidden above the first drawn one.
        pub lines_skipped: i32,
        // At most this many lines show; -1 for all.
        pub max_lines_visible: i32,
        // Characters that show; -1 for all (then `visible_ratio` decides).
        pub visible_characters: i32,
        // Fraction of the characters that show while `visible_characters` is -1.
        pub visible_ratio: f32,
        // `VC_*`.
        pub visible_behavior: u8,
        // Drawn where text is cut; 0 is U+2026.
        pub ellipsis_char: u32,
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
            v_align: VALIGN_TOP,
            uppercase: false,
            justification: DEFAULT_JUSTIFICATION,
            trim_flags: DEFAULT_TRIM_FLAGS,
            lines_skipped: 0,
            max_lines_visible: -1,
            visible_characters: -1,
            visible_ratio: 1.0,
            visible_behavior: VC_CHARS_BEFORE_SHAPING,
            ellipsis_char: 0x2026,
        }
    }
}

component! {
    /// Label settings resource entity (Godot's LabelSettings).
    pub struct UiLabelSettings {
        // A font entity; none uses the theme's.
        pub font: Option<Entity>,
        #[color(srgb)] pub font_color: [f32; 4],
        pub font_size: f32,
        pub line_spacing: f32,
        pub paragraph_spacing: f32,
        pub outline_size: f32,
        #[color(srgb)] pub outline_color: [f32; 4],
        // Outline size of the shadow.
        pub shadow_size: f32,
        #[color(srgb)] pub shadow_color: [f32; 4],
        pub shadow_offset: [f32; 2],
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
            outline_size: 0.0,
            outline_color: [1.0; 4],
            shadow_size: 1.0,
            shadow_color: [0.0; 4],
            shadow_offset: [1.0; 2],
        }
    }
}

/// Label settings' defaults (Godot's LabelSettings).
pub const DEFAULT_FONT_SIZE: f32 = 16.0;
pub const DEFAULT_LINE_SPACING: f32 = 3.0;

const OPEN_SANS: &[u8] = include_bytes!("../assets/fonts/OpenSans_SemiBold.woff2");

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiFont>();
    registry.register::<UiLabel>();
    registry.register::<UiLabelSettings>();
    registry.register::<UiText>();
    for name in BLOBS {
        registry.register_blob(name);
    }
}

const BLOBS: [&str; 12] = [
    FONT_PAGES_BLOB,
    TEXT_BLOB,
    TEXT_ARGS_BLOB,
    TEXT_KEYS_BLOB,
    FONT_DATA_BLOB,
    FALLBACKS_BLOB,
    SCRIPTS_BLOB,
    VARIATIONS_BLOB,
    FEATURES_BLOB,
    TAB_STOPS_BLOB,
    STACKED_OUTLINES_BLOB,
    STACKED_SHADOWS_BLOB,
];

/// Sets what `e` shows: plain text into its `text` blob, clearing its key, or a message as its
/// [`UiText`] key and `text_args`. On a line edit or a text edit the key binds the placeholder,
/// so plain text there is the field's text and leaves the key. False when `e` does not exist.
pub fn set_text(registry: &mut Registry, e: Entity, text: impl Into<Text>) -> bool {
    match text.into() {
        Text::Plain(s) if registry.get::<crate::UiTextEdit>(e).is_some() => {
            let id = registry.register_blob(TEXT_BLOB);
            registry.set_blob(e, id, s.into_bytes())
        }
        text => bind(registry, e, text, TEXT_BLOB, "", |t| &mut t.key),
    }
}

/// luna-ui's table in English, as its build script wrote it.
const ENGLISH: &str = include_str!(concat!(env!("OUT_DIR"), "/strings/en.strings.toml.json"));

/// Message `key` with `args` in the active language. luna-ui's own messages read in English
/// where `luna.i18n` is not loaded (it then gives the key back), so a UI without it never shows
/// their keys.
pub(crate) fn message(registry: &Registry, key: &str, args: Args) -> String {
    let resolved = luna_i18n::text(registry, key, args.clone());
    if resolved != key {
        return resolved;
    }
    english(key, &args).unwrap_or(resolved)
}

/// luna-ui's English message `key` with `args` inserted as written.
// shortcut: only `{name}` is read (`{{`, `}}` and plural forms are not, and a test keeps them
// out of luna-ui's English table) and numbers are inserted without grouping (`1500`, not
// `1,500`); only a UI without luna.i18n reads this, so ask luna.i18n for the formatting if one
// ever needs it.
fn english(key: &str, args: &Args) -> Option<String> {
    static TEXTS: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
    let texts = TEXTS.get_or_init(|| {
        let mut out = HashMap::new();
        let mut todo = vec![(
            String::new(),
            serde_json::from_str(ENGLISH).unwrap_or_default(),
        )];
        while let Some((id, v)) = todo.pop() {
            let serde_json::Value::Object(fields) = v else {
                continue;
            };
            if let Some(serde_json::Value::String(t)) = fields.get("text") {
                out.insert(id.clone(), t.clone());
            }
            let path = |k: String| match id.is_empty() {
                true => k,
                false => format!("{id}.{k}"),
            };
            todo.extend(fields.into_iter().map(|(k, v)| (path(k), v)));
        }
        out
    });
    let mut rest = texts.get(key)?.as_str();
    let mut out = String::new();
    while let Some(open) = rest.find('{') {
        let Some(len) = rest[open..].find('}') else {
            break;
        };
        out.push_str(&rest[..open]);
        let written = &rest[open..=open + len];
        match args.get(&written[1..len]) {
            Some(Arg::Int(i)) => out.push_str(&i.to_string()),
            Some(Arg::Number(n)) => out.push_str(&n.to_string()),
            Some(Arg::Str(s)) => out.push_str(s),
            Some(Arg::Message(k)) => {
                out.push_str(&english(k, &Args::default()).unwrap_or_else(|| k.clone()))
            }
            None => out.push_str(written),
        }
        rest = &rest[open + len + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// `e`'s text blob, what code wrote; empty when it has none.
pub fn text(registry: &mut Registry, e: Entity) -> String {
    let id = registry.register_blob(TEXT_BLOB);
    String::from_utf8_lossy(registry.blob(e, id).unwrap_or(&[])).into_owned()
}

/// What `e` shows: its [`UiText`] key resolved in the active language, else its text blob. A
/// line edit's or a text edit's key binds its placeholder, so it shows its text blob.
pub fn shown(registry: &Registry, e: Entity) -> String {
    let field = registry.get::<crate::UiTextEdit>(e).is_some();
    let bound = resolved(registry, e, |r| r.key.clone())
        .flatten()
        .filter(|_| !field);
    bound.unwrap_or_else(|| blob_string(registry, e, TEXT_BLOB))
}

pub(crate) fn blob_string(registry: &Registry, e: Entity, name: &str) -> String {
    let bytes = registry.blob_id(name).and_then(|id| registry.blob(e, id));
    String::from_utf8_lossy(bytes.unwrap_or_default()).into_owned()
}

/// Writes `text` as what `field` of `e`'s [`UiText`] binds: plain text into blob `blob`,
/// clearing the key, or a message as the key and its arguments in `text_args` at `slot`, unless
/// `e` binds them already. False when `e` does not exist.
pub(crate) fn bind(
    registry: &mut Registry,
    e: Entity,
    text: Text,
    blob: &str,
    slot: &str,
    field: fn(&mut UiText) -> &mut u32,
) -> bool {
    if !registry.contains(e) {
        return false;
    }
    let key = match text {
        Text::Plain(s) => {
            if let Some(mut t) = registry.get::<UiText>(e).copied()
                && *field(&mut t) != 0
            {
                *field(&mut t) = 0;
                registry.insert(e, (t,));
            }
            let id = registry.register_blob(blob);
            return registry.set_blob(e, id, s.into_bytes());
        }
        Text::Message(m) => {
            let key = registry.intern(&m.key).0;
            let bound = registry.get::<UiText>(e).copied();
            let args = registry.register_blob(TEXT_ARGS_BLOB);
            // A widget binding the same message every frame writes nothing.
            if bound.is_some_and(|mut t| *field(&mut t) == key)
                && same_args(registry.blob(e, args), slot, &m.args)
            {
                return true;
            }
            set_args(registry, e, slot, &m.args);
            key
        }
    };
    registry.register::<UiText>();
    let mut t = registry.get::<UiText>(e).copied().unwrap_or_default();
    *field(&mut t) = key;
    registry.insert(e, (t,))
}

/// Writes `args` as the arguments of binding `slot` in `e`'s `text_args` ("" for the key's),
/// keeping the other bindings'; the blob goes when no binding has any.
pub(crate) fn set_args(registry: &mut Registry, e: Entity, slot: &str, args: &Args) {
    let id = registry.register_blob(TEXT_ARGS_BLOB);
    let mut all = args_object(registry.blob(e, id));
    let serde_json::Value::Object(own) = args.to_json() else {
        unreachable!("arguments are a JSON object")
    };
    match slot {
        "" => {
            all.retain(|k, _| k.starts_with('@'));
            all.extend(own);
        }
        _ if own.is_empty() => {
            all.remove(slot);
        }
        _ => {
            all.insert(slot.to_string(), own.into());
        }
    }
    match all.is_empty() {
        true => registry.remove_blob(e, id),
        false => registry.set_blob(e, id, serde_json::Value::from(all).to_string().into_bytes()),
    };
}

/// Makes `to`'s key `from`'s, with the key's arguments; writes nothing when they match.
pub(crate) fn copy_key(registry: &mut Registry, from: Entity, to: Entity) {
    let key = registry.get::<UiText>(from).map_or(0, |t| t.key);
    let was = registry.get::<UiText>(to).copied();
    if was.map_or(0, |t| t.key) != key {
        registry.insert(
            to,
            (UiText {
                key,
                ..was.unwrap_or_default()
            },),
        );
    }
    let id = registry.register_blob(TEXT_ARGS_BLOB);
    if registry.blob(from, id).is_none() && registry.blob(to, id).is_none() {
        return;
    }
    let args = |e: Entity| slot_args(&args_object(registry.blob(e, id)), "");
    let (own, given) = (args(to), args(from));
    if own != given {
        set_args(registry, to, "", &given);
    }
}

/// Whether binding `slot` of the `text_args` blob `bytes` holds `args`.
fn same_args(bytes: Option<&[u8]>, slot: &str, args: &Args) -> bool {
    let given = args.to_json();
    // The bytes `set_args` wrote when the key's arguments are the only ones: nothing to parse.
    if slot.is_empty() && bytes.is_some_and(|b| b == given.to_string().as_bytes()) {
        return true;
    }
    slot_args(&args_object(bytes), slot).to_json() == given
}

/// The JSON object a `text_args` blob holds; empty when there is none.
fn args_object(bytes: Option<&[u8]>) -> serde_json::Map<String, serde_json::Value> {
    match bytes.and_then(|b| serde_json::from_slice(b).ok()) {
        Some(serde_json::Value::Object(o)) => o,
        _ => serde_json::Map::new(),
    }
}

/// The arguments of binding `slot` in `all` ("" for the key's).
fn slot_args(all: &serde_json::Map<String, serde_json::Value>, slot: &str) -> Args {
    match slot {
        "" => {
            let own = all.iter().filter(|(k, _)| !k.starts_with('@'));
            Args::from_json(&own.map(|(k, v)| (k.clone(), v.clone())).collect())
        }
        _ => all.get(slot).map_or_else(Args::default, Args::from_json),
    }
}

/// Spawns a font entity holding the font file `bytes`.
pub fn spawn_font(registry: &mut Registry, bytes: Vec<u8>) -> Entity {
    let id = registry.register_blob(FONT_DATA_BLOB);
    let e = registry.spawn((UiFont::default(),));
    registry.set_blob(e, id, bytes);
    e
}

/// Makes font entity `font` the fallback of `scripts` (a font pack).
pub fn set_scripts(registry: &mut Registry, font: Entity, scripts: &[[u8; 4]]) -> bool {
    let id = registry.register_blob(SCRIPTS_BLOB);
    registry.set_blob(font, id, scripts.concat())
}

/// Sets the fonts tried after `font`.
pub fn set_fallbacks(registry: &mut Registry, font: Entity, fallbacks: &[Entity]) -> bool {
    let id = registry.register_blob(FALLBACKS_BLOB);
    let bytes = fallbacks.iter().flat_map(|e| e.to_bits().to_le_bytes());
    registry.set_blob(font, id, bytes.collect::<Vec<u8>>())
}

/// Sets the page textures of bitmap font `font`, in page order.
pub fn set_font_pages(registry: &mut Registry, font: Entity, pages: &[Entity]) -> bool {
    let id = registry.register_blob(FONT_PAGES_BLOB);
    let bytes = pages.iter().flat_map(|e| e.to_bits().to_le_bytes());
    registry.set_blob(font, id, bytes.collect::<Vec<u8>>())
}

/// The texture of page `page` of the bitmap font loaded as `font`.
pub(crate) fn font_page(registry: &Registry, font: FontId, page: u32) -> Option<Entity> {
    let t = read(registry)?;
    let mut e = t
        .fonts
        .iter()
        .find(|(_, id)| **id == font)
        .map(|(e, _)| *e)?;
    // A variation draws from its base's pages.
    for _ in 0..t.fonts.len() {
        if let Some(bytes) = registry.blob(e, registry.blob_id(FONT_PAGES_BLOB)?) {
            return entities_of(Some(bytes)).nth(page as usize);
        }
        e = registry.get::<UiFont>(e)?.base?;
    }
    None
}

fn floats(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
    values.into_iter().flat_map(f32::to_le_bytes).collect()
}

fn read_floats(bytes: Option<&[u8]>) -> Vec<f32> {
    let words = bytes.unwrap_or(&[]).as_chunks::<4>().0;
    words.iter().map(|w| f32::from_le_bytes(*w)).collect()
}

/// Sets label `e`'s tab stops: the distances between stops, cycled.
pub fn set_tab_stops(registry: &mut Registry, e: Entity, stops: &[f32]) -> bool {
    let id = registry.register_blob(TAB_STOPS_BLOB);
    registry.set_blob(e, id, floats(stops.iter().copied()))
}

/// An outline drawn around the label's own outline and the stacked outlines inside it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StackedOutline {
    pub size: f32,
    pub color: [f32; 4],
}

impl Default for StackedOutline {
    fn default() -> Self {
        StackedOutline {
            size: 0.0,
            color: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

/// A shadow drawn behind the label's own shadow and the stacked shadows before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StackedShadow {
    pub offset: [f32; 2],
    pub color: [f32; 4],
    pub outline_size: f32,
}

impl Default for StackedShadow {
    fn default() -> Self {
        StackedShadow {
            offset: [1.0; 2],
            color: [0.0, 0.0, 0.0, 1.0],
            outline_size: 0.0,
        }
    }
}

/// Sets label settings `e`'s stacked outlines, innermost first.
pub fn set_stacked_outlines(
    registry: &mut Registry,
    e: Entity,
    outlines: &[StackedOutline],
) -> bool {
    let id = registry.register_blob(STACKED_OUTLINES_BLOB);
    let values = outlines
        .iter()
        .flat_map(|o| [o.size].into_iter().chain(o.color));
    registry.set_blob(e, id, floats(values))
}

/// Sets label settings `e`'s stacked shadows, front first.
pub fn set_stacked_shadows(registry: &mut Registry, e: Entity, shadows: &[StackedShadow]) -> bool {
    let id = registry.register_blob(STACKED_SHADOWS_BLOB);
    let values =
        (shadows.iter()).flat_map(|s| s.offset.into_iter().chain(s.color).chain([s.outline_size]));
    registry.set_blob(e, id, floats(values))
}

/// One paragraph of a node, shaped on demand.
struct Para {
    text: String,
    /// Shared with the nodes showing the same text in the same style until one reshapes it.
    paragraph: Arc<Paragraph>,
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

/// The text module cache ([`TEXT`]): the font database and font tables built from the
/// Registry, and each node's shaped paragraphs.
pub(crate) static TEXT: luna_app::Slot<TextCache> = luna_app::Slot::new();

thread_local! {
    /// The text cache this thread holds read, with its Registry's id.
    static HELD: RefCell<Option<(u64, Rc<luna_app::SlotRef<TextCache>>)>> =
        const { RefCell::new(None) };
}

/// The text cache, read for one use or from the read this thread holds.
pub(crate) enum TextRef {
    Held(Rc<luna_app::SlotRef<TextCache>>),
    Read(luna_app::SlotRef<TextCache>),
}

impl std::ops::Deref for TextRef {
    type Target = TextCache;
    fn deref(&self) -> &TextCache {
        match self {
            TextRef::Held(t) => t,
            TextRef::Read(t) => t,
        }
    }
}

/// `registry`'s text cache, unless it does not exist yet. Threads that read it for many nodes
/// hold it with [`hold`], so they do not contend for the slot.
pub(crate) fn read(registry: &Registry) -> Option<TextRef> {
    let held = HELD.with_borrow(|h| match h {
        Some((id, t)) if *id == registry.id() => Some(t.clone()),
        _ => None,
    });
    match held {
        Some(t) => Some(TextRef::Held(t)),
        None => TEXT.read(registry).map(TextRef::Read),
    }
}

/// Holds `registry`'s text cache read on this thread until the returned guard drops.
pub(crate) fn hold(registry: &Registry) -> Hold {
    let t = TEXT.read(registry).map(|t| (registry.id(), Rc::new(t)));
    Hold(HELD.replace(t))
}

/// Gives the thread back the text cache it held before (mostly none) when dropped.
pub(crate) struct Hold(Option<(u64, Rc<luna_app::SlotRef<TextCache>>)>);

impl Drop for Hold {
    fn drop(&mut self) {
        HELD.set(self.0.take());
    }
}

const NODE_SHARDS: usize = 64;
/// Shared paragraphs a shard holds before it starts over.
const SHARED_PER_SHARD: usize = 256;

/// A paragraph's text and what it is shaped with.
type SharedKey = (
    FontId,
    u32,
    String,
    std::mem::Discriminant<Direction>,
    String,
);

fn shared_key(style: &Style, text: &str) -> SharedKey {
    let d = std::mem::discriminant(&style.direction);
    (
        style.font,
        style.size.to_bits(),
        style.language.clone(),
        d,
        text.to_string(),
    )
}

pub struct TextCache {
    db: FontDb,
    default_font: FontId,
    fonts: HashMap<Entity, FontId>,
    /// Font entity → what its face was loaded from (its base).
    bases: HashMap<Entity, Option<Entity>>,
    /// Per script, the faces of the font packs for it (their `scripts` blob).
    packs: BTreeMap<[u8; 4], Vec<FontId>>,
    /// The script fallbacks set: the fonts `luna-i18n::fonts` names for the script, then its
    /// packs.
    scripts: BTreeMap<[u8; 4], Vec<FontId>>,
    /// The active language as of the last resolve: what paragraphs are shaped in.
    language: String,
    /// Bound elements: what their keys show in the active language.
    resolved: luna_ecs::EntityMap<Resolved>,
    /// `UiText`, `text_args` and `text_keys` changes.
    bind_logs: [ChangeCursor; 3],
    /// Where `LanguageChanged` was read to, once `luna.i18n` registered it.
    switches: Option<EventCursor>,
    /// Whether every binding was resolved since the cache was made.
    bound: bool,
    default_entity: Option<Entity>,
    ready: bool,
    /// By entity, in shards so nodes shaping in parallel rarely wait for each other.
    nodes: Vec<Mutex<luna_ecs::EntityMap<NodeText>>>,
    /// Shaped paragraphs by style and text, shared by the nodes that show the same text; in
    /// shards by key.
    shared: Vec<RwLock<HashMap<SharedKey, Arc<Paragraph>>>>,
    /// Paragraphs shaped since the last [`TextCache::take_shaped`].
    shaped: AtomicU32,
    font_logs: Vec<ChangeCursor>,
    data_log: ChangeCursor,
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
    tab_stops: BlobId,
    stacked_outlines: BlobId,
    stacked_shadows: BlobId,
    text_args: BlobId,
    text_keys: BlobId,
}

impl Blobs {
    fn new(registry: &mut Registry) -> Self {
        Blobs {
            text: registry.register_blob(TEXT_BLOB),
            data: registry.register_blob(FONT_DATA_BLOB),
            fallbacks: registry.register_blob(FALLBACKS_BLOB),
            scripts: registry.register_blob(SCRIPTS_BLOB),
            variations: registry.register_blob(VARIATIONS_BLOB),
            features: registry.register_blob(FEATURES_BLOB),
            tab_stops: registry.register_blob(TAB_STOPS_BLOB),
            stacked_outlines: registry.register_blob(STACKED_OUTLINES_BLOB),
            stacked_shadows: registry.register_blob(STACKED_SHADOWS_BLOB),
            text_args: registry.register_blob(TEXT_ARGS_BLOB),
            text_keys: registry.register_blob(TEXT_KEYS_BLOB),
        }
    }
}

fn track<C: Component>(registry: &mut Registry) -> ChangeCursor {
    let id = registry.register::<C>();
    registry.track_changes(id)
}

impl TextCache {
    fn new(registry: &mut Registry) -> Self {
        register(registry);
        let b = Blobs::new(registry);
        let mut db = FontDb::new();
        let default_font = db.load(OPEN_SANS.to_vec()).expect("Open Sans loads")[0];
        TextCache {
            db,
            default_font,
            fonts: HashMap::new(),
            bases: HashMap::new(),
            packs: BTreeMap::new(),
            scripts: BTreeMap::new(),
            language: String::new(),
            resolved: Default::default(),
            bind_logs: [
                track::<UiText>(registry),
                registry.track_blob_changes(b.text_args),
                registry.track_blob_changes(b.text_keys),
            ],
            switches: None,
            bound: false,
            default_entity: None,
            ready: false,
            nodes: (0..NODE_SHARDS).map(|_| Mutex::default()).collect(),
            shared: (0..NODE_SHARDS).map(|_| RwLock::default()).collect(),
            shaped: AtomicU32::new(0),
            font_logs: vec![
                track::<UiFont>(registry),
                registry.track_blob_changes(b.fallbacks),
                registry.track_blob_changes(b.scripts),
                registry.track_blob_changes(b.variations),
                registry.track_blob_changes(b.features),
            ],
            data_log: registry.track_blob_changes(b.data),
            label_log: track::<UiLabel>(registry),
            blobs: b,
        }
    }

    /// Paragraphs shaped since the last call.
    pub fn take_shaped(&self) -> u32 {
        self.shaped.swap(0, Ordering::Relaxed)
    }

    fn shared_shard(&self, key: &SharedKey) -> &RwLock<HashMap<SharedKey, Arc<Paragraph>>> {
        use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
        let h = BuildHasherDefault::<DefaultHasher>::default().hash_one(key);
        &self.shared[h as usize % NODE_SHARDS]
    }

    /// A paragraph shaped for another node with the same text and style.
    fn shared(&self, style: &Style, text: &str) -> Option<Arc<Paragraph>> {
        let key = shared_key(style, text);
        self.shared_shard(&key).read().unwrap().get(&key).cloned()
    }

    fn share(&self, style: &Style, text: &str, p: &Arc<Paragraph>) {
        let key = shared_key(style, text);
        let mut shard = self.shared_shard(&key).write().unwrap();
        // shortcut: a full shard starts over; keep the most used paragraphs if texts churn.
        if shard.len() >= SHARED_PER_SHARD {
            shard.clear();
        }
        shard.insert(key, p.clone());
    }

    fn node_shard(&self, e: Entity) -> &Mutex<luna_ecs::EntityMap<NodeText>> {
        let h = e.to_bits().wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58;
        &self.nodes[h as usize % NODE_SHARDS]
    }

    /// The font database, for reading.
    pub fn db(&self) -> &FontDb {
        &self.db
    }

    /// The face of font entity `f` when it is loaded, else the default font's.
    pub(crate) fn face(&self, f: Option<Entity>) -> FontId {
        let loaded = |f: &Entity| self.fonts.contains_key(f);
        let entity = f.filter(loaded).or(self.default_entity.filter(loaded));
        entity.map_or(self.default_font, |e| self.fonts[&e])
    }

    /// The active language.
    pub(crate) fn language(&self) -> &str {
        &self.language
    }
}

/// Bytes of font data the font database holds, each file once and a WOFF or WOFF2 file
/// decompressed, once text has been laid out.
pub fn font_data_bytes(registry: &Registry) -> Option<usize> {
    read(registry).map(|t| t.db.data_bytes())
}

/// Faces the font database loaded since the text cache was made, every face of a file counted;
/// unloading a face does not lower it, so a frame that loads no font leaves it as it was.
pub fn font_loads(registry: &Registry) -> Option<usize> {
    read(registry).map(|t| t.db.len())
}

/// Brings the text cache up to date with the Registry's font entities. Layout calls it first.
pub fn sync(registry: &mut Registry) {
    let mut t = match TEXT.take(registry) {
        Some(t) => t,
        None => TextCache::new(registry),
    };
    let mut missed = false;
    let mut read = |registry: &Registry, c: &mut ChangeCursor, out: &mut Vec<Entity>| match registry
        .read_changes(c)
    {
        Some(v) => out.extend_from_slice(v),
        None => missed = true,
    };
    let (mut fonts, mut data) = (Vec::new(), Vec::new());
    for c in &mut t.font_logs {
        read(registry, c, &mut fonts);
    }
    read(registry, &mut t.data_log, &mut data);
    let mut labels = Vec::new();
    read(registry, &mut t.label_log, &mut labels);
    {
        if missed {
            for shard in &t.nodes {
                let mut nodes = shard.lock().unwrap();
                nodes.retain(|&e, _| registry.get::<UiLabel>(e).is_some());
            }
        }
        for e in labels {
            if registry.get::<UiLabel>(e).is_none() {
                t.node_shard(e).lock().unwrap().remove(&e);
            }
        }
    }
    let full = missed || !t.ready;
    if full || !fonts.is_empty() || !data.is_empty() {
        sync_fonts(registry, &mut t, &data, full);
    }
    t.ready = true;
    let s = crate::all::<UiSettings>(registry).first().map(|(_, s)| *s);
    t.default_entity = s.unwrap_or_default().default_font;
    resolve_bindings(registry, &mut t);
    sync_fallbacks(registry, &mut t);
    TEXT.put(registry, t);
}

/// Sets the fallbacks of every text: the fonts `luna-i18n::fonts` names for the active
/// language, then for the other listed languages in list order; per script, the fonts named
/// for it, then its packs. When they change every text is measured and drawn again, though its
/// own text and fonts stayed.
fn sync_fallbacks(registry: &mut Registry, t: &mut TextCache) {
    let records = luna_app::state_blob(registry, luna_i18n::I18N, luna_i18n::FONTS_BLOB);
    let records = records.unwrap_or_default();
    // Most UIs name no fonts per language or script: nothing to set, nothing to clear.
    if records.is_empty()
        && t.packs.is_empty()
        && t.scripts.is_empty()
        && t.db.language_fallbacks().is_empty()
    {
        return;
    }
    let mut named: Vec<(u32, FontId)> = vec![];
    let mut scripts: BTreeMap<[u8; 4], Vec<FontId>> = BTreeMap::new();
    for r in records.as_chunks::<16>().0 {
        let e = Entity::from_bits(u64::from_le_bytes(r[..8].try_into().unwrap()));
        let Some(&id) = e.and_then(|e| t.fonts.get(&e)) else {
            continue;
        };
        match u32::from_le_bytes(r[8..12].try_into().unwrap()) {
            0 => scripts
                .entry(r[12..].try_into().unwrap())
                .or_default()
                .push(id),
            language => named.push((language, id)),
        }
    }
    let mut fallbacks: Vec<FontId> = vec![];
    if !named.is_empty() {
        let listed = luna_i18n::languages(registry);
        let rank = |symbol: u32| {
            let language = registry.symbol_name(Symbol(symbol))?;
            match language == t.language {
                true => Some(0),
                false => Some(listed.iter().position(|l| l == language)? + 1),
            }
        };
        let mut ranked: Vec<(usize, FontId)> = (named.into_iter())
            .filter_map(|(language, id)| Some((rank(language)?, id)))
            .collect();
        ranked.sort_by_key(|&(rank, _)| rank);
        for (_, id) in ranked {
            if !fallbacks.contains(&id) {
                fallbacks.push(id);
            }
        }
    }
    for (script, packs) in &t.packs {
        let fonts = scripts.entry(*script).or_default();
        for &id in packs {
            if !fonts.contains(&id) {
                fonts.push(id);
            }
        }
    }
    let db = &mut t.db;
    let mut changed = db.language_fallbacks() != fallbacks;
    if changed {
        db.set_language_fallbacks(&fallbacks);
    }
    for script in t.scripts.keys().filter(|s| !scripts.contains_key(*s)) {
        db.set_script_fallbacks(*script, &[]);
        changed = true;
    }
    for (script, fonts) in &scripts {
        if db.script_fallbacks(*script) != fonts {
            db.set_script_fallbacks(*script, fonts);
            changed = true;
        }
    }
    t.scripts = scripts;
    // Writing a font again tells layout, drawing and line edits that every text's fonts
    // changed; sync skips its own write.
    if changed && let Some(&e) = t.fonts.keys().next() {
        registry.get_mut::<UiFont>(e);
        let _ = registry.read_changes(&mut t.font_logs[0]);
    }
}

/// What an element's bindings show in the active language; `None` where nothing is bound.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Resolved {
    pub key: Option<String>,
    pub tooltip: Option<String>,
    pub name: Option<String>,
    /// A tree item's cells or a tree's column titles, per column.
    pub columns: Vec<Option<String>>,
}

impl Resolved {
    fn is_empty(&self) -> bool {
        self == &Resolved::default()
    }
}

/// `f` of what `e`'s bindings show, when it has any and the text cache exists.
pub(crate) fn resolved<T>(
    registry: &Registry,
    e: Entity,
    f: impl FnOnce(&Resolved) -> T,
) -> Option<T> {
    read(registry)?.resolved.get(&e).map(f)
}

/// Resolves the bindings that changed, and every binding when the language changed or its
/// tables were read again. Layout runs it first, and again before it syncs the text cache, so
/// what the frame's syncs bound shows in the same frame.
pub(crate) fn resolve(registry: &mut Registry) {
    let mut t = match TEXT.take(registry) {
        Some(t) => t,
        None => TextCache::new(registry),
    };
    resolve_bindings(registry, &mut t);
    TEXT.put(registry, t);
}

fn resolve_bindings(registry: &mut Registry, t: &mut TextCache) {
    let mut all = !t.bound;
    let mut changed: Vec<Entity> = vec![];
    for c in &mut t.bind_logs {
        match registry.read_changes(c) {
            Some(list) => changed.extend_from_slice(list),
            None => all = true,
        }
    }
    let language = luna_i18n::language(registry);
    all |= language != t.language;
    t.language = language;
    match &mut t.switches {
        Some(c) => {
            all |= registry
                .read_events(c)
                .map_or(true, |mut e| e.next().is_some())
        }
        None => {
            if let Some(id) = registry.channel_id(LanguageChanged::NAME) {
                t.switches = Some(registry.channel_cursor(id));
                all = true;
            }
        }
    }
    if all {
        t.bound = true;
        changed.extend(t.resolved.keys().copied());
        changed.extend(crate::all::<UiText>(registry).into_iter().map(|(e, _)| e));
        let mut trees: Vec<Entity> = crate::all::<crate::widgets::tree::UiTreeItem>(registry)
            .into_iter()
            .map(|(e, _)| e)
            .collect();
        trees.extend(
            crate::all::<crate::widgets::tree::UiTree>(registry)
                .iter()
                .map(|(e, _)| *e),
        );
        changed.extend(
            trees
                .into_iter()
                .filter(|&e| registry.blob(e, t.blobs.text_keys).is_some()),
        );
    }
    changed.sort_unstable();
    changed.dedup();
    let mut touched = vec![];
    for e in changed {
        let now = resolve_one(registry, t.blobs, e);
        let was = match now.is_empty() {
            true => t.resolved.remove(&e),
            false => t.resolved.insert(e, now.clone()),
        };
        if was.unwrap_or_default() != now {
            touched.push(e);
        }
    }
    // Writing the binding (or the tree item) again tells layout, drawing and accessibility to
    // take the new text; the resolver skips its own writes.
    for e in touched {
        if registry.get_mut::<UiText>(e).is_none() {
            registry.get_mut::<crate::widgets::tree::UiTreeItem>(e);
        }
    }
    let _ = registry.read_changes(&mut t.bind_logs[0]);
}

/// The message keys bound in `registry`, for `i18n.check`: each `UiText`'s, each tree column's
/// through `text_keys`, and the message arguments of their `text_args`, with the entity that
/// binds it (by its `Name`, else its bits), in entity order. Reads only components that are
/// registered.
pub(crate) fn bound_keys(registry: &mut Registry) -> Vec<(String, String)> {
    use luna_ecs::Component;
    let registered = |r: &Registry, name: &str| r.component_id_by_name(name).is_some();
    let mut bound: Vec<(Entity, Vec<String>)> = Vec::new();
    if registered(registry, UiText::NAME) {
        for (e, t) in crate::all::<UiText>(registry) {
            let keys = [t.key, t.tooltip, t.name].into_iter().filter(|s| *s != 0);
            let keys = keys.map(|s| {
                registry
                    .symbol_name(Symbol(s))
                    .unwrap_or_default()
                    .to_string()
            });
            bound.push((e, keys.collect()));
        }
    }
    if let Some(blob) = registry.blob_id(TEXT_KEYS_BLOB) {
        let mut trees = Vec::new();
        if registered(registry, crate::widgets::tree::UiTreeItem::NAME) {
            let items = crate::all::<crate::widgets::tree::UiTreeItem>(registry);
            trees.extend(items.into_iter().map(|(e, _)| e));
        }
        if registered(registry, crate::widgets::tree::UiTree::NAME) {
            let all = crate::all::<crate::widgets::tree::UiTree>(registry);
            trees.extend(all.into_iter().map(|(e, _)| e));
        }
        for e in trees {
            let keys = registry.blob(e, blob).unwrap_or_default();
            let keys = keys.split(|&c| c == 0).filter(|k| !k.is_empty());
            bound.push((
                e,
                keys.map(|k| String::from_utf8_lossy(k).into_owned())
                    .collect(),
            ));
        }
    }
    // In entity order, whatever order the queries found them in.
    bound.sort_by_key(|(e, _)| e.to_bits());
    let args = registry.blob_id(TEXT_ARGS_BLOB);
    let mut out = Vec::new();
    for (e, mut keys) in bound {
        // A message argument (`{"key": id}`) of the key's arguments or of a slot's (`@tooltip`).
        let all = args_object(args.and_then(|b| registry.blob(e, b)));
        let message = |v: &serde_json::Value| match v.as_object() {
            Some(o) if o.len() == 1 => o
                .get("key")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
            _ => None,
        };
        for (name, v) in &all {
            match (name.starts_with('@'), v.as_object()) {
                (true, Some(slot)) => keys.extend(slot.values().filter_map(message)),
                _ => keys.extend(message(v)),
            }
        }
        let name = registry.get::<luna_scene::Name>(e);
        let at = match name.and_then(|n| registry.symbol_name(Symbol(n.name))) {
            Some(n) => format!("entity {n}"),
            None => format!("entity {}", e.to_bits()),
        };
        out.extend(keys.into_iter().map(|k| (at.clone(), k)));
    }
    out
}

/// `e`'s bindings resolved in the active language.
fn resolve_one(registry: &Registry, b: Blobs, e: Entity) -> Resolved {
    let ui = registry.get::<UiText>(e).copied().unwrap_or_default();
    let all = args_object(registry.blob(e, b.text_args));
    let text = |key: &str, slot: &str| message(registry, key, slot_args(&all, slot));
    let symbol = |s: u32, slot: &str| {
        let name = registry.symbol_name(Symbol(s)).filter(|k| !k.is_empty());
        name.filter(|_| s != 0).map(|k| text(k, slot))
    };
    let keys = registry.blob(e, b.text_keys).unwrap_or_default();
    let columns = match keys.is_empty() {
        true => vec![],
        false => (keys.split(|&c| c == 0).enumerate())
            .map(|(c, k)| {
                let slot = format!("@{c}");
                (!k.is_empty()).then(|| text(&String::from_utf8_lossy(k), &slot))
            })
            .collect(),
    };
    Resolved {
        key: symbol(ui.key, ""),
        tooltip: symbol(ui.tooltip, "@tooltip"),
        name: symbol(ui.name, "@name"),
        columns,
    }
}

fn sync_fonts(registry: &mut Registry, t: &mut TextCache, data: &[Entity], all: bool) {
    let b = t.blobs;
    let entities: BTreeMap<Entity, UiFont> = crate::all::<UiFont>(registry).into_iter().collect();
    let db = &mut t.db;
    // A face no font has any more keeps no data; fonts without a file share the built-in one.
    let default = t.default_font;
    let drop_face = |db: &mut FontDb, id: FontId| {
        if id != default {
            db.unload(id);
        }
    };
    for (_, gone) in t.fonts.extract_if(|e, _| !entities.contains_key(e)) {
        drop_face(db, gone);
    }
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
            None => match registry.blob(e, b.data) {
                // A font without a file is the built-in face.
                None => t.default_font,
                Some(data) => match db.load(data.to_vec()) {
                    Ok(faces) => {
                        let face = faces.get(f.face as usize).copied();
                        // The file's other faces (a collection's) are no font's.
                        for &other in faces.iter().filter(|&&o| Some(o) != face) {
                            drop_face(db, other);
                        }
                        match face {
                            Some(id) => id,
                            None => {
                                log::warn!("font {} has no face {}", e.to_bits(), f.face);
                                continue;
                            }
                        }
                    }
                    Err(err) => {
                        log::warn!("font {} does not load: {err:?}", e.to_bits());
                        continue;
                    }
                },
            },
        };
        if let Some(old) = t.fonts.insert(e, id).filter(|&old| old != id) {
            drop_face(db, old);
        }
        t.bases.insert(e, f.base);
        reloaded.push(e);
    }
    for (&e, f) in &entities {
        let Some(&id) = t.fonts.get(&e) else { continue };
        let mut s = match f.base.and_then(|b| t.fonts.get(&b)) {
            Some(&base) => db.settings(base).clone(),
            None => FontSettings::default(),
        };
        apply(&mut s, f, registry, e, b);
        if *db.settings(id) != s {
            db.set_settings(id, s);
        }
        let fallbacks: Vec<FontId> = entities_of(registry.blob(e, b.fallbacks))
            .filter_map(|f| t.fonts.get(&f).copied())
            .collect();
        if db.fallbacks(id) != fallbacks
            && let Err(err) = db.set_fallbacks(id, &fallbacks)
        {
            log::warn!("fallbacks of font {}: {err:?}", e.to_bits());
        }
    }
    t.packs.clear();
    for &e in entities.keys() {
        if let (Some(&id), Some(tags)) = (t.fonts.get(&e), registry.blob(e, b.scripts)) {
            for tag in tags.as_chunks::<4>().0 {
                t.packs.entry(*tag).or_default().push(id);
            }
        }
    }
}

fn entities_of(bytes: Option<&[u8]>) -> impl Iterator<Item = Entity> + '_ {
    let words = bytes.unwrap_or(&[]).as_chunks::<8>().0;
    words
        .iter()
        .filter_map(|w| Entity::from_bits(u64::from_le_bytes(*w)))
}

fn apply(s: &mut FontSettings, f: &UiFont, registry: &Registry, e: Entity, b: Blobs) {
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
    let records = |id: BlobId| {
        registry
            .blob(e, id)
            .unwrap_or(&[])
            .as_chunks::<8>()
            .0
            .to_vec()
    };
    let tag = |r: &[u8; 8]| [r[0], r[1], r[2], r[3]];
    let word = |r: &[u8; 8]| [r[4], r[5], r[6], r[7]];
    if registry.blob(e, b.variations).is_some() {
        s.variations = (records(b.variations).iter())
            .map(|r| (tag(r), f32::from_le_bytes(word(r))))
            .collect();
    }
    if registry.blob(e, b.features).is_some() {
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

/// What a label draws with.
#[derive(Clone, Debug)]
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
    pub outline_size: f32,
    pub outline_color: [f32; 4],
    pub shadow_color: [f32; 4],
    pub shadow_offset: [f32; 2],
    pub shadow_outline_size: f32,
    pub stacked_outlines: Vec<StackedOutline>,
    pub stacked_shadows: Vec<StackedShadow>,
}

/// The theme items a label's text reads.
mod items {
    use crate::style::{DATA_COLOR as C, DATA_CONSTANT as K, DATA_FONT, DATA_FONT_SIZE, Item};
    pub(super) static FONT: Item = Item::new(DATA_FONT, "font");
    pub(super) static FONT_SIZE: Item = Item::new(DATA_FONT_SIZE, "font_size");
    pub(super) static FONT_COLOR: Item = Item::new(C, "font_color");
    pub(super) static OUTLINE_COLOR: Item = Item::new(C, "font_outline_color");
    pub(super) static SHADOW_COLOR: Item = Item::new(C, "font_shadow_color");
    pub(super) static LINE_SPACING: Item = Item::new(K, "line_spacing");
    pub(super) static PARAGRAPH_SPACING: Item = Item::new(K, "paragraph_spacing");
    pub(super) static OUTLINE_SIZE: Item = Item::new(K, "outline_size");
    pub(super) static SHADOW_X: Item = Item::new(K, "shadow_offset_x");
    pub(super) static SHADOW_Y: Item = Item::new(K, "shadow_offset_y");
    pub(super) static SHADOW_OUTLINE: Item = Item::new(K, "shadow_outline_size");
}

fn label_style(registry: &Registry, t: &TextCache, e: Entity, label: &UiLabel) -> LabelStyle {
    let settings = (label.settings).and_then(|s| Some((s, *registry.get::<UiLabelSettings>(s)?)));
    // A list item's text takes its list's theme.
    let src = crate::widgets::item_list::style_source(registry, e)
        .or_else(|| crate::widgets::tree_view::style_source(registry, e))
        .or_else(|| crate::widgets::text_edit::draw::style_source(registry, e))
        .unwrap_or(e);
    let theme = |item| style::item_value(registry, src, item);
    let loaded = |f: &Entity| t.fonts.contains_key(f);
    let entity = (settings.and_then(|(_, s)| s.font).filter(loaded))
        .or(theme(&items::FONT).entity().filter(loaded))
        .or(t.default_entity.filter(loaded));
    let f = entity.and_then(|e| registry.get::<UiFont>(e).copied());
    let int = |item| theme(item).int() as f32;
    let color = |item| theme(item).color();
    let state_color = crate::widgets::button::text_color(registry, e)
        .or_else(|| crate::widgets::item_list::text_color(registry, e))
        .or_else(|| crate::widgets::tree_view::text_color(registry, e));
    // A button's text has no shadows and its colour follows its state.
    let plain = state_color.is_none();
    let base = LabelStyle {
        font: entity.map_or(t.default_font, |e| t.fonts[&e]),
        size: int(&items::FONT_SIZE),
        color: state_color.unwrap_or_else(|| color(&items::FONT_COLOR)),
        line_spacing: int(&items::LINE_SPACING),
        paragraph_spacing: if plain {
            int(&items::PARAGRAPH_SPACING)
        } else {
            0.0
        },
        oversampling: f.map_or(0.0, |f| f.oversampling),
        antialiasing: f.map_or(AA_GRAY, |f| f.antialiasing),
        msdf: f.is_some_and(|f| f.msdf),
        outline_size: int(&items::OUTLINE_SIZE),
        outline_color: color(&items::OUTLINE_COLOR),
        shadow_color: if plain {
            color(&items::SHADOW_COLOR)
        } else {
            [0.0; 4]
        },
        shadow_offset: if plain {
            [int(&items::SHADOW_X), int(&items::SHADOW_Y)]
        } else {
            [0.0; 2]
        },
        shadow_outline_size: if plain {
            int(&items::SHADOW_OUTLINE)
        } else {
            0.0
        },
        stacked_outlines: vec![],
        stacked_shadows: vec![],
    };
    if !plain {
        return base;
    }
    let Some((se, s)) = settings else {
        return base;
    };
    let floats = |id: BlobId| read_floats(registry.blob(se, id));
    // With settings every value is theirs; only the font falls back to the theme's.
    LabelStyle {
        size: s.font_size,
        color: s.font_color,
        line_spacing: s.line_spacing,
        paragraph_spacing: s.paragraph_spacing,
        outline_size: s.outline_size,
        outline_color: s.outline_color,
        shadow_color: s.shadow_color,
        shadow_offset: s.shadow_offset,
        shadow_outline_size: s.shadow_size,
        stacked_outlines: (floats(t.blobs.stacked_outlines).as_chunks::<5>().0.iter())
            .map(|r| StackedOutline {
                size: r[0],
                color: [r[1], r[2], r[3], r[4]],
            })
            .collect(),
        stacked_shadows: (floats(t.blobs.stacked_shadows).as_chunks::<7>().0.iter())
            .map(|r| StackedShadow {
                offset: [r[0], r[1]],
                color: [r[2], r[3], r[4], r[5]],
                outline_size: r[6],
            })
            .collect(),
        ..base
    }
}

/// How glyphs of font entity `font` rasterize (its oversampling, antialiasing and MSDF); the
/// glyphs carry their own faces, sizes and colours.
pub(crate) fn raster_style(registry: &Registry, t: &TextCache, font: Option<Entity>) -> LabelStyle {
    let f = font.and_then(|e| registry.get::<UiFont>(e).copied());
    LabelStyle {
        font: t.face(font),
        size: DEFAULT_FONT_SIZE,
        color: [1.0; 4],
        line_spacing: 0.0,
        paragraph_spacing: 0.0,
        oversampling: f.map_or(0.0, |f| f.oversampling),
        antialiasing: f.map_or(AA_GRAY, |f| f.antialiasing),
        msdf: f.is_some_and(|f| f.msdf),
        outline_size: 0.0,
        outline_color: [0.0; 4],
        shadow_color: [0.0; 4],
        shadow_offset: [0.0; 2],
        shadow_outline_size: 0.0,
        stacked_outlines: vec![],
        stacked_shadows: vec![],
    }
}

/// The width of `s` and the font's height in node `e`'s theme `font` and `font_size` (Godot's
/// `get_string_size` width and `get_height`); `None` before the text cache exists.
pub(crate) fn string_size(registry: &Registry, e: Entity, s: &str) -> Option<[f32; 2]> {
    let (t, font, size) = theme_font(registry, e)?;
    let db = t.db();
    let height = db.metrics(font, size).height;
    if s.is_empty() {
        return Some([0.0, height]);
    }
    let mut p = Paragraph::new();
    p.add_text(s, TextStyle::new(font, size));
    Some([p.shape(db).width, height])
}

/// The text cache with the face and size of node `e`'s theme `font` and `font_size`; `None`
/// before the cache exists.
pub(crate) fn theme_font(registry: &Registry, e: Entity) -> Option<(TextRef, FontId, f32)> {
    let t = read(registry)?;
    let loaded = |f: &Entity| t.fonts.contains_key(f);
    let entity = (style::item_value(registry, e, &items::FONT).entity())
        .filter(loaded)
        .or(t.default_entity.filter(loaded));
    let font = entity.map_or(t.default_font, |f| t.fonts[&f]);
    let size = style::item_value(registry, e, &items::FONT_SIZE).int() as f32;
    Some((t, font, size))
}

/// The text a label shows: its key resolved, else its `text` blob.
fn shown_text(registry: &Registry, t: &TextCache, e: Entity) -> String {
    match t.resolved.get(&e).and_then(|r| r.key.as_ref()) {
        Some(s) => s.clone(),
        None => String::from_utf8_lossy(registry.blob(e, t.blobs.text).unwrap_or(&[])).into_owned(),
    }
}

/// A label's shaped paragraphs and what it draws them with.
pub(crate) struct Shaped {
    pub label: UiLabel,
    pub style: LabelStyle,
    /// Each paragraph's first character in the shown text, and the paragraph, shaped.
    pub paras: Vec<(u32, Arc<Paragraph>)>,
    /// Characters of the shown text (before uppercasing and cutting).
    pub chars: u32,
    /// Characters that show (-1: all) and their fraction of `chars`.
    pub visible: i32,
    pub ratio: f32,
    /// Distances between tab stops.
    pub tab_stops: Vec<f32>,
}

/// Shapes `e`'s paragraphs, reusing those whose text and style did not change.
pub(crate) fn shape(registry: &Registry, e: Entity) -> Option<Shaped> {
    let t = read(registry)?;
    let label = registry.get::<UiLabel>(e).copied()?;
    let style = label_style(registry, &t, e, &label);
    let shown = shown_text(registry, &t, e);
    let chars = shown.chars().count() as u32;
    // Characters win over the ratio; a ratio below 1 picks whole characters.
    let (visible, ratio) = if label.visible_characters >= 0 {
        let n = label.visible_characters;
        (
            n,
            if chars == 0 {
                1.0
            } else {
                n as f32 / chars as f32
            },
        )
    } else if label.visible_ratio < 1.0 {
        let r = label.visible_ratio.max(0.0);
        ((chars as f32 * r) as i32, r)
    } else {
        (-1, 1.0)
    };
    let mut text = match label.uppercase {
        true => luna_text::to_upper(&shown, Some(t.language.as_str()).filter(|l| !l.is_empty())),
        false => shown,
    };
    if visible >= 0 && label.visible_behavior == VC_CHARS_BEFORE_SHAPING {
        text = text.chars().take(visible as usize).collect();
    }
    let rtl = registry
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
    let old = t.node_shard(e).lock().unwrap().remove(&e);
    let mut old = old.filter(|o| o.style == key).map_or(vec![], |o| o.paras);
    let paras: Vec<Para> = text
        .split('\n')
        .map(|s| match old.iter().position(|p| p.text == s) {
            Some(i) => old.swap_remove(i),
            None => {
                let paragraph = t.shared(&key, s).unwrap_or_else(|| {
                    let mut paragraph = Paragraph::new();
                    let mut ts = TextStyle::new(key.font, key.size);
                    ts.language = Some(key.language.clone()).filter(|l| !l.is_empty());
                    paragraph.add_text(s, ts);
                    paragraph.set_direction(key.direction);
                    Arc::new(paragraph)
                });
                Para {
                    text: s.to_string(),
                    paragraph,
                }
            }
        })
        .collect();
    let mut node = NodeText { style: key, paras };
    let mut out = Vec::with_capacity(node.paras.len());
    let mut start = 0;
    for p in &mut node.paras {
        if p.paragraph.is_stale(db) {
            t.shaped.fetch_add(1, Ordering::Relaxed);
            Arc::make_mut(&mut p.paragraph).shape(db);
            t.share(&node.style, &p.text, &p.paragraph);
        }
        out.push((start, p.paragraph.clone()));
        start += p.text.chars().count() as u32 + 1;
    }
    t.node_shard(e).lock().unwrap().insert(e, node);
    Some(Shaped {
        label,
        style,
        paras: out,
        chars,
        visible,
        ratio,
        tab_stops: read_floats(registry.blob(e, t.blobs.tab_stops)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_text_cache_serves_its_registry_on_its_thread_until_the_hold_ends() {
        let (mut registry, mut other) = (Registry::new(), Registry::new());
        let _owners = (TEXT.own(&registry, None), TEXT.own(&other, None));
        sync(&mut registry);
        sync(&mut other);
        {
            let _hold = hold(&registry);
            assert!(matches!(read(&registry), Some(TextRef::Held(_))));
            assert!(matches!(read(&other), Some(TextRef::Read(_))));
            let elsewhere = std::thread::scope(|s| {
                s.spawn(|| matches!(read(&registry), Some(TextRef::Read(_))))
                    .join()
                    .unwrap()
            });
            assert!(elsewhere);
        }
        assert!(matches!(read(&registry), Some(TextRef::Read(_))));
        // Taken and put back by a sync, which a read still held would forbid.
        sync(&mut registry);
    }
}
