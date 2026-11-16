//! Tab bars (`tab_bar`, Godot's TabBar) and their tabs (`tab`).
//!
//! A tab is a child node of kind `tab`: a label part of the bar (its title is the tab's
//! `luna-ui::text` blob) with `UiTab` for the rest. The bar's current tab is an index into its
//! tabs in child order, as Godot's. Adding, removing and moving tab nodes in the Registry is adding,
//! removing and moving tabs: before each layout `sync` compares a bar's tabs with the list it
//! last saw (blob `luna-ui::tabs`) and applies Godot's rules for the change, events included.
//! The functions here apply the change at once.
//!
//! Layout ports Godot's tab widths, clipping, offset and alignment; the bar places its tabs'
//! labels and, after layout, keeps the offset in range, shows the drawn tabs and paints its
//! `draw` blob (tab boxes, icons, buttons, offset arrows, drop mark).

use luna_ecs::{Entity, Registry, Symbol, component};
use luna_platform_module::{
    INPUT_CAUSE_AGENT, INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_PRESSED, INPUT_WHEEL,
    InputEvent,
};

use crate::draw::{DRAW_BLOB, DrawList};
use crate::input::DRAG_DATA;
use crate::layout::arrangers::split::texture_size;
use crate::style::{
    DATA_COLOR, DATA_CONSTANT, DATA_FONT, DATA_FONT_SIZE, DATA_ICON, DATA_STYLEBOX, SIDE_LEFT,
    SIDE_TOP, StyleBox, value,
};
use crate::text::UiLabel;
use crate::*;

use super::tab_container::{PAGE_DRAG, UiTabContainer};

/// `UiTabBar::alignment` values.
pub const ALIGNMENT_LEFT: u8 = 0;
pub const ALIGNMENT_CENTER: u8 = 1;
pub const ALIGNMENT_RIGHT: u8 = 2;

/// `UiTabBar::close_policy` values.
pub const CLOSE_BUTTON_SHOW_NEVER: u8 = 0;
pub const CLOSE_BUTTON_SHOW_ACTIVE_ONLY: u8 = 1;
pub const CLOSE_BUTTON_SHOW_ALWAYS: u8 = 2;

/// Part name of a tab bar's tabs.
pub const TAB_PART: &str = "tab";
/// Blob on a tab bar: its tabs (entity bits, `u64` little-endian) as `luna.ui` last applied them.
pub const TABS_BLOB: &str = "luna-ui::tabs";
/// Drag payload kind of a tab bar's tab (the payload is the tab's entity bits).
pub const TAB_DRAG: &str = "tab";

/// `UiTabBarState::queued` when no tab waits.
const QUEUED_NONE: i32 = -2;

component! {
    /// A tab bar: `current` is the index of the current tab among its tabs (-1 none), `offset`
    /// the first tab drawn while tabs are clipped. Tabs wider than `max_tab_width` (0 none) are
    /// cut. `alignment` (`ALIGNMENT_*`), `close_policy` (`CLOSE_BUTTON_*`). Tabs move between
    /// bars by dragging when both have `drag_to_rearrange` and share a `rearrange_group` other
    /// than -1.
    pub struct UiTabBar {
        pub current: i32,
        pub offset: i32,
        pub max_tab_width: i32,
        pub rearrange_group: i32,
        pub alignment: u8,
        pub close_policy: u8,
        pub clip_tabs: bool,
        pub close_with_middle_mouse: bool,
        pub deselect_enabled: bool,
        pub drag_to_rearrange: bool,
        pub scroll_to_selected: bool,
        pub scrolling_enabled: bool,
        pub select_with_rmb: bool,
        pub switch_on_drag_hover: bool,
    }
}

impl Default for UiTabBar {
    fn default() -> Self {
        UiTabBar {
            current: -1,
            offset: 0,
            max_tab_width: 0,
            rearrange_group: -1,
            alignment: ALIGNMENT_LEFT,
            close_policy: CLOSE_BUTTON_SHOW_NEVER,
            clip_tabs: true,
            close_with_middle_mouse: true,
            deselect_enabled: false,
            drag_to_rearrange: false,
            scroll_to_selected: true,
            scrolling_enabled: true,
            select_with_rmb: false,
            switch_on_drag_hover: true,
        }
    }
}

component! {
    /// A tab bar's state, written by `luna.ui`: the `previous` current tab, the tab under the
    /// pointer (`hover`) and the one whose right button (`rb_hover`) or close button (`cb_hover`)
    /// it is over (-1 none), the offset arrow it is over (`arrow`: 0 decrement, 1 increment, -1
    /// none), a current tab set before the bar had tabs (`queued`, -2 none), where a valid drop
    /// would land (`drop_x`, in the bar's rect space, while `drop_valid`), since when a drag
    /// hovers a tab that is not current (`hover_since`, `Time::elapsed`, -1 none), the width the
    /// offset was last kept in range for (`width`), whether the bar has been in a root's tree or
    /// had its tab count set (`initialized`), is in one (`entered`), and whether a press armed
    /// the right button (`rb_pressing`) or close button (`cb_pressing`).
    pub struct UiTabBarState {
        pub hover_since: f64,
        pub previous: i32,
        pub hover: i32,
        pub rb_hover: i32,
        pub cb_hover: i32,
        pub arrow: i32,
        pub queued: i32,
        pub drop_x: f32,
        pub width: f32,
        pub initialized: bool,
        pub entered: bool,
        pub rb_pressing: bool,
        pub cb_pressing: bool,
        pub drop_valid: bool,
    }
}

impl Default for UiTabBarState {
    fn default() -> Self {
        UiTabBarState {
            hover_since: -1.0,
            previous: -1,
            hover: -1,
            rb_hover: -1,
            cb_hover: -1,
            arrow: -1,
            queued: QUEUED_NONE,
            drop_x: 0.0,
            width: 0.0,
            initialized: false,
            entered: false,
            rb_pressing: false,
            cb_pressing: false,
            drop_valid: false,
        }
    }
}

component! {
    /// A tab of its parent tab bar (the tab's title is its `luna-ui::text` blob, its tooltip its
    /// `luna-ui::tooltip` blob): `icon` and the right button's `button_icon` are texture
    /// entities; `icon_max_width` (0 none) narrows the icon. `page` is the tab container page
    /// the tab stands for.
    #[derive(Default)]
    pub struct UiTab {
        pub icon: Option<Entity>,
        pub button_icon: Option<Entity>,
        pub page: Option<Entity>,
        pub icon_max_width: i32,
        pub disabled: bool,
        pub hidden: bool,
    }
}

component! {
    /// Input of `luna.ui.tabs.v1` `select` and `ensure_visible`.
    #[derive(Default)]
    pub struct TabSelect { pub node: Option<Entity>, pub tab: i32 }
}

component! {
    /// Input of `luna.ui.tabs.v1` `select_available`.
    #[derive(Default)]
    pub struct TabStep { pub node: Option<Entity>, pub forward: u32 }
}

component! {
    /// Input of `luna.ui.tabs.v1` `move_tab`.
    #[derive(Default)]
    pub struct TabMove { pub node: Option<Entity>, pub from: i32, pub to: i32 }
}

component! {
    /// Output of the `luna.ui.tabs.v1` entries.
    #[derive(Default)]
    pub struct TabsDone {}
}

luna_app::api! {
    /// Typed calls into `luna.ui.tabs.v1`: selecting, moving and scrolling tabs from any module.
    pub mod tabs_api = "luna.ui.tabs.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn select(TabSelect) -> TabsDone;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, FAILED)]
            fn select_available(TabStep) -> TabsDone;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn move_tab(TabMove) -> TabsDone;
        3 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn ensure_visible(TabSelect) -> TabsDone;
    }
}

/// Provides `luna.ui.tabs.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide(tabs_api::table(), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{FAILED, INVALID, NOT_FOUND, OK, WRONG_PHASE};
    let tabs = |w: &mut Registry, e: Option<Entity>| {
        e.filter(|&e| w.contains(e)).and_then(|e| bar_of(w, e))
    };
    let done = match call.entry {
        0 | 3 => {
            let Ok(i) = call.input::<TabSelect>() else {
                return INVALID;
            };
            let entry = call.entry;
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            let Some(bar) = tabs(w, i.node) else {
                return NOT_FOUND;
            };
            let e = i.node.unwrap();
            let r = if entry == 0 {
                set_current_tab(w, e, i.tab)
            } else {
                ensure_tab_visible(w, bar, i.tab)
            };
            if r.is_ok() { OK } else { INVALID }
        }
        1 => {
            let Ok(i) = call.input::<TabStep>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            if tabs(w, i.node).is_none() {
                return NOT_FOUND;
            }
            let e = i.node.unwrap();
            let moved = if i.forward != 0 {
                select_next_available(w, e)
            } else {
                select_previous_available(w, e)
            };
            if moved { OK } else { FAILED }
        }
        _ => {
            let Ok(i) = call.input::<TabMove>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            if tabs(w, i.node).is_none() {
                return NOT_FOUND;
            }
            match move_tab(w, i.node.unwrap(), i.from, i.to) {
                Ok(()) => OK,
                Err(_) => INVALID,
            }
        }
    };
    if done != OK {
        return done;
    }
    call.output(&TabsDone {})
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiTabBar>();
    registry.register::<UiTabBarState>();
    registry.register::<UiTab>();
    registry.register_blob(TABS_BLOB);
    super::tab_container::register(registry);
}

/// Defines the kinds `tab_bar` and `tab` when they are missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "tab_bar", "TabBar") {
        let focus = UiFocus {
            mode: FOCUS_ALL,
            ..UiFocus::default()
        };
        registry.insert(e, (UiTabBar::default(), UiTabBarState::default(), focus));
    }
    if let Some(e) = kinds::define(registry, "tab", "Label") {
        let mouse = UiMouse {
            filter: MOUSE_IGNORE,
            ..UiMouse::default()
        };
        let label = UiLabel {
            text_direction: text::TEXT_DIR_INHERITED,
            ..UiLabel::default()
        };
        registry.insert(e, (UiTab::default(), label, mouse));
    }
    super::tab_container::define_kinds(registry);
}

/// The theme items a tab bar or tab container reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    if registry.get::<UiTabBar>(e).is_some() {
        return Some(&[
            (DATA_STYLEBOX, "tab_unselected"),
            (DATA_STYLEBOX, "tab_hovered"),
            (DATA_STYLEBOX, "tab_selected"),
            (DATA_STYLEBOX, "tab_disabled"),
            (DATA_STYLEBOX, "tab_focus"),
            (DATA_STYLEBOX, "button_pressed"),
            (DATA_STYLEBOX, "button_highlight"),
            (DATA_ICON, "increment"),
            (DATA_ICON, "increment_highlight"),
            (DATA_ICON, "decrement"),
            (DATA_ICON, "decrement_highlight"),
            (DATA_ICON, "drop_mark"),
            (DATA_ICON, "close"),
            (DATA_COLOR, "font_selected_color"),
            (DATA_COLOR, "font_hovered_color"),
            (DATA_COLOR, "font_unselected_color"),
            (DATA_COLOR, "font_disabled_color"),
            (DATA_COLOR, "font_outline_color"),
            (DATA_COLOR, "drop_mark_color"),
            (DATA_COLOR, "icon_selected_color"),
            (DATA_COLOR, "icon_hovered_color"),
            (DATA_COLOR, "icon_unselected_color"),
            (DATA_COLOR, "icon_disabled_color"),
            (DATA_CONSTANT, "h_separation"),
            (DATA_CONSTANT, "tab_separation"),
            (DATA_CONSTANT, "icon_max_width"),
            (DATA_CONSTANT, "outline_size"),
            (DATA_CONSTANT, "hover_switch_wait_msec"),
            (DATA_FONT, "font"),
            (DATA_FONT_SIZE, "font_size"),
        ]);
    }
    super::tab_container::theme_items(registry, e)
}

// ---------------------------------------------------------------------------------------------
// The tab list and the bar's data.

pub(crate) fn get(registry: &Registry, bar: Entity) -> (UiTabBar, UiTabBarState) {
    (
        registry.get::<UiTabBar>(bar).copied().unwrap_or_default(),
        registry
            .get::<UiTabBarState>(bar)
            .copied()
            .unwrap_or_default(),
    )
}

pub(crate) fn put(registry: &mut Registry, bar: Entity, b: UiTabBar, s: UiTabBarState) {
    if registry.get::<UiTabBar>(bar) != Some(&b) {
        registry.insert(bar, (b,));
    }
    if registry.get::<UiTabBarState>(bar) != Some(&s) {
        registry.insert(bar, (s,));
    }
}

/// The tab bar `e` stands for: itself, or a tab container's bar.
pub fn bar_of(registry: &mut Registry, e: Entity) -> Option<Entity> {
    if registry.get::<UiTabBar>(e).is_some() {
        return Some(e);
    }
    registry.get::<UiTabContainer>(e)?;
    Some(super::tab_container::container_bar(registry, e))
}

/// The tabs of tab bar `bar` (or of a tab container's bar), in order.
pub fn tab_entities(registry: &mut Registry, e: Entity) -> Vec<Entity> {
    match bar_of(registry, e) {
        Some(bar) => tab_list(registry, bar),
        None => vec![],
    }
}

pub(crate) fn tab_list(registry: &Registry, bar: Entity) -> Vec<Entity> {
    let kids = tree::children(registry, bar);
    kids.into_iter()
        .filter(|&k| registry.get::<UiTab>(k).is_some())
        .collect()
}

pub(crate) fn tab_of(registry: &Registry, t: Entity) -> UiTab {
    registry.get::<UiTab>(t).copied().unwrap_or_default()
}

pub(crate) fn available(registry: &Registry, t: Entity) -> bool {
    let tab = tab_of(registry, t);
    !tab.disabled && !tab.hidden
}

pub(crate) fn recorded(registry: &Registry, bar: Entity) -> Vec<Entity> {
    let id = registry.blob_id(TABS_BLOB);
    let bytes = id.and_then(|id| registry.blob(bar, id)).unwrap_or_default();
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .filter_map(|c| Entity::from_bits(u64::from_le_bytes(*c)))
        .collect()
}

pub(crate) fn record(registry: &mut Registry, bar: Entity, list: &[Entity]) {
    let id = registry.register_blob(TABS_BLOB);
    let bytes: Vec<u8> = list
        .iter()
        .flat_map(|e| e.to_bits().to_le_bytes())
        .collect();
    if registry.blob(bar, id) != Some(&bytes[..]) {
        registry.set_blob(bar, id, bytes);
    }
}

/// Whether node `e` is in a root's tree (Godot's `is_inside_tree`).
pub(crate) fn in_tree(registry: &Registry, e: Entity) -> bool {
    let mut n = e;
    while let Some(p) = tree::parent(registry, n) {
        n = p;
    }
    registry.get::<UiRoot>(n).is_some()
}

fn is_rtl(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

fn width_of(registry: &Registry, e: Entity) -> f32 {
    registry.get::<UiRect>(e).map_or(0.0, |r| r.size[0])
}

fn can_deselect(registry: &Registry, b: &UiTabBar, list: &[Entity]) -> bool {
    b.deselect_enabled || list.iter().all(|&t| !available(registry, t))
}

/// Godot's `get_next_available` from the current tab: the next tab that is neither disabled nor
/// hidden, not wrapping past the end.
fn next_available(registry: &Registry, list: &[Entity], current: i32) -> i32 {
    let n = list.len() as i32;
    for i in 1..n - current {
        let t = (current + i) % n;
        if available(registry, list[t as usize]) {
            return t;
        }
    }
    -1
}

fn previous_available(registry: &Registry, list: &[Entity], current: i32) -> i32 {
    let n = list.len() as i32;
    for i in 1..current + 1 {
        let mut t = current - i;
        if t < 0 {
            t += n;
        }
        if available(registry, list[t as usize]) {
            return t;
        }
    }
    -1
}

// ---------------------------------------------------------------------------------------------
// Events.

/// Kinds a tab container sends again from itself when its bar sends them.
const FORWARDED: [&str; 6] = [
    "tab_selected",
    "tab_changed",
    "tab_clicked",
    "tab_hovered",
    "tab_button_pressed",
    "active_tab_rearranged",
];

/// Emits `kind` from tab bar `bar` with `i0` the tab index and `item` the tab; a tab container
/// holding the bar sends the forwarded kinds again with `item` the page.
pub(crate) fn emit_tab(registry: &mut Registry, bar: Entity, kind: &str, idx: i32, cause: u32) {
    let list = tab_list(registry, bar);
    let tab = (idx >= 0)
        .then(|| list.get(idx as usize).copied())
        .flatten();
    let mut ev = events::event(registry, kind, cause, bar);
    ev.i[0] = idx as i64;
    ev.item = tab;
    events::emit(registry, ev, &[]);
    if let Some(c) = super::tab_container::container_of(registry, bar)
        && FORWARDED.contains(&kind)
    {
        let mut ev = events::event(registry, kind, cause, c);
        ev.i[0] = idx as i64;
        ev.item = tab.and_then(|t| tab_of(registry, t).page);
        events::emit(registry, ev, &[]);
    }
}

// ---------------------------------------------------------------------------------------------
// Godot's rules for the current tab.

/// Makes tab `i` current (Godot's `set_current_tab` once checked): `tab_selected`, then
/// `tab_changed` when the tab changed.
pub(crate) fn select(registry: &mut Registry, bar: Entity, i: i32, cause: u32) {
    let (mut b, mut s) = get(registry, bar);
    s.previous = b.current;
    b.current = i;
    put(registry, bar, b, s);
    emit_tab(registry, bar, "tab_selected", i, cause);
    if i == s.previous {
        return;
    }
    if b.scroll_to_selected {
        let _ = ensure_tab_visible(registry, bar, i);
    }
    super::tab_container::current_changed(registry, bar);
    emit_tab(registry, bar, "tab_changed", i, cause);
}

/// Godot's `TabBar::set_current_tab` on bar `bar`.
pub(crate) fn set_current(
    registry: &mut Registry,
    bar: Entity,
    i: i32,
    cause: u32,
) -> Result<(), String> {
    let list = tab_list(registry, bar);
    let (b, mut s) = get(registry, bar);
    if i == -1 {
        if !can_deselect(registry, &b, &list) {
            return Err("cannot deselect tabs: deselection is not enabled".into());
        }
    } else {
        if !s.initialized && i >= list.len() as i32 {
            s.queued = i;
            put(registry, bar, b, s);
            return Ok(());
        }
        if i < 0 || i >= list.len() as i32 {
            return Err(format!("tab {i} is out of range ({} tabs)", list.len()));
        }
    }
    select(registry, bar, i, cause);
    Ok(())
}

/// Makes tab `i` of tab bar or tab container `e` current (-1: none, when deselection is enabled
/// or no tab can be selected): `tab_selected`, then `tab_changed` when the tab changed. A tab
/// container out of a root's tree keeps it until it enters one; a bar that never had tabs keeps
/// an index past its tabs until its tab count is first set.
pub fn set_current_tab(registry: &mut Registry, e: Entity, i: i32) -> Result<(), String> {
    if registry.get::<UiTabContainer>(e).is_some() {
        return super::tab_container::set_current(registry, e, i);
    }
    let bar = bar_checked(registry, e)?;
    sync_bar(registry, bar);
    set_current(registry, bar, i, events::CAUSE_API)
}

fn bar_checked(registry: &mut Registry, e: Entity) -> Result<Entity, String> {
    bar_of(registry, e)
        .ok_or_else(|| format!("entity {} is no tab bar or tab container", e.to_bits()))
}

/// The current tab of tab bar or tab container `e` (-1 none).
pub fn current_tab(registry: &mut Registry, e: Entity) -> i32 {
    bar_of(registry, e).map_or(-1, |bar| get(registry, bar).0.current)
}

/// The tab that was current before the current one (-1 none).
pub fn previous_tab(registry: &mut Registry, e: Entity) -> i32 {
    bar_of(registry, e).map_or(-1, |bar| get(registry, bar).1.previous)
}

/// The tab under the pointer (-1 none).
pub fn hovered_tab(registry: &mut Registry, e: Entity) -> i32 {
    bar_of(registry, e).map_or(-1, |bar| get(registry, bar).1.hover)
}

/// Selects the next tab that is neither disabled nor hidden, without wrapping (Godot's
/// `select_next_available`); false when there is none.
pub fn select_next_available(registry: &mut Registry, e: Entity) -> bool {
    step(registry, e, true, events::CAUSE_API)
}

/// Selects the previous tab that is neither disabled nor hidden; false when there is none.
pub fn select_previous_available(registry: &mut Registry, e: Entity) -> bool {
    step(registry, e, false, events::CAUSE_API)
}

fn step(registry: &mut Registry, e: Entity, forward: bool, cause: u32) -> bool {
    let Some(bar) = bar_of(registry, e) else {
        return false;
    };
    sync_bar(registry, bar);
    let list = tab_list(registry, bar);
    let current = get(registry, bar).0.current;
    let t = if forward {
        next_available(registry, &list, current)
    } else {
        previous_available(registry, &list, current)
    };
    if t != -1 {
        let _ = set_current(registry, bar, t, cause);
    }
    t != -1
}

/// Sets whether the tabs of `e` may all be deselected; disabling it with no current tab selects
/// the first available one (with events).
pub fn set_deselect_enabled(
    registry: &mut Registry,
    e: Entity,
    enabled: bool,
) -> Result<(), String> {
    let bar = bar_checked(registry, e)?;
    sync_bar(registry, bar);
    let (mut b, s) = get(registry, bar);
    if b.deselect_enabled == enabled {
        return Ok(());
    }
    b.deselect_enabled = enabled;
    put(registry, bar, b, s);
    if !enabled && b.current == -1 && !tab_list(registry, bar).is_empty() {
        step(registry, bar, true, events::CAUSE_API);
    }
    Ok(())
}

/// Godot's `remove_tab` bookkeeping after tab `p` left `list` (already without it).
pub(crate) fn removed(registry: &mut Registry, bar: Entity, list: &[Entity], p: i32, cause: u32) {
    let (mut b, mut s) = get(registry, bar);
    let changing = b.current == p;
    if b.current >= p && b.current > 0 {
        b.current -= 1;
    }
    if s.previous >= p && s.previous > 0 {
        s.previous -= 1;
    }
    if list.is_empty() {
        b.offset = 0;
        b.current = -1;
        s.previous = -1;
    } else {
        if b.current != -1 {
            let n = list.len() as i32;
            if let Some(i) = (b.current..n).find(|&i| available(registry, list[i as usize])) {
                b.current = i;
            }
            if !available(registry, list[b.current as usize])
                && let Some(i) = (0..b.current)
                    .rev()
                    .find(|&i| available(registry, list[i as usize]))
            {
                b.current = i;
            }
            if !available(registry, list[b.current as usize]) {
                b.current = -1;
            }
        }
        b.offset = b.offset.min(list.len() as i32 - 1);
    }
    put(registry, bar, b, s);
    if changing && in_tree(registry, bar) {
        super::tab_container::current_changed(registry, bar);
        emit_tab(registry, bar, "tab_changed", b.current, cause);
    }
}

/// Godot's `add_tab` bookkeeping after a tab joined the end of `list`.
pub(crate) fn added(registry: &mut Registry, bar: Entity, list: &[Entity]) {
    let (mut b, mut s) = get(registry, bar);
    if !b.deselect_enabled && list.len() == 1 {
        if in_tree(registry, bar) {
            let _ = set_current(registry, bar, 0, events::CAUSE_API);
        } else {
            b.current = 0;
            s.previous = -1;
            put(registry, bar, b, s);
        }
    }
}

/// Godot's `move_tab` bookkeeping: the current and previous tabs follow their tabs.
pub(crate) fn moved(registry: &mut Registry, bar: Entity, from: i32, to: i32) {
    let (mut b, mut s) = get(registry, bar);
    let follow = |i: &mut i32| {
        if *i == from {
            *i = to;
        } else if *i > from && *i <= to {
            *i -= 1;
        } else if *i < from && *i >= to {
            *i += 1;
        }
    };
    follow(&mut b.current);
    follow(&mut s.previous);
    put(registry, bar, b, s);
}

/// After a structural change: Godot's offset correction and scrolling to the current tab.
pub(crate) fn settle_offset(registry: &mut Registry, bar: Entity) {
    let _ = ensure_no_over_offset(registry, bar);
    let b = get(registry, bar).0;
    if b.scroll_to_selected {
        let _ = ensure_tab_visible(registry, bar, b.current);
    }
}

/// Applies the differences between `bar`'s tabs and `was` (the list last applied) with Godot's
/// rules: removals as `remove_tab`, additions as `add_tab`, then moves as `move_tab`.
fn apply_diff(registry: &mut Registry, bar: Entity, was: Vec<Entity>, now: &[Entity], cause: u32) {
    let mut list = was;
    let mut i = 0;
    while i < list.len() {
        if now.contains(&list[i]) {
            i += 1;
        } else {
            list.remove(i);
            removed(registry, bar, &list, i as i32, cause);
        }
    }
    for &t in now {
        if !list.contains(&t) {
            list.push(t);
            added(registry, bar, &list);
        }
    }
    for (to, &t) in now.iter().enumerate() {
        let from = list.iter().position(|&x| x == t).unwrap();
        if from != to {
            let e = list.remove(from);
            list.insert(to, e);
            moved(registry, bar, from as i32, to as i32);
        }
    }
    record(registry, bar, now);
    settle_offset(registry, bar);
}

/// Makes tab node `t` a part of bar `bar`.
pub(crate) fn adopt(registry: &mut Registry, bar: Entity, t: Entity) {
    let part = registry.intern(TAB_PART).0;
    let want = UiPart {
        owner: Some(bar),
        part,
    };
    if registry.get::<UiPart>(t) != Some(&want) {
        registry.insert(t, (want,));
    }
    if let Some(n) = registry.get_mut::<UiNode>(t)
        && n.flags & NODE_PART == 0
    {
        n.flags |= NODE_PART;
    }
}

/// Applies what changed in tab bar `bar` since it was last synced: entering or leaving a root's
/// tree, and tabs added, removed or moved in the Registry.
pub(crate) fn sync_bar(registry: &mut Registry, bar: Entity) {
    if registry.get::<UiTabBar>(bar).is_none() || registry.get::<UiNode>(bar).is_none() {
        return;
    }
    let inside = in_tree(registry, bar);
    let (b, mut s) = get(registry, bar);
    if inside != s.entered {
        s.entered = inside;
        s.initialized |= inside;
        put(registry, bar, b, s);
        if inside && b.scroll_to_selected {
            let _ = ensure_tab_visible(registry, bar, b.current);
        }
    }
    let now = tab_list(registry, bar);
    for &t in &now {
        adopt(registry, bar, t);
    }
    let was = recorded(registry, bar);
    if now != was {
        apply_diff(registry, bar, was, &now, events::CAUSE_API);
    }
    let (mut b, s) = get(registry, bar);
    let n = now.len() as i32;
    // Raw writes: the current tab stays a tab; an unclipped bar has no offset.
    let fixed = UiTabBar {
        current: b.current.clamp(-1, n - 1),
        offset: if b.clip_tabs {
            b.offset.clamp(0, (n - 1).max(0))
        } else {
            0
        },
        ..b
    };
    if fixed != b {
        b = fixed;
        put(registry, bar, b, s);
    }
}

/// Adds a tab titled `title` at the end of tab bar `bar` (Godot's `add_tab`): the first tab
/// becomes current (with events while the bar is in a root's tree) unless deselection is
/// enabled. Returns the tab.
pub fn add_tab(
    registry: &mut Registry,
    bar: Entity,
    title: impl Into<luna_i18n::Text>,
) -> Result<Entity, String> {
    if registry.get::<UiTabBar>(bar).is_none() {
        return Err(format!("entity {} is no tab bar", bar.to_bits()));
    }
    sync_bar(registry, bar);
    let t = spawn(registry, "tab", Some(bar))?;
    text::set_text(registry, t, title);
    sync_bar(registry, bar);
    Ok(t)
}

/// Removes tab `i` of tab bar `bar` (Godot's `remove_tab`): `tab_changed` when it was current.
pub fn remove_tab(registry: &mut Registry, bar: Entity, i: i32) -> Result<(), String> {
    sync_bar(registry, bar);
    let list = tab_list(registry, bar);
    let t = *list
        .get(usize::try_from(i).map_err(|_| format!("tab {i} is out of range"))?)
        .ok_or_else(|| format!("tab {i} is out of range ({} tabs)", list.len()))?;
    registry.despawn(t);
    sync_bar(registry, bar);
    Ok(())
}

/// Removes every tab of tab bar `bar` at once, silently (Godot's `clear_tabs`).
pub fn clear_tabs(registry: &mut Registry, bar: Entity) -> Result<(), String> {
    sync_bar(registry, bar);
    let list = tab_list(registry, bar);
    if list.is_empty() {
        return Ok(());
    }
    for t in list {
        registry.despawn(t);
    }
    let (mut b, mut s) = get(registry, bar);
    b.offset = 0;
    b.current = -1;
    s.previous = -1;
    put(registry, bar, b, s);
    record(registry, bar, &[]);
    Ok(())
}

/// Sets the number of tabs of tab bar `bar` (Godot's `set_tab_count`): new tabs are untitled,
/// extra tabs go from the end; silent, except that the first count applies a current tab set
/// before (with events).
pub fn set_tab_count(registry: &mut Registry, bar: Entity, count: i32) -> Result<(), String> {
    if registry.get::<UiTabBar>(bar).is_none() {
        return Err(format!("entity {} is no tab bar", bar.to_bits()));
    }
    sync_bar(registry, bar);
    let mut list = tab_list(registry, bar);
    if count < 0 {
        return Err(format!("a tab count cannot be negative ({count})"));
    }
    if count as usize == list.len() {
        return Ok(());
    }
    while list.len() > count as usize {
        registry.despawn(list.pop().unwrap());
    }
    while list.len() < count as usize {
        let t = spawn(registry, "tab", Some(bar))?;
        adopt(registry, bar, t);
        list.push(t);
    }
    record(registry, bar, &list);
    let (mut b, mut s) = get(registry, bar);
    if count == 0 {
        b.offset = 0;
        b.current = -1;
        s.previous = -1;
    } else {
        b.offset = b.offset.min(count - 1);
        b.current = b.current.min(count - 1);
        if b.current == -1 && !can_deselect(registry, &b, &list) {
            b.current = 0;
        }
    }
    put(registry, bar, b, s);
    if count > 0 {
        settle_offset(registry, bar);
    }
    let (b, mut s) = get(registry, bar);
    if !s.initialized {
        s.initialized = true;
        put(registry, bar, b, s);
        if s.queued != QUEUED_NONE && s.queued != b.current {
            // A queued index past the tabs is dropped, as if set after.
            let _ = set_current(registry, bar, s.queued, events::CAUSE_API);
        }
    }
    Ok(())
}

/// Moves tab `from` of tab bar `bar` to index `to` (Godot's `move_tab`); the current tab
/// follows its tab, nothing is emitted. On a tab container this moves the page.
pub fn move_tab(registry: &mut Registry, e: Entity, from: i32, to: i32) -> Result<(), String> {
    if registry.get::<UiTabContainer>(e).is_some() {
        return super::tab_container::move_page(registry, e, from, to);
    }
    let bar = bar_checked(registry, e)?;
    sync_bar(registry, bar);
    if from == to {
        return Ok(());
    }
    let list = tab_list(registry, bar);
    let n = list.len() as i32;
    if !(0..n).contains(&from) || !(0..n).contains(&to) {
        return Err(format!("tab {from} or {to} is out of range ({n} tabs)"));
    }
    place_at(registry, bar, list[from as usize], to)?;
    sync_bar(registry, bar);
    Ok(())
}

/// Moves child `e` of `parent` so that it ends at index `to` among the children listed by
/// `list_of`.
pub(crate) fn place_at(
    registry: &mut Registry,
    parent: Entity,
    e: Entity,
    to: i32,
) -> Result<(), String> {
    let rest: Vec<Entity> = tab_list(registry, parent)
        .into_iter()
        .filter(|&x| x != e)
        .collect();
    let before = rest.get(to as usize).copied();
    registry
        .attach(e, parent, before)
        .map_err(|err| err.to_string())
}

/// Sets the title of tab `i` of tab bar or tab container `e`.
pub fn set_tab_title(
    registry: &mut Registry,
    e: Entity,
    i: i32,
    title: &str,
) -> Result<(), String> {
    let t = tab_at(registry, e, i)?;
    text::set_text(registry, t, title);
    Ok(())
}

/// The title tab `i` of tab bar or tab container `e` shows (empty when out of range).
pub fn tab_title(registry: &mut Registry, e: Entity, i: i32) -> String {
    match tab_at(registry, e, i) {
        Ok(t) => text::shown(registry, t),
        Err(_) => String::new(),
    }
}

/// Tab `i` of tab bar or tab container `e`.
pub fn tab_at(registry: &mut Registry, e: Entity, i: i32) -> Result<Entity, String> {
    let list = tab_entities(registry, e);
    usize::try_from(i)
        .ok()
        .and_then(|i| list.get(i).copied())
        .ok_or_else(|| format!("tab {i} is out of range ({} tabs)", list.len()))
}

// ---------------------------------------------------------------------------------------------
// Layout.

/// A style box and its metrics.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Sb {
    pub e: Option<Entity>,
    pub min: [f32; 2],
    /// Margins: left, top, right, bottom.
    pub m: [f32; 4],
}

impl Sb {
    fn of(registry: &Registry, e: Entity, name: &str) -> Sb {
        let b = value(registry, e, DATA_STYLEBOX, name).entity();
        let sb = b.and_then(|b| StyleBox::get(registry, b));
        Sb {
            e: b,
            min: sb.map_or([0.0; 2], |s| s.min_size()),
            m: std::array::from_fn(|i| sb.map_or(0.0, |s| s.margin(i))),
        }
    }
}

/// What a tab bar's layout reads of one tab.
#[derive(Clone, Debug, PartialEq)]
pub struct TabMetrics {
    pub e: Entity,
    pub tab: UiTab,
    /// The title's width (ceiled) and height.
    pub text: [f32; 2],
    pub has_text: bool,
    /// The icon's size, narrowed to its maximum width.
    pub icon: Option<[f32; 2]>,
    pub button: Option<[f32; 2]>,
}

/// What a tab bar's layout and drawing read: its tabs, state and theme.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub tabs: Vec<TabMetrics>,
    pub bar: UiTabBar,
    pub hover: i32,
    /// unselected, hovered, selected, disabled
    styles: [Sb; 4],
    button: Sb,
    close: [f32; 2],
    inc: [i32; 2],
    dec: [i32; 2],
    pub h_sep: i32,
    pub tab_sep: i32,
    /// The bar's combined maximum width (negative: none).
    pub max: f32,
}

/// Where each tab of a bar `width` wide is laid out (Godot's `_update_cache`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabCache {
    pub ofs: Vec<i32>,
    pub size: Vec<i32>,
    pub size_text: Vec<i32>,
    pub truncated: Vec<bool>,
    pub max_drawn: i32,
    pub missing_right: bool,
    pub buttons_visible: bool,
}

/// Where a tab's parts lie, in the bar's rect space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TabParts {
    pub rect: [f32; 4],
    pub style: Sb,
    pub icon: Option<[f32; 4]>,
    pub text: [f32; 4],
    pub rb: Option<[f32; 4]>,
    pub cb: Option<[f32; 4]>,
}

const UNSELECTED: usize = 0;
const HOVERED: usize = 1;
const SELECTED: usize = 2;
const DISABLED: usize = 3;

impl Bar {
    pub fn of(registry: &Registry, bar: Entity) -> Bar {
        let (b, s) = get(registry, bar);
        let icon_max = value(registry, bar, DATA_CONSTANT, "icon_max_width")
            .int()
            .max(0);
        let tabs = tab_list(registry, bar)
            .into_iter()
            .map(|t| {
                let tab = tab_of(registry, t);
                let lines = widgets::label::Lines::new(registry, t, 1.0e9);
                let text = lines.map_or([0.0; 2], |l| [l.min[0].ceil(), l.min[1].max(l.font_h)]);
                let has_text = !text::shown(registry, t).is_empty();
                let icon = tab.icon.map(|i| {
                    let [w, h] = texture_size(registry, Some(i)).map(|v| v as f32);
                    let mut max = icon_max;
                    if tab.icon_max_width > 0 && (max == 0 || tab.icon_max_width < max) {
                        max = tab.icon_max_width;
                    }
                    if max > 0 && w > max as f32 {
                        [max as f32, h * max as f32 / w]
                    } else {
                        [w, h]
                    }
                });
                let button = tab
                    .button_icon
                    .map(|i| texture_size(registry, Some(i)).map(|v| v as f32));
                TabMetrics {
                    e: t,
                    tab,
                    text,
                    has_text,
                    icon,
                    button,
                }
            })
            .collect();
        let icon = |name| texture_size(registry, value(registry, bar, DATA_ICON, name).entity());
        Bar {
            tabs,
            bar: b,
            hover: s.hover,
            styles: [
                Sb::of(registry, bar, "tab_unselected"),
                Sb::of(registry, bar, "tab_hovered"),
                Sb::of(registry, bar, "tab_selected"),
                Sb::of(registry, bar, "tab_disabled"),
            ],
            button: Sb::of(registry, bar, "button_highlight"),
            close: icon("close").map(|v| v as f32),
            inc: icon("increment"),
            dec: icon("decrement"),
            h_sep: value(registry, bar, DATA_CONSTANT, "h_separation").int(),
            tab_sep: value(registry, bar, DATA_CONSTANT, "tab_separation").int(),
            max: registry.get::<UiMeasure>(bar).map_or(-1.0, |m| m.max[0]),
        }
    }

    fn close_visible(&self, i: usize) -> bool {
        let p = self.bar.close_policy;
        p == CLOSE_BUTTON_SHOW_ALWAYS
            || (p == CLOSE_BUTTON_SHOW_ACTIVE_ONLY && i as i32 == self.bar.current)
    }

    /// The style a tab is drawn with now.
    fn draw_style(&self, i: usize) -> Sb {
        let t = &self.tabs[i].tab;
        if i as i32 == self.bar.current {
            self.styles[if t.disabled { DISABLED } else { SELECTED }]
        } else if t.disabled {
            self.styles[DISABLED]
        } else if i as i32 == self.hover {
            self.styles[HOVERED]
        } else {
            self.styles[UNSELECTED]
        }
    }

    /// Godot's `get_tab_width` with the title `size_text` wide.
    fn tab_width(&self, i: usize, size_text: i32) -> i32 {
        let t = &self.tabs[i];
        let st = if t.tab.disabled {
            self.styles[DISABLED]
        } else if i as i32 == self.bar.current {
            self.styles[SELECTED]
        } else if self.styles[HOVERED].min[0] > self.styles[UNSELECTED].min[0] {
            // The wider of the two, so hovering never changes a width.
            self.styles[HOVERED]
        } else {
            self.styles[UNSELECTED]
        };
        let sep = self.h_sep as f32;
        let mut x = st.min[0] as i32;
        if let Some([w, _]) = t.icon {
            x = (x as f32 + w + sep) as i32;
        }
        if t.has_text {
            x += size_text + self.h_sep;
        }
        let close = self.close_visible(i);
        if let Some([w, _]) = t.button {
            x = if close {
                (x as f32 + self.button.min[0] + w) as i32
            } else {
                (x as f32 + self.button.m[SIDE_LEFT] + w + sep) as i32
            };
        }
        if close {
            x = (x as f32 + self.button.m[SIDE_LEFT] + self.close[0] + sep) as i32;
        }
        if x as f32 > st.min[0] {
            x -= self.h_sep;
        }
        x
    }

    fn arrows(&self) -> i32 {
        self.inc[0] + self.dec[0]
    }

    /// Godot's `get_minimum_size`.
    pub fn min_size(&self) -> [f32; 2] {
        let n = self.tabs.len();
        if n == 0 {
            return [0.0; 2];
        }
        let buttons = if n > 1 { self.arrows() } else { 0 };
        let y_margin = self.styles.iter().fold(0.0f32, |m, s| m.max(s.min[1])) as i32 as f32;
        let sep = self.h_sep as f32;
        let mut ms = [0.0f32; 2];
        let mut widest = 0i32;
        for (i, t) in self.tabs.iter().enumerate() {
            if t.tab.hidden {
                continue;
            }
            let ofs = ms[0];
            let st = self.draw_style(i);
            ms[0] += st.min[0];
            if let Some([w, h]) = t.icon {
                ms[1] = ms[1].max(h + y_margin);
                ms[0] += w + sep;
            }
            if t.has_text {
                ms[0] += t.text[0] + sep;
            }
            ms[1] = ms[1].max(t.text[1] + y_margin);
            let close = self.close_visible(i);
            if let Some([w, h]) = t.button {
                ms[0] += if close {
                    self.button.min[0] + w
                } else {
                    self.button.m[SIDE_LEFT] + w + sep
                };
                ms[1] = ms[1].max(h + y_margin);
            }
            if close {
                ms[0] += self.button.m[SIDE_LEFT] + self.close[0] + sep;
                ms[1] = ms[1].max(self.close[1] + y_margin);
            }
            if ms[0] - ofs > st.min[0] {
                ms[0] -= sep;
            }
            if i < n - 1 {
                ms[0] += self.tab_sep as f32;
            }
            if ms[0] - ofs > widest as f32 {
                widest = (ms[0] - ofs) as i32;
            }
        }
        if self.bar.clip_tabs {
            ms[0] = (widest + buttons) as f32;
        }
        if self.max >= 0.0 {
            ms[0] = ms[0].min((self.max as i32) as f32);
        }
        ms
    }

    /// Godot's `get_desired_size`: with clipped tabs and a maximum width, the width the tabs
    /// from the offset fit in.
    pub fn desired(&self, cache: &TabCache) -> [f32; 2] {
        if !self.bar.clip_tabs || self.tabs.is_empty() || self.max < 0.0 {
            return [0.0; 2];
        }
        let buttons = if self.tabs.len() > 1 {
            self.arrows()
        } else {
            0
        };
        let limit = self.max as i32;
        let fit = |limit: i32| {
            let (mut w, mut over) = (0, false);
            for i in self.bar.offset.max(0) as usize..self.tabs.len() {
                if self.tabs[i].tab.hidden {
                    continue;
                }
                let mut next = w + cache.size[i];
                if i as i32 > self.bar.offset {
                    next += self.tab_sep;
                }
                if next > limit {
                    over = true;
                    break;
                }
                w = next;
            }
            (w, over)
        };
        let (mut w, over) = fit(limit);
        let scrolled = self.bar.offset > 0 || over;
        if scrolled {
            w = fit(limit - buttons).0 + buttons;
        }
        [w.min(limit) as f32, 0.0]
    }

    /// Godot's `_update_cache` for a bar `width` wide.
    pub fn cache(&self, width: f32) -> TabCache {
        let n = self.tabs.len();
        if n == 0 {
            return TabCache::default();
        }
        let arrows = self.arrows();
        let cmw = if self.max >= 0.0 {
            self.max as i32 - arrows
        } else {
            i32::MAX
        };
        let eff = if self.bar.max_tab_width > 0 {
            self.bar.max_tab_width.min(cmw)
        } else {
            cmw
        };
        let limit = if self.max > 0.0 {
            self.max.min(width)
        } else {
            width
        } as i32;
        let lmb = limit - arrows;
        let offset = self.bar.offset.max(0);
        let mut c = TabCache {
            ofs: vec![0; n],
            size: vec![0; n],
            size_text: vec![0; n],
            truncated: vec![false; n],
            max_drawn: n as i32 - 1,
            ..TabCache::default()
        };
        let mut w = 0;
        for i in 0..n {
            c.size_text[i] = self.tabs[i].text[0] as i32;
            c.size[i] = self.tab_width(i, c.size_text[i]);
            c.truncated[i] = eff > 0 && eff < i32::MAX && c.size[i] > eff;
            if c.truncated[i] {
                let textless = c.size[i] - c.size_text[i];
                let mw = textless.max(eff);
                c.size_text[i] = (mw - textless).max(1);
                c.size[i] = textless + c.size_text[i];
            }
            if (i as i32) < offset || i as i32 > c.max_drawn {
                c.ofs[i] = 0;
                continue;
            }
            c.ofs[i] = w;
            if self.tabs[i].tab.hidden {
                continue;
            }
            w += c.size[i];
            if self.bar.clip_tabs && i as i32 > offset && (w > limit || (offset > 0 && w > lmb)) {
                c.ofs[i] = 0;
                w -= c.size[i];
                w -= self.tab_sep;
                c.max_drawn = i as i32 - 1;
                while w > lmb && c.max_drawn > offset {
                    let m = c.max_drawn as usize;
                    c.ofs[m] = 0;
                    if !self.tabs[m].tab.hidden {
                        w -= c.size[m];
                        w -= self.tab_sep;
                    }
                    c.max_drawn -= 1;
                }
            } else if i < n - 1 {
                w += self.tab_sep;
            }
        }
        c.missing_right = c.max_drawn < n as i32 - 1;
        c.buttons_visible = offset > 0 || c.missing_right;
        let room = if c.buttons_visible { lmb } else { limit };
        let start = match self.bar.alignment {
            ALIGNMENT_CENTER => Some((room - w) / 2),
            ALIGNMENT_RIGHT => Some(room - w),
            _ => None,
        };
        if let Some(mut w) = start {
            for i in offset..=c.max_drawn {
                let i = i as usize;
                if !self.tabs[i].tab.hidden {
                    c.ofs[i] = w;
                    w += c.size[i] + self.tab_sep;
                }
            }
        }
        c
    }

    /// Whether tab `i` is drawn.
    pub fn drawn(&self, c: &TabCache, i: usize) -> bool {
        i < self.tabs.len()
            && !self.tabs[i].tab.hidden
            && i as i32 >= self.bar.offset
            && i as i32 <= c.max_drawn
    }

    /// Godot's `get_tab_rect` in a bar of `size`.
    pub fn tab_rect(&self, c: &TabCache, i: usize, size: [f32; 2], rtl: bool) -> [f32; 4] {
        let (x, w) = (c.ofs[i] as f32, c.size[i] as f32);
        let x = if rtl { size[0] - x - w } else { x };
        [x, 0.0, w, size[1]]
    }

    /// Where tab `i`'s box, icon, title and buttons lie (Godot's `_draw_tab`).
    pub(crate) fn parts(&self, c: &TabCache, i: usize, size: [f32; 2], rtl: bool) -> TabParts {
        let rect = self.tab_rect(c, i, size, rtl);
        let st = self.draw_style(i);
        let t = &self.tabs[i];
        let ms = [st.min[0] as i32 as f32, st.min[1] as i32 as f32];
        let sep = self.h_sep as f32;
        let inner = size[1] - ms[1];
        let mut x = if rtl {
            rect[0] + rect[2] - st.m[SIDE_LEFT]
        } else {
            rect[0] + st.m[SIDE_LEFT]
        };
        let mut out = TabParts {
            rect,
            style: st,
            ..TabParts::default()
        };
        if let Some([w, h]) = t.icon {
            let at = [
                (if rtl { x - w } else { x }) as i32 as f32,
                (st.m[SIDE_TOP] + (inner - h) / 2.0) as i32 as f32,
            ];
            out.icon = Some([at[0], at[1], w, h]);
            x = if rtl { x - w - sep } else { x + w + sep };
        }
        let tw = c.size_text[i] as f32;
        out.text = [
            (if rtl { x - tw } else { x }) as i32 as f32,
            (st.m[SIDE_TOP] + (inner - t.text[1]) / 2.0) as i32 as f32,
            tw,
            t.text[1],
        ];
        if t.has_text {
            x = if rtl { x - tw - sep } else { x + tw + sep };
        }
        let button_at = |x: f32, size: [f32; 2]| {
            let s = [self.button.min[0] + size[0], self.button.min[1] + size[1]];
            [
                if rtl { x - s[0] } else { x },
                st.m[SIDE_TOP] + (inner - s[1]) / 2.0,
                s[0],
                s[1],
            ]
        };
        if let Some(b) = t.button {
            let r = button_at(x, b);
            out.rb = Some(r);
            x = if rtl { r[0] } else { r[0] + r[2] };
        }
        if self.close_visible(i) {
            out.cb = Some(button_at(x, self.close));
        }
        out
    }

    /// The drawn tab whose rect holds `p` (Godot's `get_tab_idx_at_point`), -1 none.
    pub fn tab_at_point(&self, c: &TabCache, size: [f32; 2], rtl: bool, p: [f32; 2]) -> i32 {
        let mut found = -1;
        for i in 0..self.tabs.len() {
            if self.drawn(c, i) && contains(self.tab_rect(c, i, size, rtl), p) {
                found = i as i32;
            }
        }
        found
    }

    /// The drawn tab whose rect holds `p`, else the one whose centre is nearest along the bar.
    fn closest_tab(&self, c: &TabCache, size: [f32; 2], rtl: bool, p: [f32; 2]) -> i32 {
        if self.tabs.is_empty() {
            return -1;
        }
        let at = self.tab_at_point(c, size, rtl, p);
        if at != -1 {
            return at;
        }
        let mut best = (-1, f32::MAX);
        for i in 0..self.tabs.len() {
            if self.drawn(c, i) {
                let r = self.tab_rect(c, i, size, rtl);
                let d = (r[0] + r[2] / 2.0 - p[0]).abs();
                if d < best.1 {
                    best = (i as i32, d);
                }
            }
        }
        best.0
    }
}

fn contains(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[1] >= r[1] && p[0] < r[0] + r[2] && p[1] < r[1] + r[3]
}

/// The tab bar's content minimum and desired size, for layout.
pub(crate) fn measure(bar: &Bar, size: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let c = bar.cache(size[0]);
    (bar.min_size(), bar.desired(&c))
}

/// The rects of tab bar `e`'s tab labels in a bar of `size`, for layout.
pub(crate) fn place_parts(bar: &Bar, size: [f32; 2], rtl: bool) -> Vec<(Entity, UiRect)> {
    let c = bar.cache(size[0]);
    (0..bar.tabs.len())
        .map(|i| {
            let p = bar.parts(&c, i, size, rtl);
            let [x, y, w, h] = p.text;
            let rect = UiRect {
                position: [x, y],
                size: [w, h],
            };
            (bar.tabs[i].e, rect)
        })
        .collect()
}

/// Godot's `get_tab_rect` for tab `i` of tab bar or tab container `e`, in the bar's rect space.
pub fn tab_rect(registry: &mut Registry, e: Entity, i: i32) -> [f32; 4] {
    let Some(bar) = bar_of(registry, e) else {
        return [0.0; 4];
    };
    let b = Bar::of(registry, bar);
    if !(0..b.tabs.len() as i32).contains(&i) {
        return [0.0; 4];
    }
    let size = registry.get::<UiRect>(bar).map_or([0.0; 2], |r| r.size);
    let c = b.cache(size[0]);
    b.tab_rect(&c, i as usize, size, is_rtl(registry, bar))
}

/// The drawn tab of tab bar or tab container `e` at `p` (the bar's rect space), -1 none.
pub fn tab_idx_at_point(registry: &mut Registry, e: Entity, p: [f32; 2]) -> i32 {
    let Some(bar) = bar_of(registry, e) else {
        return -1;
    };
    let b = Bar::of(registry, bar);
    let size = registry.get::<UiRect>(bar).map_or([0.0; 2], |r| r.size);
    let c = b.cache(size[0]);
    b.tab_at_point(&c, size, is_rtl(registry, bar), p)
}

/// Whether the offset arrows of tab bar or tab container `e` show (tabs are clipped).
pub fn offset_buttons_visible(registry: &mut Registry, e: Entity) -> bool {
    let Some(bar) = bar_of(registry, e) else {
        return false;
    };
    Bar::of(registry, bar)
        .cache(width_of(registry, bar))
        .buttons_visible
}

/// Sets the first drawn tab of tab bar `e` (Godot's `set_tab_offset`).
pub fn set_tab_offset(registry: &mut Registry, e: Entity, offset: i32) -> Result<(), String> {
    let bar = bar_checked(registry, e)?;
    let n = tab_list(registry, bar).len() as i32;
    if !(0..n).contains(&offset) {
        return Err(format!("offset {offset} is out of range ({n} tabs)"));
    }
    let (mut b, s) = get(registry, bar);
    b.offset = offset;
    put(registry, bar, b, s);
    Ok(())
}

/// Scrolls tab bar `e` so tab `i` is drawn (Godot's `ensure_tab_visible`): nothing for -1, out
/// of a root's tree, without offset arrows, for a hidden or drawn tab.
pub fn ensure_tab_visible(registry: &mut Registry, e: Entity, i: i32) -> Result<(), String> {
    let bar = bar_checked(registry, e)?;
    let width = width_of(registry, bar);
    let b = Bar::of(registry, bar);
    let c = b.cache(width);
    if i == -1 || !in_tree(registry, bar) || !c.buttons_visible {
        return Ok(());
    }
    if !(0..b.tabs.len() as i32).contains(&i) {
        return Err(format!("tab {i} is out of range ({} tabs)", b.tabs.len()));
    }
    let mut offset = b.bar.offset;
    if b.tabs[i as usize].tab.hidden || (i >= offset && i <= c.max_drawn) {
        return Ok(());
    }
    if i < offset {
        offset = i;
    } else {
        let lmb = width as i32 - b.arrows();
        let md = c.max_drawn as usize;
        let mut total = c.ofs[md] - c.ofs[offset as usize];
        for j in md..=i as usize {
            if !b.tabs[j].tab.hidden {
                total += c.size[j];
            }
        }
        for j in offset as usize..i as usize {
            if b.tabs[j].tab.hidden {
                continue;
            }
            if total > lmb {
                total -= c.size[j];
                offset += 1;
            } else {
                break;
            }
        }
    }
    let (mut bb, s) = get(registry, bar);
    bb.offset = offset;
    put(registry, bar, bb, s);
    Ok(())
}

/// Godot's `_ensure_no_over_offset`: scrolls back while earlier tabs fit.
fn ensure_no_over_offset(registry: &mut Registry, bar: Entity) -> Result<(), String> {
    let width = width_of(registry, bar);
    let b = Bar::of(registry, bar);
    let c = b.cache(width);
    if !in_tree(registry, bar) || !c.buttons_visible || b.tabs.is_empty() {
        return Ok(());
    }
    let with = width as i32 - b.arrows();
    let without = width as i32;
    let offset = b.bar.offset.max(0);
    let (mut ob, mut onb) = (offset, offset);
    let md = c.max_drawn.max(0) as usize;
    let mut total = c.ofs[md] + c.size[md] - c.ofs[offset as usize];
    for i in (0..offset as usize).rev() {
        if !b.tabs[i].tab.hidden {
            total += c.size[i];
        }
        if total < with {
            ob -= 1;
            onb -= 1;
        } else if total < without {
            onb -= 1;
        } else {
            break;
        }
    }
    let new = if onb == 0 { 0 } else { ob };
    if new != offset {
        let (mut bb, s) = get(registry, bar);
        bb.offset = new;
        put(registry, bar, bb, s);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Before and after layout.

/// Before layout: applies tab containers' and tab bars' changes and gives each tab label its
/// look.
pub(crate) fn sync(registry: &mut Registry) {
    super::tab_container::sync_all(registry);
    for (bar, _) in all::<UiTabBar>(registry) {
        sync_bar(registry, bar);
        style_tabs(registry, bar);
    }
}

/// Gives the tab labels of `bar` the bar's font and the colour of their state, and cuts the
/// titles of truncated tabs with an ellipsis.
fn style_tabs(registry: &mut Registry, bar: Entity) {
    if registry.get::<UiNode>(bar).is_none() {
        return;
    }
    let b = Bar::of(registry, bar);
    let c = b.cache(width_of(registry, bar));
    let own = |w: &Registry, dt, name| style::resolve(w, bar, dt, name, "");
    let common = [
        ("font", own(registry, DATA_FONT, "font")),
        ("font_size", own(registry, DATA_FONT_SIZE, "font_size")),
        ("outline_size", own(registry, DATA_CONSTANT, "outline_size")),
        (
            "font_outline_color",
            own(registry, DATA_COLOR, "font_outline_color"),
        ),
    ];
    for (i, t) in b.tabs.iter().enumerate() {
        let colour = if i as i32 == b.bar.current {
            "font_selected_color"
        } else if t.tab.disabled {
            "font_disabled_color"
        } else if i as i32 == b.hover {
            "font_hovered_color"
        } else {
            "font_unselected_color"
        };
        let colour = own(registry, DATA_COLOR, colour);
        for (name, v) in common.iter().copied().chain([("font_color", colour)]) {
            style::set_override(registry, t.e, name, v).expect("a tab is a node");
        }
        let overrun = if c.truncated.get(i).copied().unwrap_or(false) {
            text::OVERRUN_TRIM_ELLIPSIS
        } else {
            text::OVERRUN_NO_TRIMMING
        };
        if let Some(l) = registry.get::<UiLabel>(t.e).copied()
            && l.overrun != overrun
        {
            registry.insert(t.e, (UiLabel { overrun, ..l },));
        }
    }
}

fn now(registry: &Registry) -> f64 {
    let core = registry.find_singleton(luna_ecs::CORE);
    core.and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.elapsed)
}

/// After layout: keeps each bar's offset in range for its width, forgets the pointer of bars it
/// left, switches tabs a drag rested on, and shows the drawn tabs. Returns whether a tab label
/// must be laid out again.
pub(crate) fn settle(registry: &mut Registry) -> bool {
    let mut again = false;
    let dragging = input::dragging(registry);
    for (bar, _) in all::<UiTabBar>(registry) {
        if registry.get::<UiNode>(bar).is_none() {
            continue;
        }
        let width = width_of(registry, bar);
        let (b, mut s) = get(registry, bar);
        if s.width != width {
            s.width = width;
            put(registry, bar, b, s);
            let before = b.offset;
            settle_offset(registry, bar);
            again |= get(registry, bar).0.offset != before;
        }
        let (b, mut s) = get(registry, bar);
        let hovered = registry
            .get::<UiState>(bar)
            .is_some_and(|st| st.flags & STATE_HOVERED != 0);
        if !hovered {
            // Godot's mouse exit.
            s.hover = -1;
            s.rb_hover = -1;
            s.cb_hover = -1;
            s.arrow = -1;
            s.drop_valid = false;
            s.hover_since = -1.0;
        }
        if !dragging {
            s.drop_valid = false;
            s.hover_since = -1.0;
        }
        let wait = value(registry, bar, DATA_CONSTANT, "hover_switch_wait_msec").int();
        let switch = s.hover_since >= 0.0 && now(registry) - s.hover_since >= wait as f64 / 1000.0;
        if switch {
            s.hover_since = -1.0;
        }
        put(registry, bar, b, s);
        if switch {
            let _ = set_current(registry, bar, s.hover, events::CAUSE_POINTER);
        }
        let bm = Bar::of(registry, bar);
        let c = bm.cache(width);
        for (i, t) in bm.tabs.iter().enumerate() {
            let show = bm.drawn(&c, i) && t.has_text;
            if let Some(&cv) = registry.get::<UiCanvas>(t.e)
                && cv.visible != show
            {
                registry.insert(
                    t.e,
                    (UiCanvas {
                        visible: show,
                        ..cv
                    },),
                );
                again = true;
            }
        }
    }
    again
}

// ---------------------------------------------------------------------------------------------
// Input.

fn cause_of(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    }
}

fn button_name(registry: &Registry, r: &InputEvent) -> &'static str {
    match registry.symbol_name(Symbol(r.code)) {
        Some("Left") => "Left",
        Some("Right") => "Right",
        Some("Middle") => "Middle",
        _ => "",
    }
}

/// Godot's `_update_hover`: the tab under `p` and the button it is over; `tab_hovered` when the
/// hovered tab changes to a tab.
fn update_hover(registry: &mut Registry, bar: Entity, p: [f32; 2], cause: u32) {
    let b = Bar::of(registry, bar);
    if b.tabs.is_empty() {
        return;
    }
    let size = registry.get::<UiRect>(bar).map_or([0.0; 2], |r| r.size);
    let rtl = is_rtl(registry, bar);
    let c = b.cache(size[0]);
    let (bb, mut s) = get(registry, bar);
    let mut hover = -1;
    let mut buttons = -1;
    for i in 0..b.tabs.len() {
        if !b.drawn(&c, i) {
            continue;
        }
        let parts = b.parts(&c, i, size, rtl);
        if contains(parts.rect, p) {
            hover = i as i32;
        }
        if parts.rb.is_some_and(|r| contains(r, p)) {
            s.rb_hover = i as i32;
            s.cb_hover = -1;
            buttons = i as i32;
        } else if !b.tabs[i].tab.disabled && parts.cb.is_some_and(|r| contains(r, p)) {
            s.cb_hover = i as i32;
            s.rb_hover = -1;
            buttons = i as i32;
        }
        if buttons != -1 {
            break;
        }
    }
    if buttons == -1 {
        s.rb_hover = -1;
        s.cb_hover = -1;
    }
    let changed = s.hover != hover;
    s.hover = hover;
    put(registry, bar, bb, s);
    if changed && hover != -1 {
        emit_tab(registry, bar, "tab_hovered", hover, cause);
    }
}

/// Pointer input on node `e`: a tab bar's Godot `gui_input` for the mouse, or the menu button of
/// a tab container. Returns whether it took the event.
pub(crate) fn pointer(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    if registry.get::<UiTabBar>(e).is_none() {
        return super::tab_container::pointer(registry, e, r);
    }
    let Some(p) = input::local_point(registry, e, at) else {
        return false;
    };
    sync_bar(registry, e);
    let cause = cause_of(r);
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let rtl = is_rtl(registry, e);
    let b = Bar::of(registry, e);
    let c = b.cache(size[0]);
    let arrows = (b.inc[0], b.dec[0]);
    // Which arrow `p` is over: 0 decrement, 1 increment.
    let arrow_at = |p: [f32; 2]| -> i32 {
        if !c.buttons_visible {
            return -1;
        }
        if rtl {
            if p[0] < arrows.1 as f32 {
                1
            } else if p[0] < (arrows.0 + arrows.1) as f32 {
                0
            } else {
                -1
            }
        } else {
            let limit = (size[0] as i32 - arrows.0 - arrows.1) as f32;
            if p[0] > limit + arrows.1 as f32 {
                1
            } else if p[0] > limit {
                0
            } else {
                -1
            }
        }
    };
    match r.kind {
        INPUT_POINTER_MOVED => {
            let (bb, mut s) = get(registry, e);
            s.arrow = arrow_at(p);
            if let Some(d) = input::drag_state(registry).filter(|d| d.dragging) {
                let tab_kind = d.kind != 0
                    && [TAB_DRAG, PAGE_DRAG]
                        .iter()
                        .any(|k| registry.symbol(k).is_some_and(|s| s.0 == d.kind));
                if accepts_drag(registry, e, &d) {
                    s.drop_valid = true;
                    s.drop_x = p[0];
                }
                put(registry, e, bb, s);
                if !b.tabs.is_empty() {
                    update_hover(registry, e, p, cause);
                }
                // Godot's switch on drag hover: a drag that is no tab resting on another tab.
                let (bb, mut s) = get(registry, e);
                if bb.switch_on_drag_hover && !tab_kind {
                    if s.hover > -1 && s.hover != bb.current {
                        if s.hover_since < 0.0 {
                            s.hover_since = now(registry);
                        }
                    } else {
                        s.hover_since = -1.0;
                    }
                    put(registry, e, bb, s);
                }
                return false;
            }
            put(registry, e, bb, s);
            if !b.tabs.is_empty() {
                update_hover(registry, e, p, cause);
            }
            false
        }
        INPUT_WHEEL => {
            let (mut bb, s) = get(registry, e);
            if !(bb.scrolling_enabled && c.buttons_visible) {
                return false;
            }
            let back = r.dy > 0.0 || if rtl { r.dx > 0.0 } else { r.dx < 0.0 };
            let forward = r.dy < 0.0 || if rtl { r.dx < 0.0 } else { r.dx > 0.0 };
            if back && bb.offset > 0 {
                bb.offset -= 1;
            } else if forward && c.missing_right && bb.offset < b.tabs.len() as i32 {
                bb.offset += 1;
            }
            put(registry, e, bb, s);
            false
        }
        INPUT_MOUSE_BUTTON => {
            let pressed = r.flags & INPUT_PRESSED != 0;
            let button = button_name(registry, r);
            let (bb, mut s) = get(registry, e);
            if !pressed && button == "Left" {
                if s.rb_pressing {
                    s.rb_pressing = false;
                    put(registry, e, bb, s);
                    if s.rb_hover != -1 {
                        emit_tab(registry, e, "tab_button_pressed", s.rb_hover, cause);
                    }
                }
                if s.cb_pressing {
                    s.cb_pressing = false;
                    put(registry, e, bb, s);
                    if s.cb_hover != -1 {
                        emit_tab(registry, e, "tab_close_pressed", s.cb_hover, cause);
                    }
                }
            }
            if bb.close_with_middle_mouse && pressed && button == "Middle" && s.hover != -1 {
                emit_tab(registry, e, "tab_close_pressed", s.hover, cause);
            }
            if !pressed {
                return false;
            }
            press(registry, e, &b, &c, p, button, cause, arrow_at(p))
        }
        _ => false,
    }
}

/// A press of `button` at `p` on tab bar `e`: an offset arrow scrolls, a tab's buttons arm, a
/// tab body selects it (`tab_clicked`, and `tab_rmb_clicked` for the right button).
#[allow(clippy::too_many_arguments)]
fn press(
    registry: &mut Registry,
    e: Entity,
    b: &Bar,
    c: &TabCache,
    p: [f32; 2],
    button: &str,
    cause: u32,
    arrow: i32,
) -> bool {
    let (mut bb, mut s) = get(registry, e);
    let selecting = button == "Left" || (bb.select_with_rmb && button == "Right");
    if arrow != -1 && selecting {
        if arrow == 1 && c.missing_right {
            bb.offset += 1;
        } else if arrow == 0 && bb.offset > 0 {
            bb.offset -= 1;
        }
        put(registry, e, bb, s);
        return false;
    }
    set_drag_source(registry, e, None);
    if b.tabs.is_empty() {
        return false;
    }
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let rtl = is_rtl(registry, e);
    let found = b.tab_at_point(c, size, rtl, p);
    if found == -1 {
        return false;
    }
    let parts = b.parts(c, found as usize, size, rtl);
    if parts.rb.is_some_and(|r| contains(r, p)) {
        if selecting {
            s.rb_pressing = true;
            put(registry, e, bb, s);
            update_hover(registry, e, p, cause);
        }
        return false;
    }
    if parts.cb.is_some_and(|r| contains(r, p)) {
        if selecting {
            s.cb_pressing = true;
            put(registry, e, bb, s);
            update_hover(registry, e, p, cause);
        }
        return false;
    }
    let tab = b.tabs[found as usize].e;
    if selecting && !b.tabs[found as usize].tab.disabled {
        set_drag_source(registry, e, Some(tab));
        let i = if bb.deselect_enabled && bb.current == found {
            -1
        } else {
            found
        };
        let _ = set_current(registry, e, i, cause);
        emit_tab(registry, e, "tab_clicked", found, cause);
    }
    if button == "Right" {
        emit_tab(registry, e, "tab_rmb_clicked", found, cause);
    }
    false
}

/// Key input on focused tab bar `e`: `ui_right` and `ui_left` (repeats too) select the next and
/// previous available tab (swapped right to left). Returns whether a tab was selected.
pub(crate) fn key(
    registry: &mut Registry,
    e: Entity,
    r: &InputEvent,
    matches: &mut dyn FnMut(&mut Registry, &str) -> bool,
) -> bool {
    if registry.get::<UiTabBar>(e).is_none() || r.flags & INPUT_PRESSED == 0 {
        return false;
    }
    let rtl = is_rtl(registry, e);
    let cause = input::key_cause(r);
    let forward = if matches(registry, "ui_right") {
        !rtl
    } else if matches(registry, "ui_left") {
        rtl
    } else {
        return false;
    };
    step(registry, e, forward, cause)
}

// ---------------------------------------------------------------------------------------------
// Drag and drop.

/// The payload kind tab bar `bar` drags and takes: a container's tabs move pages.
fn drag_kind(registry: &mut Registry, bar: Entity) -> Option<u32> {
    let kind = match super::tab_container::container_of(registry, bar) {
        Some(c) => registry
            .get::<UiTabContainer>(c)
            .is_some_and(|tc| tc.drag_to_rearrange)
            .then_some(PAGE_DRAG),
        None => get(registry, bar).0.drag_to_rearrange.then_some(TAB_DRAG),
    }?;
    Some(registry.intern(kind).0)
}

/// Arms (`tab`) or disarms dragging from tab bar `bar`: with rearranging on, a drag that starts
/// from this press carries `tab`.
fn set_drag_source(registry: &mut Registry, bar: Entity, tab: Option<Entity>) {
    let kind = drag_kind(registry, bar);
    match (tab, kind) {
        (Some(t), Some(kind)) => {
            let id = registry.register_blob(DRAG_DATA);
            registry.set_blob(bar, id, t.to_bits().to_le_bytes().to_vec());
            let src = UiDragSource {
                preview: None,
                kind,
            };
            if registry.get::<UiDragSource>(bar) != Some(&src) {
                registry.insert(bar, (src,));
            }
        }
        _ => {
            if registry.get::<UiDragSource>(bar).is_some() {
                registry.remove::<UiDragSource>(bar);
            }
        }
    }
}

/// Keeps a drop target on each tab bar that rearranges tabs.
fn sync_drop_target(registry: &mut Registry, bar: Entity) {
    let want = drag_kind(registry, bar).map(|k| UiDropTarget {
        kinds: [k, 0, 0, 0],
        area: [0.0; 4],
    });
    match want {
        Some(t) if registry.get::<UiDropTarget>(bar) != Some(&t) => {
            registry.insert(bar, (t,));
        }
        None if registry.get::<UiDropTarget>(bar).is_some() => {
            registry.remove::<UiDropTarget>(bar);
        }
        _ => {}
    }
}

fn dragged_tab(payload: &[u8]) -> Option<Entity> {
    let bits: [u8; 8] = payload.get(..8)?.try_into().ok()?;
    Entity::from_bits(u64::from_le_bytes(bits))
}

/// Whether drop target `target` takes drag `d`: a tab bar takes its own tabs, and tabs of
/// another bar of its rearrange group (other than -1). Other targets take any payload.
pub(crate) fn accepts(registry: &mut Registry, target: Entity, d: &UiDrag) -> bool {
    if registry.get::<UiTabBar>(target).is_none() {
        return true;
    }
    accepts_drag(registry, target, d)
}

fn accepts_drag(registry: &mut Registry, bar: Entity, d: &UiDrag) -> bool {
    let Some(kind) = drag_kind(registry, bar) else {
        return false;
    };
    let Some(src) = d.source.filter(|_| d.kind == kind) else {
        return false;
    };
    if src == bar {
        return true;
    }
    let group = get(registry, bar).0.rearrange_group;
    group != -1
        && registry.get::<UiTabBar>(src).is_some()
        && get(registry, src).0.rearrange_group == group
}

/// A payload dropped on node `target` at `at` (its rect space): a tab bar moves the dragged tab
/// there (Godot's `_handle_drop_data`).
pub(crate) fn dropped(
    registry: &mut Registry,
    target: Entity,
    d: &UiDrag,
    payload: &[u8],
    at: [f32; 2],
    cause: u32,
) {
    if registry.get::<UiTabBar>(target).is_none() || !accepts_drag(registry, target, d) {
        return;
    }
    let (Some(src), Some(tab)) = (d.source, dragged_tab(payload)) else {
        return;
    };
    sync_bar(registry, src);
    sync_bar(registry, target);
    let from_list = tab_list(registry, src);
    let Some(from) = from_list.iter().position(|&t| t == tab) else {
        return;
    };
    let from = from as i32;
    let b = Bar::of(registry, target);
    let size = registry.get::<UiRect>(target).map_or([0.0; 2], |r| r.size);
    let rtl = is_rtl(registry, target);
    let c = b.cache(size[0]);
    let mut hover = b.closest_tab(&c, size, rtl, at);
    if src == target {
        if from == hover {
            return;
        }
        if hover != -1 {
            let r = b.tab_rect(&c, hover as usize, size, rtl);
            if rtl ^ (at[0] <= r[0] + r[2] / 2.0) {
                if hover > from {
                    hover -= 1;
                }
            } else if from > hover {
                hover += 1;
            }
        } else {
            let x = if b.tabs.is_empty() {
                0.0
            } else {
                b.tab_rect(&c, 0, size, rtl)[0]
            };
            hover = if rtl ^ (at[0] < x) {
                0
            } else {
                b.tabs.len() as i32 - 1
            };
        }
        match super::tab_container::container_of(registry, target) {
            Some(cont) => {
                let _ = super::tab_container::move_page(registry, cont, from, hover);
            }
            None => {
                let _ = move_tab(registry, target, from, hover);
            }
        }
        if !available_disabled(registry, target, hover) {
            emit_tab(registry, target, "active_tab_rearranged", hover, cause);
            let _ = set_current(registry, target, hover, cause);
        }
        return;
    }
    if hover != -1 {
        let r = b.tab_rect(&c, hover as usize, size, rtl);
        if rtl ^ (at[0] > r[0] + r[2] / 2.0) {
            hover += 1;
        }
    } else {
        let first = (!b.tabs.is_empty()).then(|| b.tab_rect(&c, 0, size, rtl)[0]);
        hover = match first {
            Some(x) if !(rtl ^ (at[0] < x)) => b.tabs.len() as i32,
            _ => 0,
        };
    }
    match (
        super::tab_container::container_of(registry, src),
        super::tab_container::container_of(registry, target),
    ) {
        (Some(from_c), Some(to_c)) => {
            super::tab_container::move_page_from(registry, from_c, from, to_c, hover, cause);
        }
        _ => move_tab_from(registry, src, from, target, hover, cause),
    }
}

/// Whether tab `i` of `bar` is disabled.
fn available_disabled(registry: &Registry, bar: Entity, i: i32) -> bool {
    let list = tab_list(registry, bar);
    list.get(i as usize)
        .is_some_and(|&t| tab_of(registry, t).disabled)
}

/// Godot's `_move_tab_from`: tab `from` of bar `src` moves to index `to` of bar `dst`, which
/// selects it when it is enabled.
fn move_tab_from(
    registry: &mut Registry,
    src: Entity,
    from: i32,
    dst: Entity,
    to: i32,
    cause: u32,
) {
    let list = tab_list(registry, src);
    let Some(&tab) = list.get(from as usize) else {
        return;
    };
    let dst_list = tab_list(registry, dst);
    let before = dst_list.get(to as usize).copied();
    if registry.attach(tab, dst, before).is_err() {
        return;
    }
    adopt(registry, dst, tab);
    let src_list = tab_list(registry, src);
    record(registry, src, &src_list);
    removed(registry, src, &src_list, from, cause);
    settle_offset(registry, src);
    let dst_list = tab_list(registry, dst);
    record(registry, dst, &dst_list);
    let (mut b, mut s) = get(registry, dst);
    if dst_list.len() > 1 {
        if b.current >= to {
            b.current += 1;
        }
        if s.previous >= to {
            s.previous += 1;
        }
    }
    put(registry, dst, b, s);
    if !tab_of(registry, tab).disabled {
        let _ = set_current(registry, dst, to, cause);
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing.

/// After layout: each tab bar's and tab container's `draw` blob.
pub(crate) fn paint(registry: &mut Registry) {
    let id = registry.register_blob(DRAW_BLOB);
    for (bar, _) in all::<UiTabBar>(registry) {
        if registry.get::<UiNode>(bar).is_none() {
            continue;
        }
        sync_drop_target(registry, bar);
        let bytes = drawing(registry, bar).to_bytes();
        if registry.blob(bar, id) != Some(&bytes[..]) {
            registry.set_blob(bar, id, bytes);
        }
    }
    super::tab_container::paint(registry);
}

fn draw_box(l: &mut DrawList, b: Option<Entity>, rect: [f32; 4], flip: bool) {
    let Some(b) = b else { return };
    if flip {
        l.set_transform([1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * rect[1] + rect[3]]);
        l.style_box(b, rect);
        l.set_transform(IDENTITY);
    } else {
        l.style_box(b, rect);
    }
}

/// What tab bar `bar` draws under its tab labels (Godot's `NOTIFICATION_DRAW`): the tabs other
/// than the current one, then the current one with the focus box, the offset arrows and the
/// drop mark.
fn drawing(registry: &Registry, bar: Entity) -> DrawList {
    let mut l = DrawList::new();
    let b = Bar::of(registry, bar);
    let (_, s) = get(registry, bar);
    let size = registry.get::<UiRect>(bar).map_or([0.0; 2], |r| r.size);
    let rtl = is_rtl(registry, bar);
    let flip = super::tab_container::flips_tabs(registry, bar);
    let icon = |name: &str| value(registry, bar, DATA_ICON, name).entity();
    let colour = |name: &str| value(registry, bar, DATA_COLOR, name).color();
    let drop_mark = |l: &mut DrawList, x: f32| {
        if let Some(t) = icon("drop_mark") {
            let [w, h] = texture_size(registry, Some(t)).map(|v| v as f32);
            let at = [(x - w / 2.0).trunc(), ((size[1] - h) / 2.0).trunc()];
            l.texture(t, at, colour("drop_mark_color"));
        }
    };
    if b.tabs.is_empty() {
        if s.drop_valid {
            drop_mark(&mut l, if rtl { size[0] } else { 0.0 });
        }
        return l;
    }
    let c = b.cache(size[0]);
    let focus = registry
        .get::<UiState>(bar)
        .is_some_and(|st| st.flags & STATE_FOCUS_VISIBLE != 0);
    let current = b.bar.current;
    let mut order: Vec<usize> = (0..b.tabs.len())
        .filter(|&i| b.drawn(&c, i) && i as i32 != current)
        .collect();
    if current >= 0 && b.drawn(&c, current as usize) {
        order.push(current as usize);
    }
    let pressed = value(registry, bar, DATA_STYLEBOX, "button_pressed").entity();
    let close = icon("close");
    for i in order {
        let t = &b.tabs[i];
        let p = b.parts(&c, i, size, rtl);
        draw_box(&mut l, p.style.e, p.rect, flip);
        if i as i32 == current && focus {
            let f = value(registry, bar, DATA_STYLEBOX, "tab_focus").entity();
            draw_box(&mut l, f, p.rect, false);
        }
        let icon_colour = if i as i32 == current {
            "icon_selected_color"
        } else if t.tab.disabled {
            "icon_disabled_color"
        } else if i as i32 == b.hover {
            "icon_hovered_color"
        } else {
            "icon_unselected_color"
        };
        if let (Some(ic), Some(r)) = (t.tab.icon, p.icon) {
            l.texture_rect(ic, r, false, colour(icon_colour), false);
        }
        let button = |l: &mut DrawList, r: [f32; 4], tex: Option<Entity>, lit: bool, down: bool| {
            if lit {
                let bx = if down { pressed } else { b.button.e };
                draw_box(l, bx, r, false);
            }
            if let Some(tex) = tex {
                let at = [
                    (r[0] + b.button.m[SIDE_LEFT]) as i32 as f32,
                    (r[1] + b.button.m[SIDE_TOP]) as i32 as f32,
                ];
                l.texture(tex, at, [1.0; 4]);
            }
        };
        if let Some(r) = p.rb {
            button(
                &mut l,
                r,
                t.tab.button_icon,
                s.rb_hover == i as i32,
                s.rb_pressing,
            );
        }
        if let Some(r) = p.cb {
            let lit = !t.tab.disabled && s.cb_hover == i as i32;
            button(&mut l, r, close, lit, s.cb_pressing);
        }
    }
    if c.buttons_visible {
        let (inc, dec) = (b.inc, b.dec);
        let vofs = ((size[1] - inc[1] as f32) / 2.0) as i32 as f32;
        let lmb = (size[0] as i32 - inc[0] - dec[0]) as f32;
        let lit = |l: &mut DrawList, name: &str, hl: bool, active: bool, x: f32| {
            let name = if active && hl {
                format!("{name}_highlight")
            } else {
                name.to_string()
            };
            if let Some(t) = icon(&name) {
                let a = if active { 1.0 } else { 0.5 };
                l.texture(t, [x, vofs], [1.0, 1.0, 1.0, a]);
            }
        };
        if rtl {
            lit(&mut l, "decrement", s.arrow == 1, c.missing_right, 0.0);
            lit(
                &mut l,
                "increment",
                s.arrow == 0,
                b.bar.offset > 0,
                inc[0] as f32,
            );
        } else {
            lit(&mut l, "decrement", s.arrow == 0, b.bar.offset > 0, lmb);
            lit(
                &mut l,
                "increment",
                s.arrow == 1,
                c.missing_right,
                lmb + dec[0] as f32,
            );
        }
    }
    if s.drop_valid {
        let closest = b.closest_tab(&c, size, rtl, [s.drop_x, 0.0]);
        let list = tab_list(registry, bar);
        let x = if closest != -1 {
            let r = b.tab_rect(&c, closest as usize, size, rtl);
            let not_first = -1
                != if rtl {
                    next_available(registry, &list, closest)
                } else {
                    previous_available(registry, &list, closest)
                };
            let not_last = -1
                != if rtl {
                    previous_available(registry, &list, closest)
                } else {
                    next_available(registry, &list, closest)
                };
            if s.drop_x > r[0] + r[2] / 2.0 {
                r[0] + r[2]
                    + if not_last {
                        (0.5 * b.tab_sep as f32).ceil()
                    } else {
                        0.0
                    }
            } else if not_first {
                r[0] - (0.5 * b.tab_sep as f32).floor()
            } else {
                r[0]
            }
        } else {
            let r0 = b.tab_rect(&c, 0, size, rtl);
            if rtl ^ (s.drop_x < r0[0]) {
                r0[0] + if rtl { r0[2] } else { 0.0 }
            } else {
                let r = b.tab_rect(&c, b.tabs.len() - 1, size, rtl);
                r[0] + if rtl { 0.0 } else { r[2] }
            }
        };
        drop_mark(&mut l, x);
    }
    l
}
