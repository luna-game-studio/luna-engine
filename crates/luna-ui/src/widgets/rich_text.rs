//! Rich text labels (`rich_text_label`, Godot's `RichTextLabel`): a `luna_text::rich` document
//! built from the `text` blob (BBCode with `bbcode`) or through the push / pop API, laid out in
//! paragraphs, sized to its content with `fit_content`, scrolled by its `v_scroll` part.
//!
//! The document lives in the module cache [`UiRichDocs`] (with its layout cache). Writing
//! the `text` blob replaces it, as Godot's `set_text`; while the API edited it, a change of the
//! paragraph defaults only lays it out again instead of parsing the text again. With
//! `threaded`, layout runs in the background: a budget of characters per frame, the finished
//! paragraphs drawn meanwhile, `finished` once all are laid out.
//!
//! Drawing is in `rich_text_draw.rs`, links, selection and the context menu in
//! `rich_text_input.rs`, images and fonts by asset path in `rich_text_assets.rs`.

use std::collections::HashMap;
use std::sync::Mutex;

use luna_ecs::{Entity, EventCursor, Registry, Symbol, component};
use luna_platform_module::{INPUT_CAUSE_AGENT, INPUT_PAN, INPUT_PRESSED, INPUT_WHEEL, InputEvent};
use luna_text::rich::{
    Align, BbcodeEnv, FontResolver, ImageResolver, ItemKind, LayoutEnv, ParagraphItem, RichDoc,
    RichLayout, StParser, TextDir,
};
use luna_text::{BreakFlags, FontId};

use crate::draw::UiTexture;
use crate::style::{
    DATA_COLOR, DATA_CONSTANT, DATA_FONT, DATA_FONT_SIZE, DATA_ICON, DATA_STYLEBOX, SIDE_BOTTOM,
    StyleBox, value,
};
use crate::text::{self, TAB_STOPS_BLOB, TextCache};
use crate::widgets::range::{self, UiRange};
use crate::*;

#[path = "rich_text_assets.rs"]
mod assets;
#[path = "rich_text_draw.rs"]
mod draw;
#[path = "rich_text_input.rs"]
mod input_;

pub use draw::{RICH_FX_BLOB, RICH_FX_ENV_BLOB, RichFxGlyph, UiTextEffect};
pub(crate) use draw::{drawing, front, text_draws};
pub(crate) use input_::tooltip;
pub use input_::{
    RICH_MENU_COPY, RICH_MENU_SELECT_ALL, rich_text_deselect, rich_text_is_menu_visible,
    rich_text_menu_option, rich_text_select_all, rich_text_selected_text,
};

/// Characters a label lays out per frame while it lays out in the background.
const BACKGROUND_BUDGET: u32 = 4096;

/// The vertical scroll bar part of a rich text label.
pub const RICH_V_SCROLL_PART: &str = "v_scroll";
/// Text `luna.ui.rich_text.v1` `append_text` appends (BBCode with `bbcode`), UTF-8.
pub const RICH_APPEND_BLOB: &str = "luna-ui::rich_append";
/// Text `luna.ui.rich_text.v1` `selected_text` writes (UTF-8).
pub const RICH_SELECTED_BLOB: &str = "luna-ui::rich_selected";
/// The image and font assets a rich text label's last parse found by path, as entity bits
/// (`u64` little endian): they stay loaded while the label shows them.
pub const RICH_ASSETS_BLOB: &str = "luna-ui::rich_assets";

component! {
    /// A rich text label (Godot's `RichTextLabel`): its text is the `text` blob, BBCode with
    /// `bbcode`; `tab_stops` blob holds its default tab stops. `h_align`, `text_direction`,
    /// `justification`, `language` (a symbol; 0 is the active language), `st_parser` and the
    /// tab stops are the defaults of paragraphs without their own; `autowrap` (`AUTOWRAP_*`) and
    /// `trim_flags` break lines; `tab_size` spaces make an indent level and a tab without tab
    /// stops; `v_align` places short content; `fit_content` makes the content the minimum;
    /// `scroll_active` shows the scroll bar when the content is taller; `scroll_following`
    /// keeps the end in view while the reader is at it. `selection_enabled` lets the pointer
    /// select (and takes focus by clicks and keys), `context_menu` opens the Copy / Select All
    /// menu, `shortcut_keys` copy and select all with keys, `deselect_on_focus_loss` drops the
    /// selection when the focus leaves; `meta_underlined` and `hint_underlined` underline links
    /// and hints; `threaded` lays out in the background, showing a loading bar after
    /// `progress_bar_delay` milliseconds (0 or less: never).
    pub struct UiRichText {
        pub language: u32,
        pub tab_size: i32,
        pub justification: u16,
        pub trim_flags: u16,
        pub autowrap: u8,
        pub h_align: u8,
        pub v_align: u8,
        pub text_direction: u8,
        pub st_parser: u8,
        pub bbcode: bool,
        pub fit_content: bool,
        pub scroll_active: bool,
        pub scroll_following: bool,
        pub selection_enabled: bool,
        pub context_menu: bool,
        pub shortcut_keys: bool,
        pub deselect_on_focus_loss: bool,
        pub meta_underlined: bool,
        pub hint_underlined: bool,
        pub threaded: bool,
        pub progress_bar_delay: i32,
    }
}

impl Default for UiRichText {
    fn default() -> Self {
        Self {
            language: 0,
            tab_size: 4,
            justification: text::DEFAULT_JUSTIFICATION,
            trim_flags: text::DEFAULT_TRIM_FLAGS,
            autowrap: text::AUTOWRAP_WORD_SMART,
            h_align: text::ALIGN_LEFT,
            v_align: text::VALIGN_TOP,
            text_direction: text::TEXT_DIR_AUTO,
            st_parser: 0,
            bbcode: false,
            fit_content: false,
            scroll_active: true,
            scroll_following: false,
            selection_enabled: false,
            context_menu: false,
            shortcut_keys: true,
            deselect_on_focus_loss: true,
            meta_underlined: true,
            hint_underlined: true,
            threaded: false,
            progress_bar_delay: 1000,
        }
    }
}

component! {
    /// A rich text label's layout, written by `luna.ui`: the content's size, the scroll
    /// position, the width lines wrap at, wrapped lines, paragraphs, characters, whether it
    /// follows the end and whether the scroll bar shows; the `selection` (Godot's
    /// `get_selection_from` and `get_selection_to`: first and last character, -1 for none),
    /// the `hovered` link item (-1 for none), the effects' time `fx_time` (seconds), how much
    /// is laid out (`loaded`, 1 when finished) and the context `menu` once made.
    pub struct UiRichTextState {
        pub content: [f32; 2],
        pub scroll: f32,
        pub wrap: f32,
        pub lines: u32,
        pub paragraphs: u32,
        pub chars: u32,
        pub following: bool,
        pub bar: bool,
        pub selection: [i32; 2],
        pub hovered: i32,
        pub fx_time: f32,
        pub loaded: f32,
        pub menu: Option<Entity>,
    }
}

impl Default for UiRichTextState {
    fn default() -> Self {
        Self {
            content: [0.0; 2],
            scroll: 0.0,
            wrap: 0.0,
            lines: 0,
            paragraphs: 0,
            chars: 0,
            following: false,
            bar: false,
            selection: [-1; 2],
            hovered: -1,
            fx_time: 0.0,
            loaded: 1.0,
            menu: None,
        }
    }
}

/// What parsing the text reads besides the text.
#[derive(Clone, Default, PartialEq)]
struct Defaults {
    bbcode: bool,
    h_align: u8,
    text_direction: u8,
    justification: u16,
    language: u32,
    st_parser: u8,
    tab_stops: Vec<f32>,
}

struct Node {
    doc: RichDoc,
    layout: RichLayout,
    /// The text and defaults the document was parsed from.
    text: Option<String>,
    defaults: Defaults,
    /// Paragraphs were shaped since `finished` was last emitted.
    shaped: bool,
    /// Every paragraph is laid out.
    done: bool,
    /// Characters a background layout may still shape this frame, and when it started
    /// (seconds).
    budget: u32,
    loading_since: f64,
    /// The last paint's glyphs and front, until the paint takes them.
    painted: Option<draw::Painted>,
    click: input_::Click,
    /// The focus as of the last frame, and whether selecting was on.
    focused: bool,
    selectable: bool,
    /// The asset paths the last parse found no imported asset at.
    missed: Vec<String>,
}

impl Node {
    fn new() -> Self {
        Node {
            doc: RichDoc::new(),
            layout: RichLayout::default(),
            text: None,
            defaults: Defaults::default(),
            shaped: false,
            done: true,
            budget: 0,
            loading_since: 0.0,
            painted: None,
            click: input_::Click::default(),
            focused: false,
            selectable: false,
            missed: vec![],
        }
    }
}

/// Rich text documents and their layouts, by node, while `luna.ui` runs.
pub(crate) static RICH_DOCS: luna_app::ModuleCache<UiRichDocs> = luna_app::ModuleCache::new();

/// Rich text documents and their layouts, by node (the module cache [`RICH_DOCS`]).
#[derive(Default)]
pub struct UiRichDocs {
    nodes: Mutex<HashMap<Entity, Node>>,
    /// Where reading the frame's events for context menu items left off.
    events: Mutex<Option<EventCursor>>,
    /// The imported assets image and font paths name.
    assets: Mutex<assets::Assets>,
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiRichText>();
    registry.register::<UiRichTextState>();
    registry.register::<UiTextEffect>();
    registry.register_blob(RICH_APPEND_BLOB);
    registry.register_blob(RICH_SELECTED_BLOB);
    registry.register_blob(RICH_ASSETS_BLOB);
    registry.register_blob(RICH_FX_BLOB);
    registry.register_blob(RICH_FX_ENV_BLOB);
}

/// Seconds of the frame clock.
fn now(registry: &Registry) -> f64 {
    registry
        .find_singleton(luna_ecs::CORE)
        .and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.elapsed)
}

/// How much of node `n`'s document is laid out, 0 to 1.
fn loaded(n: &Node) -> f32 {
    match n.doc.paragraph_count() {
        _ if n.done => 1.0,
        0 => 1.0,
        c => n.layout.paras.len() as f32 / c as f32,
    }
}

/// Defines the kind `rich_text_label` when it is missing, with Godot's defaults.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "rich_text_label", "RichTextLabel") {
        let canvas = UiCanvas {
            clip_contents: true,
            ..UiCanvas::default()
        };
        let focus = UiFocus {
            mode: crate::input::FOCUS_ACCESSIBILITY,
            ..UiFocus::default()
        };
        let st = UiRichTextState::default();
        registry.insert(e, (UiRichText::default(), st, canvas, focus));
    }
}

const FONTS: [&str; 5] = [
    "normal_font",
    "bold_font",
    "italics_font",
    "bold_italics_font",
    "mono_font",
];
const SIZES: [&str; 5] = [
    "normal_font_size",
    "bold_font_size",
    "italics_font_size",
    "bold_italics_font_size",
    "mono_font_size",
];

/// The theme items a rich text label reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    registry
        .get::<UiRichText>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_STYLEBOX, "normal"),
                (DATA_STYLEBOX, "focus"),
                (DATA_FONT, "normal_font"),
                (DATA_FONT, "bold_font"),
                (DATA_FONT, "italics_font"),
                (DATA_FONT, "bold_italics_font"),
                (DATA_FONT, "mono_font"),
                (DATA_FONT_SIZE, "normal_font_size"),
                (DATA_FONT_SIZE, "bold_font_size"),
                (DATA_FONT_SIZE, "italics_font_size"),
                (DATA_FONT_SIZE, "bold_italics_font_size"),
                (DATA_FONT_SIZE, "mono_font_size"),
                (DATA_COLOR, "default_color"),
                (DATA_COLOR, "font_outline_color"),
                (DATA_CONSTANT, "line_separation"),
                (DATA_CONSTANT, "paragraph_separation"),
                (DATA_CONSTANT, "outline_size"),
                (DATA_ICON, "horizontal_rule"),
                (DATA_COLOR, "font_selected_color"),
                (DATA_COLOR, "selection_color"),
                (DATA_COLOR, "font_shadow_color"),
                (DATA_COLOR, "table_odd_row_bg"),
                (DATA_COLOR, "table_even_row_bg"),
                (DATA_COLOR, "table_border"),
                (DATA_CONSTANT, "shadow_offset_x"),
                (DATA_CONSTANT, "shadow_offset_y"),
                (DATA_CONSTANT, "shadow_outline_size"),
                (DATA_CONSTANT, "table_h_separation"),
                (DATA_CONSTANT, "table_v_separation"),
                (DATA_CONSTANT, "text_highlight_h_padding"),
                (DATA_CONSTANT, "text_highlight_v_padding"),
                (DATA_CONSTANT, "underline_alpha"),
                (DATA_CONSTANT, "strikethrough_alpha"),
            ]
        })
}

/// Whether `e` is a rich text label node (kind definitions carry the component too).
pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiRichText>(e).is_some() && registry.get::<UiNode>(e).is_some()
}

fn put<T: luna_ecs::Component + PartialEq>(registry: &mut Registry, e: Entity, v: T) -> bool {
    let differs = registry.get::<T>(e) != Some(&v);
    if differs {
        registry.insert(e, (v,));
    }
    differs
}

fn rich_of(registry: &Registry, e: Entity) -> Result<UiRichText, String> {
    (registry.get::<UiRichText>(e).copied())
        .filter(|_| registry.get::<UiNode>(e).is_some())
        .ok_or_else(|| format!("entity {} is no rich text label", e.to_bits()))
}

fn state(registry: &Registry, e: Entity) -> UiRichTextState {
    registry
        .get::<UiRichTextState>(e)
        .copied()
        .unwrap_or_default()
}

/// The `normal` style box: minimum size, offset and bottom margin.
fn inset(registry: &Registry, e: Entity) -> ([f32; 2], [f32; 2], f32) {
    let b = value(registry, e, DATA_STYLEBOX, "normal").entity();
    match b.and_then(|b| StyleBox::get(registry, b)) {
        Some(b) => (b.min_size(), b.offset(), b.margin(SIDE_BOTTOM)),
        None => ([0.0; 2], [0.0; 2], 0.0),
    }
}

fn int(registry: &Registry, e: Entity, name: &str) -> i32 {
    value(registry, e, DATA_CONSTANT, name).int()
}

fn color(registry: &Registry, e: Entity, name: &str) -> [f32; 4] {
    value(registry, e, DATA_COLOR, name).color()
}

fn tab_stops(registry: &Registry, e: Entity) -> Vec<f32> {
    let id = registry.blob_id(TAB_STOPS_BLOB);
    let bytes = id.and_then(|id| registry.blob(e, id)).unwrap_or(&[]);
    let (chunks, _) = bytes.as_chunks::<4>();
    chunks.iter().map(|&b| f32::from_le_bytes(b)).collect()
}

fn text_dir(d: u8) -> TextDir {
    match d {
        text::TEXT_DIR_LTR => TextDir::Ltr,
        text::TEXT_DIR_RTL => TextDir::Rtl,
        text::TEXT_DIR_INHERITED => TextDir::Inherited,
        _ => TextDir::Auto,
    }
}

fn align(a: u8) -> Align {
    match a {
        text::ALIGN_H_CENTER => Align::Center,
        text::ALIGN_RIGHT => Align::Right,
        text::ALIGN_FILL => Align::Fill,
        _ => Align::Left,
    }
}

fn st_parser(p: u8) -> StParser {
    match p {
        1 => StParser::Uri,
        2 => StParser::File,
        3 => StParser::Email,
        4 => StParser::List,
        5 => StParser::GdScript,
        6 => StParser::Custom,
        _ => StParser::Default,
    }
}

fn language(registry: &Registry, r: &UiRichText) -> String {
    (r.language != 0)
        .then(|| registry.symbol_name(Symbol(r.language)))
        .flatten()
        .unwrap_or("")
        .to_string()
}

fn defaults(registry: &Registry, e: Entity, r: &UiRichText) -> Defaults {
    Defaults {
        bbcode: r.bbcode,
        h_align: r.h_align,
        text_direction: r.text_direction,
        justification: r.justification,
        language: r.language,
        st_parser: r.st_parser,
        tab_stops: tab_stops(registry, e),
    }
}

/// What BBCode of node `e` falls back to; `effect` says whether a custom effect is named so,
/// `image` and `font` find images and fonts by path.
fn bbcode_env<'a>(
    registry: &Registry,
    e: Entity,
    r: &UiRichText,
    effect: &'a dyn Fn(&str) -> bool,
    image: &'a ImageResolver<'a>,
    font: &'a FontResolver<'a>,
) -> BbcodeEnv<'a> {
    let rule = value(registry, e, DATA_ICON, "horizontal_rule").entity();
    let size = rule.and_then(|t| registry.get::<UiTexture>(t));
    let size = size.map_or([0.0; 2], |t| [t.width as f32, t.height as f32]);
    BbcodeEnv {
        default_color: color(registry, e, "default_color"),
        font_outline_color: color(registry, e, "font_outline_color"),
        normal_font_size: value(registry, e, DATA_FONT_SIZE, "normal_font_size").int(),
        outline_size: int(registry, e, "outline_size"),
        paragraph: ParagraphItem {
            alignment: align(r.h_align),
            direction: text_dir(r.text_direction),
            language: language(registry, r),
            st_parser: st_parser(r.st_parser),
            justify: r.justification,
            tab_stops: tab_stops(registry, e),
        },
        rule: (rule.map_or(0, Entity::to_bits), size),
        image: Some(image),
        font: Some(font),
        effect: Some(effect),
    }
}

/// The custom effects by name (symbol).
fn effects(registry: &mut Registry) -> Vec<(u32, Entity)> {
    let all = all::<UiTextEffect>(registry);
    all.into_iter().map(|(e, fx)| (fx.name, e)).collect()
}

/// The names of the custom effects.
fn effect_names(registry: &mut Registry) -> Vec<String> {
    let all = effects(registry);
    let name = |n: u32| registry.symbol_name(Symbol(n)).map(str::to_string);
    all.into_iter().filter_map(|(n, _)| name(n)).collect()
}

fn is_rtl(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

/// What layout of node `e` reads from its theme and settings.
fn layout_env(
    registry: &Registry,
    t: &TextCache,
    e: Entity,
    r: &UiRichText,
    doc: &RichDoc,
) -> LayoutEnv {
    let fonts = FONTS.map(|n| t.face(value(registry, e, DATA_FONT, n).entity()));
    let sizes = SIZES.map(|n| match value(registry, e, DATA_FONT_SIZE, n).int() {
        s if s > 0 => s as f32,
        _ => text::DEFAULT_FONT_SIZE,
    });
    let breaks = BreakFlags::MANDATORY
        | match r.autowrap {
            text::AUTOWRAP_ARBITRARY => BreakFlags::GRAPHEME_BOUND,
            text::AUTOWRAP_WORD => BreakFlags::WORD_BOUND,
            text::AUTOWRAP_WORD_SMART => BreakFlags::WORD_BOUND | BreakFlags::ADAPTIVE,
            _ => BreakFlags::NONE,
        }
        // Only the edge trimming bits.
        | BreakFlags(r.trim_flags & 0xE0);
    let mut custom: Vec<(u64, FontId)> = vec![];
    for it in doc.items() {
        let font = match &it.kind {
            ItemKind::Font(f) => f.font,
            ItemKind::Dropcap(d) => d.font,
            _ => None,
        };
        if let Some(bits) = font
            && !custom.iter().any(|(b, _)| *b == bits)
        {
            custom.push((bits, t.face(Entity::from_bits(bits))));
        }
    }
    LayoutEnv {
        fonts,
        sizes,
        line_separation: int(registry, e, "line_separation") as f32,
        paragraph_separation: int(registry, e, "paragraph_separation") as f32,
        table_separation: [
            int(registry, e, "table_h_separation") as f32,
            int(registry, e, "table_v_separation") as f32,
        ],
        breaks,
        tab_size: r.tab_size,
        alignment: align(r.h_align),
        direction: text_dir(r.text_direction),
        layout_rtl: is_rtl(registry, e),
        justify: r.justification,
        tab_stops: tab_stops(registry, e),
        language: language(registry, r),
        locale: t.language().to_string(),
        st_parser: st_parser(r.st_parser),
        custom_fonts: custom,
    }
}

/// Lays node `e`'s document out at `width`; in the background new paragraphs are shaped only
/// while the frame's budget lasts.
fn lay_out(registry: &Registry, e: Entity, r: &UiRichText, node: &mut Node, width: f32) {
    let Some(t) = crate::text::read(registry) else {
        return;
    };
    let env = layout_env(registry, &t, e, r, &node.doc);
    let db = t.db();
    let budget = match r.threaded {
        true => std::mem::take(&mut node.budget),
        false => u32::MAX,
    };
    let was_done = node.done;
    let (shaped, done) = node
        .layout
        .update_some(&mut node.doc, db, &env, width, budget);
    node.shaped |= shaped > 0;
    node.done = done;
    if was_done && !done {
        node.loading_since = now(registry);
    }
}

/// Godot's `_get_wrap_width`: the text rect's width, within the maximum while wrapping.
fn wrap_width(registry: &Registry, e: Entity, r: &UiRichText, text_w: f32, inset_w: f32) -> f32 {
    let max = registry.get::<UiMeasure>(e).map_or(-1.0, |m| m.max[0]);
    let mut w = text_w.trunc();
    if r.autowrap != text::AUTOWRAP_OFF && max > 0.0 {
        let maximum = ((max - inset_w) as i32).max(1) as f32;
        w = w.min(maximum).max(1.0);
    }
    w
}

/// The node's document, parsed from its text unless it is up to date (Godot's `set_text`).
/// Returns whether it was parsed, and the assets its paths found.
fn sync_node(
    registry: &Registry,
    e: Entity,
    r: &UiRichText,
    nodes: &mut HashMap<Entity, Node>,
    effects: &[String],
) -> (bool, Vec<Entity>) {
    // A bound label's key gives its BBCode.
    let text = text::shown(registry, e);
    let d = defaults(registry, e, r);
    let node = nodes.entry(e).or_insert_with(Node::new);
    let reparse = node.text.as_ref() != Some(&text)
        || node.defaults.bbcode != d.bbcode
        || (node.defaults != d && !node.doc.modified());
    let mut found = vec![];
    if reparse {
        let effect = |name: &str| effects.iter().any(|n| n == name);
        let lookup = assets::Lookup::new(registry);
        let (image, font) = (|p: &str| lookup.image(p), |p: &str| lookup.font(p));
        let env = bbcode_env(registry, e, r, &effect, &image, &font);
        node.doc.set_text(&text, r.bbcode, &env);
        node.text = Some(text);
        node.missed = lookup.missed.take();
        found = lookup.found.take();
    }
    node.defaults = d;
    (reparse, found)
}

/// Applies the context menu items pressed since the last frame.
fn react(registry: &mut Registry) {
    let docs = RICH_DOCS.get(registry);
    let kept = docs.as_ref().and_then(|d| d.events.lock().unwrap().take());
    let mut cursor = kept.unwrap_or_else(|| events::cursor(registry));
    let read = events::read(registry, &mut cursor).unwrap_or_default();
    if let Some(d) = docs {
        *d.events.lock().unwrap() = Some(cursor);
    }
    let pressed = registry.symbol("id_pressed").map(|s| s.0);
    for (ev, _) in read {
        if Some(ev.kind) == pressed
            && let Some(src) = ev.source.filter(|&s| registry.contains(s))
        {
            input_::menu_pressed(registry, src, ev.i[0] as u32);
        }
    }
}

/// Before layout: applies context menu choices, parses changed texts, spawns the scroll bar
/// part, follows the reader's scrolling, keeps the focus mode with selecting, drops the
/// selection when the focus leaves, ends the hover of a link the pointer left and advances the
/// effects of laid out labels.
pub(crate) fn sync(registry: &mut Registry) {
    react(registry);
    let rich = all::<UiRichText>(registry);
    let docs = RICH_DOCS.get(registry).unwrap_or_default();
    let effects = effect_names(registry);
    let delta = (registry.find_singleton(luna_ecs::CORE))
        .and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.delta as f32);
    let mut changes = vec![];
    let mut followed = vec![];
    {
        let mut assets = docs.assets.lock().unwrap();
        assets.refresh(registry);
        let imported = assets.take_changed(registry);
        let mut nodes = docs.nodes.lock().unwrap();
        nodes.retain(|&e, _| registry.get::<UiRichText>(e).is_some());
        for (e, r) in rich {
            if registry.get::<UiNode>(e).is_none() {
                continue;
            }
            if let Some(node) = nodes.get_mut(&e) {
                let (resized, found) = assets::follow(&mut node.doc, &node.missed, &imported);
                let reparse = found && !node.doc.modified();
                if reparse {
                    node.text = None;
                }
                if resized || reparse {
                    followed.push(e);
                }
            }
            let bar = ensure_bar(registry, e);
            // shortcut: every rich text's blob is compared with its parsed text each frame;
            // follow the text blob's change log when texts get long.
            let (reparsed, found) = sync_node(registry, e, &r, &mut nodes, &effects);
            if reparsed {
                assets::hold(registry, e, &found, false);
            }
            let node = nodes.get_mut(&e).unwrap();
            node.budget = BACKGROUND_BUDGET;
            let b = registry.get::<UiRange>(bar).copied().unwrap_or_default();
            let mut st = state(registry, e);
            // Godot's `_scroll_changed`: the reader follows while at the end.
            let at_end = !st.bar || b.value > b.max - b.page - 1.0;
            st.following = r.scroll_following && (reparsed || at_end);
            st.scroll = b.value as f32;
            if reparsed {
                st.selection = [-1; 2];
            }
            let flags = registry.get::<UiState>(e).map_or(0, |s| s.flags);
            let focused = flags & STATE_FOCUSED != 0;
            let left = std::mem::replace(&mut node.focused, focused) && !focused;
            let unselectable = node.selectable && !r.selection_enabled;
            if (left && r.deselect_on_focus_loss) || unselectable {
                st.selection = [-1; 2];
            }
            if node.selectable != r.selection_enabled {
                node.selectable = r.selection_enabled;
                changes.push((e, r.selection_enabled));
            }
            if flags & STATE_HOVERED == 0 && st.hovered >= 0 {
                node.click.pointer = None;
                node.click.tooltip = None;
                changes.push((e, r.selection_enabled));
            }
            // shortcut: each label's items are scanned for effects every frame (and for custom
            // ones after layout); keep flags with the document when documents get long.
            let fx = node.doc.items().iter().any(|i| {
                matches!(
                    i.kind,
                    ItemKind::Shake { .. }
                        | ItemKind::Wave { .. }
                        | ItemKind::Tornado { .. }
                        | ItemKind::Rainbow { .. }
                        | ItemKind::Pulse { .. }
                        | ItemKind::CustomFx { .. }
                )
            });
            let visible = registry.get::<UiCanvas>(e).is_some_and(|c| c.visible);
            if fx && visible && node.done {
                st.fx_time += delta;
            }
            put(registry, e, st);
        }
    }
    drop(docs);
    for e in followed {
        // Measured, laid out and drawn again.
        registry.get_mut::<UiRichText>(e);
    }
    for (e, selectable) in changes {
        // Godot's `set_selection_enabled`: selecting takes the focus by clicks and keys.
        if let Some(f) = registry.get_mut::<UiFocus>(e) {
            let mode = if selectable {
                crate::input::FOCUS_ALL
            } else {
                crate::input::FOCUS_ACCESSIBILITY
            };
            if f.mode != mode {
                f.mode = mode;
            }
        }
        if registry
            .get::<UiState>(e)
            .is_some_and(|s| s.flags & STATE_HOVERED == 0)
        {
            input_::hover(registry, e, -1, events::CAUSE_POINTER);
        }
    }
}

/// The scroll bar of node `e`, spawned hidden when it has none.
fn ensure_bar(registry: &mut Registry, e: Entity) -> Entity {
    if let Some(b) = find_bar(registry, e) {
        return b;
    }
    let sym = registry.intern(RICH_V_SCROLL_PART).0;
    let b = spawn(registry, "vscroll_bar", Some(e)).expect("a rich text label is a node");
    registry.get_mut::<UiNode>(b).unwrap().flags |= NODE_PART;
    registry.get_mut::<UiFocus>(b).unwrap().mode = crate::input::FOCUS_NONE;
    registry.get_mut::<UiCanvas>(b).unwrap().visible = false;
    registry.get_mut::<UiRange>(b).unwrap().step = 1.0;
    let part = UiPart {
        owner: Some(e),
        part: sym,
    };
    registry.insert(b, (part,));
    b
}

fn find_bar(registry: &Registry, e: Entity) -> Option<Entity> {
    let sym = registry.symbol(RICH_V_SCROLL_PART)?.0;
    (tree::children(registry, e).into_iter()).find(|&k| {
        registry
            .get::<UiPart>(k)
            .is_some_and(|p| p.owner == Some(e) && p.part == sym)
    })
}

/// The vertical scroll bar of rich text label `e` (Godot's `get_v_scroll_bar`).
pub fn rich_text_scroll_bar(registry: &mut Registry, e: Entity) -> Result<Entity, String> {
    rich_of(registry, e)?;
    Ok(ensure_bar(registry, e))
}

pub(crate) fn measure_fn(registry: &Registry, e: Entity) -> Option<layout::MeasureFn> {
    registry.get::<UiRichText>(e).map(|_| layout::MeasureFn {
        min: measure,
        height_for_width: true,
    })
}

/// Godot's `get_minimum_size`: the `normal` box, plus the content with `fit_content`, at most
/// the maximum width while wrapping.
fn measure(registry: &Registry, e: Entity, width: f32) -> [f32; 2] {
    let Some(&r) = registry.get::<UiRichText>(e) else {
        return [0.0; 2];
    };
    let ([iw, ih], _, _) = inset(registry, e);
    let max = registry.get::<UiMeasure>(e).map_or(-1.0, |m| m.max[0]);
    let wraps = r.autowrap != text::AUTOWRAP_OFF;
    let wrap_max = wraps && max > 0.0;
    let mut min = [0.0f32; 2];
    if r.fit_content || wrap_max {
        let Some(docs) = RICH_DOCS.get(registry) else {
            return [iw, ih];
        };
        let mut nodes = docs.nodes.lock().unwrap();
        let Some(node) = nodes.get_mut(&e) else {
            return [iw, ih];
        };
        lay_out(
            registry,
            e,
            &r,
            node,
            wrap_width(registry, e, &r, width - iw, iw),
        );
        if r.fit_content {
            if !wrap_max {
                min[0] = node.layout.content_width();
            }
            min[1] = node.layout.content_height();
        }
        if wrap_max {
            let maximum = ((max - iw) as i32).max(1) as f32;
            min[0] = node.layout.natural_width().min(maximum);
        }
    }
    match (wraps, wrap_max) {
        (true, true) => [iw + min[0].max(1.0), ih + min[1]],
        (true, false) => [iw + 1.0, ih + min[1]],
        _ => [iw + min[0], ih + min[1]],
    }
}

/// After layout: lays every rich text out at its size, beside its scroll bar when the content
/// is taller (Godot's `_update_scroll_exceeds`), sets the bar's range, follows the end, writes
/// the state and emits `finished` after shaping. Returns whether the bars changed.
pub(crate) fn after_layout(registry: &mut Registry) -> bool {
    let rich = all::<UiRichText>(registry);
    let Some(docs) = RICH_DOCS.get(registry) else {
        return false;
    };
    let effects = effects(registry);
    let mut changed = false;
    let mut finished = vec![];
    {
        let mut nodes = docs.nodes.lock().unwrap();
        for (e, r) in rich {
            let (Some(node), Some(bar)) = (nodes.get_mut(&e), find_bar(registry, e)) else {
                continue;
            };
            let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
            let ([iw, ih], _, _) = inset(registry, e);
            let wrap = wrap_width(registry, e, &r, size[0] - iw, iw);
            let bar_w = layout::arrangers::kid(registry, bar).bound_min()[0];
            lay_out(registry, e, &r, node, wrap);
            let mut total = node.layout.content_height();
            let exceeds = r.scroll_active && total > size[1] && wrap > bar_w;
            let laid = if exceeds { wrap - bar_w } else { wrap };
            if exceeds {
                lay_out(registry, e, &r, node, laid);
                total = node.layout.content_height();
            }
            let mut st = state(registry, e);
            let b = registry.get::<UiRange>(bar).copied().unwrap_or_default();
            let ranged = UiRange {
                min: 0.0,
                max: total as f64,
                page: (size[1] - ih) as f64,
                ..b
            };
            put(registry, bar, ranged);
            let to = if st.following { total as f64 } else { b.value };
            let _ = range::set(registry, bar, to, Some(events::CAUSE_API));
            let c = *registry.get::<UiCanvas>(bar).unwrap();
            changed |= put(
                registry,
                bar,
                UiCanvas {
                    visible: exceeds,
                    ..c
                },
            );
            let p = *registry.get::<UiPlace>(bar).unwrap();
            let place = UiPlace {
                anchors: [1.0, 0.0, 1.0, 1.0],
                offsets: [-bar_w, 0.0, 0.0, 0.0],
                ..p
            };
            changed |= put(registry, bar, place);
            st.content = [node.layout.content_width(), total];
            st.scroll = registry.get::<UiRange>(bar).map_or(0.0, |b| b.value as f32);
            st.wrap = laid;
            st.lines = node.layout.line_count() as u32;
            st.paragraphs = node.doc.paragraph_count() as u32;
            st.chars = node.doc.total_character_count();
            st.bar = exceeds;
            st.loaded = loaded(node);
            put(registry, e, st);
            if node.done && std::mem::take(&mut node.shaped) {
                finished.push(e);
            }
            draw::write_fx(registry, e, node, &r, &effects);
        }
    }
    drop(docs);
    for e in finished {
        let ev = events::event(registry, "finished", events::CAUSE_API, e);
        events::emit(registry, ev, &[]);
    }
    changed
}

/// Runs `f` on rich text label `e`'s document and lays it out again (the push / pop API: see
/// `luna_text::rich::RichDoc`). The document is parsed from the text first if it is not yet.
pub fn rich_text_edit<R>(
    registry: &mut Registry,
    e: Entity,
    f: impl FnOnce(&mut RichDoc) -> R,
) -> Result<R, String> {
    edit(registry, e, |_, d| f(d))
}

/// [`rich_text_edit`] with path lookups; the label holds the assets they find.
fn edit<R>(
    registry: &mut Registry,
    e: Entity,
    f: impl FnOnce(&assets::Lookup, &mut RichDoc) -> R,
) -> Result<R, String> {
    let r = rich_of(registry, e)?;
    let docs = RICH_DOCS.get(registry).unwrap_or_default();
    let effects = effect_names(registry);
    let (out, found) = {
        let mut assets = docs.assets.lock().unwrap();
        assets.refresh(registry);
        let mut nodes = docs.nodes.lock().unwrap();
        let (reparsed, mut found) = sync_node(registry, e, &r, &mut nodes, &effects);
        let lookup = assets::Lookup::new(registry);
        let out = f(&lookup, &mut nodes.get_mut(&e).unwrap().doc);
        found.extend(lookup.found.take());
        (out, (reparsed, found))
    };
    drop(docs);
    let (reparsed, found) = found;
    assets::hold(registry, e, &found, !reparsed);
    // Measured and laid out again.
    registry.get_mut::<UiRichText>(e);
    Ok(out)
}

/// Appends `text` to rich text label `e` (Godot's `append_text` with `bbcode`, else
/// `add_text`); open tags stay open for the next append.
pub fn rich_text_append(registry: &mut Registry, e: Entity, text: &str) -> Result<(), String> {
    let r = rich_of(registry, e)?;
    let effects = effect_names(registry);
    let effect = move |name: &str| effects.iter().any(|n| n == name);
    edit(registry, e, |lookup, d| match r.bbcode {
        true => {
            let (image, font) = (|p: &str| lookup.image(p), |p: &str| lookup.font(p));
            d.append_text(
                text,
                &bbcode_env(lookup.registry(), e, &r, &effect, &image, &font),
            )
        }
        false => d.add_text(text),
    })
}

/// Reads rich text label `e`'s document and layout.
pub fn rich_text_read<R>(
    registry: &mut Registry,
    e: Entity,
    f: impl FnOnce(&RichDoc, &RichLayout) -> R,
) -> Result<R, String> {
    rich_text_edit(registry, e, |_| ())?;
    let docs = RICH_DOCS.get(registry).unwrap();
    let nodes = docs.nodes.lock().unwrap();
    let node = &nodes[&e];
    Ok(f(&node.doc, &node.layout))
}

/// The text of rich text label `e` without tags (Godot's `get_parsed_text`).
pub fn rich_text_parsed_text(registry: &mut Registry, e: Entity) -> Result<String, String> {
    rich_text_read(registry, e, |d, _| d.parsed_text())
}

fn scroll_bar_to(registry: &mut Registry, e: Entity, v: f64) -> Result<(), String> {
    let b = rich_text_scroll_bar(registry, e)?;
    range::set(registry, b, v, Some(events::CAUSE_API)).map(|_| ())
}

/// Scrolls rich text label `e` to wrapped line `line` (Godot's `scroll_to_line`): 0 and below
/// to the top, past the last line to the end.
pub fn rich_text_scroll_to_line(
    registry: &mut Registry,
    e: Entity,
    line: i32,
) -> Result<(), String> {
    let to = rich_text_read(registry, e, |_, l| {
        let lines = l.line_count() as i32;
        match line {
            ..=0 => Some(0.0),
            l2 if l2 > lines => None,
            _ => Some(l.line_offset(line as usize) as f64),
        }
    })?;
    let b = rich_text_scroll_bar(registry, e)?;
    let max = registry.get::<UiRange>(b).map_or(0.0, |r| r.max);
    scroll_bar_to(registry, e, to.unwrap_or(max))
}

/// Scrolls rich text label `e` to paragraph `paragraph` (Godot's `scroll_to_paragraph`).
pub fn rich_text_scroll_to_paragraph(
    registry: &mut Registry,
    e: Entity,
    paragraph: i32,
) -> Result<(), String> {
    let to = rich_text_read(registry, e, |_, l| match paragraph {
        ..=0 => Some(0.0),
        p if p as usize >= l.paras.len() => None,
        p => Some(l.paragraph_offset(p as usize) as f64),
    })?;
    let b = rich_text_scroll_bar(registry, e)?;
    let max = registry.get::<UiRange>(b).map_or(0.0, |r| r.max);
    scroll_bar_to(registry, e, to.unwrap_or(max))
}

// ---- input ----

fn cause(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    }
}

/// The wheel and pan gestures on rich text label `e` scroll it while scrolling is active; the
/// wheel is taken only when the position moved. Other pointer input goes to links, selecting
/// and the context menu.
pub(crate) fn pointer(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    let Some(&rt) = registry.get::<UiRichText>(e) else {
        return false;
    };
    if !matches!(r.kind, INPUT_WHEEL | INPUT_PAN) {
        return input_::pointer(registry, e, r, at);
    }
    let Some(bar) = find_bar(registry, e).filter(|_| rt.scroll_active) else {
        return false;
    };
    let b = registry.get::<UiRange>(bar).copied().unwrap_or_default();
    match r.kind {
        INPUT_WHEEL if r.dy != 0.0 => {
            range::scroll(registry, bar, -r.dy as f64 * b.page / 16.0, cause(r));
            registry
                .get::<UiRange>(bar)
                .is_some_and(|n| n.value != b.value)
        }
        INPUT_PAN => {
            let _ = range::set(
                registry,
                bar,
                b.value + b.page * r.dy as f64 / 16.0,
                Some(cause(r)),
            );
            false
        }
        _ => false,
    }
}

/// Keys on the focused rich text label: select all, copy and the menu (see `rich_text_input`),
/// and while its scroll bar shows page up and down, up and down by a line of the normal font,
/// home and end.
pub(crate) fn key(
    registry: &mut Registry,
    e: Entity,
    r: &InputEvent,
    matches: &mut dyn FnMut(&mut Registry, &str) -> bool,
) -> bool {
    if input_::key(registry, e, r, matches) {
        return true;
    }
    if r.flags & INPUT_PRESSED == 0 || !state(registry, e).bar {
        return false;
    }
    let Some(bar) = find_bar(registry, e) else {
        return false;
    };
    let b = registry.get::<UiRange>(bar).copied().unwrap_or_default();
    let line = crate::text::read(registry).map_or(0.0, |t| {
        let font = t.face(value(registry, e, DATA_FONT, "normal_font").entity());
        let size = value(registry, e, DATA_FONT_SIZE, "normal_font_size").int() as f32;
        t.db().metrics(font, size).height as f64
    });
    let by = [
        ("ui_page_up", -b.page),
        ("ui_page_down", b.page),
        ("ui_up", -line),
        ("ui_down", line),
    ];
    let cause = if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_KEY
    };
    for (action, d) in by {
        if matches(registry, action) {
            range::scroll(registry, bar, d, cause);
            return true;
        }
    }
    for (action, to) in [("ui_home", 0.0), ("ui_end", b.max)] {
        if matches(registry, action) {
            range::scroll_to(registry, bar, to, cause);
            return true;
        }
    }
    false
}

// ---- accessibility ----

/// What a screen reader gets of rich text label `e`: static text whose value is the text
/// without tags, scrolled as its scroll bar.
pub(crate) fn describe(
    registry: &Registry,
    e: Entity,
    n: &mut luna_platform::accesskit::Node,
) -> bool {
    if !draws(registry, e) {
        return false;
    }
    n.set_role(luna_platform::accesskit::Role::Label);
    let docs = RICH_DOCS.get(registry);
    let nodes = docs.as_ref().map(|d| d.nodes.lock().unwrap());
    if let Some(node) = nodes.as_ref().and_then(|n| n.get(&e)) {
        n.set_value(node.doc.parsed_text());
    }
    if let Some(r) = find_bar(registry, e).and_then(|b| registry.get::<UiRange>(b))
        && state(registry, e).bar
    {
        n.set_scroll_y(r.value);
        n.set_scroll_y_min(r.min);
        n.set_scroll_y_max((r.max - r.page).max(r.min));
    }
    n.clear_children();
    true
}

// ---- API table ----

component! {
    /// Input of `luna.ui.rich_text.v1` `append_text` and `clear`.
    #[derive(Default)]
    pub struct RichTextNode { pub node: Option<Entity> }
}

component! {
    /// Input of `luna.ui.rich_text.v1` `pop`: `mode` 0 closes the current tag, 1 up to the
    /// innermost context, 2 all of them.
    #[derive(Default)]
    pub struct RichTextPop { pub node: Option<Entity>, pub mode: u32 }
}

component! {
    /// Input of `luna.ui.rich_text.v1` `scroll_to`: line `index`, or paragraph `index` with
    /// `paragraph` 1.
    #[derive(Default)]
    pub struct RichTextScrollTo { pub node: Option<Entity>, pub index: i32, pub paragraph: u32 }
}

component! {
    /// Output of the `luna.ui.rich_text.v1` entries.
    #[derive(Default)]
    pub struct RichTextDone {}
}

component! {
    /// Input of `luna.ui.rich_text.v1` `menu_option`: a `RICH_MENU_*` option.
    #[derive(Default)]
    pub struct RichTextMenu { pub node: Option<Entity>, pub option: u32 }
}

luna_app::api! {
    /// Typed calls into `luna.ui.rich_text.v1`: building and scrolling rich text labels from
    /// any module.
    pub mod rich_text_api = "luna.ui.rich_text.v1", minor 1 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn append_text(RichTextNode) -> RichTextDone;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn clear(RichTextNode) -> RichTextDone;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn pop(RichTextPop) -> RichTextDone;
        3 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn scroll_to(RichTextScrollTo) -> RichTextDone;
        4 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn select_all(RichTextNode) -> RichTextDone;
        5 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn deselect(RichTextNode) -> RichTextDone;
        6 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn selected_text(RichTextNode) -> RichTextDone;
        7 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn menu_option(RichTextMenu) -> RichTextDone;
    }
}

/// Provides `luna.ui.rich_text.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide(rich_text_api::table(), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, OK, WRONG_PHASE};
    let node = |n: Option<Entity>, w: &Registry| n.filter(|&n| w.contains(n));
    let done = match call.entry {
        0 | 1 | 4 | 5 | 6 => {
            let Ok(i) = call.input::<RichTextNode>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            let Some(e) = node(i.node, w) else {
                return NOT_FOUND;
            };
            let res = match call.entry {
                0 => {
                    let id = w.register_blob(RICH_APPEND_BLOB);
                    let text = String::from_utf8_lossy(w.blob(e, id).unwrap_or(&[])).into_owned();
                    rich_text_append(w, e, &text)
                }
                1 => rich_text_edit(w, e, |d| d.clear()),
                4 => rich_of(w, e).map(|_| rich_text_select_all(w, e)),
                5 => rich_of(w, e).map(|_| rich_text_deselect(w, e)),
                _ => rich_text_selected_text(w, e).map(|text| {
                    let id = w.register_blob(RICH_SELECTED_BLOB);
                    w.set_blob(e, id, text.into_bytes());
                }),
            };
            res.map_or(NOT_FOUND, |_| OK)
        }
        7 => {
            let Ok(i) = call.input::<RichTextMenu>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            let Some(e) = node(i.node, w) else {
                return NOT_FOUND;
            };
            let res = rich_text_menu_option(w, e, i.option);
            res.map_or(NOT_FOUND, |_| OK)
        }
        2 => {
            let Ok(i) = call.input::<RichTextPop>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            let Some(e) = node(i.node, w) else {
                return NOT_FOUND;
            };
            let res = rich_text_edit(w, e, |d| match i.mode {
                0 => {
                    d.pop();
                }
                1 => {
                    d.pop_context();
                }
                _ => d.pop_all(),
            });
            res.map_or(NOT_FOUND, |_| OK)
        }
        _ => {
            let Ok(i) = call.input::<RichTextScrollTo>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            let Some(e) = node(i.node, w) else {
                return NOT_FOUND;
            };
            let res = match i.paragraph {
                0 => rich_text_scroll_to_line(w, e, i.index),
                _ => rich_text_scroll_to_paragraph(w, e, i.index),
            };
            res.map_or(NOT_FOUND, |_| OK)
        }
    };
    if done != OK {
        return done;
    }
    call.output(&RichTextDone {})
}
