//! Rich text labels (`rich_text_label`, Godot's `RichTextLabel`): a `luna_text::rich` document
//! built from the `text` blob (BBCode with `bbcode`) or through the push / pop API, laid out in
//! paragraphs, sized to its content with `fit_content`, scrolled by its `v_scroll` part.
//!
//! The document lives in the module cache [`UiRichDocs`] (with its layout cache). Writing
//! the `text` blob replaces it, as Godot's `set_text`; while the API edited it, a change of the
//! paragraph defaults only lays it out again instead of parsing the text again.

use std::collections::HashMap;
use std::sync::Mutex;

use luna_ecs::{Entity, Symbol, World, component};
use luna_platform_module::{INPUT_CAUSE_AGENT, INPUT_PAN, INPUT_PRESSED, INPUT_WHEEL, InputEvent};
use luna_text::rich::{
    Align, BbcodeEnv, LayoutEnv, ParagraphItem, RichDoc, RichLayout, StParser, TextDir, View,
};
use luna_text::{BreakFlags, FontId};

use crate::draw::{DrawList, UiTexture};
use crate::style::{
    DATA_COLOR, DATA_CONSTANT, DATA_FONT, DATA_FONT_SIZE, DATA_ICON, DATA_STYLEBOX, SIDE_BOTTOM,
    StyleBox, value,
};
use crate::text::{self, LabelStyle, TAB_STOPS_BLOB, TEXT_BLOB, UiText};
use crate::widgets::label::GlyphDraw;
use crate::widgets::range::{self, UiRange};
use crate::*;

/// The vertical scroll bar part of a rich text label.
pub const RICH_V_SCROLL_PART: &str = "v_scroll";
/// Text `luna.ui.rich_text.v1` `append_text` appends (BBCode with `bbcode`), UTF-8.
pub const RICH_APPEND_BLOB: &str = "luna-ui::rich_append";

component! {
    /// A rich text label (Godot's `RichTextLabel`): its text is the `text` blob, BBCode with
    /// `bbcode`; `tab_stops` blob holds its default tab stops. `h_align`, `text_direction`,
    /// `justification`, `language` (a symbol; 0 is the locale), `st_parser` and the tab stops
    /// are the defaults of paragraphs without their own; `autowrap` (`AUTOWRAP_*`) and
    /// `trim_flags` break lines; `tab_size` spaces make an indent level and a tab without tab
    /// stops; `v_align` places short content; `fit_content` makes the content the minimum;
    /// `scroll_active` shows the scroll bar when the content is taller; `scroll_following`
    /// keeps the end in view while the reader is at it.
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
        }
    }
}

component! {
    /// A rich text label's layout, written by `luna.ui`: the content's size, the scroll
    /// position, the width lines wrap at, wrapped lines, paragraphs, characters, whether it
    /// follows the end and whether the scroll bar shows.
    #[derive(Default)]
    pub struct UiRichTextState {
        pub content: [f32; 2],
        pub scroll: f32,
        pub wrap: f32,
        pub lines: u32,
        pub paragraphs: u32,
        pub chars: u32,
        pub following: bool,
        pub bar: bool,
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
}

/// Rich text documents and their layouts, by node, while `luna.ui` runs.
pub(crate) static RICH_DOCS: luna_app::ModuleCache<UiRichDocs> = luna_app::ModuleCache::new();

/// Rich text documents and their layouts, by node (the module cache [`RICH_DOCS`]).
#[derive(Default)]
pub struct UiRichDocs {
    nodes: Mutex<HashMap<Entity, Node>>,
}

pub(crate) fn register(world: &mut World) {
    world.register::<UiRichText>();
    world.register::<UiRichTextState>();
    world.register_blob(RICH_APPEND_BLOB);
}

/// Defines the kind `rich_text_label` when it is missing, with Godot's defaults.
pub(crate) fn define_kinds(world: &mut World) {
    if let Some(e) = kinds::define(world, "rich_text_label", "RichTextLabel") {
        let canvas = UiCanvas {
            clip_contents: true,
            ..UiCanvas::default()
        };
        let focus = UiFocus {
            mode: crate::input::FOCUS_ACCESSIBILITY,
            ..UiFocus::default()
        };
        let st = UiRichTextState::default();
        world.insert(e, (UiRichText::default(), st, canvas, focus));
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
pub(crate) fn theme_items(world: &World, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    world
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
            ]
        })
}

/// Whether `e` is a rich text label node (kind definitions carry the component too).
pub(crate) fn draws(world: &World, e: Entity) -> bool {
    world.get::<UiRichText>(e).is_some() && world.get::<UiNode>(e).is_some()
}

fn put<T: luna_ecs::Component + PartialEq>(world: &mut World, e: Entity, v: T) -> bool {
    let differs = world.get::<T>(e) != Some(&v);
    if differs {
        world.insert(e, (v,));
    }
    differs
}

fn rich_of(world: &World, e: Entity) -> Result<UiRichText, String> {
    (world.get::<UiRichText>(e).copied())
        .filter(|_| world.get::<UiNode>(e).is_some())
        .ok_or_else(|| format!("entity {} is no rich text label", e.to_bits()))
}

fn state(world: &World, e: Entity) -> UiRichTextState {
    world.get::<UiRichTextState>(e).copied().unwrap_or_default()
}

/// The `normal` style box: minimum size, offset and bottom margin.
fn inset(world: &World, e: Entity) -> ([f32; 2], [f32; 2], f32) {
    let b = value(world, e, DATA_STYLEBOX, "normal").entity();
    match b.and_then(|b| StyleBox::get(world, b)) {
        Some(b) => (b.min_size(), b.offset(), b.margin(SIDE_BOTTOM)),
        None => ([0.0; 2], [0.0; 2], 0.0),
    }
}

fn int(world: &World, e: Entity, name: &str) -> i32 {
    value(world, e, DATA_CONSTANT, name).int()
}

fn color(world: &World, e: Entity, name: &str) -> [f32; 4] {
    value(world, e, DATA_COLOR, name).color()
}

fn tab_stops(world: &World, e: Entity) -> Vec<f32> {
    let id = world.blob_id(TAB_STOPS_BLOB);
    let bytes = id.and_then(|id| world.blob(e, id)).unwrap_or(&[]);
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

fn language(world: &World, r: &UiRichText) -> String {
    (r.language != 0)
        .then(|| world.symbol_name(Symbol(r.language)))
        .flatten()
        .unwrap_or("")
        .to_string()
}

fn defaults(world: &World, e: Entity, r: &UiRichText) -> Defaults {
    Defaults {
        bbcode: r.bbcode,
        h_align: r.h_align,
        text_direction: r.text_direction,
        justification: r.justification,
        language: r.language,
        st_parser: r.st_parser,
        tab_stops: tab_stops(world, e),
    }
}

/// What BBCode of node `e` falls back to.
fn bbcode_env<'a>(world: &World, e: Entity, r: &UiRichText) -> BbcodeEnv<'a> {
    let rule = value(world, e, DATA_ICON, "horizontal_rule").entity();
    let size = rule.and_then(|t| world.get::<UiTexture>(t));
    let size = size.map_or([0.0; 2], |t| [t.width as f32, t.height as f32]);
    BbcodeEnv {
        default_color: color(world, e, "default_color"),
        font_outline_color: color(world, e, "font_outline_color"),
        normal_font_size: value(world, e, DATA_FONT_SIZE, "normal_font_size").int(),
        outline_size: int(world, e, "outline_size"),
        paragraph: ParagraphItem {
            alignment: align(r.h_align),
            direction: text_dir(r.text_direction),
            language: language(world, r),
            st_parser: st_parser(r.st_parser),
            justify: r.justification,
            tab_stops: tab_stops(world, e),
        },
        rule: (rule.map_or(0, Entity::to_bits), size),
        // shortcut: image and font paths load nothing until the asset paths of images and fonts
        // exist; `[img]` is skipped and `[font=…]` varies the current font.
        image: None,
        font: None,
        effect: None,
    }
}

fn is_rtl(world: &World, e: Entity) -> bool {
    world
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

/// What layout of node `e` reads from its theme and settings.
fn layout_env(world: &World, t: &UiText, e: Entity, r: &UiRichText, doc: &RichDoc) -> LayoutEnv {
    let fonts = FONTS.map(|n| t.face(value(world, e, DATA_FONT, n).entity()));
    let sizes = SIZES.map(|n| match value(world, e, DATA_FONT_SIZE, n).int() {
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
        if let luna_text::rich::ItemKind::Font(f) = &it.kind
            && let Some(bits) = f.font
            && !custom.iter().any(|(b, _)| *b == bits)
        {
            custom.push((bits, t.face(Entity::from_bits(bits))));
        }
    }
    LayoutEnv {
        fonts,
        sizes,
        line_separation: int(world, e, "line_separation") as f32,
        paragraph_separation: int(world, e, "paragraph_separation") as f32,
        breaks,
        tab_size: r.tab_size,
        alignment: align(r.h_align),
        direction: text_dir(r.text_direction),
        layout_rtl: is_rtl(world, e),
        justify: r.justification,
        tab_stops: tab_stops(world, e),
        language: language(world, r),
        locale: t.language().to_string(),
        st_parser: st_parser(r.st_parser),
        custom_fonts: custom,
    }
}

/// Lays node `e`'s document out at `width`.
fn lay_out(world: &World, e: Entity, r: &UiRichText, node: &mut Node, width: f32) {
    let Some(t) = crate::text::TEXT.read(world) else {
        return;
    };
    let env = layout_env(world, &t, e, r, &node.doc);
    let db = t.db();
    node.shaped |= node.layout.update(&mut node.doc, &db, &env, width) > 0;
}

/// Godot's `_get_wrap_width`: the text rect's width, within the maximum while wrapping.
fn wrap_width(world: &World, e: Entity, r: &UiRichText, text_w: f32, inset_w: f32) -> f32 {
    let max = world.get::<UiMeasure>(e).map_or(-1.0, |m| m.max[0]);
    let mut w = text_w.trunc();
    if r.autowrap != text::AUTOWRAP_OFF && max > 0.0 {
        let maximum = ((max - inset_w) as i32).max(1) as f32;
        w = w.min(maximum).max(1.0);
    }
    w
}

/// The node's document, parsed from its text unless it is up to date (Godot's `set_text`).
fn sync_node(world: &World, e: Entity, r: &UiRichText, nodes: &mut HashMap<Entity, Node>) -> bool {
    let text = (world.blob_id(TEXT_BLOB))
        .and_then(|id| world.blob(e, id))
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let d = defaults(world, e, r);
    let node = nodes.entry(e).or_insert_with(|| Node {
        doc: RichDoc::new(),
        layout: RichLayout::default(),
        text: None,
        defaults: Defaults::default(),
        shaped: false,
    });
    let reparse = node.text.as_ref() != Some(&text)
        || node.defaults.bbcode != d.bbcode
        || (node.defaults != d && !node.doc.modified());
    if reparse {
        node.doc.set_text(&text, r.bbcode, &bbcode_env(world, e, r));
        node.text = Some(text);
    }
    node.defaults = d;
    reparse
}

/// Before layout: parses changed texts, spawns the scroll bar part and follows the reader's
/// scrolling.
pub(crate) fn sync(world: &mut World) {
    let rich = all::<UiRichText>(world);
    let docs = RICH_DOCS.get(world).unwrap_or_default();
    {
        let mut nodes = docs.nodes.lock().unwrap();
        nodes.retain(|&e, _| world.get::<UiRichText>(e).is_some());
        for (e, r) in rich {
            if world.get::<UiNode>(e).is_none() {
                continue;
            }
            let bar = ensure_bar(world, e);
            // shortcut: every rich text's blob is compared with its parsed text each frame;
            // follow the text blob's change log when texts get long.
            let reparsed = sync_node(world, e, &r, &mut nodes);
            let b = world.get::<UiRange>(bar).copied().unwrap_or_default();
            let mut st = state(world, e);
            // Godot's `_scroll_changed`: the reader follows while at the end.
            let at_end = !st.bar || b.value > b.max - b.page - 1.0;
            st.following = r.scroll_following && (reparsed || at_end);
            st.scroll = b.value as f32;
            put(world, e, st);
        }
    }
}

/// The scroll bar of node `e`, spawned hidden when it has none.
fn ensure_bar(world: &mut World, e: Entity) -> Entity {
    if let Some(b) = find_bar(world, e) {
        return b;
    }
    let sym = world.intern(RICH_V_SCROLL_PART).0;
    let b = spawn(world, "vscroll_bar", Some(e)).expect("a rich text label is a node");
    world.get_mut::<UiNode>(b).unwrap().flags |= NODE_PART;
    world.get_mut::<UiFocus>(b).unwrap().mode = crate::input::FOCUS_NONE;
    world.get_mut::<UiCanvas>(b).unwrap().visible = false;
    world.get_mut::<UiRange>(b).unwrap().step = 1.0;
    let part = UiPart {
        owner: Some(e),
        part: sym,
    };
    world.insert(b, (part,));
    b
}

fn find_bar(world: &World, e: Entity) -> Option<Entity> {
    let sym = world.symbol(RICH_V_SCROLL_PART)?.0;
    (tree::children(world, e).into_iter()).find(|&k| {
        world
            .get::<UiPart>(k)
            .is_some_and(|p| p.owner == Some(e) && p.part == sym)
    })
}

/// The vertical scroll bar of rich text label `e` (Godot's `get_v_scroll_bar`).
pub fn rich_text_scroll_bar(world: &mut World, e: Entity) -> Result<Entity, String> {
    rich_of(world, e)?;
    Ok(ensure_bar(world, e))
}

pub(crate) fn measure_fn(world: &World, e: Entity) -> Option<layout::MeasureFn> {
    world.get::<UiRichText>(e).map(|_| layout::MeasureFn {
        min: measure,
        height_for_width: true,
    })
}

/// Godot's `get_minimum_size`: the `normal` box, plus the content with `fit_content`, at most
/// the maximum width while wrapping.
fn measure(world: &World, e: Entity, width: f32) -> [f32; 2] {
    let Some(&r) = world.get::<UiRichText>(e) else {
        return [0.0; 2];
    };
    let ([iw, ih], _, _) = inset(world, e);
    let max = world.get::<UiMeasure>(e).map_or(-1.0, |m| m.max[0]);
    let wraps = r.autowrap != text::AUTOWRAP_OFF;
    let wrap_max = wraps && max > 0.0;
    let mut min = [0.0f32; 2];
    if r.fit_content || wrap_max {
        let Some(docs) = RICH_DOCS.get(world) else {
            return [iw, ih];
        };
        let mut nodes = docs.nodes.lock().unwrap();
        let Some(node) = nodes.get_mut(&e) else {
            return [iw, ih];
        };
        lay_out(world, e, &r, node, wrap_width(world, e, &r, width - iw, iw));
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
pub(crate) fn after_layout(world: &mut World) -> bool {
    let rich = all::<UiRichText>(world);
    let Some(docs) = RICH_DOCS.get(world) else {
        return false;
    };
    let mut changed = false;
    let mut finished = vec![];
    {
        let mut nodes = docs.nodes.lock().unwrap();
        for (e, r) in rich {
            let (Some(node), Some(bar)) = (nodes.get_mut(&e), find_bar(world, e)) else {
                continue;
            };
            let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
            let ([iw, ih], _, _) = inset(world, e);
            let wrap = wrap_width(world, e, &r, size[0] - iw, iw);
            let bar_w = layout::arrangers::kid(world, bar).bound_min()[0];
            lay_out(world, e, &r, node, wrap);
            let mut total = node.layout.content_height();
            let exceeds = r.scroll_active && total > size[1] && wrap > bar_w;
            let laid = if exceeds { wrap - bar_w } else { wrap };
            if exceeds {
                lay_out(world, e, &r, node, laid);
                total = node.layout.content_height();
            }
            let mut st = state(world, e);
            let b = world.get::<UiRange>(bar).copied().unwrap_or_default();
            let ranged = UiRange {
                min: 0.0,
                max: total as f64,
                page: (size[1] - ih) as f64,
                ..b
            };
            put(world, bar, ranged);
            let to = if st.following { total as f64 } else { b.value };
            let _ = range::set(world, bar, to, Some(events::CAUSE_API));
            let c = *world.get::<UiCanvas>(bar).unwrap();
            changed |= put(
                world,
                bar,
                UiCanvas {
                    visible: exceeds,
                    ..c
                },
            );
            let p = *world.get::<UiPlace>(bar).unwrap();
            let place = UiPlace {
                anchors: [1.0, 0.0, 1.0, 1.0],
                offsets: [-bar_w, 0.0, 0.0, 0.0],
                ..p
            };
            changed |= put(world, bar, place);
            st.content = [node.layout.content_width(), total];
            st.scroll = world.get::<UiRange>(bar).map_or(0.0, |b| b.value as f32);
            st.wrap = laid;
            st.lines = node.layout.line_count() as u32;
            st.paragraphs = node.doc.paragraph_count() as u32;
            st.chars = node.doc.total_character_count();
            st.bar = exceeds;
            put(world, e, st);
            if std::mem::take(&mut node.shaped) {
                finished.push(e);
            }
        }
    }
    drop(docs);
    for e in finished {
        let ev = events::event(world, "finished", events::CAUSE_API, e);
        events::emit(world, ev, &[]);
    }
    changed
}

/// Runs `f` on rich text label `e`'s document and lays it out again (the push / pop API: see
/// `luna_text::rich::RichDoc`). The document is parsed from the text first if it is not yet.
pub fn rich_text_edit<R>(
    world: &mut World,
    e: Entity,
    f: impl FnOnce(&mut RichDoc) -> R,
) -> Result<R, String> {
    let r = rich_of(world, e)?;
    let docs = RICH_DOCS.get(world).unwrap_or_default();
    let out = {
        let mut nodes = docs.nodes.lock().unwrap();
        sync_node(world, e, &r, &mut nodes);
        f(&mut nodes.get_mut(&e).unwrap().doc)
    };
    // Measured and laid out again.
    world.get_mut::<UiRichText>(e);
    Ok(out)
}

/// Appends `text` to rich text label `e` (Godot's `append_text` with `bbcode`, else
/// `add_text`); open tags stay open for the next append.
pub fn rich_text_append(world: &mut World, e: Entity, text: &str) -> Result<(), String> {
    let r = rich_of(world, e)?;
    let env = bbcode_env(world, e, &r);
    rich_text_edit(world, e, |d| match r.bbcode {
        true => d.append_text(text, &env),
        false => d.add_text(text),
    })
}

/// Reads rich text label `e`'s document and layout.
pub fn rich_text_read<R>(
    world: &mut World,
    e: Entity,
    f: impl FnOnce(&RichDoc, &RichLayout) -> R,
) -> Result<R, String> {
    rich_text_edit(world, e, |_| ())?;
    let docs = RICH_DOCS.get(world).unwrap();
    let nodes = docs.nodes.lock().unwrap();
    let node = &nodes[&e];
    Ok(f(&node.doc, &node.layout))
}

/// The text of rich text label `e` without tags (Godot's `get_parsed_text`).
pub fn rich_text_parsed_text(world: &mut World, e: Entity) -> Result<String, String> {
    rich_text_read(world, e, |d, _| d.parsed_text())
}

fn scroll_bar_to(world: &mut World, e: Entity, v: f64) -> Result<(), String> {
    let b = rich_text_scroll_bar(world, e)?;
    range::set(world, b, v, Some(events::CAUSE_API)).map(|_| ())
}

/// Scrolls rich text label `e` to wrapped line `line` (Godot's `scroll_to_line`): 0 and below
/// to the top, past the last line to the end.
pub fn rich_text_scroll_to_line(world: &mut World, e: Entity, line: i32) -> Result<(), String> {
    let to = rich_text_read(world, e, |_, l| {
        let lines = l.line_count() as i32;
        match line {
            ..=0 => Some(0.0),
            l2 if l2 > lines => None,
            _ => Some(l.line_offset(line as usize) as f64),
        }
    })?;
    let b = rich_text_scroll_bar(world, e)?;
    let max = world.get::<UiRange>(b).map_or(0.0, |r| r.max);
    scroll_bar_to(world, e, to.unwrap_or(max))
}

/// Scrolls rich text label `e` to paragraph `paragraph` (Godot's `scroll_to_paragraph`).
pub fn rich_text_scroll_to_paragraph(
    world: &mut World,
    e: Entity,
    paragraph: i32,
) -> Result<(), String> {
    let to = rich_text_read(world, e, |_, l| match paragraph {
        ..=0 => Some(0.0),
        p if p as usize >= l.paras.len() => None,
        p => Some(l.paragraph_offset(p as usize) as f64),
    })?;
    let b = rich_text_scroll_bar(world, e)?;
    let max = world.get::<UiRange>(b).map_or(0.0, |r| r.max);
    scroll_bar_to(world, e, to.unwrap_or(max))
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
/// wheel is taken only when the position moved.
pub(crate) fn pointer(world: &mut World, e: Entity, r: &InputEvent, _at: [f32; 2]) -> bool {
    let Some(&rt) = world.get::<UiRichText>(e) else {
        return false;
    };
    let Some(bar) = find_bar(world, e).filter(|_| rt.scroll_active) else {
        return false;
    };
    let b = world.get::<UiRange>(bar).copied().unwrap_or_default();
    match r.kind {
        INPUT_WHEEL if r.dy != 0.0 => {
            range::scroll(world, bar, -r.dy as f64 * b.page / 16.0, cause(r));
            world
                .get::<UiRange>(bar)
                .is_some_and(|n| n.value != b.value)
        }
        INPUT_PAN => {
            let _ = range::set(
                world,
                bar,
                b.value + b.page * r.dy as f64 / 16.0,
                Some(cause(r)),
            );
            false
        }
        _ => false,
    }
}

/// Keys on the focused rich text label while its scroll bar shows: page up and down, up and
/// down by a line of the normal font, home and end.
pub(crate) fn key(
    world: &mut World,
    e: Entity,
    r: &InputEvent,
    matches: &mut dyn FnMut(&mut World, &str) -> bool,
) -> bool {
    if r.flags & INPUT_PRESSED == 0 || !state(world, e).bar {
        return false;
    }
    let Some(bar) = find_bar(world, e) else {
        return false;
    };
    let b = world.get::<UiRange>(bar).copied().unwrap_or_default();
    let line = crate::text::TEXT.read(world).map_or(0.0, |t| {
        let font = t.face(value(world, e, DATA_FONT, "normal_font").entity());
        let size = value(world, e, DATA_FONT_SIZE, "normal_font_size").int() as f32;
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
        if matches(world, action) {
            range::scroll(world, bar, d, cause);
            return true;
        }
    }
    for (action, to) in [("ui_home", 0.0), ("ui_end", b.max)] {
        if matches(world, action) {
            range::scroll_to(world, bar, to, cause);
            return true;
        }
    }
    false
}

// ---- drawing ----

/// The `normal` box over the node, and the `focus` box while the focus shows.
pub(crate) fn drawing(world: &World, e: Entity) -> Vec<u8> {
    if world.get::<UiRichText>(e).is_none() {
        return vec![];
    }
    let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let rect = [0.0, 0.0, size[0], size[1]];
    let mut l = DrawList::new();
    if let Some(b) = value(world, e, DATA_STYLEBOX, "normal").entity() {
        l.style_box(b, rect);
    }
    let focused = (world.get::<UiState>(e)).is_some_and(|s| s.flags & STATE_FOCUS_VISIBLE != 0);
    if focused && let Some(b) = value(world, e, DATA_STYLEBOX, "focus").entity() {
        l.style_box(b, rect);
    }
    l.to_bytes()
}

/// The glyphs rich text label `e` draws at `size`: each in the colour of its nearest colour
/// tag, else the theme's `default_color`; list prefixes in their row's colour.
pub(crate) fn text_draws(
    world: &World,
    e: Entity,
    size: [f32; 2],
) -> Option<(LabelStyle, Vec<GlyphDraw>)> {
    let r = *world.get::<UiRichText>(e)?;
    let st = state(world, e);
    let t = crate::text::TEXT.read(world)?;
    let docs = RICH_DOCS.get(world)?;
    let mut nodes = docs.nodes.lock().unwrap();
    let node = nodes.get_mut(&e)?;
    lay_out(world, e, &r, node, st.wrap);
    let (inset, offset, bottom) = inset(world, e);
    let bar_w = find_bar(world, e).map_or(0.0, |b| layout::arrangers::kid(world, b).bound_min()[0]);
    let view = View {
        size,
        offset,
        inset,
        margin_bottom: bottom,
        scroll: st.scroll,
        v_align: r.v_align,
        layout_rtl: is_rtl(world, e),
        scroll_w: if st.bar { bar_w } else { 0.0 },
    };
    let base = color(world, e, "default_color");
    let drawn = node.layout.draws(&node.doc, &view);
    let glyphs = (drawn.glyphs.into_iter())
        .map(|g| GlyphDraw {
            font: g.glyph.font,
            id: g.glyph.id,
            size: g.glyph.size,
            flags: g.glyph.flags,
            at: g.at,
            color: node.doc.find_color(g.item, base),
            outline: 0.0,
        })
        .collect();
    let font = value(world, e, DATA_FONT, "normal_font").entity();
    Some((text::raster_style(world, &t, font), glyphs))
}

// ---- accessibility ----

/// What a screen reader gets of rich text label `e`: static text whose value is the text
/// without tags, scrolled as its scroll bar.
pub(crate) fn describe(world: &World, e: Entity, n: &mut luna_platform::accesskit::Node) -> bool {
    if !draws(world, e) {
        return false;
    }
    n.set_role(luna_platform::accesskit::Role::Label);
    let docs = RICH_DOCS.get(world);
    let nodes = docs.as_ref().map(|d| d.nodes.lock().unwrap());
    if let Some(node) = nodes.as_ref().and_then(|n| n.get(&e)) {
        n.set_value(node.doc.parsed_text());
    }
    if let Some(r) = find_bar(world, e).and_then(|b| world.get::<UiRange>(b))
        && state(world, e).bar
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

luna_app::api_facade! {
    /// Typed calls into `luna.ui.rich_text.v1`: building and scrolling rich text labels from
    /// any module.
    pub mod rich_text_api = "luna.ui.rich_text.v1" {
        0 => fn append_text(RichTextNode) -> RichTextDone;
        1 => fn clear(RichTextNode) -> RichTextDone;
        2 => fn pop(RichTextPop) -> RichTextDone;
        3 => fn scroll_to(RichTextScrollTo) -> RichTextDone;
    }
}

/// Provides `luna.ui.rich_text.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide_api(include_str!("../../api/luna.ui.rich_text.v1.json"), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, OK, WRONG_PHASE};
    let node = |n: Option<Entity>, w: &World| n.filter(|&n| w.contains(n));
    let done = match call.entry {
        0 | 1 => {
            let Ok(i) = call.input::<RichTextNode>() else {
                return INVALID;
            };
            let Some(w) = call.world.write() else {
                return WRONG_PHASE;
            };
            let Some(e) = node(i.node, w) else {
                return NOT_FOUND;
            };
            let res = if call.entry == 0 {
                let id = w.register_blob(RICH_APPEND_BLOB);
                let text = String::from_utf8_lossy(w.blob(e, id).unwrap_or(&[])).into_owned();
                rich_text_append(w, e, &text)
            } else {
                rich_text_edit(w, e, |d| d.clear())
            };
            res.map_or(NOT_FOUND, |_| OK)
        }
        2 => {
            let Ok(i) = call.input::<RichTextPop>() else {
                return INVALID;
            };
            let Some(w) = call.world.write() else {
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
            let Some(w) = call.world.write() else {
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
