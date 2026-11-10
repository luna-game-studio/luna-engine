//! Item lists (`item_list`, Godot's ItemList): selectable items in one or more columns, with
//! icons, scrolled by two scroll bars.
//!
//! Each item is a child node of kind `list_item` (`UiListItem`, its text the `luna-ui::text`
//! blob shaped as a label's), ignoring the mouse; the list routes the pointer and keys and
//! emits the events. The list's arranger is Godot's best fit: items keep their minimum (icon,
//! text and separations), rows take their tallest item, and columns are as many as fit. The
//! scroll position is the `UiRange::value` of the scroll bar parts `v_scroll` and `h_scroll`.
//!
//! Before each layout `sync` keeps the parts and gives every item the list's text settings;
//! after it `after_layout` sets the bars from the content, scrolls the current item into view
//! when asked, and writes each item's `look` (hovered, cursor, focus, guide line) for drawing.

use luna_ecs::{Entity, Registry, Symbol, component};
use luna_platform_module::{
    INPUT_CAUSE_AGENT, INPUT_KEY, INPUT_MOUSE_BUTTON, INPUT_PAN, INPUT_POINTER_MOVED,
    INPUT_PRESSED, INPUT_REPEAT, INPUT_WHEEL, InputEvent, KeyboardState, MOD_ALT, MOD_CTRL,
    MOD_META, MOD_SHIFT, PLATFORM,
};

use crate::draw::{DrawList, UiTexture};
use crate::layout::arrangers::{Kid, Me};
use crate::style::{
    DATA_COLOR, DATA_CONSTANT, DATA_FONT, DATA_FONT_SIZE, DATA_ICON, DATA_STYLEBOX, StyleBox, value,
};
use crate::text::{LabelStyle, TEXT_BLOB, UiLabel};
use crate::widgets::label::{GlyphDraw, Inset, Lines, draws_with};
use crate::widgets::range::{self, UiRange};
use crate::*;

/// `UiItemList::select_mode` values.
pub const LIST_SELECT_SINGLE: u8 = 0;
pub const LIST_SELECT_MULTI: u8 = 1;
pub const LIST_SELECT_TOGGLE: u8 = 2;

/// `UiItemList::icon_mode` values: the icon above the text, or before it.
pub const ICON_MODE_TOP: u8 = 0;
pub const ICON_MODE_LEFT: u8 = 1;

/// `UiItemList::scroll_hint_mode` values.
pub const LIST_HINT_DISABLED: u8 = 0;
pub const LIST_HINT_BOTH: u8 = 1;
pub const LIST_HINT_TOP: u8 = 2;
pub const LIST_HINT_BOTTOM: u8 = 3;

/// `UiListItem::look` bits, written by `luna.ui`: the pointer is over the item, it is the
/// list's current item shown as a cursor, the list shows the focus, a guide line runs above it.
pub const LOOK_HOVERED: u8 = 1;
pub const LOOK_CURSOR: u8 = 2;
pub const LOOK_FOCUS: u8 = 4;
pub const LOOK_GUIDE: u8 = 8;

/// Part names of an item list's scroll bars.
pub const LIST_V_SCROLL_PART: &str = "v_scroll";
pub const LIST_H_SCROLL_PART: &str = "h_scroll";

/// Blob of an item list: the type-ahead search text (UTF-8), written by `luna.ui`.
pub const SEARCH_BLOB: &str = "luna-ui::search";

/// The wheel and pan gestures scroll by the page over this.
const PAGE_DIVISOR: f64 = 8.0;
/// Seconds between typed characters that keep extending the type-ahead search (Godot's
/// `gui/timers/incremental_search_max_interval_msec`).
const SEARCH_INTERVAL: f64 = 2.0;
/// Two left presses this close in seconds and units make a double click.
const DOUBLE_CLICK_TIME: f64 = 0.4;
const DOUBLE_CLICK_DISTANCE: f32 = 5.0;
/// Godot's column count when columns are unlimited.
const UNLIMITED: i64 = 0x7FFF_FFFF;

component! {
    /// An item list's configuration. `select_mode` (`LIST_SELECT_*`); `icon_mode`
    /// (`ICON_MODE_*`); `max_columns` (0: as many as fit); `max_text_lines` (at least 1) lines
    /// of text under a top icon; `fixed_column_width` (0: the item's own); `fixed_icon_size`
    /// (both axes above 0 to apply) and `icon_scale`; `same_column_width`; `auto_width` and
    /// `auto_height` make the content the list's minimum; `wraparound_items` wraps items into
    /// rows (else one row scrolls sideways); `text_overrun` (`text::OVERRUN_*`);
    /// `scroll_hint_mode` (`LIST_HINT_*`) tiled with `tile_scroll_hint`; `allow_reselect`,
    /// `allow_rmb_select`, `allow_search`. Written by `luna.ui`: `scroll`, the whole-pixel
    /// scroll position (the bars' values, truncated).
    pub struct UiItemList {
        pub fixed_icon_size: [i32; 2],
        pub scroll: [i32; 2],
        pub icon_scale: f32,
        pub fixed_column_width: i32,
        pub max_columns: i32,
        pub max_text_lines: i32,
        pub select_mode: u8,
        pub icon_mode: u8,
        pub text_overrun: u8,
        pub scroll_hint_mode: u8,
        pub allow_reselect: bool,
        pub allow_rmb_select: bool,
        pub allow_search: bool,
        pub auto_width: bool,
        pub auto_height: bool,
        pub same_column_width: bool,
        pub wraparound_items: bool,
        pub tile_scroll_hint: bool,
    }
}

impl Default for UiItemList {
    fn default() -> Self {
        UiItemList {
            fixed_icon_size: [0; 2],
            scroll: [0; 2],
            icon_scale: 1.0,
            fixed_column_width: 0,
            max_columns: 1,
            max_text_lines: 1,
            select_mode: LIST_SELECT_SINGLE,
            icon_mode: ICON_MODE_LEFT,
            text_overrun: text::OVERRUN_TRIM_ELLIPSIS,
            scroll_hint_mode: LIST_HINT_DISABLED,
            allow_reselect: false,
            allow_rmb_select: false,
            allow_search: true,
            auto_width: false,
            auto_height: false,
            same_column_width: false,
            wraparound_items: true,
            tile_scroll_hint: false,
        }
    }
}

component! {
    /// What an item list remembers between inputs, written by `luna.ui` (and `current` by the
    /// selection functions): the `current` item (the keyboard cursor), the `hovered` one, the
    /// anchor of a Shift range, a press whose single selection waits for its release
    /// (`deferred`), the last left press (`clicked` at `click_at`, `click_time`), when the
    /// type-ahead text was last typed (`search_time`), a pending `ensure_visible`, and
    /// `layout_key`, the item settings the items were last measured with.
    #[derive(Default)]
    pub struct UiItemListState {
        pub current: Option<Entity>,
        pub hovered: Option<Entity>,
        pub shift_anchor: Option<Entity>,
        pub deferred: Option<Entity>,
        pub click_time: f64,
        pub search_time: f64,
        pub layout_key: u64,
        pub click_at: [f32; 2],
        pub clicked: bool,
        pub ensure_visible: bool,
    }
}

component! {
    /// An item of the item list it is a child of; its text is its `luna-ui::text` blob. `icon`
    /// is a texture entity drawn with `icon_modulate`, cut to `icon_region` (x, y, width,
    /// height; a zero size takes the whole texture) and drawn sideways when `icon_transposed`.
    /// `custom_fg` replaces the text colour and `custom_bg` fills the item when their alpha is
    /// above 0. Only `selectable` items that are not `disabled` can be selected; a disabled
    /// item ignores clicks and draws at half alpha. `look` (`LOOK_*`) is written by `luna.ui`.
    pub struct UiListItem {
        pub icon: Option<Entity>,
        pub icon_region: [f32; 4],
        #[color(srgb)] pub icon_modulate: [f32; 4],
        #[color(srgb)] pub custom_fg: [f32; 4],
        #[color(srgb)] pub custom_bg: [f32; 4],
        pub selectable: bool,
        pub selected: bool,
        pub disabled: bool,
        pub icon_transposed: bool,
        pub look: u8,
    }
}

impl Default for UiListItem {
    fn default() -> Self {
        UiListItem {
            icon: None,
            icon_region: [0.0; 4],
            icon_modulate: [1.0; 4],
            custom_fg: [0.0; 4],
            custom_bg: [0.0; 4],
            selectable: true,
            selected: false,
            disabled: false,
            icon_transposed: false,
            look: 0,
        }
    }
}

component! {
    /// Input of `luna.ui.item_list.v1` `select`.
    #[derive(Default)]
    pub struct ItemListSelect { pub node: Option<Entity>, pub item: Option<Entity>, pub single: u32 }
}

component! {
    /// Input of `luna.ui.item_list.v1` `deselect`.
    #[derive(Default)]
    pub struct ItemListDeselect { pub node: Option<Entity>, pub item: Option<Entity> }
}

component! {
    /// Output of the `luna.ui.item_list.v1` entries.
    #[derive(Default)]
    pub struct ItemListDone {}
}

luna_app::api_facade! {
    /// Typed calls into `luna.ui.item_list.v1`: selecting items of item lists from any module.
    pub mod item_list_api = "luna.ui.item_list.v1" {
        0 => fn select(ItemListSelect) -> ItemListDone;
        1 => fn deselect(ItemListDeselect) -> ItemListDone;
    }
}

/// Provides `luna.ui.item_list.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide_api(include_str!("../../api/luna.ui.item_list.v1.luna"), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, OK, WRONG_PHASE};
    let done = match call.entry {
        0 => {
            let Ok(i) = call.input::<ItemListSelect>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            match (i.node, i.item) {
                (Some(l), Some(it)) if w.contains(l) && w.contains(it) => {
                    select_item(w, l, it, i.single != 0).map_or(NOT_FOUND, |_| OK)
                }
                _ => NOT_FOUND,
            }
        }
        _ => {
            let Ok(i) = call.input::<ItemListDeselect>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            match (i.node.filter(|&l| w.contains(l)), i.item) {
                (Some(l), None) => deselect_all_items(w, l).map_or(NOT_FOUND, |_| OK),
                (Some(l), Some(it)) if w.contains(it) => {
                    deselect_item(w, l, it).map_or(NOT_FOUND, |_| OK)
                }
                _ => NOT_FOUND,
            }
        }
    };
    if done != OK {
        return done;
    }
    call.output(&ItemListDone {})
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiItemList>();
    registry.register::<UiItemListState>();
    registry.register::<UiListItem>();
    registry.register_blob(SEARCH_BLOB);
}

/// Defines the kinds `item_list` and `list_item` when they are missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "item_list", "ItemList") {
        let canvas = UiCanvas {
            clip_contents: true,
            ..UiCanvas::default()
        };
        let focus = UiFocus {
            mode: FOCUS_ALL,
            ..UiFocus::default()
        };
        let state = UiItemListState::default();
        registry.insert(e, (UiItemList::default(), state, canvas, focus));
    }
    if let Some(e) = kinds::define(registry, "list_item", "ItemList") {
        let mouse = UiMouse {
            filter: MOUSE_IGNORE,
            ..UiMouse::default()
        };
        registry.insert(e, (UiListItem::default(), UiLabel::default(), mouse));
    }
}

/// The theme items an item list reads; its items read their list's.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    if registry.get::<UiListItem>(e).is_some() {
        return Some(&[]);
    }
    registry
        .get::<UiItemList>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_STYLEBOX, "panel"),
                (DATA_STYLEBOX, "focus"),
                (DATA_STYLEBOX, "hovered"),
                (DATA_STYLEBOX, "hovered_selected"),
                (DATA_STYLEBOX, "hovered_selected_focus"),
                (DATA_STYLEBOX, "selected"),
                (DATA_STYLEBOX, "selected_focus"),
                (DATA_STYLEBOX, "cursor"),
                (DATA_STYLEBOX, "cursor_unfocused"),
                (DATA_CONSTANT, "h_separation"),
                (DATA_CONSTANT, "v_separation"),
                (DATA_CONSTANT, "icon_margin"),
                (DATA_CONSTANT, "line_separation"),
                (DATA_CONSTANT, "outline_size"),
                (DATA_FONT, "font"),
                (DATA_FONT_SIZE, "font_size"),
                (DATA_COLOR, "font_color"),
                (DATA_COLOR, "font_hovered_color"),
                (DATA_COLOR, "font_selected_color"),
                (DATA_COLOR, "font_hovered_selected_color"),
                (DATA_COLOR, "font_outline_color"),
                (DATA_COLOR, "guide_color"),
                (DATA_COLOR, "scroll_hint_color"),
                (DATA_ICON, "scroll_hint"),
            ]
        })
}

fn list_of(registry: &Registry, e: Entity) -> Result<UiItemList, String> {
    registry
        .get::<UiItemList>(e)
        .copied()
        .filter(|_| registry.get::<UiNode>(e).is_some())
        .ok_or_else(|| format!("entity {} is no item list", e.to_bits()))
}

fn state(registry: &Registry, e: Entity) -> UiItemListState {
    registry
        .get::<UiItemListState>(e)
        .copied()
        .unwrap_or_default()
}

/// Writes `v` unless `e` holds it already; returns whether it wrote.
fn put<T: luna_ecs::Component + PartialEq>(registry: &mut Registry, e: Entity, v: T) -> bool {
    let differs = registry.get::<T>(e) != Some(&v);
    if differs {
        registry.insert(e, (v,));
    }
    differs
}

fn item(registry: &Registry, e: Entity) -> UiListItem {
    registry.get::<UiListItem>(e).copied().unwrap_or_default()
}

/// The items of item list `e` in index order: its visible children that are not parts.
pub fn list_items(registry: &Registry, e: Entity) -> Vec<Entity> {
    layout::arrangers::arranged(registry, e)
}

fn can_select(registry: &Registry, it: Entity) -> bool {
    registry
        .get::<UiListItem>(it)
        .is_some_and(|i| i.selectable && !i.disabled)
}

fn set_selected(registry: &mut Registry, it: Entity, on: bool) {
    if let Some(&i) = registry.get::<UiListItem>(it) {
        put(registry, it, UiListItem { selected: on, ..i });
    }
}

fn index_in(registry: &Registry, l: Entity, it: Entity) -> Result<usize, String> {
    list_items(registry, l)
        .iter()
        .position(|&x| x == it)
        .ok_or_else(|| format!("entity {} is no item of the list", it.to_bits()))
}

/// Selects item `it` of item list `l` (Godot's `select`): with `single` or in single mode it
/// becomes the only selected item and the current one (unless it cannot be selected); else
/// it is added to the selection. Emits nothing.
pub fn select_item(
    registry: &mut Registry,
    l: Entity,
    it: Entity,
    single: bool,
) -> Result<(), String> {
    let list = list_of(registry, l)?;
    index_in(registry, l, it)?;
    select(
        registry,
        l,
        it,
        single || list.select_mode == LIST_SELECT_SINGLE,
    );
    Ok(())
}

fn select(registry: &mut Registry, l: Entity, it: Entity, single: bool) {
    if !can_select(registry, it) {
        return;
    }
    if single {
        for x in list_items(registry, l) {
            set_selected(registry, x, x == it);
        }
        let s = state(registry, l);
        put(
            registry,
            l,
            UiItemListState {
                current: Some(it),
                ensure_visible: false,
                ..s
            },
        );
    } else {
        set_selected(registry, it, true);
    }
}

/// Deselects item `it` of item list `l` (Godot's `deselect`); in single mode the list has no
/// current item afterwards. Emits nothing.
pub fn deselect_item(registry: &mut Registry, l: Entity, it: Entity) -> Result<(), String> {
    let list = list_of(registry, l)?;
    index_in(registry, l, it)?;
    deselect(registry, l, it, list.select_mode);
    Ok(())
}

fn deselect(registry: &mut Registry, l: Entity, it: Entity, mode: u8) {
    set_selected(registry, it, false);
    if mode == LIST_SELECT_SINGLE {
        set_current_raw(registry, l, None);
    }
}

fn set_current_raw(registry: &mut Registry, l: Entity, current: Option<Entity>) {
    let s = state(registry, l);
    put(registry, l, UiItemListState { current, ..s });
}

/// Deselects every item of item list `l`, which has no current item afterwards (Godot's
/// `deselect_all`; nothing happens to an empty list). Emits nothing.
pub fn deselect_all_items(registry: &mut Registry, l: Entity) -> Result<(), String> {
    list_of(registry, l)?;
    let items = list_items(registry, l);
    if items.is_empty() {
        return Ok(());
    }
    for it in items {
        set_selected(registry, it, false);
    }
    set_current_raw(registry, l, None);
    Ok(())
}

/// The selected items of item list `l` in index order; in single mode only the first.
pub fn selected_items(registry: &Registry, l: Entity) -> Vec<Entity> {
    let single = registry
        .get::<UiItemList>(l)
        .is_some_and(|s| s.select_mode == LIST_SELECT_SINGLE);
    let mut out: Vec<Entity> = list_items(registry, l)
        .into_iter()
        .filter(|&x| item(registry, x).selected)
        .collect();
    if single {
        out.truncate(1);
    }
    out
}

/// Scrolls item list `l` so its current item shows, at the next layout (Godot's
/// `ensure_current_is_visible`).
pub fn ensure_current_item_visible(registry: &mut Registry, l: Entity) -> Result<(), String> {
    list_of(registry, l)?;
    let s = state(registry, l);
    put(
        registry,
        l,
        UiItemListState {
            ensure_visible: true,
            ..s
        },
    );
    Ok(())
}

/// Godot's `set_current`: in single mode selects `it` alone; else only moves the cursor.
fn set_current(registry: &mut Registry, l: Entity, it: Entity, mode: u8) {
    if state(registry, l).current == Some(it) {
        return;
    }
    if mode == LIST_SELECT_SINGLE {
        select(registry, l, it, true);
    } else {
        set_current_raw(registry, l, Some(it));
    }
}

// ---- metrics and layout ----

fn int(registry: &Registry, e: Entity, name: &str) -> f32 {
    value(registry, e, DATA_CONSTANT, name).int() as f32
}

fn margins(registry: &Registry, e: Entity) -> [f32; 4] {
    let b = value(registry, e, DATA_STYLEBOX, "panel").entity();
    let sb = b.and_then(|b| StyleBox::get(registry, b));
    std::array::from_fn(|s| sb.map_or(0.0, |sb| sb.margin(s)))
}

fn is_rtl(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

fn size_of(registry: &Registry, e: Entity) -> [f32; 2] {
    registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size)
}

fn shown(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiCanvas>(e).is_some_and(|c| c.visible)
}

/// The size an item's icon takes before scaling: its region, else its texture, swapped when
/// transposed; `None` without a texture.
fn icon_size(registry: &Registry, i: &UiListItem) -> Option<[f32; 2]> {
    let t = i.icon.and_then(|t| registry.get::<UiTexture>(t))?;
    let r = i.icon_region;
    let mut s = if r[2] != 0.0 && r[3] != 0.0 {
        [r[2].abs(), r[3].abs()]
    } else {
        [t.width as f32, t.height as f32]
    };
    if i.icon_transposed {
        s.swap(0, 1);
    }
    Some(s)
}

fn icon_scale(list: &UiItemList) -> f32 {
    if list.icon_scale.is_finite() {
        list.icon_scale
    } else {
        1.0
    }
}

/// The size an item's icon is drawn at: the fixed icon size or its own, scaled.
fn icon_box(registry: &Registry, list: &UiItemList, i: &UiListItem) -> Option<[f32; 2]> {
    let own = icon_size(registry, i)?;
    let s = icon_scale(list);
    let f = list.fixed_icon_size;
    Some(if f[0] > 0 && f[1] > 0 {
        [f[0] as f32 * s, f[1] as f32 * s]
    } else {
        [own[0] * s, own[1] * s]
    })
}

fn has_text(registry: &Registry, it: Entity) -> bool {
    let id = registry.blob_id(TEXT_BLOB);
    id.and_then(|id| registry.blob(it, id))
        .is_some_and(|t| !t.is_empty())
}

/// The size of an item's text when it is `width` wide: its widest shown line by the shown
/// lines' height (Godot's `TextParagraph::get_size`).
fn text_size(registry: &Registry, it: Entity, width: f32) -> [f32; 2] {
    let Some(l) = Lines::with_inset(registry, it, width, Inset::default()) else {
        return [0.0; 2];
    };
    let max = l.s.label.max_lines_visible;
    let lines = l.paras.iter().flat_map(|p| &p.lines);
    let shown = if max >= 0 { max as usize } else { usize::MAX };
    let w = lines
        .take(shown)
        .fold(0.0f32, |w, line| w.max(line.text.width));
    [w, l.min[1]]
}

/// Godot's item minimum: icon, icon margin and text, the fixed column width, plus the
/// separations.
pub(crate) fn item_min(registry: &Registry, it: Entity, _width: f32) -> [f32; 2] {
    let Some(l) = tree::parent(registry, it).filter(|&l| registry.get::<UiItemList>(l).is_some())
    else {
        return [0.0; 2];
    };
    let list = *registry.get::<UiItemList>(l).unwrap();
    let i = item(registry, it);
    let top = list.icon_mode == ICON_MODE_TOP;
    let text = has_text(registry, it);
    let mut m = [0.0f32; 2];
    if let Some(s) = icon_box(registry, &list, &i) {
        m = s;
        if text {
            m[if top { 1 } else { 0 }] += int(registry, l, "icon_margin");
        }
    }
    if text {
        let wrap = match list.fixed_column_width {
            w if w > 0 => w as f32,
            _ => f32::MAX,
        };
        let s = text_size(registry, it, wrap);
        if top {
            m[0] = m[0].max(s[0]);
            m[1] += s[1] + int(registry, l, "line_separation") * max_lines(&list) as f32;
        } else {
            m[1] = m[1].max(s[1]);
            m[0] += s[0];
        }
    }
    if list.fixed_column_width > 0 {
        m[0] = list.fixed_column_width as f32;
    }
    m[1] += int(registry, l, "v_separation").max(0.0);
    m[0] += int(registry, l, "h_separation").max(0.0);
    m
}

fn max_lines(list: &UiItemList) -> i32 {
    list.max_text_lines.max(1)
}

/// The measure function of list items.
pub(crate) fn measure_fn(registry: &Registry, e: Entity) -> Option<layout::MeasureFn> {
    registry.get::<UiListItem>(e)?;
    Some(layout::MeasureFn {
        min: item_min,
        height_for_width: false,
    })
}

/// Items placed by Godot's best fit, in content space (before the panel offset and scroll).
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    /// Each item's x, y, width and height.
    pub cells: Vec<[f32; 4]>,
    /// Items per row (`0x7FFFFFFF` when unlimited and all fit).
    pub columns: i64,
    /// The content's width and height.
    pub content: [f32; 2],
}

/// What an item list's layout reads.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemList {
    pub max_columns: i32,
    pub auto: [bool; 2],
    pub wrap: bool,
    pub same_width: bool,
    pub rtl: bool,
    /// The theme's `h_separation`, at least 0.
    pub hsep: f32,
    /// The `panel` box's margins (left, top, right, bottom).
    pub margins: [f32; 4],
    pub scroll: [i32; 2],
    /// The minimum width of the vertical bar and height of the horizontal one.
    pub bar_min: [f32; 2],
    /// The same capped by their maximums, 0 while hidden (the room they take).
    pub bar_room: [f32; 2],
}

impl ItemList {
    pub fn of(registry: &Registry, e: Entity, l: &UiItemList) -> ItemList {
        let bars = find_parts(registry, e);
        let kid = |i: usize| bars.map(|b| layout::arrangers::kid(registry, b[i]));
        let v = kid(0);
        let h = kid(1);
        let room = |k: Option<Kid>, i: usize, a: usize| match (k, bars) {
            (Some(k), Some(b)) if shown(registry, b[i]) => k.bound_min()[a],
            _ => 0.0,
        };
        ItemList {
            max_columns: l.max_columns,
            auto: [l.auto_width, l.auto_height],
            wrap: l.wraparound_items,
            same_width: l.same_column_width,
            rtl: is_rtl(registry, e),
            hsep: int(registry, e, "h_separation").max(0.0),
            margins: margins(registry, e),
            scroll: l.scroll,
            bar_min: [
                v.map_or(0.0, |k| k.measure.min[0]),
                h.map_or(0.0, |k| k.measure.min[1]),
            ],
            bar_room: [room(v, 0, 0), room(h, 1, 1)],
        }
    }

    fn panel_min(&self) -> [f32; 2] {
        let [l, t, r, b] = self.margins;
        [l + r, t + b]
    }

    /// Godot's `force_update_list_size` over the items' minimums in a list of `size`.
    pub fn grid(&self, size: [f32; 2], mins: &[[f32; 2]]) -> Grid {
        let pm = self.panel_min();
        let max_col = mins.iter().fold(0.0f32, |m, s| m.max(s[0] - self.hsep));
        let mut fit = size[0] - pm[0];
        let mut cols = if self.max_columns > 0 {
            self.max_columns as i64
        } else {
            UNLIMITED
        };
        loop {
            let mut cells: Vec<[f32; 4]> = mins.iter().map(|m| [0.0, 0.0, m[0], m[1]]).collect();
            let (mut x, mut y, mut col) = (0.0f32, 0.0f32, 0i64);
            let (mut max_w, mut max_h) = (0i64, 0i64);
            let (mut all_fit, mut row) = (true, 0);
            for i in 0..cells.len() {
                if self.same_width {
                    cells[i][2] = max_col + self.hsep;
                }
                if cols > 1 && cells[i][2] + x > fit && !self.auto[0] && self.wrap {
                    cols = col.max(1);
                    all_fit = false;
                    break;
                }
                cells[i][0] = x;
                cells[i][1] = y;
                max_h = max_h.max(cells[i][3] as i64);
                x += cells[i][2];
                max_w = max_w.max(x as i64);
                col += 1;
                if col == cols {
                    for c in &mut cells[row..=i] {
                        c[3] = max_h as f32;
                    }
                    x = 0.0;
                    y += max_h as f32;
                    (col, max_h, row) = (0, 0, i + 1);
                }
            }
            let v_page = (size[1] - pm[1]).max(0.0);
            let v_max = v_page.max(y + max_h as f32);
            if v_page >= v_max || self.rtl {
                fit -= self.bar_min[0];
            }
            if all_fit {
                for c in &mut cells[row..] {
                    c[3] = max_h as f32;
                }
                return Grid {
                    cells,
                    columns: cols,
                    content: [max_w as f32, y + max_h as f32],
                };
            }
        }
    }

    /// The bars' pages and maximums (vertical, horizontal) for content in a list of `size`.
    fn ranges(&self, size: [f32; 2], content: [f32; 2]) -> [[f32; 2]; 2] {
        let pm = self.panel_min();
        let v_page = (size[1] - pm[1]).max(0.0);
        let h_page = (size[0] - pm[0]).max(0.0);
        let h_max = if self.wrap {
            0.0
        } else {
            h_page.max(content[0])
        };
        [[v_page, v_page.max(content[1])], [h_page, h_max]]
    }

    /// The content as the minimum along the auto axes, with the bar it would need.
    pub fn measure(&self, size: [f32; 2], kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        let mins: Vec<[f32; 2]> = kids.iter().map(|k| k.measure.min).collect();
        let g = self.grid(size, &mins);
        let [[vp, vm], [hp, hm]] = self.ranges(size, g.content);
        let pm = self.panel_min();
        let w = g.content[0] + pm[0] + if vm > vp { self.bar_min[0] } else { 0.0 };
        let h = g.content[1] + pm[1] + if hm > hp { self.bar_min[1] } else { 0.0 };
        let min = [
            if self.auto[0] { w } else { 0.0 },
            if self.auto[1] { h } else { 0.0 },
        ];
        (min, min)
    }

    /// The width items have: the list less its panel and the vertical bar while it shows.
    fn width(&self, size: [f32; 2]) -> f32 {
        size[0] - self.panel_min()[0] - self.bar_room[0]
    }

    /// Each item's rect: its cell moved by the panel offset and the scroll position, mirrored
    /// under RTL; in one column items reach the end of the list.
    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        let mins: Vec<[f32; 2]> = kids.iter().map(|k| k.measure.min).collect();
        let g = self.grid(size, &mins);
        let width = self.width(size);
        let [ml, mt, mr, _] = self.margins;
        let [hs, vs] = self.scroll.map(|v| v as f32);
        g.cells
            .iter()
            .map(|&[cx, cy, w, h]| {
                let w = if g.columns == 1 { width - cx } else { w };
                let x = if me.rtl {
                    size[0] - mr - cx - w - hs
                } else {
                    ml + cx - hs
                };
                UiRect {
                    position: [x, mt + cy - vs],
                    size: [w, h],
                }
            })
            .collect()
    }
}

/// The grid of item list `e` at its current size, from its items' measures.
fn current_grid(registry: &Registry, e: Entity) -> Option<(ItemList, Grid)> {
    let l = registry.get::<UiItemList>(e)?;
    let il = ItemList::of(registry, e, l);
    let mins: Vec<[f32; 2]> = list_items(registry, e)
        .into_iter()
        .map(|k| layout::arrangers::kid(registry, k).measure.min)
        .collect();
    let g = il.grid(size_of(registry, e), &mins);
    Some((il, g))
}

// ---- parts ----

/// The vertical and horizontal scroll bars of item list `e`, when it has them.
fn find_parts(registry: &Registry, e: Entity) -> Option<[Entity; 2]> {
    let kids = tree::children(registry, e);
    let find = |name: &str| {
        let sym = registry.symbol(name)?.0;
        kids.iter().copied().find(|&k| {
            registry
                .get::<UiPart>(k)
                .is_some_and(|p| p.owner == Some(e) && p.part == sym)
        })
    };
    Some([find(LIST_V_SCROLL_PART)?, find(LIST_H_SCROLL_PART)?])
}

fn ensure_parts(registry: &mut Registry, e: Entity) -> [Entity; 2] {
    if let Some(p) = find_parts(registry, e) {
        return p;
    }
    let mut out = [e; 2];
    for (i, (name, kind)) in [
        (LIST_V_SCROLL_PART, "vscroll_bar"),
        (LIST_H_SCROLL_PART, "hscroll_bar"),
    ]
    .into_iter()
    .enumerate()
    {
        let sym = registry.intern(name).0;
        let kids = tree::children(registry, e);
        let found = kids.into_iter().find(|&k| {
            registry
                .get::<UiPart>(k)
                .is_some_and(|p| p.owner == Some(e) && p.part == sym)
        });
        out[i] = found.unwrap_or_else(|| {
            let p = spawn(registry, kind, Some(e)).expect("an item list is a node");
            registry.get_mut::<UiNode>(p).unwrap().flags |= NODE_PART;
            registry.get_mut::<UiFocus>(p).unwrap().mode = FOCUS_NONE;
            registry.get_mut::<UiCanvas>(p).unwrap().visible = false;
            registry.insert(
                p,
                (UiPart {
                    owner: Some(e),
                    part: sym,
                },),
            );
            p
        });
    }
    out
}

/// The vertical and horizontal scroll bars of item list `e` (Godot's `get_v_scroll_bar` and
/// `get_h_scroll_bar`), spawned when it has none yet.
pub fn item_list_scroll_bars(registry: &mut Registry, e: Entity) -> Result<[Entity; 2], String> {
    list_of(registry, e)?;
    Ok(ensure_parts(registry, e))
}

fn bar_value(registry: &Registry, bar: Entity) -> f64 {
    registry.get::<UiRange>(bar).map_or(0.0, |r| r.value)
}

/// What the measured items depend on in their list, hashed.
fn layout_key(registry: &Registry, e: Entity, l: &UiItemList) -> u64 {
    let font = value(registry, e, DATA_FONT, "font").entity();
    let words = [
        l.icon_mode as u64,
        l.max_text_lines as u64,
        l.fixed_column_width as u64,
        l.fixed_icon_size[0] as u64,
        l.fixed_icon_size[1] as u64,
        l.icon_scale.to_bits() as u64,
        l.text_overrun as u64,
        font.map_or(0, Entity::to_bits),
        value(registry, e, DATA_FONT_SIZE, "font_size").int() as u64,
        int(registry, e, "icon_margin") as u64,
        int(registry, e, "line_separation") as u64,
        int(registry, e, "h_separation") as u64,
        int(registry, e, "v_separation") as u64,
    ];
    // FNV-1a.
    words.iter().fold(0xcbf2_9ce4_8422_2325, |h, w| {
        (h ^ w).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Before layout: keeps every item list's scroll bars and scroll position, forgets the
/// hovered item once the pointer left, and gives each item the list's text settings.
pub(crate) fn sync(registry: &mut Registry) {
    // shortcut: every item of every list is visited each frame; follow change logs when lists
    // get long.
    for (e, l) in all::<UiItemList>(registry) {
        if registry.get::<UiNode>(e).is_none() {
            continue;
        }
        let [v, h] = ensure_parts(registry, e);
        let scroll = [bar_value(registry, h) as i32, bar_value(registry, v) as i32];
        put(registry, e, UiItemList { scroll, ..l });
        let mut s = state(registry, e);
        let inside = registry
            .get::<UiState>(e)
            .is_some_and(|st| st.flags & STATE_HOVERED != 0);
        if !inside {
            s.hovered = None;
        }
        let key = layout_key(registry, e, &l);
        let touch = s.layout_key != key;
        s.layout_key = key;
        put(registry, e, s);
        let top = l.icon_mode == ICON_MODE_TOP;
        for it in list_items(registry, e) {
            if let Some(&old) = registry.get::<UiLabel>(it) {
                let label = UiLabel {
                    h_align: if top {
                        text::ALIGN_H_CENTER
                    } else {
                        text::ALIGN_LEFT
                    },
                    autowrap: if top {
                        text::AUTOWRAP_WORD_SMART
                    } else {
                        text::AUTOWRAP_OFF
                    },
                    overrun: l.text_overrun,
                    max_lines_visible: max_lines(&l),
                    v_align: text::VALIGN_TOP,
                    ..old
                };
                put(registry, it, label);
            }
            if touch && registry.get::<UiListItem>(it).is_some() {
                // Measured again with the list's new settings.
                registry.get_mut::<UiListItem>(it);
            }
        }
    }
}

/// After layout: sets the bars from the content (showing those it needs) and places them,
/// scrolls the current item into view when asked, and writes each item's look. Returns whether
/// anything a layout reads changed.
pub(crate) fn after_layout(registry: &mut Registry) -> bool {
    let mut changed = false;
    for (e, l) in all::<UiItemList>(registry) {
        if registry.get::<UiNode>(e).is_none() {
            continue;
        }
        let Some([v, h]) = find_parts(registry, e) else {
            continue;
        };
        let Some((il, g)) = current_grid(registry, e) else {
            continue;
        };
        let size = size_of(registry, e);
        let [[vp, vm], [hp, hm]] = il.ranges(size, g.content);
        let rtl = il.rtl;
        let r = registry.get::<UiRange>(v).copied().unwrap_or_default();
        put(
            registry,
            v,
            UiRange {
                min: 0.0,
                max: vm as f64,
                page: vp as f64,
                ..r
            },
        );
        let (h_min, h_max) = if rtl && !il.wrap {
            (-(hm - hp) as f64, hp as f64)
        } else {
            (0.0, hm as f64)
        };
        let r = registry.get::<UiRange>(h).copied().unwrap_or_default();
        put(
            registry,
            h,
            UiRange {
                min: h_min,
                max: h_max,
                page: hp as f64,
                ..r
            },
        );
        for (bar, need) in [(v, vm > vp), (h, hm > hp)] {
            let value = if need { bar_value(registry, bar) } else { 0.0 };
            let _ = range::set(registry, bar, value, Some(events::CAUSE_API));
            let c = *registry.get::<UiCanvas>(bar).unwrap();
            changed |= put(registry, bar, UiCanvas { visible: need, ..c });
        }
        let s = state(registry, e);
        if s.ensure_visible {
            let items = list_items(registry, e);
            if let Some(i) = s.current.and_then(|c| items.iter().position(|&x| x == c)) {
                reveal(registry, g.cells[i], v, h);
            }
            put(
                registry,
                e,
                UiItemListState {
                    ensure_visible: false,
                    ..s
                },
            );
        }
        changed |= place_bars(registry, e, v, h, rtl);
        let scroll = [bar_value(registry, h) as i32, bar_value(registry, v) as i32];
        changed |= put(registry, e, UiItemList { scroll, ..l });
        write_looks(registry, e, &l, &g);
    }
    changed
}

/// Godot's ensure-selected-visible: the least scroll that shows `cell`.
fn reveal(registry: &mut Registry, cell: [f32; 4], v: Entity, h: Entity) {
    let [x, y, w, ht] = cell;
    for (bar, pos, len) in [(v, y, ht), (h, x, w)] {
        let Some(r) = registry.get::<UiRange>(bar).copied() else {
            continue;
        };
        let from = r.value as i32;
        let to = (from as f64 + r.page) as i32;
        let target = if pos < from as f32 {
            Some(pos as f64)
        } else if pos + len > to as f32 {
            Some((pos + len - (to - from) as f32) as f64)
        } else {
            None
        };
        if let Some(t) = target {
            let _ = range::set(registry, bar, t, Some(events::CAUSE_API));
        }
    }
}

/// Anchors the bars inside the panel margins as Godot does on each draw: the vertical one at
/// the end side above the horizontal one, the horizontal one along the bottom.
fn place_bars(registry: &mut Registry, e: Entity, v: Entity, h: Entity, rtl: bool) -> bool {
    let [ml, mt, mr, mb] = margins(registry, e);
    let room = |b: Entity| {
        if shown(registry, b) {
            layout::arrangers::kid(registry, b).bound_min()
        } else {
            [0.0; 2]
        }
    };
    let (vmin, hmin) = (room(v), room(h));
    let (lm, rm) = if rtl { (mr, ml) } else { (ml, mr) };
    let mut changed = false;
    for (bar, anchors, offsets) in [
        (
            v,
            [1.0, 0.0, 1.0, 1.0],
            [-vmin[0] - rm, mt, -rm, -hmin[1] - mb],
        ),
        (
            h,
            [0.0, 1.0, 1.0, 1.0],
            [lm, -hmin[1] - mb, -rm - vmin[0], -mb],
        ),
    ] {
        let p = *registry.get::<UiPlace>(bar).unwrap();
        changed |= put(
            registry,
            bar,
            UiPlace {
                anchors,
                offsets,
                ..p
            },
        );
    }
    changed
}

/// Writes each item's `look` from the list's state, focus and grid.
fn write_looks(registry: &mut Registry, e: Entity, l: &UiItemList, g: &Grid) {
    let s = state(registry, e);
    let focus = registry
        .get::<UiState>(e)
        .is_some_and(|st| st.flags & STATE_FOCUS_VISIBLE != 0);
    let cursor_mode = l.select_mode != LIST_SELECT_SINGLE;
    let guides = l.icon_mode != ICON_MODE_TOP;
    for (i, it) in list_items(registry, e).into_iter().enumerate() {
        let Some(&old) = registry.get::<UiListItem>(it) else {
            continue;
        };
        let mut look = 0;
        if s.hovered == Some(it) {
            look |= LOOK_HOVERED;
        }
        if cursor_mode && s.current == Some(it) {
            look |= LOOK_CURSOR;
        }
        if focus {
            look |= LOOK_FOCUS;
        }
        if guides && i as i64 >= g.columns && i as i64 % g.columns == 0 {
            look |= LOOK_GUIDE;
        }
        put(registry, it, UiListItem { look, ..old });
    }
}

// ---- input ----

pub(crate) fn now(registry: &Registry) -> f64 {
    let core = registry.find_singleton(luna_ecs::CORE);
    core.and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.elapsed)
}

pub(crate) fn modifiers(registry: &Registry) -> u32 {
    // shortcut: the modifiers at the end of the frame's input, as the view panner reads them.
    registry
        .find_singleton(PLATFORM)
        .and_then(|p| registry.get::<KeyboardState>(p))
        .map_or(0, |k| k.modifiers)
}

pub(crate) fn command_held(registry: &Registry) -> bool {
    let bit = if luna_platform::command_is_meta() {
        MOD_META
    } else {
        MOD_CTRL
    };
    modifiers(registry) & bit != 0
}

/// Godot's mouse button index of a button symbol (left 1, right 2, middle 3, back 8,
/// forward 9).
pub(crate) fn button_index(registry: &Registry, code: u32) -> i64 {
    match registry.symbol_name(Symbol(code)) {
        Some("Left") => 1,
        Some("Right") => 2,
        Some("Middle") => 3,
        Some("Back") => 8,
        Some("Forward") => 9,
        _ => 0,
    }
}

/// Emits `kind` from list `l` about item `it` (`item`, `i0` its index).
fn emit_item(
    registry: &mut Registry,
    l: Entity,
    kind: &str,
    cause: u32,
    it: Entity,
    i1: i64,
    f: [f32; 2],
) {
    let index = list_items(registry, l).iter().position(|&x| x == it);
    let mut ev = events::event(registry, kind, cause, l);
    ev.item = Some(it);
    ev.i = [index.map_or(-1, |i| i as i64), i1];
    ev.f[0] = f[0] as f64;
    ev.f[1] = f[1] as f64;
    events::emit(registry, ev, &[]);
}

/// The item of list `e` under point `p` of its rect space (Godot's exact
/// `get_item_at_position`): the last item of each row reaches the list's end.
pub fn item_at_position(registry: &Registry, e: Entity, p: [f32; 2]) -> Option<Entity> {
    let (_, g) = current_grid(registry, e)?;
    let size = size_of(registry, e);
    let rtl = is_rtl(registry, e);
    let items = list_items(registry, e);
    items.into_iter().enumerate().find_map(|(i, it)| {
        let r = registry.get::<UiRect>(it)?;
        let [mut x, y] = r.position;
        let [mut w, h] = r.size;
        if i as i64 % g.columns == g.columns - 1 {
            if rtl {
                w += x;
                x = 0.0;
            } else {
                w = size[0] - x;
            }
        }
        let inside = p[0] >= x && p[1] >= y && p[0] < x + w && p[1] < y + h;
        (w >= 0.0 && inside).then_some(it)
    })
}

fn pointer_cause(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    }
}

/// Pointer input on item list `e` (Godot's `gui_input` for the mouse): motion tracks the
/// hovered item, presses select and emit the click events, the wheel and pan gestures scroll.
/// Returns whether it took the event.
pub(crate) fn pointer(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    let Some(&l) = registry.get::<UiItemList>(e) else {
        return false;
    };
    let Some(p) = input::local_point(registry, e, at) else {
        return false;
    };
    let cause = pointer_cause(r);
    let mut s = state(registry, e);
    match r.kind {
        INPUT_POINTER_MOVED => {
            if s.deferred.is_some() {
                s.deferred = None;
            } else {
                s.hovered = item_at_position(registry, e, p);
            }
            put(registry, e, s);
            false
        }
        INPUT_MOUSE_BUTTON => {
            let button = button_index(registry, r.code);
            if r.flags & INPUT_PRESSED == 0 {
                if button == 1
                    && let Some(d) = s.deferred
                {
                    select(registry, e, d, true);
                    emit_item(registry, e, "multi_selected", cause, d, 1, [0.0; 2]);
                    let s = state(registry, e);
                    put(
                        registry,
                        e,
                        UiItemListState {
                            deferred: None,
                            ..s
                        },
                    );
                }
                return false;
            }
            press(registry, e, &l, button, p, at, cause);
            false
        }
        INPUT_WHEEL => wheel(registry, e, r, cause),
        INPUT_PAN => {
            let Some([v, h]) = find_parts(registry, e) else {
                return false;
            };
            for (bar, d) in [(v, r.dy), (h, r.dx)] {
                let r = registry.get::<UiRange>(bar).copied().unwrap_or_default();
                let to = r.value + r.page * d as f64 / PAGE_DIVISOR;
                let _ = range::set(registry, bar, to, Some(cause));
            }
            false
        }
        _ => false,
    }
}

/// A button press at `p` (Godot's mouse-press rules, in their order).
fn press(
    registry: &mut Registry,
    e: Entity,
    l: &UiItemList,
    button: i64,
    p: [f32; 2],
    at: [f32; 2],
    cause: u32,
) {
    clear_search(registry, e);
    let mut s = state(registry, e);
    let t = now(registry);
    let mut double = false;
    if button == 1 {
        let near = (at[0] - s.click_at[0]).hypot(at[1] - s.click_at[1]) < DOUBLE_CLICK_DISTANCE;
        double = s.clicked && t - s.click_time < DOUBLE_CLICK_TIME && near;
        s.clicked = !double;
        (s.click_time, s.click_at) = (t, at);
    } else {
        s.clicked = false;
    }
    put(registry, e, s);
    let Some(it) = item_at_position(registry, e, p) else {
        let mut ev = events::event(registry, "empty_clicked", cause, e);
        ev.i[1] = button;
        ev.f[0] = p[0] as f64;
        ev.f[1] = p[1] as f64;
        events::emit(registry, ev, &[]);
        return;
    };
    let i = item(registry, it);
    let selects = button == 1 || l.allow_rmb_select && button == 2;
    if !selects {
        if !i.disabled {
            emit_item(registry, e, "item_clicked", cause, it, button, p);
        }
        return;
    }
    if i.disabled {
        return;
    }
    let mode = l.select_mode;
    let command = command_held(registry);
    let shift = modifiers(registry) & MOD_SHIFT != 0;
    let items = list_items(registry, e);
    let current = s.current.and_then(|c| items.iter().position(|&x| x == c));
    let at_index = items.iter().position(|&x| x == it).unwrap_or(0);
    if mode == LIST_SELECT_MULTI && i.selected && command {
        deselect(registry, e, it, mode);
        emit_item(registry, e, "multi_selected", cause, it, 0, [0.0; 2]);
        emit_item(registry, e, "item_clicked", cause, it, button, p);
        return;
    }
    if mode == LIST_SELECT_MULTI
        && shift
        && let Some(c) = current.filter(|&c| c != at_index)
    {
        for &j in &items[c.min(at_index)..=c.max(at_index)] {
            if !can_select(registry, j) {
                continue;
            }
            let was = item(registry, j).selected;
            select(registry, e, j, false);
            if !was {
                emit_item(registry, e, "multi_selected", cause, j, 1, [0.0; 2]);
            }
        }
        emit_item(registry, e, "item_clicked", cause, it, button, p);
        return;
    }
    if !double && !command && mode == LIST_SELECT_MULTI && i.selectable && i.selected && button == 1
    {
        let s = state(registry, e);
        put(
            registry,
            e,
            UiItemListState {
                deferred: Some(it),
                ..s
            },
        );
        return;
    }
    if mode == LIST_SELECT_TOGGLE {
        if i.selectable {
            let on = !i.selected;
            if on {
                select(registry, e, it, false);
            } else {
                deselect(registry, e, it, mode);
            }
            set_current_raw(registry, e, Some(it));
            emit_item(
                registry,
                e,
                "multi_selected",
                cause,
                it,
                on as i64,
                [0.0; 2],
            );
        }
    } else if i.selectable && (!i.selected || l.allow_reselect) {
        select(registry, e, it, mode == LIST_SELECT_SINGLE || !command);
        if mode == LIST_SELECT_SINGLE {
            emit_item(registry, e, "item_selected", cause, it, 0, [0.0; 2]);
        } else {
            emit_item(registry, e, "multi_selected", cause, it, 1, [0.0; 2]);
        }
    }
    emit_item(registry, e, "item_clicked", cause, it, button, p);
    if button == 1 && double {
        emit_item(registry, e, "item_activated", cause, it, 0, [0.0; 2]);
    }
}

/// The wheel scrolls an eighth of a page per line, vertically unless Shift is held or the
/// vertical bar is hidden. Returns whether a bar moved.
fn wheel(registry: &mut Registry, e: Entity, r: &InputEvent, cause: u32) -> bool {
    let Some([v, h]) = find_parts(registry, e) else {
        return false;
    };
    let before = [bar_value(registry, v), bar_value(registry, h)];
    let shift = modifiers(registry) & MOD_SHIFT != 0;
    let by_pages = |registry: &mut Registry, bar: Entity, lines: f64| {
        let page = registry.get::<UiRange>(bar).map_or(0.0, |r| r.page);
        range::scroll(registry, bar, page / PAGE_DIVISOR * lines, cause);
    };
    if r.dy != 0.0 {
        let bar = if shift || !shown(registry, v) { h } else { v };
        by_pages(registry, bar, -r.dy as f64);
    }
    if r.dx != 0.0 {
        let bar = if shift || !shown(registry, h) { v } else { h };
        by_pages(registry, bar, r.dx as f64);
    }
    [bar_value(registry, v), bar_value(registry, h)] != before
}

fn clear_search(registry: &mut Registry, e: Entity) {
    let id = registry.register_blob(SEARCH_BLOB);
    if registry.blob(e, id).is_some_and(|b| !b.is_empty()) {
        registry.set_blob(e, id, vec![]);
    }
}

fn search_text(registry: &Registry, e: Entity) -> String {
    let id = registry.blob_id(SEARCH_BLOB);
    let b = id.and_then(|id| registry.blob(e, id)).unwrap_or_default();
    String::from_utf8_lossy(b).into_owned()
}

fn item_text(registry: &Registry, it: Entity) -> String {
    let id = registry.blob_id(TEXT_BLOB);
    let b = id.and_then(|id| registry.blob(it, id)).unwrap_or_default();
    String::from_utf8_lossy(b).into_owned()
}

fn key_cause(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_KEY
    }
}

/// The character a key record types, for the type-ahead search.
fn typed(registry: &Registry, r: &InputEvent) -> Option<char> {
    if r.kind != INPUT_KEY || r.flags & (MOD_CTRL | MOD_META | MOD_ALT) != 0 {
        return None;
    }
    let name = registry.symbol_name(Symbol(r.key))?;
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_control() => Some(c),
        _ => None,
    }
}

/// Key input on focused item list `e` (Godot's `gui_input` for keys): arrows, pages and
/// type-ahead move the current item (selecting it in single mode), Shift extends a multiple
/// selection, `ui_select` toggles, `ui_accept` activates, `ui_menu` clicks. `matches(name,
/// echo)` tells whether the record is that action. Returns whether it took the record.
pub(crate) fn key(
    registry: &mut Registry,
    e: Entity,
    r: &InputEvent,
    matches: &mut dyn FnMut(&mut Registry, &str) -> bool,
) -> bool {
    let Some(&l) = registry.get::<UiItemList>(e) else {
        return false;
    };
    let pressed = r.flags & INPUT_PRESSED != 0;
    let echo = r.flags & INPUT_REPEAT != 0;
    if r.kind == INPUT_KEY && !pressed && registry.symbol_name(Symbol(r.key)) == Some("Shift") {
        let s = state(registry, e);
        put(
            registry,
            e,
            UiItemListState {
                shift_anchor: None,
                ..s
            },
        );
    }
    let items = list_items(registry, e);
    if !pressed || items.is_empty() {
        return false;
    }
    let Some((_, g)) = current_grid(registry, e) else {
        return false;
    };
    let cause = key_cause(r);
    let n = items.len() as i64;
    let cols = g.columns;
    let mode = l.select_mode;
    let s = state(registry, e);
    let current = s
        .current
        .and_then(|c| items.iter().position(|&x| x == c))
        .map_or(-1, |c| c as i64);
    let shift = r.flags & MOD_SHIFT != 0;
    let multi = mode == LIST_SELECT_MULTI;
    let ok = |w: &Registry, i: i64| i >= 0 && i < n && can_select(w, items[i as usize]);
    // Moves the current item to `i`, scrolls to it and reports it in single mode.
    let go = |registry: &mut Registry, i: i64| {
        let it = items[i as usize];
        set_current(registry, e, it, mode);
        let _ = ensure_current_item_visible(registry, e);
        if mode == LIST_SELECT_SINGLE {
            emit_item(registry, e, "item_selected", cause, it, 0, [0.0; 2]);
        }
    };
    let mut is = |registry: &mut Registry, name: &str, allow_echo: bool| {
        (allow_echo || !echo) && matches(registry, name)
    };
    if is(registry, "ui_menu", true) && current != -1 && l.allow_rmb_select {
        let it = items[current as usize];
        if item(registry, it).disabled {
            return false;
        }
        let pos = registry.get::<UiRect>(it).map_or([0.0; 2], |r| r.position);
        emit_item(registry, e, "item_clicked", cause, it, 2, pos);
        return true;
    }
    let search = search_text(registry, e);
    let searching = !search.is_empty() && now(registry) - s.search_time < SEARCH_INTERVAL * 2.0;
    let type_ahead = |registry: &mut Registry, range: Vec<i64>| {
        let hit = range.into_iter().find(|&i| {
            ok(registry, i) && item_text(registry, items[i as usize]).starts_with(&search)
        });
        if let Some(i) = hit {
            go(registry, i);
        }
    };
    if multi && shift && is(registry, "ui_up", false) {
        shift_range(
            registry,
            e,
            &items,
            current,
            (current - l.max_columns as i64).max(0),
            cause,
        );
        return true;
    }
    if is(registry, "ui_up", true) {
        if searching {
            type_ahead(registry, (0..current).rev().collect());
            return true;
        }
        if current >= cols {
            let mut next = current - cols;
            while next >= 0 && !ok(registry, next) {
                next -= cols;
            }
            if next >= 0 {
                go(registry, next);
            }
            return true;
        }
        return false;
    }
    if multi && shift && is(registry, "ui_down", false) {
        let to = (current + l.max_columns as i64).min(n - 1);
        shift_range(registry, e, &items, current, to, cause);
        return true;
    }
    if is(registry, "ui_down", true) {
        if searching {
            type_ahead(registry, (current + 1..n).collect());
            return true;
        }
        if current < n - cols {
            let mut next = current + cols;
            while next < n && !ok(registry, next) {
                next += cols;
            }
            if next < n {
                go(registry, next);
            }
            return true;
        }
        return false;
    }
    for (name, dir) in [("ui_page_up", -1), ("ui_page_down", 1)] {
        if is(registry, name, true) {
            clear_search(registry, e);
            for k in (1..=4).rev() {
                let i = current + dir * cols.saturating_mul(k);
                if ok(registry, i) {
                    go(registry, i);
                    return true;
                }
            }
            return false;
        }
    }
    if multi && shift && is(registry, "ui_left", false) {
        shift_range(registry, e, &items, current, (current - 1).max(0), cause);
        return true;
    }
    if is(registry, "ui_left", true) {
        clear_search(registry, e);
        if current % cols != 0 {
            let row = current / cols;
            let mut next = current - 1;
            while next >= 0 && !ok(registry, next) {
                next -= 1;
            }
            if next >= 0 && next / cols == row {
                go(registry, next);
            }
            return true;
        }
        return false;
    }
    if multi && shift && is(registry, "ui_right", false) {
        shift_range(
            registry,
            e,
            &items,
            current,
            (current + 1).min(n - 1),
            cause,
        );
        return true;
    }
    if is(registry, "ui_right", true) {
        clear_search(registry, e);
        if current % cols != cols - 1 && current + 1 < n {
            let row = current / cols;
            let mut next = current + 1;
            while next < n && !ok(registry, next) {
                next += 1;
            }
            if next < n && next / cols == row {
                go(registry, next);
            }
            return true;
        }
        return false;
    }
    if is(registry, "ui_cancel", true) {
        clear_search(registry, e);
        return false;
    }
    if mode != LIST_SELECT_SINGLE && is(registry, "ui_select", true) {
        if current >= 0 {
            let it = items[current as usize];
            let i = item(registry, it);
            if can_select(registry, it) && !i.selected {
                select(registry, e, it, false);
                emit_item(registry, e, "multi_selected", cause, it, 1, [0.0; 2]);
            } else if i.selected {
                deselect(registry, e, it, mode);
                emit_item(registry, e, "multi_selected", cause, it, 0, [0.0; 2]);
            }
        }
        return false;
    }
    if is(registry, "ui_accept", true) {
        clear_search(registry, e);
        if current >= 0 && !item(registry, items[current as usize]).disabled {
            emit_item(
                registry,
                e,
                "item_activated",
                cause,
                items[current as usize],
                0,
                [0.0; 2],
            );
        }
        return false;
    }
    if l.allow_search
        && let Some(c) = typed(registry, r)
    {
        type_search(registry, e, &items, current, c, mode, cause);
    }
    false
}

/// Godot's `_shift_range_select`: selects every item between the anchor and `to`, deselects
/// the selected ones outside, in index order, and makes `to` current.
fn shift_range(
    registry: &mut Registry,
    e: Entity,
    items: &[Entity],
    from: i64,
    to: i64,
    cause: u32,
) {
    if from < 0 || to < 0 {
        return;
    }
    let mut s = state(registry, e);
    let anchor = match s
        .shift_anchor
        .and_then(|a| items.iter().position(|&x| x == a))
    {
        Some(a) => a as i64,
        None => {
            s.shift_anchor = Some(items[from as usize]);
            from
        }
    };
    s.current = Some(items[to as usize]);
    s.ensure_visible = true;
    put(registry, e, s);
    let (lo, hi) = (anchor.min(to), anchor.max(to));
    for (i, &it) in items.iter().enumerate() {
        let i = i as i64;
        let was = item(registry, it).selected;
        if (lo..=hi).contains(&i) {
            if !was && can_select(registry, it) {
                set_selected(registry, it, true);
                emit_item(registry, e, "multi_selected", cause, it, 1, [0.0; 2]);
            }
        } else if was {
            set_selected(registry, it, false);
            emit_item(registry, e, "multi_selected", cause, it, 0, [0.0; 2]);
        }
    }
}

/// A typed character extends the type-ahead text (a repeated single character cycles) and
/// moves to the next item whose text starts with it, ignoring case, wrapping around.
fn type_search(
    registry: &mut Registry,
    e: Entity,
    items: &[Entity],
    current: i64,
    c: char,
    mode: u8,
    cause: u32,
) {
    let t = now(registry);
    let mut s = state(registry, e);
    let mut search = search_text(registry, e);
    if t - s.search_time > SEARCH_INTERVAL {
        search.clear();
    }
    s.search_time = t;
    put(registry, e, s);
    if search != c.to_string() {
        search.push(c);
    }
    let id = registry.register_blob(SEARCH_BLOB);
    registry.set_blob(e, id, search.clone().into_bytes());
    let n = items.len() as i64;
    let lower = search.to_lowercase();
    let mut i = current + 1;
    loop {
        if i == n {
            if current <= 0 {
                break;
            }
            i = 0;
        }
        if i == current {
            break;
        }
        if item_text(registry, items[i as usize])
            .to_lowercase()
            .starts_with(&lower)
        {
            let it = items[i as usize];
            set_current(registry, e, it, mode);
            let _ = ensure_current_item_visible(registry, e);
            if mode == LIST_SELECT_SINGLE {
                emit_item(registry, e, "item_selected", cause, it, 0, [0.0; 2]);
            }
            break;
        }
        i += 1;
    }
}

// ---- drawing ----

/// Whether node `e` draws as an item list or a list item.
pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiItemList>(e).is_some() || registry.get::<UiListItem>(e).is_some()
}

/// Whether `e` is an item of an item list (its text is placed by the list).
pub(crate) fn is_item(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiListItem>(e).is_some() && parent_list(registry, e).is_some()
}

fn parent_list(registry: &Registry, it: Entity) -> Option<(Entity, UiItemList)> {
    let l = tree::parent(registry, it)?;
    Some((l, *registry.get::<UiItemList>(l)?))
}

/// The node an item's text style comes from: its list.
pub(crate) fn style_source(registry: &Registry, e: Entity) -> Option<Entity> {
    registry.get::<UiListItem>(e)?;
    parent_list(registry, e).map(|(l, _)| l)
}

/// The colour of an item's text: its custom colour, else the list's for its state; half
/// alpha while disabled.
pub(crate) fn text_color(registry: &Registry, e: Entity) -> Option<[f32; 4]> {
    let i = registry.get::<UiListItem>(e)?;
    let (l, _) = parent_list(registry, e)?;
    let hovered = i.look & LOOK_HOVERED != 0;
    let mut c = if i.custom_fg[3] > 0.0 {
        i.custom_fg
    } else {
        let name = match (i.selected, hovered) {
            (true, true) => "font_hovered_selected_color",
            (true, false) => "font_selected_color",
            (false, true) => "font_hovered_color",
            _ => "font_color",
        };
        value(registry, l, DATA_COLOR, name).color()
    };
    if i.disabled {
        c[3] *= 0.5;
    }
    Some(c)
}

/// What an item's text and icon take: the icon's rect (drawn size, before fitting) and the
/// text's x, y and width, in the item's rect space (LTR; mirrored by the callers).
struct ItemLook {
    icon: Option<[f32; 4]>,
    text: [f32; 3],
}

fn item_look(
    registry: &Registry,
    it: Entity,
    l: Entity,
    list: &UiItemList,
    size: [f32; 2],
) -> ItemLook {
    let i = item(registry, it);
    let hsep = int(registry, l, "h_separation").max(0.0);
    let vsep = int(registry, l, "v_separation").max(0.0);
    let top = list.icon_mode == ICON_MODE_TOP;
    let width = ItemList::of(registry, l, list).width(size_of(registry, l));
    let mut ofs = [0.0f32; 2];
    let mut icon = None;
    if let Some(s) = icon_box(registry, list, &i) {
        let margin = int(registry, l, "icon_margin");
        let pos = if top {
            ofs[1] = s[1] + margin;
            [((size[0] - s[0]) / 2.0).floor(), (vsep as i32 / 2) as f32]
        } else {
            ofs[0] = s[0] + margin;
            [(hsep as i32 / 2) as f32, ((size[1] - s[1]) / 2.0).floor()]
        };
        icon = Some([pos[0], pos[1], s[0], s[1]]);
    }
    let half = [(hsep as i32 / 2) as f32, (vsep as i32 / 2) as f32];
    let text = if top {
        ofs[1] += half[1];
        ofs[0] += half[0];
        let mut w = size[0] - ofs[0] * 2.0;
        if list.wraparound_items && w + ofs[0] > width {
            w = width - ofs[0];
        }
        [ofs[0], ofs[1], w]
    } else {
        ofs[0] += half[0];
        let mut w = size[0] - ofs[0];
        if list.wraparound_items && size[0] > width {
            w -= size[0] - width;
        }
        [ofs[0], 0.0, w]
    };
    ItemLook { icon, text }
}

/// The glyphs of list item `e` at `size`, placed where the list puts its text: under a top
/// icon, centred; beside a left icon, vertically centred (mirrored under RTL).
pub(crate) fn text_draws(
    registry: &Registry,
    e: Entity,
    size: [f32; 2],
) -> Option<(LabelStyle, Vec<GlyphDraw>)> {
    let (l, list) = parent_list(registry, e)?;
    if !has_text(registry, e) {
        return None;
    }
    let look = item_look(registry, e, l, &list, size);
    let [x, mut y, w] = look.text;
    let w = w.max(1.0);
    let area_h = if list.icon_mode == ICON_MODE_TOP {
        1e6
    } else {
        let h = text_size(registry, e, w)[1];
        y += (size[1] - h) / 2.0;
        h
    };
    let (style, mut glyphs) = draws_with(registry, e, [w, area_h], Inset::default())?;
    let x = if is_rtl(registry, e) {
        size[0] - x - w
    } else {
        x
    };
    for g in &mut glyphs {
        g.at = [g.at[0] + x, g.at[1] + y];
    }
    Some((style, glyphs))
}

fn style_box(registry: &Registry, e: Entity, name: &str) -> Option<Entity> {
    value(registry, e, DATA_STYLEBOX, name).entity()
}

/// Godot's `_adjust_to_max_size`: `size` fitted into `max`, centred, in whole units.
fn adjust_to_max(size: [f32; 2], max: [f32; 2]) -> [f32; 4] {
    let mut tw = (size[0] * max[1] / size[1]) as i32;
    let mut th = max[1] as i32;
    if tw as f32 > max[0] {
        tw = max[0] as i32;
        th = (size[1] * tw as f32 / size[0]) as i32;
    }
    let ox = ((max[0] - tw as f32) / 2.0) as i32;
    let oy = ((max[1] - th as f32) / 2.0) as i32;
    [ox as f32, oy as f32, tw as f32, th as f32]
}

/// What a list item draws behind its text: its selected or hovered box and custom
/// background, the guide line above its row, its icon and the cursor.
fn item_drawing(registry: &Registry, it: Entity) -> Vec<u8> {
    let Some((l, list)) = parent_list(registry, it) else {
        return vec![];
    };
    let i = item(registry, it);
    let size = size_of(registry, it);
    let full = [0.0, 0.0, size[0], size[1]];
    let rtl = is_rtl(registry, l);
    let focus = i.look & LOOK_FOCUS != 0;
    let hovered = i.look & LOOK_HOVERED != 0;
    let mut d = DrawList::new();
    if i.look & LOOK_GUIDE != 0 {
        let il = ItemList::of(registry, l, &list);
        let ls = size_of(registry, l);
        let width = il.width(ls);
        let pos = registry.get::<UiRect>(it).map_or([0.0; 2], |r| r.position);
        let mut x0 = il.margins[0];
        if rtl {
            x0 += il.bar_room[0];
        }
        let color = value(registry, l, DATA_COLOR, "guide_color").color();
        d.line(
            [x0 - pos[0], 0.0],
            [x0 + width - pos[0], 0.0],
            color,
            -1.0,
            false,
        );
    }
    let bg = match (i.selected, hovered, focus) {
        (true, false, true) => style_box(registry, l, "selected_focus"),
        (true, false, false) => style_box(registry, l, "selected"),
        (true, true, true) => style_box(registry, l, "hovered_selected_focus"),
        (true, true, false) => style_box(registry, l, "hovered_selected"),
        (false, true, _) => style_box(registry, l, "hovered"),
        _ => None,
    };
    if let Some(b) = bg {
        d.style_box(b, full);
    }
    if i.custom_bg[3] > 0.001 {
        d.rect(full, i.custom_bg, true, -1.0, false);
    }
    if let (Some(t), Some([x, y, w, h])) = (i.icon, item_look(registry, it, l, &list, size).icon) {
        let mut r = [x, y, w, h];
        let f = list.fixed_icon_size;
        if f[0] > 0
            && f[1] > 0
            && let Some(own) = icon_size(registry, &i)
        {
            let s = icon_scale(&list);
            let a = adjust_to_max([own[0] * s, own[1] * s], [w, h]);
            r = [x + a[0], y + a[1], a[2], a[3]];
        }
        if i.icon_transposed {
            r.swap(2, 3);
        }
        let tex = registry.get::<UiTexture>(t).copied();
        let region = match i.icon_region {
            [_, _, rw, rh] if rw != 0.0 && rh != 0.0 => i.icon_region,
            _ => [
                0.0,
                0.0,
                tex.map_or(0.0, |t| t.width as f32),
                tex.map_or(0.0, |t| t.height as f32),
            ],
        };
        if rtl {
            r[0] = size[0] - r[0] - r[2];
        }
        let mut m = i.icon_modulate;
        if i.disabled {
            m[3] *= 0.5;
        }
        d.texture_rect_region(t, r, region, m, i.icon_transposed, false);
    }
    if i.look & LOOK_CURSOR != 0 {
        let name = if focus { "cursor" } else { "cursor_unfocused" };
        if let Some(b) = style_box(registry, l, name) {
            d.style_box(b, full);
        }
    }
    d.to_bytes()
}

/// What an item list draws under its items: its panel, the scroll hints and, while it shows
/// the focus, the focus box; a list item draws its own look.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    if registry.get::<UiNode>(e).is_none() {
        return vec![];
    }
    if registry.get::<UiListItem>(e).is_some() {
        return item_drawing(registry, e);
    }
    let Some(l) = registry.get::<UiItemList>(e) else {
        return vec![];
    };
    let size = size_of(registry, e);
    let mut d = DrawList::new();
    if let Some(b) = style_box(registry, e, "panel") {
        d.style_box(b, [0.0, 0.0, size[0], size[1]]);
    }
    let bars = find_parts(registry, e);
    let range = |i: usize| {
        bars.and_then(|b| registry.get::<UiRange>(b[i]).copied())
            .unwrap_or_default()
    };
    if l.scroll_hint_mode != LIST_HINT_DISABLED
        && let Some(t) = value(registry, e, DATA_ICON, "scroll_hint").entity()
    {
        let v = range(0);
        let below = v.value < v.max - v.page - 1.0;
        let th = registry
            .get::<UiTexture>(t)
            .map_or(0.0, |t| t.height as f32);
        let color = value(registry, e, DATA_COLOR, "scroll_hint_color").color();
        let mode = l.scroll_hint_mode;
        if matches!(mode, LIST_HINT_BOTH | LIST_HINT_TOP) && v.value > 1.0 {
            d.texture_rect(t, [0.0, 0.0, size[0], th], l.tile_scroll_hint, color, false);
        }
        if matches!(mode, LIST_HINT_BOTH | LIST_HINT_BOTTOM) && below {
            let r = [0.0, size[1] - th, size[0], -th];
            d.texture_rect(t, r, l.tile_scroll_hint, color, false);
        }
    }
    let focus = registry
        .get::<UiState>(e)
        .is_some_and(|s| s.flags & STATE_FOCUS_VISIBLE != 0);
    if focus && let Some(b) = style_box(registry, e, "focus") {
        let h = range(1);
        let w = size[0] - (h.max - h.page) as f32;
        d.style_box(b, [0.0, 0.0, w, size[1]]);
    }
    d.to_bytes()
}
