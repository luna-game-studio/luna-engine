//! Trees (`tree`, Godot's Tree): rows of items in a hierarchy, one cell per column.
//!
//! The items are plain entities with `UiTreeItem` (not UI nodes) in the Registry's hierarchy: the
//! root item hangs under the tree node, every other item under its parent item, in child
//! order. Creating, moving and removing items are `attach`, `move_before`, `detach` and
//! `despawn`; the functions here add Godot's rules. An item's cells are records in its blobs:
//! `luna-ui::cells` (one `UiTreeCell` per column), `luna-ui::cell_text` (the column texts
//! joined by NUL) and `luna-ui::cell_buttons` (`UiTreeButton` records). Columns are
//! `UiTreeColumn` records in the tree's `luna-ui::columns` blob, their titles in
//! `luna-ui::column_titles`.
//!
//! The selection lives in the cells (`selected`) and the tree's cursor in `UiTreeState`.
//! Geometry, input and drawing are in `tree_view`.

use std::sync::OnceLock;

use luna_ecs::{Component, ComponentDesc, Entity, Registry, ScalarKind, component};

use crate::*;

/// `UiTree::select_mode` values: one cell, one row, or many cells with a cursor.
pub const TREE_SELECT_SINGLE: u8 = 0;
pub const TREE_SELECT_ROW: u8 = 1;
pub const TREE_SELECT_MULTI: u8 = 2;

/// `UiTreeCell::mode` values.
pub const CELL_MODE_STRING: u8 = 0;
pub const CELL_MODE_CHECK: u8 = 1;
pub const CELL_MODE_RANGE: u8 = 2;
pub const CELL_MODE_ICON: u8 = 3;
pub const CELL_MODE_CUSTOM: u8 = 4;

/// `UiTree::drop_mode_flags` bits: drops on items, drops between them.
pub const TREE_DROP_ON_ITEM: u8 = 1;
pub const TREE_DROP_INBETWEEN: u8 = 2;
/// The drop section where a drag would not drop (Godot's `-100`).
pub const TREE_DROP_NONE: i32 = -100;

/// `UiTree::scroll_hint_mode` values.
pub const TREE_HINT_DISABLED: u8 = 0;
pub const TREE_HINT_BOTH: u8 = 1;
pub const TREE_HINT_TOP: u8 = 2;
pub const TREE_HINT_BOTTOM: u8 = 3;

/// Blobs of a tree item: its cells, its column texts (NUL between columns) and its buttons.
pub const CELLS_BLOB: &str = "luna-ui::cells";
pub const CELL_TEXT_BLOB: &str = "luna-ui::cell_text";
pub const CELL_BUTTONS_BLOB: &str = "luna-ui::cell_buttons";
/// Blobs of a tree: its column records and their titles (NUL between columns).
pub const COLUMNS_BLOB: &str = "luna-ui::columns";
pub const COLUMN_TITLES_BLOB: &str = "luna-ui::column_titles";

component! {
    /// A tree's configuration: `columns` (at least 1), `select_mode` (`TREE_SELECT_*`),
    /// `column_titles_visible`, `hide_root`, `hide_folding` (no fold arrows),
    /// `enable_recursive_folding` (Shift folds a whole branch), `allow_reselect`,
    /// `allow_rmb_select`, `allow_search` (type-ahead), `scroll_horizontal_enabled` and
    /// `scroll_vertical_enabled` (an axis that does not scroll makes the content the tree's
    /// minimum), `scroll_hint_mode` (`TREE_HINT_*`) tiled with `tile_scroll_hint`,
    /// `drop_mode_flags` (`TREE_DROP_*`: where a drag over it would drop, shown while one is in
    /// progress) and `enable_drag_unfolding` (a drag resting on a folded row unfolds it). Written by
    /// `luna.ui`: `content`, the size of all rows (Godot's internal minimum size),
    /// `title_height`, and `scroll`, the whole-pixel scroll position.
    pub struct UiTree {
        pub content: [f32; 2],
        pub scroll: [i32; 2],
        pub title_height: f32,
        pub columns: i32,
        pub select_mode: u8,
        pub scroll_hint_mode: u8,
        pub drop_mode_flags: u8,
        pub column_titles_visible: bool,
        pub hide_root: bool,
        pub hide_folding: bool,
        pub enable_recursive_folding: bool,
        pub allow_reselect: bool,
        pub allow_rmb_select: bool,
        pub allow_search: bool,
        pub scroll_horizontal_enabled: bool,
        pub scroll_vertical_enabled: bool,
        pub tile_scroll_hint: bool,
        pub enable_drag_unfolding: bool,
    }
}

impl Default for UiTree {
    fn default() -> Self {
        UiTree {
            content: [0.0; 2],
            scroll: [0; 2],
            title_height: 0.0,
            columns: 1,
            select_mode: TREE_SELECT_SINGLE,
            scroll_hint_mode: TREE_HINT_DISABLED,
            drop_mode_flags: 0,
            column_titles_visible: false,
            hide_root: false,
            hide_folding: false,
            enable_recursive_folding: true,
            allow_reselect: false,
            allow_rmb_select: false,
            allow_search: true,
            scroll_horizontal_enabled: true,
            scroll_vertical_enabled: true,
            tile_scroll_hint: false,
            enable_drag_unfolding: true,
        }
    }
}

component! {
    /// What a tree remembers between inputs, written by `luna.ui` (`cursor` and
    /// `cursor_column` also by the selection functions): the `cursor` cell (Godot's selected
    /// item and column), the hovered item, column, button and column title, the anchor of a
    /// Shift range, a press whose single selection waits for its release (`deferred`), the
    /// pressed cell button or title, the last left press (`clicked` at `click_at`,
    /// `click_time`), when the type-ahead text was last typed (`search_time`), and a pending
    /// scroll: to the cursor (`ensure_visible`) or to `scroll_to` (centred with
    /// `scroll_center`), its inline `editor` and `option_menu` windows once made, a press on
    /// an editable cell waiting for its release to edit it (`edit_press` on `edit_item`,
    /// `edit_column`, last at `edit_at`) or dragging a range's value (`range_drag` from
    /// `range_value`), a held range spinner (`range_item`, `range_column`, `range_up`, next
    /// step at `range_time`), whether the tree had the focus before this frame's input
    /// (`focus_seen`), and during a drag where it would drop (`drop_item`, `drop_section`, the
    /// item under the pointer since `drop_since`). Columns and buttons are -1 for none.
    pub struct UiTreeState {
        pub cursor: Option<Entity>,
        pub drop_item: Option<Entity>,
        pub drop_since: f64,
        pub drop_section: i32,
        pub editor: Option<Entity>,
        pub option_menu: Option<Entity>,
        pub edit_item: Option<Entity>,
        pub range_item: Option<Entity>,
        pub range_value: f64,
        pub range_time: f64,
        pub edit_at: [f32; 2],
        pub edit_column: i32,
        pub range_column: i32,
        pub edit_press: bool,
        pub range_drag: bool,
        pub range_up: bool,
        pub focus_seen: bool,
        pub hovered: Option<Entity>,
        pub shift_anchor: Option<Entity>,
        pub deferred: Option<Entity>,
        pub pressed_item: Option<Entity>,
        pub scroll_to: Option<Entity>,
        pub click_time: f64,
        pub search_time: f64,
        pub click_at: [f32; 2],
        pub pressed_at: [f32; 2],
        pub cursor_column: i32,
        pub hovered_column: i32,
        pub hovered_button: i32,
        pub hovered_title: i32,
        pub deferred_column: i32,
        pub pressed_column: i32,
        pub pressed_button: i32,
        pub pressed_id: i32,
        pub pressed_title: i32,
        pub clicked: bool,
        pub ensure_visible: bool,
        pub scroll_center: bool,
    }
}

impl Default for UiTreeState {
    fn default() -> Self {
        UiTreeState {
            cursor: None,
            drop_item: None,
            drop_since: 0.0,
            drop_section: TREE_DROP_NONE,
            editor: None,
            option_menu: None,
            edit_item: None,
            range_item: None,
            range_value: 0.0,
            range_time: 0.0,
            edit_at: [0.0; 2],
            edit_column: -1,
            range_column: -1,
            edit_press: false,
            range_drag: false,
            range_up: false,
            focus_seen: false,
            hovered: None,
            shift_anchor: None,
            deferred: None,
            pressed_item: None,
            scroll_to: None,
            click_time: 0.0,
            search_time: 0.0,
            click_at: [0.0; 2],
            pressed_at: [0.0; 2],
            cursor_column: -1,
            hovered_column: -1,
            hovered_button: -1,
            hovered_title: -1,
            deferred_column: -1,
            pressed_column: -1,
            pressed_button: -1,
            pressed_id: -1,
            pressed_title: -1,
            clicked: false,
            ensure_visible: false,
            scroll_center: false,
        }
    }
}

component! {
    /// A row of a tree (Godot's TreeItem): the root item hangs under the tree node, the others
    /// under their parent item. A `collapsed` item hides its children; a hidden one (`visible`
    /// false) hides its subtree; `disable_folding` removes its fold arrow; its row is at least
    /// `custom_min_height` tall. Its cells are its `luna-ui::cells`, `luna-ui::cell_text` and
    /// `luna-ui::cell_buttons` blobs.
    pub struct UiTreeItem {
        pub custom_min_height: i32,
        pub collapsed: bool,
        pub visible: bool,
        pub disable_folding: bool,
    }
}

impl Default for UiTreeItem {
    fn default() -> Self {
        UiTreeItem {
            custom_min_height: 0,
            collapsed: false,
            visible: true,
            disable_folding: false,
        }
    }
}

component! {
    /// One cell of a tree item, a record of its `luna-ui::cells` blob (one per column, in
    /// column order; missing records are defaults). `mode` (`CELL_MODE_*`); `icon` (a texture
    /// cut to `icon_region` when its size is not zero, drawn with `icon_modulate`, at most
    /// `icon_max_width` wide when above 0); `text_alignment` (`text::ALIGN_*`), `overrun`
    /// (`text::OVERRUN_*`, ellipsis by default) and `text_direction` (`text::TEXT_DIR_*`) of
    /// its text; a range cell's `value` within `min`, `max` by `step`; `checked` and
    /// `indeterminate` of a check cell; `selectable`, `selected`, `editable`; an editable
    /// string cell with `edit_multiline` edits in a text edit; an editable custom cell with
    /// `custom_button` draws as a button and pops up only from its arrow; a custom cell draws
    /// the `luna-ui::draw` blob of its `custom_draw` entity in its space (Godot's custom draw
    /// callback); `expand_right` spills it into
    /// the empty cells after it; `color` replaces the text colour with `custom_color`,
    /// `bg_color` fills it (or outlines it, with `bg_outline`) with `custom_bg`.
    pub struct UiTreeCell {
        pub icon: Option<Entity>,
        pub value: f64,
        pub min: f64,
        pub max: f64,
        pub step: f64,
        pub icon_region: [f32; 4],
        #[color(srgb)] pub icon_modulate: [f32; 4],
        #[color(srgb)] pub color: [f32; 4],
        #[color(srgb)] pub bg_color: [f32; 4],
        pub icon_max_width: i32,
        pub mode: u8,
        pub text_alignment: u8,
        pub overrun: u8,
        pub text_direction: u8,
        pub selectable: bool,
        pub selected: bool,
        pub editable: bool,
        pub checked: bool,
        pub indeterminate: bool,
        pub expand_right: bool,
        pub custom_color: bool,
        pub custom_bg: bool,
        pub bg_outline: bool,
        pub edit_multiline: bool,
        pub custom_button: bool,
        pub custom_draw: Option<Entity>,
    }
}

impl Default for UiTreeCell {
    fn default() -> Self {
        UiTreeCell {
            icon: None,
            value: 0.0,
            min: 0.0,
            max: 100.0,
            step: 1.0,
            icon_region: [0.0; 4],
            icon_modulate: [1.0; 4],
            color: [0.0, 0.0, 0.0, 1.0],
            bg_color: [0.0, 0.0, 0.0, 1.0],
            icon_max_width: 0,
            mode: CELL_MODE_STRING,
            text_alignment: text::ALIGN_LEFT,
            overrun: text::OVERRUN_TRIM_ELLIPSIS,
            text_direction: text::TEXT_DIR_INHERITED,
            selectable: true,
            selected: false,
            editable: false,
            checked: false,
            indeterminate: false,
            expand_right: false,
            custom_color: false,
            custom_bg: false,
            bg_outline: false,
            edit_multiline: false,
            custom_button: false,
            custom_draw: None,
        }
    }
}

component! {
    /// A button of a tree item's cell, a record of its `luna-ui::cell_buttons` blob: the cell's
    /// buttons are the records of its `column`, in blob order, drawn from the cell's end.
    /// `texture` drawn with `color` (half alpha while `disabled`), `id` reported by
    /// `button_clicked`.
    pub struct UiTreeButton {
        pub texture: Option<Entity>,
        #[color(srgb)] pub color: [f32; 4],
        pub column: i32,
        pub id: i32,
        pub disabled: bool,
    }
}

impl Default for UiTreeButton {
    fn default() -> Self {
        UiTreeButton {
            texture: None,
            color: [1.0; 4],
            column: 0,
            id: -1,
            disabled: false,
        }
    }
}

component! {
    /// A tree column, a record of the tree's `luna-ui::columns` blob (missing records are
    /// defaults): at least `custom_min_width` wide; with `expand` it shares the room left by
    /// `expand_ratio`; with `clip_content` its cells do not widen it; its title (in
    /// `luna-ui::column_titles`) is aligned by `title_alignment` (`text::ALIGN_*`, not fill)
    /// in direction `title_direction` (`text::TEXT_DIR_*`).
    pub struct UiTreeColumn {
        pub custom_min_width: i32,
        pub expand_ratio: i32,
        pub expand: bool,
        pub clip_content: bool,
        pub title_alignment: u8,
        pub title_direction: u8,
    }
}

impl Default for UiTreeColumn {
    fn default() -> Self {
        UiTreeColumn {
            custom_min_width: 0,
            expand_ratio: 1,
            expand: true,
            clip_content: false,
            title_alignment: text::ALIGN_H_CENTER,
            title_direction: text::TEXT_DIR_INHERITED,
        }
    }
}

component! {
    /// A label part of a tree showing a cell's or a column title's text, written by `luna.ui`:
    /// the text colour for the cell's state.
    #[derive(Default)]
    pub struct UiTreeText { #[color(srgb)] pub color: [f32; 4] }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiTree>();
    registry.register::<UiTreeState>();
    registry.register::<UiTreeItem>();
    registry.register::<UiTreeCell>();
    registry.register::<UiTreeButton>();
    registry.register::<UiTreeColumn>();
    registry.register::<UiTreeText>();
    for b in [
        CELLS_BLOB,
        CELL_TEXT_BLOB,
        CELL_BUTTONS_BLOB,
        COLUMNS_BLOB,
        COLUMN_TITLES_BLOB,
    ] {
        registry.register_blob(b);
    }
}

/// Defines the kind `tree` when it is missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "tree", "Tree") {
        let canvas = UiCanvas {
            clip_contents: true,
            ..UiCanvas::default()
        };
        let focus = UiFocus {
            mode: FOCUS_ALL,
            ..UiFocus::default()
        };
        registry.insert(
            e,
            (UiTree::default(), UiTreeState::default(), canvas, focus),
        );
    }
}

/// The theme items a tree reads (its labels read their tree's).
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    use crate::style::DATA_STYLEBOX as SB;
    use crate::style::{DATA_COLOR, DATA_CONSTANT, DATA_FONT, DATA_FONT_SIZE, DATA_ICON};
    registry.get::<UiTree>(e)?;
    Some(&[
        (SB, "panel"),
        (SB, "focus"),
        (SB, "hovered"),
        (SB, "hovered_dimmed"),
        (SB, "hovered_selected"),
        (SB, "hovered_selected_focus"),
        (SB, "selected"),
        (SB, "selected_focus"),
        (SB, "cursor"),
        (SB, "cursor_unfocused"),
        (SB, "button_hover"),
        (SB, "button_pressed"),
        (SB, "title_button_normal"),
        (SB, "title_button_hover"),
        (SB, "title_button_pressed"),
        (SB, "custom_button"),
        (SB, "custom_button_hover"),
        (SB, "custom_button_pressed"),
        (DATA_CONSTANT, "h_separation"),
        (DATA_CONSTANT, "v_separation"),
        (DATA_CONSTANT, "item_margin"),
        (DATA_CONSTANT, "inner_item_margin_left"),
        (DATA_CONSTANT, "inner_item_margin_top"),
        (DATA_CONSTANT, "inner_item_margin_right"),
        (DATA_CONSTANT, "inner_item_margin_bottom"),
        (DATA_CONSTANT, "check_h_separation"),
        (DATA_CONSTANT, "icon_h_separation"),
        (DATA_CONSTANT, "button_margin"),
        (DATA_CONSTANT, "icon_max_width"),
        (DATA_CONSTANT, "scrollbar_h_separation"),
        (DATA_CONSTANT, "scrollbar_v_separation"),
        (DATA_CONSTANT, "scrollbar_margin_left"),
        (DATA_CONSTANT, "scrollbar_margin_top"),
        (DATA_CONSTANT, "scrollbar_margin_right"),
        (DATA_CONSTANT, "scrollbar_margin_bottom"),
        (DATA_CONSTANT, "draw_guides"),
        (DATA_CONSTANT, "outline_size"),
        (DATA_FONT, "font"),
        (DATA_FONT_SIZE, "font_size"),
        (DATA_COLOR, "font_color"),
        (DATA_COLOR, "font_hovered_color"),
        (DATA_COLOR, "font_hovered_dimmed_color"),
        (DATA_COLOR, "font_hovered_selected_color"),
        (DATA_COLOR, "font_selected_color"),
        (DATA_COLOR, "font_disabled_color"),
        (DATA_COLOR, "font_outline_color"),
        (DATA_COLOR, "guide_color"),
        (DATA_COLOR, "title_button_color"),
        (DATA_COLOR, "scroll_hint_color"),
        (DATA_COLOR, "custom_button_font_highlight"),
        (DATA_COLOR, "drop_on_item_color"),
        (DATA_COLOR, "drop_position_color"),
        (DATA_CONSTANT, "children_hl_line_width"),
        (DATA_CONSTANT, "parent_hl_line_width"),
        (DATA_CONSTANT, "dragging_unfold_wait_msec"),
        (DATA_CONSTANT, "scroll_border"),
        (DATA_CONSTANT, "scroll_speed"),
        (DATA_ICON, "checked"),
        (DATA_ICON, "checked_disabled"),
        (DATA_ICON, "unchecked"),
        (DATA_ICON, "unchecked_disabled"),
        (DATA_ICON, "indeterminate"),
        (DATA_ICON, "indeterminate_disabled"),
        (DATA_ICON, "updown"),
        (DATA_ICON, "select_arrow"),
        (DATA_ICON, "arrow"),
        (DATA_ICON, "arrow_collapsed"),
        (DATA_ICON, "arrow_collapsed_mirrored"),
        (DATA_ICON, "scroll_hint"),
    ])
}

// ---- records ----

/// A record type of a blob, read and written field by field.
pub(crate) trait Record: Component + Default {
    fn desc() -> &'static ComponentDesc;
}

macro_rules! record {
    ($t:ty) => {
        impl Record for $t {
            fn desc() -> &'static ComponentDesc {
                static D: OnceLock<ComponentDesc> = OnceLock::new();
                D.get_or_init(<$t as Component>::descriptor)
            }
        }
    };
}
record!(UiTreeCell);
record!(UiTreeButton);
record!(UiTreeColumn);

/// The records in `bytes` (a partial record at the end is dropped); bool fields read any
/// byte but 0 as true.
pub(crate) fn read_records<T: Record>(bytes: &[u8]) -> Vec<T> {
    let n = size_of::<T>();
    let d = T::desc();
    bytes
        .chunks_exact(n)
        .map(|c| {
            let mut b = c.to_vec();
            for f in d.fields.iter().filter(|f| f.kind == ScalarKind::Bool) {
                for i in 0..f.count as usize {
                    let at = f.offset as usize + i;
                    b[at] = (b[at] != 0) as u8;
                }
            }
            // SAFETY: `T` is a plain-data component whose every field accepts any bit pattern
            // but bools, which hold 0 or 1 now.
            unsafe { (b.as_ptr() as *const T).read_unaligned() }
        })
        .collect()
}

/// The bytes of `records`, fields at their offsets and zeros in between.
pub(crate) fn write_records<T: Record>(records: &[T]) -> Vec<u8> {
    let n = size_of::<T>();
    let d = T::desc();
    let mut out = vec![0u8; size_of_val(records)];
    for (r, chunk) in records.iter().zip(out.chunks_exact_mut(n)) {
        for f in &d.fields {
            let (at, len) = (f.offset as usize, (f.kind.size() * f.count) as usize);
            // SAFETY: the descriptor's fields are initialized scalars inside `T`.
            let src =
                unsafe { std::slice::from_raw_parts((r as *const T as *const u8).add(at), len) };
            chunk[at..at + len].copy_from_slice(src);
        }
    }
    out
}

fn blob<'w>(registry: &'w Registry, e: Entity, name: &str) -> &'w [u8] {
    registry
        .blob_id(name)
        .and_then(|id| registry.blob(e, id))
        .unwrap_or_default()
}

fn set_blob_if(registry: &mut Registry, e: Entity, name: &str, bytes: Vec<u8>) {
    let id = registry.register_blob(name);
    if registry.blob(e, id) != Some(&bytes[..]) {
        registry.set_blob(e, id, bytes);
    }
}

/// `n` records of `T` from blob `name` of `e`, defaults where it has none.
fn records<T: Record>(registry: &Registry, e: Entity, name: &str, n: usize) -> Vec<T> {
    let mut r: Vec<T> = read_records(blob(registry, e, name));
    r.resize(n.max(r.len()), T::default());
    r
}

/// The strings of blob `name` of `e` split at NUL, at least `n` of them.
fn strings(registry: &Registry, e: Entity, name: &str, n: usize) -> Vec<String> {
    let b = blob(registry, e, name);
    let mut s: Vec<String> = if b.is_empty() {
        vec![]
    } else {
        b.split(|&c| c == 0)
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect()
    };
    s.resize(n.max(s.len()), String::new());
    s
}

/// Column `c` of `e`'s blob `name` shown: what its key in `text_keys` resolves to, else the
/// blob's.
fn shown_strings(registry: &Registry, e: Entity, name: &str, n: usize) -> Vec<String> {
    let mut s = strings(registry, e, name, n);
    text::resolved(registry, e, |r| {
        for (s, k) in s.iter_mut().zip(&r.columns) {
            if let Some(k) = k {
                *s = k.clone();
            }
        }
    });
    s
}

/// Writes `text` as column `c` of `e`'s blob `name`: plain text there, clearing the column's
/// key in `text_keys`, or a message as that key and its arguments in `text_args`. Returns what
/// the column shows.
fn set_column_text(
    registry: &mut Registry,
    e: Entity,
    name: &str,
    c: usize,
    text: luna_i18n::Text,
) -> String {
    let (key, shown) = match text {
        luna_i18n::Text::Plain(s) => {
            let mut all = strings(registry, e, name, c + 1);
            all[c] = s.clone();
            set_strings(registry, e, name, &all);
            (String::new(), s)
        }
        luna_i18n::Text::Message(m) => {
            text::set_args(registry, e, &format!("@{c}"), &m.args);
            let shown = text::message(registry, &m.key, m.args);
            (m.key, shown)
        }
    };
    let mut keys = strings(registry, e, text::TEXT_KEYS_BLOB, c + 1);
    if keys[c] != key {
        keys[c] = key;
        match keys.iter().all(String::is_empty) {
            true => {
                let id = registry.register_blob(text::TEXT_KEYS_BLOB);
                registry.remove_blob(e, id);
            }
            false => set_strings(registry, e, text::TEXT_KEYS_BLOB, &keys),
        }
    }
    shown
}

fn set_strings(registry: &mut Registry, e: Entity, name: &str, s: &[String]) {
    let mut s = s.to_vec();
    while s.last().is_some_and(|x| x.is_empty()) {
        s.pop();
    }
    set_blob_if(registry, e, name, s.join("\0").into_bytes());
}

// ---- trees and items ----

pub(crate) fn tree_config(registry: &Registry, t: Entity) -> Result<UiTree, String> {
    registry
        .get::<UiTree>(t)
        .copied()
        .filter(|_| registry.get::<UiNode>(t).is_some())
        .ok_or_else(|| format!("entity {} is no tree", t.to_bits()))
}

pub(crate) fn state(registry: &Registry, t: Entity) -> UiTreeState {
    registry.get::<UiTreeState>(t).copied().unwrap_or_default()
}

pub(crate) fn put<T: Component + PartialEq>(registry: &mut Registry, e: Entity, v: T) -> bool {
    let differs = registry.get::<T>(e) != Some(&v);
    if differs {
        registry.insert(e, (v,));
    }
    differs
}

pub(crate) fn columns(registry: &Registry, t: Entity) -> usize {
    registry
        .get::<UiTree>(t)
        .map_or(1, |c| c.columns.max(1) as usize)
}

pub(crate) fn is_item(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiTreeItem>(e).is_some()
}

pub(crate) fn row(registry: &Registry, e: Entity) -> UiTreeItem {
    registry.get::<UiTreeItem>(e).copied().unwrap_or_default()
}

/// The child items of item `e` in order (Godot's `get_children`).
pub fn item_children(registry: &Registry, e: Entity) -> Vec<Entity> {
    registry
        .children(e)
        .filter(|&c| is_item(registry, c))
        .collect()
}

/// The parent item of item `e`; `None` for a root item (Godot's `get_parent`).
pub fn item_parent(registry: &Registry, e: Entity) -> Option<Entity> {
    registry.parent(e).filter(|&p| is_item(registry, p))
}

/// The tree item `e` belongs to (Godot's `get_tree`): the tree its root item hangs under.
pub fn item_tree(registry: &Registry, e: Entity) -> Option<Entity> {
    if !is_item(registry, e) {
        return None;
    }
    let mut top = e;
    while let Some(p) = item_parent(registry, top) {
        top = p;
    }
    registry
        .parent(top)
        .filter(|&t| registry.get::<UiTree>(t).is_some() && tree_root(registry, t) == Some(top))
}

/// The root item of tree `t` (Godot's `get_root`): its first child that is an item.
pub fn tree_root(registry: &Registry, t: Entity) -> Option<Entity> {
    registry.children(t).find(|&c| is_item(registry, c))
}

fn tree_of(registry: &Registry, e: Entity) -> Result<(Entity, UiTree), String> {
    let t = item_tree(registry, e)
        .ok_or_else(|| format!("entity {} is no item of a tree", e.to_bits()))?;
    Ok((t, tree_config(registry, t)?))
}

fn new_item(registry: &mut Registry, parent: Entity, index: i32) -> Entity {
    let kids = item_children(registry, parent);
    let before = usize::try_from(index)
        .ok()
        .and_then(|i| kids.get(i).copied());
    let e = registry.spawn((UiTreeItem::default(),));
    registry
        .attach(e, parent, before)
        .expect("a live parent takes a new item");
    e
}

/// Creates an item in tree `t` (Godot's `create_item`): under `parent` at `index` (-1 or past
/// the end: last); without a parent the root when the tree has none, else a child of the root.
pub fn create_tree_item(
    registry: &mut Registry,
    t: Entity,
    parent: Option<Entity>,
    index: i32,
) -> Result<Entity, String> {
    tree_config(registry, t)?;
    match parent {
        Some(p) => {
            if item_tree(registry, p) != Some(t) {
                return Err(format!("entity {} is no item of the tree", p.to_bits()));
            }
            Ok(new_item(registry, p, index))
        }
        None => match tree_root(registry, t) {
            Some(r) => Ok(new_item(registry, r, index)),
            None => Ok(new_item(registry, t, -1)),
        },
    }
}

/// Creates a child of item `e` at `index` (-1 or past the end: last; Godot's
/// `create_child`).
pub fn create_item_child(registry: &mut Registry, e: Entity, index: i32) -> Result<Entity, String> {
    if !is_item(registry, e) {
        return Err(format!("entity {} is no tree item", e.to_bits()));
    }
    Ok(new_item(registry, e, index))
}

/// Appends item `child`, which must have no parent, to the children of item `parent` (Godot's
/// `add_child`).
pub fn add_item_child(
    registry: &mut Registry,
    parent: Entity,
    child: Entity,
) -> Result<(), String> {
    if !is_item(registry, parent) || !is_item(registry, child) {
        return Err("both entities must be tree items".into());
    }
    if registry.parent(child).is_some() {
        return Err(format!("item {} has a parent already", child.to_bits()));
    }
    registry
        .attach(child, parent, None)
        .map_err(|e| e.to_string())
}

/// Takes item `child` and its subtree out of item `parent`'s children without despawning
/// them (Godot's `remove_child`); the tree forgets any reference to them.
pub fn remove_item_child(
    registry: &mut Registry,
    parent: Entity,
    child: Entity,
) -> Result<(), String> {
    if item_parent(registry, child) != Some(parent) {
        return Err(format!(
            "item {} is no child of {}",
            child.to_bits(),
            parent.to_bits()
        ));
    }
    let t = item_tree(registry, parent);
    registry.detach(child).map_err(|e| e.to_string())?;
    if let Some(t) = t {
        forget(registry, t);
    }
    Ok(())
}

/// Despawns every child of item `e` (Godot's `clear_children`).
pub fn clear_item_children(registry: &mut Registry, e: Entity) {
    let t = item_tree(registry, e);
    for c in item_children(registry, e) {
        registry.despawn(c);
    }
    if let Some(t) = t {
        forget(registry, t);
    }
}

/// Despawns the items of tree `t` (Godot's `clear`).
pub fn clear_tree(registry: &mut Registry, t: Entity) -> Result<(), String> {
    tree_config(registry, t)?;
    if let Some(r) = tree_root(registry, t) {
        registry.despawn(r);
    }
    forget(registry, t);
    Ok(())
}

/// Clears the tree's references to items that are no longer its own.
pub(crate) fn forget(registry: &mut Registry, t: Entity) {
    let mut s = state(registry, t);
    let mine = |registry: &Registry, e: Option<Entity>| {
        e.filter(|&e| registry.contains(e) && item_tree(registry, e) == Some(t))
    };
    if mine(registry, s.cursor).is_none() {
        s.cursor = None;
        s.cursor_column = -1;
    }
    s.hovered = mine(registry, s.hovered);
    s.shift_anchor = mine(registry, s.shift_anchor);
    s.deferred = mine(registry, s.deferred);
    s.pressed_item = mine(registry, s.pressed_item);
    s.edit_item = mine(registry, s.edit_item);
    s.range_item = mine(registry, s.range_item);
    s.drop_item = mine(registry, s.drop_item);
    s.scroll_to = mine(registry, s.scroll_to);
    put(registry, t, s);
}

fn child_at(registry: &Registry, e: Entity, i: i32) -> Option<Entity> {
    let kids = item_children(registry, e);
    let n = kids.len() as i32;
    let i = if i < 0 { i + n } else { i };
    (0..n).contains(&i).then(|| kids[i as usize])
}

/// Child `index` of item `e`; a negative index counts from the end (Godot's `get_child`).
pub fn item_child(registry: &Registry, e: Entity, index: i32) -> Option<Entity> {
    child_at(registry, e, index)
}

fn siblings(registry: &Registry, e: Entity) -> Vec<Entity> {
    item_parent(registry, e).map_or_else(Vec::new, |p| item_children(registry, p))
}

/// The next sibling of item `e` (Godot's `get_next`).
pub fn next_item(registry: &Registry, e: Entity) -> Option<Entity> {
    let s = siblings(registry, e);
    let i = s.iter().position(|&x| x == e)?;
    s.get(i + 1).copied()
}

/// The previous sibling of item `e` (Godot's `get_prev`).
pub fn prev_item(registry: &Registry, e: Entity) -> Option<Entity> {
    let s = siblings(registry, e);
    let i = s.iter().position(|&x| x == e)?;
    i.checked_sub(1).map(|i| s[i])
}

/// Whether item `e` and every item above it are visible (Godot's `is_visible_in_tree`).
pub fn item_visible_in_tree(registry: &Registry, e: Entity) -> bool {
    let mut at = Some(e);
    while let Some(x) = at {
        if !row(registry, x).visible {
            return false;
        }
        at = item_parent(registry, x);
    }
    true
}

fn hides_root(registry: &Registry, e: Entity) -> bool {
    item_tree(registry, e)
        .and_then(|t| registry.get::<UiTree>(t))
        .is_some_and(|c| c.hide_root)
}

fn next_raw(registry: &Registry, e: Entity, wrap: bool, all: bool) -> Option<Entity> {
    let kids = item_children(registry, e);
    if (!row(registry, e).collapsed || all) && !kids.is_empty() {
        return Some(kids[0]);
    }
    let mut at = e;
    loop {
        if let Some(n) = next_item(registry, at) {
            return Some(n);
        }
        match item_parent(registry, at) {
            Some(p) => at = p,
            None => {
                return if wrap {
                    item_tree(registry, e).and_then(|t| tree_root(registry, t))
                } else {
                    None
                };
            }
        }
    }
}

fn prev_raw(registry: &Registry, e: Entity, wrap: bool, all: bool) -> Option<Entity> {
    match prev_item(registry, e) {
        Some(mut at) => {
            loop {
                let kids = item_children(registry, at);
                if (row(registry, at).collapsed && !all) || kids.is_empty() {
                    break;
                }
                at = *kids.last().unwrap();
            }
            Some(at)
        }
        None => {
            let p = item_parent(registry, e);
            let hidden_root =
                p.is_some_and(|p| item_parent(registry, p).is_none() && hides_root(registry, e));
            if p.is_some() && !hidden_root {
                return p;
            }
            if !wrap {
                return None;
            }
            // Wrap around to the last visible item.
            let mut at = e;
            while let Some(n) = next_visible_item(registry, at, false) {
                at = n;
            }
            Some(at)
        }
    }
}

/// The item after `e` in pre-order, ignoring collapse and visibility; with `wrap` the root
/// follows the last item (Godot's `get_next_in_tree`).
pub fn next_in_tree(registry: &Registry, e: Entity, wrap: bool) -> Option<Entity> {
    next_raw(registry, e, wrap, true)
}

/// The item before `e` in pre-order, ignoring collapse and visibility; with `wrap` the last
/// item precedes the root (or the first child of a hidden root) (Godot's `get_prev_in_tree`).
pub fn prev_in_tree(registry: &Registry, e: Entity, wrap: bool) -> Option<Entity> {
    prev_raw(registry, e, wrap, true)
}

/// The next item shown after `e`: in pre-order, past collapsed and hidden items (Godot's
/// `get_next_visible`).
pub fn next_visible_item(registry: &Registry, e: Entity, wrap: bool) -> Option<Entity> {
    let mut n = next_raw(registry, e, wrap, false);
    while let Some(x) = n {
        if item_visible_in_tree(registry, x) {
            break;
        }
        n = next_raw(registry, x, wrap, false).filter(|&y| y != e);
    }
    n
}

/// The item shown before `e` (Godot's `get_prev_visible`).
pub fn prev_visible_item(registry: &Registry, e: Entity, wrap: bool) -> Option<Entity> {
    let mut n = prev_raw(registry, e, wrap, false);
    while let Some(x) = n {
        if item_visible_in_tree(registry, x) {
            break;
        }
        n = prev_raw(registry, x, wrap, false).filter(|&y| y != e);
    }
    n
}

/// The last item shown when everything above it is expanded, the root without children
/// (Godot's `get_last_item`).
pub fn last_tree_item(registry: &Registry, t: Entity) -> Option<Entity> {
    let mut last = tree_root(registry, t)?;
    while !row(registry, last).collapsed
        && let Some(&c) = item_children(registry, last).last()
    {
        last = c;
    }
    Some(last)
}

fn check_move(registry: &Registry, e: Entity, target: Entity) -> Result<Entity, String> {
    if !is_item(registry, e) || !is_item(registry, target) {
        return Err("both entities must be tree items".into());
    }
    if item_parent(registry, e).is_none() && item_tree(registry, e).is_some() {
        return Err("the root item cannot move".into());
    }
    let p = item_parent(registry, target)
        .ok_or_else(|| format!("item {} has no parent", target.to_bits()))?;
    let mut at = Some(target);
    while let Some(x) = at {
        if x == e {
            return Err("an item cannot move into its own subtree".into());
        }
        at = item_parent(registry, x);
    }
    Ok(p)
}

/// Moves item `e` with its subtree in front of item `target`, under `target`'s parent (Godot's
/// `move_before`).
pub fn move_item_before(registry: &mut Registry, e: Entity, target: Entity) -> Result<(), String> {
    let p = check_move(registry, e, target)?;
    let t = item_tree(registry, e);
    registry
        .attach(e, p, Some(target))
        .map_err(|x| x.to_string())?;
    if let Some(t) = t {
        forget(registry, t);
    }
    Ok(())
}

/// Moves item `e` with its subtree behind item `target` (Godot's `move_after`).
pub fn move_item_after(registry: &mut Registry, e: Entity, target: Entity) -> Result<(), String> {
    let p = check_move(registry, e, target)?;
    let t = item_tree(registry, e);
    let before = next_item(registry, target).filter(|&n| n != e);
    registry.attach(e, p, before).map_err(|x| x.to_string())?;
    if let Some(t) = t {
        forget(registry, t);
    }
    Ok(())
}

/// Whether `e` or an item below it (with `only_visible`, one shown) is collapsed with
/// children (Godot's `is_any_collapsed`).
pub fn is_any_collapsed(registry: &Registry, e: Entity, only_visible: bool) -> bool {
    if only_visible && !item_visible_in_tree(registry, e) {
        return false;
    }
    let counts = |registry: &Registry, x: Entity| {
        let kids = item_children(registry, x);
        !kids.is_empty()
            && (!only_visible
                || row(registry, x).visible && kids.iter().any(|&k| row(registry, k).visible))
    };
    let mut stack = vec![e];
    while let Some(x) = stack.pop() {
        if row(registry, x).collapsed && counts(registry, x) {
            return true;
        }
        for k in item_children(registry, x) {
            if counts(registry, k) || !only_visible {
                stack.push(k);
            }
        }
    }
    false
}

// ---- events ----

/// Emits `kind` from tree `t` about `item` (`i0`, `i1`, `f0`, `f1`).
pub(crate) fn emit(
    registry: &mut Registry,
    t: Entity,
    kind: &str,
    cause: u32,
    item: Option<Entity>,
    i: [i64; 2],
    f: [f32; 2],
) {
    let mut ev = events::event(registry, kind, cause, t);
    ev.item = item;
    ev.i = i;
    ev.f[0] = f[0] as f64;
    ev.f[1] = f[1] as f64;
    events::emit(registry, ev, &[]);
}

// ---- collapse and visibility ----

/// Collapses or expands item `e` (Godot's `set_collapsed`): a cursor inside its subtree moves
/// to it (selecting it outside multi mode), then the tree emits `item_collapsed`.
pub fn set_item_collapsed(
    registry: &mut Registry,
    e: Entity,
    collapsed: bool,
) -> Result<(), String> {
    collapse(registry, e, collapsed, events::CAUSE_API)
}

pub(crate) fn collapse(
    registry: &mut Registry,
    e: Entity,
    collapsed: bool,
    cause: u32,
) -> Result<(), String> {
    let (t, c) = tree_of(registry, e)?;
    let r = row(registry, e);
    if r.collapsed == collapsed {
        return Ok(());
    }
    put(registry, e, UiTreeItem { collapsed, ..r });
    let s = state(registry, t);
    let mut at = s.cursor;
    while let Some(x) = at {
        if x == e {
            break;
        }
        at = item_parent(registry, x);
    }
    if at.is_some() {
        if c.select_mode == TREE_SELECT_MULTI {
            put(
                registry,
                t,
                UiTreeState {
                    cursor: Some(e),
                    ..s
                },
            );
            emit(
                registry,
                t,
                "cell_selected",
                cause,
                Some(e),
                [s.cursor_column as i64, 0],
                [0.0; 2],
            );
        } else {
            select_cell_as(
                registry,
                t,
                &c,
                e,
                s.cursor_column.max(0) as usize,
                true,
                cause,
            );
        }
    }
    emit(
        registry,
        t,
        "item_collapsed",
        cause,
        Some(e),
        [collapsed as i64, 0],
        [0.0; 2],
    );
    Ok(())
}

/// Collapses or expands item `e` and every item below it (Godot's `set_collapsed_recursive`).
pub fn set_item_collapsed_recursive(
    registry: &mut Registry,
    e: Entity,
    collapsed: bool,
) -> Result<(), String> {
    collapse_recursive(registry, e, collapsed, events::CAUSE_API)
}

pub(crate) fn collapse_recursive(
    registry: &mut Registry,
    e: Entity,
    collapsed: bool,
    cause: u32,
) -> Result<(), String> {
    collapse(registry, e, collapsed, cause)?;
    for k in item_children(registry, e) {
        collapse_recursive(registry, k, collapsed, cause)?;
    }
    Ok(())
}

/// Expands item `e` and every item above it (Godot's `uncollapse_tree`).
pub fn uncollapse_item_tree(registry: &mut Registry, e: Entity) -> Result<(), String> {
    let mut at = Some(e);
    while let Some(x) = at {
        collapse(registry, x, false, events::CAUSE_API)?;
        at = item_parent(registry, x);
    }
    Ok(())
}

/// Shows or hides item `e` with its subtree (Godot's `set_visible`); hiding it deselects its
/// cells.
pub fn set_item_visible(registry: &mut Registry, e: Entity, visible: bool) -> Result<(), String> {
    let r = registry
        .get::<UiTreeItem>(e)
        .copied()
        .ok_or_else(|| format!("entity {} is no tree item", e.to_bits()))?;
    if r.visible == visible {
        return Ok(());
    }
    put(registry, e, UiTreeItem { visible, ..r });
    if !visible && let Ok((t, c)) = tree_of(registry, e) {
        for (i, cell) in item_cells(registry, e).iter().enumerate() {
            if cell.selected {
                deselect_as(registry, t, &c, e, i);
            }
        }
    }
    Ok(())
}

// ---- cells ----

/// The cells of item `e`, one per column of its tree (defaults where it has no record).
pub fn item_cells(registry: &Registry, e: Entity) -> Vec<UiTreeCell> {
    let n = item_tree(registry, e).map_or(1, |t| columns(registry, t));
    let mut c = records::<UiTreeCell>(registry, e, CELLS_BLOB, n);
    c.truncate(n);
    c
}

fn column_index(registry: &Registry, e: Entity, col: i32) -> Result<usize, String> {
    let n = item_tree(registry, e).map_or(1, |t| columns(registry, t));
    usize::try_from(col)
        .ok()
        .filter(|&c| c < n)
        .ok_or_else(|| format!("column {col} is out of range"))
}

/// Cell `col` of item `e`.
pub fn item_cell(registry: &Registry, e: Entity, col: i32) -> Result<UiTreeCell, String> {
    let c = column_index(registry, e, col)?;
    let all = records::<UiTreeCell>(registry, e, CELLS_BLOB, c + 1);
    Ok(all[c])
}

/// Replaces cell `col` of item `e`.
pub fn set_item_cell(
    registry: &mut Registry,
    e: Entity,
    col: i32,
    cell: UiTreeCell,
) -> Result<(), String> {
    let c = column_index(registry, e, col)?;
    let mut all = records::<UiTreeCell>(registry, e, CELLS_BLOB, c + 1);
    all[c] = cell;
    set_blob_if(registry, e, CELLS_BLOB, write_records(&all));
    Ok(())
}

fn edit_cell(
    registry: &mut Registry,
    e: Entity,
    col: i32,
    f: impl FnOnce(&mut UiTreeCell),
) -> Result<(), String> {
    let mut c = item_cell(registry, e, col)?;
    f(&mut c);
    set_item_cell(registry, e, col, c)
}

/// The texts item `e`'s cells show, one per column: bound ones resolved.
pub fn item_texts(registry: &Registry, e: Entity) -> Vec<String> {
    let n = item_tree(registry, e).map_or(1, |t| columns(registry, t));
    shown_strings(registry, e, CELL_TEXT_BLOB, n)
}

/// The text cell `col` of item `e` shows (Godot's `get_text`).
pub fn item_text(registry: &Registry, e: Entity, col: i32) -> Result<String, String> {
    let c = column_index(registry, e, col)?;
    Ok(shown_strings(registry, e, CELL_TEXT_BLOB, c + 1).swap_remove(c))
}

/// Sets the text of cell `col` of item `e` (Godot's `set_text`): plain text, or a message the
/// column's key in `text_keys` binds. A range cell's text lists its options
/// (`label[:id],...`), which set its `min` and `max` to the ids' range and its step to 0.
pub fn set_item_text(
    registry: &mut Registry,
    e: Entity,
    col: i32,
    text: impl Into<luna_i18n::Text>,
) -> Result<(), String> {
    let c = column_index(registry, e, col)?;
    // What the column holds: its text and its key.
    let held = |w: &Registry| {
        let at = |name| strings(w, e, name, c + 1).swap_remove(c);
        (at(CELL_TEXT_BLOB), at(text::TEXT_KEYS_BLOB))
    };
    let was = held(registry);
    let text = set_column_text(registry, e, CELL_TEXT_BLOB, c, text.into());
    if held(registry) == was {
        return Ok(());
    }
    let cell = item_cell(registry, e, col)?;
    if cell.mode == CELL_MODE_RANGE {
        let ids = options(&text).into_iter().map(|o| o.1);
        let (min, max) = ids.fold((i32::MAX, i32::MIN), |(a, b), v| (a.min(v), b.max(v)));
        let cell = UiTreeCell {
            min: min as f64,
            max: max as f64,
            step: 0.0,
            ..cell
        };
        set_item_cell(registry, e, col, cell)?;
    }
    Ok(())
}

/// The options of a range cell's text: each label and its id (its explicit `:id`, else its
/// index).
pub(crate) fn options(text: &str) -> Vec<(String, i32)> {
    text.split(',')
        .enumerate()
        .map(|(i, s)| {
            let mut parts = s.split(':');
            let label = parts.next().unwrap_or("").to_string();
            let id = parts
                .next()
                .filter(|s| !s.is_empty())
                .map_or(i as i32, int_prefix);
            (label, id)
        })
        .collect()
}

/// Godot's `String::to_int`: the leading integer of `s` (0 without one).
fn int_prefix(s: &str) -> i32 {
    let s = s.trim_start();
    let (neg, digits) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let v = digits
        .chars()
        .take_while(char::is_ascii_digit)
        .fold(0i64, |v, d| {
            (v * 10 + d.to_digit(10).unwrap() as i64).min(i32::MAX as i64)
        });
    (if neg { -v } else { v }) as i32
}

/// The text cell `cell` shows for its stored `text`: an editable range cell with options shows
/// the label of its value (`(Other)` when none matches) and a numeric one its value with the
/// step's decimals; other cells their text.
pub(crate) fn shown_text(cell: &UiTreeCell, text: &str) -> String {
    if cell.mode != CELL_MODE_RANGE {
        return text.to_string();
    }
    if text.is_empty() {
        let d = super::spin_box::range_step_decimals(cell.step);
        return super::spin_box::num(cell.value, d);
    }
    if !cell.editable {
        return String::new();
    }
    let v = cell.value as i32;
    options(text)
        .into_iter()
        .find(|o| o.1 == v)
        .map_or_else(|| "(Other)".to_string(), |o| o.0)
}

/// Sets the mode of cell `col` of item `e` (Godot's `set_cell_mode`): a new mode resets the
/// range, the check, the icon, the icon width and the text.
pub fn set_cell_mode(registry: &mut Registry, e: Entity, col: i32, mode: u8) -> Result<(), String> {
    let cell = item_cell(registry, e, col)?;
    if cell.mode == mode {
        return Ok(());
    }
    let d = UiTreeCell::default();
    let cell = UiTreeCell {
        mode,
        min: d.min,
        max: d.max,
        step: d.step,
        value: d.value,
        checked: false,
        icon: None,
        icon_max_width: 0,
        ..cell
    };
    set_item_cell(registry, e, col, cell)?;
    let c = column_index(registry, e, col)?;
    let mut all = strings(registry, e, CELL_TEXT_BLOB, c + 1);
    all[c].clear();
    set_strings(registry, e, CELL_TEXT_BLOB, &all);
    Ok(())
}

/// Checks or unchecks cell `col` of item `e`, which is then not indeterminate (Godot's
/// `set_checked`; nothing happens when it already is so).
pub fn set_item_checked(
    registry: &mut Registry,
    e: Entity,
    col: i32,
    checked: bool,
) -> Result<(), String> {
    edit_cell(registry, e, col, |c| {
        if c.checked != checked {
            c.checked = checked;
            c.indeterminate = false;
        }
    })
}

/// Makes cell `col` of item `e` indeterminate or not, which unchecks it (Godot's
/// `set_indeterminate`; nothing happens when it already is so).
pub fn set_item_indeterminate(
    registry: &mut Registry,
    e: Entity,
    col: i32,
    indeterminate: bool,
) -> Result<(), String> {
    edit_cell(registry, e, col, |c| {
        if c.indeterminate != indeterminate {
            c.indeterminate = indeterminate;
            c.checked = false;
        }
    })
}

/// Godot's `propagate_check`: every item below `e` takes its check state in column `col`, then
/// each item above it becomes indeterminate when its children are mixed (or one is), plain
/// again when none is checked, else checked when any is. With `report` the tree emits
/// `check_propagated_to_item` for `e`, then each item below it in pre-order, then each item
/// above it from the nearest.
pub fn propagate_check(
    registry: &mut Registry,
    e: Entity,
    col: i32,
    report: bool,
) -> Result<(), String> {
    let (t, _) = tree_of(registry, e)?;
    let checked = item_cell(registry, e, col)?.checked;
    let note = |registry: &mut Registry, x: Entity| {
        if report {
            emit(
                registry,
                t,
                "check_propagated_to_item",
                events::CAUSE_API,
                Some(x),
                [col as i64, 0],
                [0.0; 2],
            );
        }
    };
    note(registry, e);
    fn down(
        registry: &mut Registry,
        x: Entity,
        col: i32,
        checked: bool,
        note: &dyn Fn(&mut Registry, Entity),
    ) {
        for k in item_children(registry, x) {
            let _ = set_item_checked(registry, k, col, checked);
            note(registry, k);
            down(registry, k, col, checked, note);
        }
    }
    down(registry, e, col, checked, &note);
    let mut at = item_parent(registry, e);
    while let Some(p) = at {
        let (mut any_checked, mut any_unchecked, mut any_indeterminate) = (false, false, false);
        for k in item_children(registry, p) {
            let c = item_cell(registry, k, col)?;
            if !c.checked {
                any_unchecked = true;
                if c.indeterminate {
                    any_indeterminate = true;
                    break;
                }
            } else {
                any_checked = true;
            }
        }
        if any_indeterminate || any_checked && any_unchecked {
            set_item_indeterminate(registry, p, col, true)?;
        } else if item_cell(registry, p, col)?.indeterminate && !any_checked {
            set_item_indeterminate(registry, p, col, false)?;
        } else {
            set_item_checked(registry, p, col, any_checked)?;
        }
        note(registry, p);
        at = item_parent(registry, p);
    }
    Ok(())
}

/// Sets the value of range cell `col` of item `e`, snapped to its step (when above 0) and
/// clamped to its range (Godot's `set_range`).
pub fn set_item_range(
    registry: &mut Registry,
    e: Entity,
    col: i32,
    value: f64,
) -> Result<(), String> {
    edit_cell(registry, e, col, |c| {
        let mut v = value;
        if c.step > 0.0 {
            v = (v / c.step + 0.5).floor() * c.step;
        }
        c.value = v.max(c.min).min(c.max);
    })
}

/// The buttons of cell `col` of item `e`, in order.
pub fn item_buttons(registry: &Registry, e: Entity, col: i32) -> Result<Vec<UiTreeButton>, String> {
    column_index(registry, e, col)?;
    let all: Vec<UiTreeButton> = read_records(blob(registry, e, CELL_BUTTONS_BLOB));
    Ok(all.into_iter().filter(|b| b.column == col).collect())
}

pub(crate) fn all_buttons(registry: &Registry, e: Entity) -> Vec<UiTreeButton> {
    read_records(blob(registry, e, CELL_BUTTONS_BLOB))
}

/// Adds a button drawing `texture` to cell `col` of item `e` (Godot's `add_button`): `id` -1
/// takes the cell's button count. Returns the button's index in the cell.
pub fn add_item_button(
    registry: &mut Registry,
    e: Entity,
    col: i32,
    texture: Entity,
    id: i32,
    disabled: bool,
) -> Result<usize, String> {
    let n = item_buttons(registry, e, col)?.len();
    let mut all = all_buttons(registry, e);
    all.push(UiTreeButton {
        texture: Some(texture),
        column: col,
        id: if id < 0 { n as i32 } else { id },
        disabled,
        ..UiTreeButton::default()
    });
    set_blob_if(registry, e, CELL_BUTTONS_BLOB, write_records(&all));
    Ok(n)
}

/// Replaces button `index` of cell `col` of item `e` (its column stays).
pub fn set_item_button(
    registry: &mut Registry,
    e: Entity,
    col: i32,
    index: usize,
    button: UiTreeButton,
) -> Result<(), String> {
    edit_button(registry, e, col, index, |b| {
        *b = UiTreeButton {
            column: col,
            ..button
        }
    })
}

/// Removes button `index` of cell `col` of item `e` (Godot's `erase_button`).
pub fn erase_item_button(
    registry: &mut Registry,
    e: Entity,
    col: i32,
    index: usize,
) -> Result<(), String> {
    column_index(registry, e, col)?;
    let mut all = all_buttons(registry, e);
    let at = all
        .iter()
        .enumerate()
        .filter(|(_, b)| b.column == col)
        .nth(index)
        .map(|(i, _)| i)
        .ok_or_else(|| format!("cell {col} has no button {index}"))?;
    all.remove(at);
    set_blob_if(registry, e, CELL_BUTTONS_BLOB, write_records(&all));
    Ok(())
}

fn edit_button(
    registry: &mut Registry,
    e: Entity,
    col: i32,
    index: usize,
    f: impl FnOnce(&mut UiTreeButton),
) -> Result<(), String> {
    column_index(registry, e, col)?;
    let mut all = all_buttons(registry, e);
    let b = all
        .iter_mut()
        .filter(|b| b.column == col)
        .nth(index)
        .ok_or_else(|| format!("cell {col} has no button {index}"))?;
    f(b);
    set_blob_if(registry, e, CELL_BUTTONS_BLOB, write_records(&all));
    Ok(())
}

/// The index of the button with `id` in cell `col` of item `e` (Godot's `get_button_by_id`).
pub fn item_button_by_id(registry: &Registry, e: Entity, col: i32, id: i32) -> Option<usize> {
    item_buttons(registry, e, col)
        .ok()?
        .iter()
        .position(|b| b.id == id)
}

// ---- columns ----

/// The records of tree `t`'s columns.
pub fn tree_columns(registry: &Registry, t: Entity) -> Vec<UiTreeColumn> {
    let n = columns(registry, t);
    let mut c = records::<UiTreeColumn>(registry, t, COLUMNS_BLOB, n);
    c.truncate(n);
    c
}

/// The column titles of tree `t`.
pub fn column_titles(registry: &Registry, t: Entity) -> Vec<String> {
    let mut s = shown_strings(registry, t, COLUMN_TITLES_BLOB, columns(registry, t));
    s.truncate(columns(registry, t));
    s
}

fn tree_column_index(registry: &Registry, t: Entity, col: i32) -> Result<usize, String> {
    tree_config(registry, t)?;
    usize::try_from(col)
        .ok()
        .filter(|&c| c < columns(registry, t))
        .ok_or_else(|| format!("column {col} is out of range"))
}

/// Sets the number of columns of tree `t` (Godot's `set_columns`; at least 1); the cursor
/// column stays inside.
pub fn set_tree_columns(registry: &mut Registry, t: Entity, n: i32) -> Result<(), String> {
    let c = tree_config(registry, t)?;
    if n < 1 {
        return Err(format!("a tree needs a column, not {n}"));
    }
    put(registry, t, UiTree { columns: n, ..c });
    let s = state(registry, t);
    if s.cursor_column > n - 1 {
        put(
            registry,
            t,
            UiTreeState {
                cursor_column: n - 1,
                ..s
            },
        );
    }
    Ok(())
}

/// Replaces column `col` of tree `t`; a negative `custom_min_width` keeps the old one and a
/// fill title alignment is refused (Godot's setters).
pub fn set_tree_column(
    registry: &mut Registry,
    t: Entity,
    col: i32,
    column: UiTreeColumn,
) -> Result<(), String> {
    let c = tree_column_index(registry, t, col)?;
    if column.title_alignment == text::ALIGN_FILL {
        return Err("a column title cannot fill".into());
    }
    let mut all = records::<UiTreeColumn>(registry, t, COLUMNS_BLOB, c + 1);
    let min = if column.custom_min_width < 0 {
        all[c].custom_min_width
    } else {
        column.custom_min_width
    };
    all[c] = UiTreeColumn {
        custom_min_width: min,
        ..column
    };
    set_blob_if(registry, t, COLUMNS_BLOB, write_records(&all));
    Ok(())
}

/// Sets the title of column `col` of tree `t`: plain text, or a message the column's key in
/// `text_keys` binds.
pub fn set_column_title(
    registry: &mut Registry,
    t: Entity,
    col: i32,
    title: impl Into<luna_i18n::Text>,
) -> Result<(), String> {
    let c = tree_column_index(registry, t, col)?;
    set_column_text(registry, t, COLUMN_TITLES_BLOB, c, title.into());
    Ok(())
}

// ---- selection ----

/// Godot's `select_single_item` from `current` down: `selected`'s cell `col` becomes the
/// selection (the row in row mode); inside a Shift range (`range`: whether the walk is in
/// it) the cells between `selected` and `prev` are added; `force` deselects everything below
/// a collapsed item.
#[allow(clippy::too_many_arguments)]
fn select_single(
    registry: &mut Registry,
    t: Entity,
    c: &UiTree,
    selected: Entity,
    current: Entity,
    col: usize,
    prev: Option<Entity>,
    range: &mut Option<bool>,
    force: bool,
    cause: u32,
) {
    super::tree_edit::hide(registry, t);
    let mut switched = false;
    if let Some(r) = range.as_mut()
        && !*r
        && (current == selected || Some(current) == prev)
    {
        *r = true;
        switched = true;
    }
    let mut cells = item_cells(registry, current);
    let mut emitted_row = false;
    for i in 0..cells.len() {
        if !cells[i].selectable {
            continue;
        }
        let is_target = current == selected && i == col;
        if c.select_mode == TREE_SELECT_ROW {
            if current == selected && (!cells[i].selected || c.allow_reselect) {
                cells[i].selected = true;
                write_cells(registry, current, &cells);
                let s = state(registry, t);
                put(
                    registry,
                    t,
                    UiTreeState {
                        cursor: Some(selected),
                        ..s
                    },
                );
                if !emitted_row {
                    emit(
                        registry,
                        t,
                        "item_selected",
                        cause,
                        Some(selected),
                        [col as i64, 0],
                        [0.0; 2],
                    );
                    emitted_row = true;
                }
            } else if cells[i].selected && current != selected {
                cells[i].selected = false;
            }
            if is_target {
                let s = state(registry, t);
                put(
                    registry,
                    t,
                    UiTreeState {
                        cursor_column: i as i32,
                        ..s
                    },
                );
            }
        } else if range.is_none() && is_target {
            let s = state(registry, t);
            if !cells[i].selected || c.allow_reselect {
                cells[i].selected = true;
                write_cells(registry, current, &cells);
                put(
                    registry,
                    t,
                    UiTreeState {
                        cursor: Some(selected),
                        cursor_column: i as i32,
                        ..s
                    },
                );
                emit(
                    registry,
                    t,
                    "cell_selected",
                    cause,
                    Some(selected),
                    [i as i64, 0],
                    [0.0; 2],
                );
                if c.select_mode == TREE_SELECT_MULTI {
                    emit(
                        registry,
                        t,
                        "multi_selected",
                        cause,
                        Some(current),
                        [i as i64, 1],
                        [0.0; 2],
                    );
                } else {
                    emit(
                        registry,
                        t,
                        "item_selected",
                        cause,
                        Some(selected),
                        [i as i64, 0],
                        [0.0; 2],
                    );
                }
            } else if c.select_mode == TREE_SELECT_MULTI
                && (s.cursor != Some(selected) || s.cursor_column != i as i32)
            {
                put(
                    registry,
                    t,
                    UiTreeState {
                        cursor: Some(selected),
                        cursor_column: i as i32,
                        ..s
                    },
                );
                emit(
                    registry,
                    t,
                    "cell_selected",
                    cause,
                    Some(selected),
                    [i as i64, 0],
                    [0.0; 2],
                );
            }
        } else if *range == Some(true) && !force {
            if !cells[i].selected {
                cells[i].selected = true;
                write_cells(registry, current, &cells);
                emit(
                    registry,
                    t,
                    "multi_selected",
                    cause,
                    Some(current),
                    [i as i64, 1],
                    [0.0; 2],
                );
            }
        } else if range.is_none() || force {
            if c.select_mode == TREE_SELECT_MULTI && cells[i].selected {
                cells[i].selected = false;
                write_cells(registry, current, &cells);
                emit(
                    registry,
                    t,
                    "multi_selected",
                    cause,
                    Some(current),
                    [i as i64, 0],
                    [0.0; 2],
                );
            }
            cells[i].selected = false;
        }
    }
    write_cells(registry, current, &cells);
    if let Some(r) = range.as_mut()
        && !switched
        && *r
        && (current == selected || Some(current) == prev)
    {
        *r = false;
    }
    let collapsed = row(registry, current).collapsed;
    for k in item_children(registry, current) {
        if row(registry, k).visible {
            select_single(
                registry,
                t,
                c,
                selected,
                k,
                col,
                prev,
                range,
                collapsed || force,
                cause,
            );
        }
    }
}

fn write_cells(registry: &mut Registry, e: Entity, cells: &[UiTreeCell]) {
    let n = cells.len();
    let mut all = records::<UiTreeCell>(registry, e, CELLS_BLOB, n);
    all[..n].copy_from_slice(cells);
    set_blob_if(registry, e, CELLS_BLOB, write_records(&all));
}

/// Selects cell `col` of item `e` alone from the root down, with the events of the tree's
/// mode.
pub(crate) fn select_alone(
    registry: &mut Registry,
    t: Entity,
    c: &UiTree,
    e: Entity,
    col: usize,
    cause: u32,
) {
    if let Some(root) = tree_root(registry, t) {
        select_single(registry, t, c, e, root, col, None, &mut None, false, cause);
    }
}

/// Selects the cells from the cursor to `e` (Godot's Shift-click range).
pub(crate) fn select_range(
    registry: &mut Registry,
    t: Entity,
    c: &UiTree,
    e: Entity,
    col: usize,
    cause: u32,
) {
    let prev = state(registry, t).cursor;
    if let Some(root) = tree_root(registry, t) {
        select_single(
            registry,
            t,
            c,
            e,
            root,
            col,
            prev,
            &mut Some(false),
            false,
            cause,
        );
    }
}

/// Godot's `TreeItem::select`: in multi mode the cell joins the selection (and with
/// `as_cursor` takes the cursor), silently; else it becomes the selection, with events.
pub(crate) fn select_cell_as(
    registry: &mut Registry,
    t: Entity,
    c: &UiTree,
    e: Entity,
    col: usize,
    as_cursor: bool,
    cause: u32,
) {
    if c.select_mode == TREE_SELECT_MULTI {
        let mut cells = item_cells(registry, e);
        if col >= cells.len() || !cells[col].selectable {
            return;
        }
        cells[col].selected = true;
        write_cells(registry, e, &cells);
        if as_cursor {
            let s = state(registry, t);
            put(
                registry,
                t,
                UiTreeState {
                    cursor: Some(e),
                    cursor_column: col as i32,
                    ..s
                },
            );
        }
    } else {
        select_alone(registry, t, c, e, col, cause);
    }
}

/// Godot's `TreeItem::deselect`: single mode forgets the cursor on this cell, row mode clears
/// the row (and the cursor on it), multi mode moves the cursor here. Emits nothing.
pub(crate) fn deselect_as(registry: &mut Registry, t: Entity, c: &UiTree, e: Entity, col: usize) {
    let mut s = state(registry, t);
    if c.select_mode == TREE_SELECT_SINGLE && s.cursor == Some(e) && s.cursor_column == col as i32
        || c.select_mode == TREE_SELECT_ROW && s.cursor == Some(e)
    {
        s.cursor = None;
        s.cursor_column = -1;
    } else if c.select_mode == TREE_SELECT_MULTI {
        s.cursor = Some(e);
        s.cursor_column = col as i32;
    }
    put(registry, t, s);
    let mut cells = item_cells(registry, e);
    if c.select_mode == TREE_SELECT_ROW {
        for x in &mut cells {
            x.selected = false;
        }
    } else if col < cells.len() {
        cells[col].selected = false;
    }
    write_cells(registry, e, &cells);
}

/// Selects cell `col` of item `e` (Godot's `TreeItem::select`): in multi mode it joins the
/// selection and takes the cursor, silently; else it becomes the selection, with the events of
/// the mode (`cell_selected` and `item_selected`, or one `item_selected` for a row).
pub fn select_cell(registry: &mut Registry, e: Entity, col: i32) -> Result<(), String> {
    let (t, c) = tree_of(registry, e)?;
    let col = column_index(registry, e, col)?;
    select_cell_as(registry, t, &c, e, col, true, events::CAUSE_API);
    Ok(())
}

/// Deselects cell `col` of item `e` (Godot's `TreeItem::deselect`). Emits nothing.
pub fn deselect_cell(registry: &mut Registry, e: Entity, col: i32) -> Result<(), String> {
    let (t, c) = tree_of(registry, e)?;
    let col = column_index(registry, e, col)?;
    deselect_as(registry, t, &c, e, col);
    Ok(())
}

/// Makes cell `col` of item `e` the selection of its tree in every mode (Godot's
/// `set_selected`), with the mode's events; in multi mode the other cells are deselected with
/// `multi_selected`.
pub fn set_selected_cell(registry: &mut Registry, e: Entity, col: i32) -> Result<(), String> {
    let (t, c) = tree_of(registry, e)?;
    let col = column_index(registry, e, col)?;
    select_alone(registry, t, &c, e, col, events::CAUSE_API);
    Ok(())
}

/// Deselects every cell of tree `t` and forgets its cursor (Godot's `deselect_all`). Emits
/// nothing.
pub fn deselect_all_cells(registry: &mut Registry, t: Entity) -> Result<(), String> {
    let c = tree_config(registry, t)?;
    let mut at = tree_root(registry, t);
    while let Some(e) = at {
        if c.select_mode == TREE_SELECT_ROW {
            deselect_as(registry, t, &c, e, 0);
        } else {
            for i in 0..columns(registry, t) {
                deselect_as(registry, t, &c, e, i);
            }
        }
        at = next_in_tree(registry, e, false);
    }
    let s = state(registry, t);
    put(
        registry,
        t,
        UiTreeState {
            cursor: None,
            cursor_column: -1,
            ..s
        },
    );
    Ok(())
}

/// The cursor of tree `t`, its item and column (Godot's `get_selected` and
/// `get_selected_column`).
pub fn tree_cursor(registry: &Registry, t: Entity) -> Option<(Entity, i32)> {
    let s = state(registry, t);
    s.cursor
        .filter(|&e| registry.contains(e) && item_tree(registry, e) == Some(t))
        .map(|e| (e, s.cursor_column))
}

/// Whether cell `col` of item `e` is selected (Godot's `is_selected`).
pub fn is_cell_selected(registry: &Registry, e: Entity, col: i32) -> bool {
    item_cell(registry, e, col).is_ok_and(|c| c.selectable && c.selected)
}

/// The next item after `from` (from the root when `None`) in pre-order with a selected cell,
/// ignoring collapse and visibility (Godot's `get_next_selected`).
pub fn next_selected(registry: &Registry, t: Entity, from: Option<Entity>) -> Option<Entity> {
    let mut at = match from {
        Some(f) => next_in_tree(registry, f, false),
        None => tree_root(registry, t),
    };
    while let Some(e) = at {
        if item_cells(registry, e).iter().any(|c| c.selected) {
            return Some(e);
        }
        at = next_in_tree(registry, e, false);
    }
    None
}

/// Edits the cursor cell of tree `t` (Godot's `edit_selected`): a check cell toggles, a string
/// cell or a numeric range opens its inline editor, an option range its option menu, each
/// only when the cell is editable; a check toggle emits `item_edited`, the editors when they
/// commit. Returns whether the cell edits.
pub fn edit_selected(registry: &mut Registry, t: Entity) -> Result<bool, String> {
    edit(registry, t, events::CAUSE_API)
}

pub(crate) fn edit(registry: &mut Registry, t: Entity, cause: u32) -> Result<bool, String> {
    tree_config(registry, t)?;
    let (e, col) = tree_cursor(registry, t).ok_or("no item is selected")?;
    let cell = item_cell(registry, e, col)?;
    request_cursor_visible(registry, t);
    if !cell.editable {
        return Ok(false);
    }
    let c = col as usize;
    match cell.mode {
        CELL_MODE_CHECK => {
            set_item_checked(registry, e, col, !cell.checked)?;
            emit(
                registry,
                t,
                "item_edited",
                cause,
                Some(e),
                [col as i64, 0],
                [0.0; 2],
            );
        }
        CELL_MODE_RANGE if !item_text(registry, e, col)?.is_empty() => {
            super::tree_edit::open_menu(registry, t, e, c)
        }
        CELL_MODE_STRING | CELL_MODE_RANGE => super::tree_edit::open(registry, t, e, c, &cell),
        CELL_MODE_CUSTOM => {
            super::tree_edit::custom_popup(registry, t, e, c, false, cause);
            emit(
                registry,
                t,
                "item_edited",
                cause,
                Some(e),
                [col as i64, 0],
                [0.0; 2],
            );
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Asks tree `t` to scroll its cursor into view at the next layout.
pub(crate) fn request_cursor_visible(registry: &mut Registry, t: Entity) {
    let s = state(registry, t);
    put(
        registry,
        t,
        UiTreeState {
            ensure_visible: true,
            ..s
        },
    );
}

/// Scrolls tree `t` so its cursor cell shows, at the next layout (Godot's
/// `ensure_cursor_is_visible`).
pub fn ensure_cursor_visible(registry: &mut Registry, t: Entity) -> Result<(), String> {
    tree_config(registry, t)?;
    request_cursor_visible(registry, t);
    Ok(())
}

/// Scrolls the tree of item `e` vertically so the item shows, centred with `center`, at the
/// next layout (Godot's `scroll_to_item`).
pub fn scroll_to_item(registry: &mut Registry, e: Entity, center: bool) -> Result<(), String> {
    let (t, _) = tree_of(registry, e)?;
    let s = state(registry, t);
    put(
        registry,
        t,
        UiTreeState {
            scroll_to: Some(e),
            scroll_center: center,
            ..s
        },
    );
    Ok(())
}

// ---- API table ----

component! {
    /// Input of `luna.ui.tree.v1` `create_item`.
    #[derive(Default)]
    pub struct TreeCreateItem { pub node: Option<Entity>, pub parent: Option<Entity>, pub index: i32 }
}

component! {
    /// Output of `luna.ui.tree.v1` `create_item`.
    #[derive(Default)]
    pub struct TreeItemOut { pub item: Option<Entity> }
}

component! {
    /// Input of `luna.ui.tree.v1` `select`.
    #[derive(Default)]
    pub struct TreeSelect { pub node: Option<Entity>, pub item: Option<Entity>, pub column: i32, pub add: u32 }
}

component! {
    /// Input of `luna.ui.tree.v1` `set_collapsed`.
    #[derive(Default)]
    pub struct TreeCollapse { pub item: Option<Entity>, pub collapsed: u32, pub recursive: u32 }
}

component! {
    /// Input of `luna.ui.tree.v1` `propagate_check`.
    #[derive(Default)]
    pub struct TreeCheck { pub item: Option<Entity>, pub column: i32, pub report: u32 }
}

component! {
    /// Input of `luna.ui.tree.v1` `scroll_to_item`.
    #[derive(Default)]
    pub struct TreeScrollTo { pub item: Option<Entity>, pub center: u32 }
}

component! {
    /// Input of `luna.ui.tree.v1` `edit_selected`.
    #[derive(Default)]
    pub struct TreeNode { pub node: Option<Entity> }
}

component! {
    /// Output of `luna.ui.tree.v1` `edit_selected`: 1 when the cursor cell edits.
    #[derive(Default)]
    pub struct TreeEdited { pub edited: u32 }
}

component! {
    /// Input of `luna.ui.tree.v1` `drop_target`: a point of tree `node`'s rect space.
    #[derive(Default)]
    pub struct TreeDropAt { pub node: Option<Entity>, pub x: f32, pub y: f32 }
}

component! {
    /// Output of `luna.ui.tree.v1` `drop_target`: the item a drag would drop on and its section
    /// (`TREE_DROP_NONE` and no item where it would not).
    #[derive(Default)]
    pub struct TreeDropTarget { pub item: Option<Entity>, pub section: i32 }
}

component! {
    /// Output of the `luna.ui.tree.v1` entries that return nothing.
    #[derive(Default)]
    pub struct TreeDone {}
}

luna_app::api! {
    /// Typed calls into `luna.ui.tree.v1`: creating, selecting, folding, scrolling and editing
    /// tree items, and finding where a drag would drop, from any module.
    pub mod tree_api = "luna.ui.tree.v1", minor 1 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn create_item(TreeCreateItem) -> TreeItemOut;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn select(TreeSelect) -> TreeDone;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn set_collapsed(TreeCollapse) -> TreeDone;
        3 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn propagate_check(TreeCheck) -> TreeDone;
        4 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn scroll_to_item(TreeScrollTo) -> TreeDone;
        5 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn edit_selected(TreeNode) -> TreeEdited;
        6 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn drop_target(TreeDropAt) -> TreeDropTarget;
    }
}

/// Provides `luna.ui.tree.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide(tree_api::table(), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, OK, WRONG_PHASE};
    let live = |w: &Registry, e: Option<Entity>| e.filter(|&e| w.contains(e));
    let found = |r: Result<(), String>| r.map_or(NOT_FOUND, |_| OK);
    match call.entry {
        5 => {
            let Ok(i) = call.input::<TreeNode>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            let Some(t) = live(w, i.node) else {
                return NOT_FOUND;
            };
            match edit(w, t, events::CAUSE_API) {
                Ok(e) => call.output(&TreeEdited { edited: e as u32 }),
                Err(_) => NOT_FOUND,
            }
        }
        6 => {
            let Ok(i) = call.input::<TreeDropAt>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            let Some(t) = live(w, i.node).filter(|&t| tree_config(w, t).is_ok()) else {
                return NOT_FOUND;
            };
            let found = super::tree_view::tree_drop_target_at_position(w, t, [i.x, i.y]);
            call.output(&TreeDropTarget {
                item: found.map(|x| x.0),
                section: found.map_or(TREE_DROP_NONE, |x| x.1),
            })
        }
        0 => {
            let Ok(i) = call.input::<TreeCreateItem>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            let Some(t) = live(w, i.node) else {
                return NOT_FOUND;
            };
            if i.parent.is_some() && live(w, i.parent).is_none() {
                return NOT_FOUND;
            }
            match create_tree_item(w, t, i.parent, i.index) {
                Ok(item) => call.output(&TreeItemOut { item: Some(item) }),
                Err(_) => NOT_FOUND,
            }
        }
        n => {
            let done = match n {
                1 => {
                    let Ok(i) = call.input::<TreeSelect>() else {
                        return INVALID;
                    };
                    let Some(w) = call.registry.write() else {
                        return WRONG_PHASE;
                    };
                    match (live(w, i.node), i.item) {
                        (Some(t), None) => found(deselect_all_cells(w, t)),
                        (Some(t), Some(e)) if w.contains(e) && item_tree(w, e) == Some(t) => {
                            found(if i.add != 0 {
                                select_cell(w, e, i.column)
                            } else {
                                set_selected_cell(w, e, i.column)
                            })
                        }
                        _ => NOT_FOUND,
                    }
                }
                2 => {
                    let Ok(i) = call.input::<TreeCollapse>() else {
                        return INVALID;
                    };
                    let Some(w) = call.registry.write() else {
                        return WRONG_PHASE;
                    };
                    match live(w, i.item) {
                        Some(e) if i.recursive != 0 => {
                            found(set_item_collapsed_recursive(w, e, i.collapsed != 0))
                        }
                        Some(e) => found(set_item_collapsed(w, e, i.collapsed != 0)),
                        None => NOT_FOUND,
                    }
                }
                3 => {
                    let Ok(i) = call.input::<TreeCheck>() else {
                        return INVALID;
                    };
                    let Some(w) = call.registry.write() else {
                        return WRONG_PHASE;
                    };
                    match live(w, i.item) {
                        Some(e) => found(propagate_check(w, e, i.column, i.report != 0)),
                        None => NOT_FOUND,
                    }
                }
                _ => {
                    let Ok(i) = call.input::<TreeScrollTo>() else {
                        return INVALID;
                    };
                    let Some(w) = call.registry.write() else {
                        return WRONG_PHASE;
                    };
                    match live(w, i.item) {
                        Some(e) => found(scroll_to_item(w, e, i.center != 0)),
                        None => NOT_FOUND,
                    }
                }
            };
            if done != OK {
                return done;
            }
            call.output(&TreeDone {})
        }
    }
}
