//! Tab containers (`tab_container`, Godot's TabContainer): each child is a page with a tab in
//! the container's tab bar (a part `tab_bar`); only the current page shows, inside the `panel`
//! box below (or above) the bar.
//!
//! Before each layout `sync` keeps the bar's tabs in step with the pages (a page added, removed
//! or moved is a tab added, removed or moved, with the tab bar's rules), forwards the
//! container's tab theme items to the bar, and follows pages shown or hidden in the World: a
//! page shown becomes current, the current page hidden hands over to the next available one.

use luna_ecs::{Entity, World, component};
use luna_platform_module::{INPUT_MOUSE_BUTTON, INPUT_PRESSED, InputEvent};

use super::button::{ACTION_MODE_BUTTON_PRESS, UiPressable};
use super::button_look::UiButton;
use super::tabs::*;
use crate::draw::{DRAW_BLOB, DrawList};
use crate::input::TOOLTIP_BLOB;
use crate::style::{
    DATA_COLOR, DATA_CONSTANT, DATA_FONT, DATA_FONT_SIZE, DATA_ICON, DATA_STYLEBOX, SIDE_BOTTOM,
    SIDE_LEFT, SIDE_RIGHT, SIDE_TOP, value,
};
use crate::text::TEXT_BLOB;
use crate::*;

/// `UiTabContainer::tabs_position` values.
pub const POSITION_TOP: u8 = 0;
pub const POSITION_BOTTOM: u8 = 1;

/// Part name of a tab container's tab bar.
pub const TAB_BAR_PART: &str = "tab_bar";
/// Part name of a tab container's menu button, shown while it has a popup.
pub const MENU_BUTTON_PART: &str = "menu_button";
/// Blob holding a node's name (Godot's `Node.name`): a tab container titles a page's tab with it.
pub const NAME_BLOB: &str = "luna-ui::name";
/// Drag payload kind of a tab container's tab (the payload is the tab's entity bits).
pub const PAGE_DRAG: &str = "tab_page";

/// `UiTabContainer::setup_current` when no tab waits.
const SETUP_NONE: i32 = -2;

component! {
    /// A tab container: its bar sits at `tabs_position` (`POSITION_*`) unless `!tabs_visible`;
    /// `popup` (a popup window) is opened by the menu button at the bar's end. Pages move
    /// between containers by dragging when both have `drag_to_rearrange` and their bars share a
    /// rearrange group. With `use_hidden_tabs_for_min_size` every page counts for the minimum
    /// size. Written by `luna.ui`: `setup_current` (a current tab set out of a root's tree, -2
    /// none), `last_current` (the current tab the pages show) and `entered` (in a root's tree).
    pub struct UiTabContainer {
        pub popup: Option<Entity>,
        pub setup_current: i32,
        pub last_current: i32,
        pub tabs_position: u8,
        pub tabs_visible: bool,
        pub use_hidden_tabs_for_min_size: bool,
        pub drag_to_rearrange: bool,
        pub entered: bool,
    }
}

impl Default for UiTabContainer {
    fn default() -> Self {
        UiTabContainer {
            popup: None,
            setup_current: SETUP_NONE,
            last_current: -1,
            tabs_position: POSITION_TOP,
            tabs_visible: true,
            use_hidden_tabs_for_min_size: false,
            drag_to_rearrange: false,
            entered: false,
        }
    }
}

pub(crate) fn register(world: &mut World) {
    world.register::<UiTabContainer>();
    world.register_blob(NAME_BLOB);
}

pub(crate) fn define_kinds(world: &mut World) {
    if let Some(e) = kinds::define(world, "tab_container", "TabContainer") {
        let place = UiPlace {
            propagate_max: true,
            ..UiPlace::default()
        };
        let mouse = UiMouse {
            filter: MOUSE_PASS,
            ..UiMouse::default()
        };
        world.insert(e, (UiTabContainer::default(), place, mouse));
    }
}

/// Theme items a tab container hands to its bar: (the bar's name, the container's name).
const FORWARD: [(u8, &str, &str); 25] = [
    (DATA_STYLEBOX, "tab_unselected", "tab_unselected"),
    (DATA_STYLEBOX, "tab_hovered", "tab_hovered"),
    (DATA_STYLEBOX, "tab_selected", "tab_selected"),
    (DATA_STYLEBOX, "tab_disabled", "tab_disabled"),
    (DATA_STYLEBOX, "tab_focus", "tab_focus"),
    (DATA_ICON, "increment", "increment"),
    (DATA_ICON, "increment_highlight", "increment_highlight"),
    (DATA_ICON, "decrement", "decrement"),
    (DATA_ICON, "decrement_highlight", "decrement_highlight"),
    (DATA_ICON, "drop_mark", "drop_mark"),
    (DATA_COLOR, "drop_mark_color", "drop_mark_color"),
    (DATA_COLOR, "font_selected_color", "font_selected_color"),
    (DATA_COLOR, "font_hovered_color", "font_hovered_color"),
    (DATA_COLOR, "font_unselected_color", "font_unselected_color"),
    (DATA_COLOR, "font_disabled_color", "font_disabled_color"),
    (DATA_COLOR, "font_outline_color", "font_outline_color"),
    (DATA_COLOR, "icon_selected_color", "icon_selected_color"),
    (DATA_COLOR, "icon_hovered_color", "icon_hovered_color"),
    (DATA_COLOR, "icon_unselected_color", "icon_unselected_color"),
    (DATA_COLOR, "icon_disabled_color", "icon_disabled_color"),
    (DATA_FONT, "font", "font"),
    (DATA_FONT_SIZE, "font_size", "font_size"),
    (DATA_CONSTANT, "h_separation", "icon_separation"),
    (DATA_CONSTANT, "tab_separation", "tab_separation"),
    (DATA_CONSTANT, "icon_max_width", "icon_max_width"),
];

pub(crate) fn theme_items(world: &World, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    world.get::<UiTabContainer>(e)?;
    Some(&[
        (DATA_STYLEBOX, "panel"),
        (DATA_STYLEBOX, "tabbar_background"),
        (DATA_ICON, "menu"),
        (DATA_ICON, "menu_highlight"),
        (DATA_CONSTANT, "side_margin"),
        (DATA_CONSTANT, "outline_size"),
        (DATA_STYLEBOX, "tab_unselected"),
        (DATA_STYLEBOX, "tab_hovered"),
        (DATA_STYLEBOX, "tab_selected"),
        (DATA_STYLEBOX, "tab_disabled"),
        (DATA_STYLEBOX, "tab_focus"),
        (DATA_ICON, "increment"),
        (DATA_ICON, "increment_highlight"),
        (DATA_ICON, "decrement"),
        (DATA_ICON, "decrement_highlight"),
        (DATA_ICON, "drop_mark"),
        (DATA_COLOR, "drop_mark_color"),
        (DATA_COLOR, "font_selected_color"),
        (DATA_COLOR, "font_hovered_color"),
        (DATA_COLOR, "font_unselected_color"),
        (DATA_COLOR, "font_disabled_color"),
        (DATA_COLOR, "font_outline_color"),
        (DATA_COLOR, "icon_selected_color"),
        (DATA_COLOR, "icon_hovered_color"),
        (DATA_COLOR, "icon_unselected_color"),
        (DATA_COLOR, "icon_disabled_color"),
        (DATA_FONT, "font"),
        (DATA_FONT_SIZE, "font_size"),
        (DATA_CONSTANT, "icon_separation"),
        (DATA_CONSTANT, "tab_separation"),
        (DATA_CONSTANT, "icon_max_width"),
    ])
}

fn tc(world: &World, c: Entity) -> UiTabContainer {
    world.get::<UiTabContainer>(c).copied().unwrap_or_default()
}

fn put_tc(world: &mut World, c: Entity, v: UiTabContainer) {
    if world.get::<UiTabContainer>(c) != Some(&v) {
        world.insert(c, (v,));
    }
}

/// The child of `e` that is its part named `part`.
fn part(world: &World, e: Entity, part: &str) -> Option<Entity> {
    let name = world.symbol(part)?.0;
    tree::children(world, e).into_iter().find(|&k| {
        world
            .get::<UiPart>(k)
            .is_some_and(|p| p.owner == Some(e) && p.part == name)
    })
}

fn make_part(world: &mut World, owner: Entity, e: Entity, name: &str) {
    world.get_mut::<UiNode>(e).unwrap().flags |= NODE_PART;
    let part = world.intern(name).0;
    world.insert(
        e,
        (UiPart {
            owner: Some(owner),
            part,
        },),
    );
}

/// The tab bar of tab container `c`, made when it has none.
pub fn container_bar(world: &mut World, c: Entity) -> Entity {
    if let Some(b) = part(world, c, TAB_BAR_PART) {
        return b;
    }
    let b = spawn(world, "tab_bar", Some(c)).expect("a tab container is a node");
    let first = tree::children(world, c).into_iter().next();
    if first != Some(b) {
        world
            .attach(b, c, first)
            .expect("the tab bar attaches to its container");
    }
    make_part(world, c, b, TAB_BAR_PART);
    // The container keeps the bar's tabs, so the bar has applied every change.
    record(world, b, &[]);
    b
}

/// The tab container whose bar is `bar`.
pub(crate) fn container_of(world: &World, bar: Entity) -> Option<Entity> {
    let name = world.symbol(TAB_BAR_PART)?.0;
    let p = world.get::<UiPart>(bar).filter(|p| p.part == name)?;
    p.owner
        .filter(|&c| world.get::<UiTabContainer>(c).is_some())
}

/// Whether tab bar `bar` draws its tabs upside down (a tab container's bar at the bottom).
pub(crate) fn flips_tabs(world: &World, bar: Entity) -> bool {
    container_of(world, bar).is_some_and(|c| tc(world, c).tabs_position == POSITION_BOTTOM)
}

/// The pages of tab container `c`: its children that are not parts or top-level, in order.
pub fn pages(world: &World, c: Entity) -> Vec<Entity> {
    tree::children(world, c)
        .into_iter()
        .filter(|&k| {
            let n = world.get::<UiNode>(k).map_or(0, |n| n.flags);
            n & (NODE_PART | NODE_TOP_LEVEL) == 0
        })
        .collect()
}

/// Page `i` of tab container `c` (Godot's `get_tab_control`).
pub fn tab_control(world: &mut World, c: Entity, i: i32) -> Option<Entity> {
    let p = pages(world, c);
    usize::try_from(i).ok().and_then(|i| p.get(i).copied())
}

/// The tab index of page `page` of tab container `c` (Godot's `get_tab_idx_from_control`).
pub fn tab_idx_from_control(world: &mut World, c: Entity, page: Entity) -> Result<i32, String> {
    if tree::parent(world, page) != Some(c) {
        return Err(format!(
            "entity {} is no child of the tab container",
            page.to_bits()
        ));
    }
    Ok(pages(world, c)
        .iter()
        .position(|&p| p == page)
        .map_or(-1, |i| i as i32))
}

/// The current page of tab container `c`.
pub fn current_tab_control(world: &mut World, c: Entity) -> Option<Entity> {
    let i = current_tab(world, c);
    tab_control(world, c, i)
}

fn visible(world: &World, e: Entity) -> bool {
    world.get::<UiCanvas>(e).is_none_or(|c| c.visible)
}

fn set_visible(world: &mut World, e: Entity, v: bool) {
    if let Some(&c) = world.get::<UiCanvas>(e).filter(|c| c.visible != v) {
        world.insert(e, (UiCanvas { visible: v, ..c },));
    }
}

/// Shows the current page and hides the others (Godot's `_repaint`); what it shows is no
/// change made in the World.
fn repaint(world: &mut World, c: Entity) {
    let bar = container_bar(world, c);
    let current = get_bar(world, bar).current;
    for (i, p) in pages(world, c).into_iter().enumerate() {
        set_visible(world, p, i as i32 == current);
    }
    let mut t = tc(world, c);
    t.last_current = current;
    put_tc(world, c, t);
    snapshot(world, c, bar);
}

/// Blob on a tab container: each page (entity bits, `u64` little-endian) with whether it was
/// visible and its tab hidden (a byte each) when `luna.ui` last looked.
const PAGES_BLOB: &str = "luna-ui::tab_pages";

fn snapshot(world: &mut World, c: Entity, bar: Entity) {
    let tabs = tab_list(world, bar);
    let mut bytes = Vec::new();
    for (i, p) in pages(world, c).into_iter().enumerate() {
        let hidden = tabs
            .get(i)
            .is_some_and(|&t| world.get::<UiTab>(t).is_some_and(|t| t.hidden));
        bytes.extend(p.to_bits().to_le_bytes());
        bytes.push(visible(world, p) as u8);
        bytes.push(hidden as u8);
    }
    let id = world.register_blob(PAGES_BLOB);
    if world.blob(c, id) != Some(&bytes[..]) {
        world.set_blob(c, id, bytes);
    }
}

/// The pages' state at the last snapshot: (page, visible, tab hidden).
fn snapshotted(world: &World, c: Entity) -> Vec<(Entity, bool, bool)> {
    let id = world.blob_id(PAGES_BLOB);
    let bytes = id.and_then(|id| world.blob(c, id)).unwrap_or_default();
    bytes
        .as_chunks::<10>()
        .0
        .iter()
        .filter_map(|ch| {
            let e = Entity::from_bits(u64::from_le_bytes(ch[..8].try_into().unwrap()))?;
            Some((e, ch[8] != 0, ch[9] != 0))
        })
        .collect()
}

fn get_bar(world: &World, bar: Entity) -> UiTabBar {
    world.get::<UiTabBar>(bar).copied().unwrap_or_default()
}

/// The current tab of tab bar `bar` changed: its tab container shows the new page.
pub(crate) fn current_changed(world: &mut World, bar: Entity) {
    if let Some(c) = container_of(world, bar) {
        repaint(world, c);
    }
}

/// Godot's `TabContainer::set_current_tab`: out of a root's tree the tab waits for the
/// container to enter one.
pub(crate) fn set_current(world: &mut World, c: Entity, i: i32) -> Result<(), String> {
    sync_container(world, c);
    apply_current(world, c, i)
}

fn apply_current(world: &mut World, c: Entity, i: i32) -> Result<(), String> {
    if !in_tree(world, c) {
        let mut t = tc(world, c);
        t.setup_current = i;
        put_tc(world, c, t);
        return Ok(());
    }
    let bar = container_bar(world, c);
    super::tabs::set_current(world, bar, i, events::CAUSE_API)
}

/// Moves page `from` of tab container `c` to index `to` among its pages; its tab follows.
pub(crate) fn move_page(world: &mut World, c: Entity, from: i32, to: i32) -> Result<(), String> {
    sync_container(world, c);
    if from == to {
        return Ok(());
    }
    let p = pages(world, c);
    let n = p.len() as i32;
    if !(0..n).contains(&from) || !(0..n).contains(&to) {
        return Err(format!("page {from} or {to} is out of range ({n} pages)"));
    }
    let page = p[from as usize];
    let rest: Vec<Entity> = p.into_iter().filter(|&x| x != page).collect();
    world
        .attach(page, c, rest.get(to as usize).copied())
        .map_err(|e| e.to_string())?;
    sync_container(world, c);
    Ok(())
}

/// Godot's `move_tab_from_tab_container`: page `from` of `src` moves to index `to` of `dst`
/// with its tab's title, tooltip, icons and flags, and becomes current there when enabled.
pub(crate) fn move_page_from(
    world: &mut World,
    src: Entity,
    from: i32,
    dst: Entity,
    to: i32,
    cause: u32,
) {
    sync_container(world, src);
    let Some(page) = tab_control(world, src, from) else {
        return;
    };
    let Ok(old) = tab_at(world, src, from) else {
        return;
    };
    let text = world.register_blob(TEXT_BLOB);
    let tooltip = world.register_blob(TOOLTIP_BLOB);
    let title = world.blob(old, text).unwrap_or_default().to_vec();
    let tip = world.blob(old, tooltip).map(<[u8]>::to_vec);
    let props = world.get::<UiTab>(old).copied().unwrap_or_default();
    if world.attach(page, dst, None).is_err() {
        return;
    }
    sync_container(world, src);
    sync_container(world, dst);
    let count = pages(world, dst).len() as i32;
    let to = if to < 0 || to > count - 1 {
        count - 1
    } else {
        to
    };
    let _ = move_page(world, dst, count - 1, to);
    let Ok(t) = tab_at(world, dst, to) else {
        return;
    };
    world.set_blob(t, text, title);
    if let Some(tip) = tip {
        world.set_blob(t, tooltip, tip);
    }
    world.insert(
        t,
        (UiTab {
            page: Some(page),
            ..props
        },),
    );
    if !props.disabled {
        let bar = container_bar(world, dst);
        let _ = super::tabs::set_current(world, bar, to, cause);
    }
}

/// Before layout: every tab container's sync.
pub(crate) fn sync_all(world: &mut World) {
    for (c, _) in all::<UiTabContainer>(world) {
        sync_container(world, c);
    }
}

/// Applies what changed in tab container `c`: pages added, removed or moved, entering a root's
/// tree, pages shown or hidden; then shows only the page it shows and styles its bar.
pub(crate) fn sync_container(world: &mut World, c: Entity) {
    if world.get::<UiNode>(c).is_none() || world.get::<UiTabContainer>(c).is_none() {
        return;
    }
    let bar = container_bar(world, c);
    forward_theme(world, c, bar);
    sync_menu_button(world, c);
    let t = tc(world, c);
    set_visible(world, bar, t.tabs_visible);
    let pages = pages(world, c);
    let mut repaint = false;
    let mut list = super::tabs::recorded(world, bar);
    // Tabs whose page left (or that are no tabs of this bar any more).
    let mut i = 0;
    while i < list.len() {
        let tab = list[i];
        let kept = world.contains(tab)
            && world.parent(tab) == Some(bar)
            && world
                .get::<UiTab>(tab)
                .and_then(|t| t.page)
                .is_some_and(|p| pages.contains(&p));
        if kept {
            i += 1;
            continue;
        }
        if world.contains(tab) && world.parent(tab) == Some(bar) {
            world.despawn(tab);
        }
        list.remove(i);
        record(world, bar, &list);
        super::tabs::removed(world, bar, &list, i as i32, events::CAUSE_API);
    }
    // Tabs added to the bar by hand stand for no page.
    for tab in tab_list(world, bar) {
        if !list.contains(&tab) {
            world.despawn(tab);
        }
    }
    // Pages without a tab.
    let name = world.register_blob(NAME_BLOB);
    let text = world.register_blob(TEXT_BLOB);
    for &p in &pages {
        let has = list
            .iter()
            .any(|&tab| world.get::<UiTab>(tab).and_then(|t| t.page) == Some(p));
        if has {
            continue;
        }
        set_visible(world, p, false);
        repaint |= !in_tree(world, c);
        let tab = spawn(world, "tab", Some(bar)).expect("a tab bar is a node");
        super::tabs::adopt(world, bar, tab);
        let title = world.blob(p, name).unwrap_or_default().to_vec();
        world.set_blob(tab, text, title);
        world.get_mut::<UiTab>(tab).unwrap().page = Some(p);
        list.push(tab);
        record(world, bar, &list);
        super::tabs::added(world, bar, &list);
    }
    // Tabs follow their pages' order.
    for (to, &p) in pages.iter().enumerate() {
        let from = list
            .iter()
            .position(|&tab| world.get::<UiTab>(tab).and_then(|t| t.page) == Some(p))
            .unwrap();
        if from != to {
            let tab = list.remove(from);
            list.insert(to, tab);
            super::tabs::moved(world, bar, from as i32, to as i32);
        }
    }
    if tab_list(world, bar) != list {
        for &tab in &list {
            let _ = world.attach(tab, bar, None);
        }
    }
    record(world, bar, &list);
    super::tabs::settle_offset(world, bar);
    // Entering a root's tree applies a current tab set before.
    let inside = in_tree(world, c);
    let mut t = tc(world, c);
    if inside != t.entered {
        t.entered = inside;
        let setup = t.setup_current;
        if inside {
            t.setup_current = SETUP_NONE;
        }
        put_tc(world, c, t);
        if inside && setup > SETUP_NONE {
            let _ = super::tabs::set_current(world, bar, setup, events::CAUSE_API);
        }
    }
    // A current tab written to the bar directly.
    if get_bar(world, bar).current != tc(world, c).last_current {
        repaint = true;
    }
    if follow_visibility(world, c, bar) {
        repaint = true;
    }
    if repaint {
        self::repaint(world, c);
    }
    snapshot(world, c, bar);
}

/// Applies pages shown or hidden in the World since the last snapshot (Godot's
/// `_on_tab_visibility_changed`): a page shown becomes current; the current page hidden hands
/// over to the next available tab, else the previous, else none, but stays shown as the only tab
/// when tabs cannot be deselected. A tab newly hidden or shown hides its page. Returns whether
/// the pages must be shown again as the current tab says.
fn follow_visibility(world: &mut World, c: Entity, bar: Entity) -> bool {
    let snap = snapshotted(world, c);
    let pages = pages(world, c);
    let tabs = tab_list(world, bar);
    let mut again = false;
    for (i, &p) in pages.iter().enumerate() {
        let hidden = tabs
            .get(i)
            .is_some_and(|&t| world.get::<UiTab>(t).is_some_and(|t| t.hidden));
        if snap.iter().any(|s| s.0 == p && s.2 != hidden) {
            set_visible(world, p, false);
            again = true;
        }
    }
    let changed: Vec<(i32, Entity, bool)> = pages
        .iter()
        .enumerate()
        .filter_map(|(i, &p)| {
            let was = snap.iter().find(|s| s.0 == p)?.1;
            let now = visible(world, p);
            (now != was).then_some((i as i32, p, now))
        })
        .collect();
    for (i, p, shown) in changed {
        let current = get_bar(world, bar).current;
        if !shown && current == i {
            let count = pages.len();
            if get_bar(world, bar).deselect_enabled || count == 0 {
                let _ = apply_current(world, c, -1);
            } else if count == 1 {
                set_visible(world, p, true);
            } else if !select_next_available(world, bar) && !select_previous_available(world, bar) {
                let _ = apply_current(world, c, -1);
            }
        } else if shown && current != i {
            let _ = apply_current(world, c, i);
        }
    }
    again
}

/// Hands the container's tab theme items to its bar as the bar's own.
fn forward_theme(world: &mut World, c: Entity, bar: Entity) {
    for (dt, to, from) in FORWARD {
        let v = style::resolve(world, c, dt, from, "");
        style::set_override(world, bar, to, v).expect("the tab bar is a node");
    }
    let v = style::resolve(world, c, DATA_CONSTANT, "outline_size", "");
    style::set_override(world, bar, "outline_size", v).expect("the tab bar is a node");
}

/// Keeps the menu button: shown while the container has a popup, with the `menu` icon
/// (`menu_highlight` while hovered).
fn sync_menu_button(world: &mut World, c: Entity) {
    let popup = tc(world, c).popup.filter(|&p| world.contains(p));
    let btn = match part(world, c, MENU_BUTTON_PART) {
        Some(b) => b,
        None if popup.is_none() => return,
        None => {
            let b = spawn(world, "button", Some(c)).expect("a tab container is a node");
            make_part(world, c, b, MENU_BUTTON_PART);
            let press = UiPressable {
                action_mode: ACTION_MODE_BUTTON_PRESS,
                ..world.get::<UiPressable>(b).copied().unwrap_or_default()
            };
            world.insert(b, (press,));
            if let Some(f) = world.get_mut::<UiFocus>(b) {
                f.mode = FOCUS_NONE;
            }
            b
        }
    };
    set_visible(world, btn, popup.is_some());
    let hovered = world
        .get::<UiState>(btn)
        .is_some_and(|s| s.flags & STATE_HOVERED != 0);
    let icon = value(
        world,
        c,
        DATA_ICON,
        if hovered { "menu_highlight" } else { "menu" },
    )
    .entity();
    let old = world.get::<UiButton>(btn).copied().unwrap_or_default();
    let want = UiButton {
        icon,
        flat: true,
        ..old
    };
    if want != old {
        world.insert(btn, (want,));
    }
}

/// The menu button of a tab container takes a left press: `pre_popup_pressed`, then the popup
/// opens at the button's end edge, below it (above for tabs at the bottom).
pub(crate) fn pointer(world: &mut World, e: Entity, r: &InputEvent) -> bool {
    let name = world.symbol(MENU_BUTTON_PART).map(|s| s.0);
    let Some(c) = world
        .get::<UiPart>(e)
        .filter(|p| Some(p.part) == name)
        .and_then(|p| p.owner)
        .filter(|&c| world.get::<UiTabContainer>(c).is_some())
    else {
        return false;
    };
    let left = world.symbol_name(luna_ecs::Symbol(r.code)) == Some("Left");
    if r.kind != INPUT_MOUSE_BUTTON || r.flags & INPUT_PRESSED == 0 || !left {
        return false;
    }
    let t = tc(world, c);
    let Some(popup) = t.popup.filter(|&p| world.contains(p)) else {
        return false;
    };
    let cause = if r.cause == luna_platform_module::INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    };
    let ev = events::event(world, "pre_popup_pressed", cause, c);
    events::emit(world, ev, &[]);
    let g = world.get::<UiGlobal>(e).map_or(IDENTITY, |g| g.xform);
    let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let psize = world.get::<UiWindow>(popup).map_or([0.0; 2], |w| w.size);
    let rtl = world
        .get::<UiGlobal>(c)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0);
    let x = g[4] + if rtl { 0.0 } else { size[0] - psize[0] };
    let y = if t.tabs_position == POSITION_BOTTOM {
        g[5] - psize[1]
    } else {
        g[5] + size[1]
    };
    let _ = popup_window(world, popup, [x, y, psize[0], psize[1]]);
    true
}

fn popup_window(world: &mut World, w: Entity, rect: [f32; 4]) -> Result<(), String> {
    crate::overlay::popup(world, w, rect)
}

// ---------------------------------------------------------------------------------------------
// Layout.

/// What a tab container's layout reads: its bar, menu button and theme.
#[derive(Clone, Debug, PartialEq)]
pub struct Tc {
    pub tabs_visible: bool,
    pub bottom: bool,
    pub tabs: usize,
    pub bar: Option<Entity>,
    bar_min: [f32; 2],
    bar_desired: [f32; 2],
    menu: Option<(Entity, [f32; 2], [f32; 2])>,
    /// `tabbar_background` and `panel` margins: left, top, right, bottom.
    bg: [f32; 4],
    panel: [f32; 4],
    side: f32,
    alignment: u8,
    /// The largest minimum and desired size of the hidden pages, when they count.
    hidden: Option<([f32; 2], [f32; 2])>,
}

fn margins(world: &World, e: Entity, name: &str) -> [f32; 4] {
    let b = value(world, e, DATA_STYLEBOX, name).entity();
    let sb = b.and_then(|b| crate::style::StyleBox::get(world, b));
    std::array::from_fn(|i| sb.map_or(0.0, |s| s.margin(i)))
}

impl Tc {
    pub fn of(world: &World, c: Entity, t: &UiTabContainer) -> Tc {
        let bar = part(world, c, TAB_BAR_PART);
        let tabs = bar.map_or(0, |b| tab_list(world, b).len());
        let m = |e: Option<Entity>| e.and_then(|e| world.get::<UiMeasure>(e).copied());
        let bm = m(bar).unwrap_or_default();
        let menu = part(world, c, MENU_BUTTON_PART)
            .filter(|&b| visible(world, b))
            .map(|b| {
                let bm = m(Some(b)).unwrap_or_default();
                (b, bm.min, bm.desired)
            });
        let hidden = t.use_hidden_tabs_for_min_size.then(|| {
            let kids: Vec<_> = pages(world, c)
                .into_iter()
                .filter(|&p| !visible(world, p))
                .map(|p| layout::arrangers::kid(world, p))
                .collect();
            (
                layout::arrangers::largest(&kids, |k| k.bound_min()),
                layout::arrangers::largest(&kids, |k| k.measure.desired),
            )
        });
        Tc {
            tabs_visible: t.tabs_visible,
            bottom: t.tabs_position == POSITION_BOTTOM,
            tabs,
            bar,
            bar_min: bm.min,
            bar_desired: bm.desired,
            menu,
            bg: margins(world, c, "tabbar_background"),
            panel: margins(world, c, "panel"),
            side: value(world, c, DATA_CONSTANT, "side_margin").int() as f32,
            alignment: bar.map_or(ALIGNMENT_LEFT, |b| get_bar(world, b).alignment),
            hidden,
        }
    }

    /// Godot's `_get_tab_height`: the bar's height within the `tabbar_background` margins.
    pub fn header(&self) -> f32 {
        if self.tabs_visible && self.tabs > 0 {
            self.bar_min[1] + self.bg[SIDE_TOP] + self.bg[SIDE_BOTTOM]
        } else {
            0.0
        }
    }

    fn side_counts(&self) -> bool {
        self.side > 0.0
            && self.alignment != ALIGNMENT_CENTER
            && (self.alignment != ALIGNMENT_RIGHT || self.menu.is_none())
    }

    /// Godot's `_get_minimum_size` (and with `desired`, its desired size).
    pub fn measure(&self, kids: &[layout::arrangers::Kid]) -> ([f32; 2], [f32; 2]) {
        let size = |desired: bool| {
            let mut ms = [0.0f32; 2];
            if self.tabs_visible {
                ms = if desired {
                    self.bar_desired
                } else {
                    self.bar_min
                };
                ms[0] += self.bg[SIDE_LEFT] + self.bg[SIDE_RIGHT];
                ms[1] += self.bg[SIDE_TOP] + self.bg[SIDE_BOTTOM];
                if let Some((_, min, des)) = self.menu {
                    ms[0] += if desired { des[0] } else { min[0] };
                }
                if self.side_counts() {
                    ms[0] += self.side;
                }
            }
            let mut largest = if desired {
                layout::arrangers::largest(kids, |k| k.measure.desired)
            } else {
                layout::arrangers::largest(kids, |k| k.bound_min())
            };
            if let Some((min, des)) = self.hidden {
                let h = if desired { des } else { min };
                largest = [largest[0].max(h[0]), largest[1].max(h[1])];
            }
            let panel = [
                self.panel[SIDE_LEFT] + self.panel[SIDE_RIGHT],
                self.panel[SIDE_TOP] + self.panel[SIDE_BOTTOM],
            ];
            ms[1] += largest[1];
            ms[0] = ms[0].max(largest[0] + panel[0]);
            ms[1] += panel[1];
            ms
        };
        (size(false), size(true))
    }

    /// The current page fills the panel's inside on the side away from the bar.
    pub fn slots(&self, size: [f32; 2], kids: &[layout::arrangers::Kid]) -> Vec<UiRect> {
        let h = if self.tabs_visible {
            self.header()
        } else {
            0.0
        };
        let [l, t, r, b] = self.panel;
        let top = if self.bottom { 0.0 } else { h };
        let slot = UiRect {
            position: [l, top + t],
            size: [size[0] - l - r, size[1] - h - t - b],
        };
        vec![slot; kids.len()]
    }

    /// The maximum less the header and the panel.
    pub fn inner_less(&self) -> [f32; 2] {
        let h = if self.tabs_visible {
            self.bar_min[1] + self.bg[SIDE_TOP] + self.bg[SIDE_BOTTOM]
        } else {
            0.0
        };
        [
            self.panel[SIDE_LEFT] + self.panel[SIDE_RIGHT],
            self.panel[SIDE_TOP] + self.panel[SIDE_BOTTOM] + h,
        ]
    }

    /// The bar's and the menu button's rects (Godot's header container and its children).
    pub fn place_parts(&self, size: [f32; 2], rtl: bool) -> Vec<(Entity, UiRect)> {
        let Some(bar) = self.bar else {
            return vec![];
        };
        let [bl, bt, br, bb] = self.bg;
        let (mut left, mut right) = (bl, br);
        if self.tabs > 0 {
            let side = |s: &mut f32| *s += self.side;
            match self.alignment {
                ALIGNMENT_LEFT => side(if rtl { &mut right } else { &mut left }),
                ALIGNMENT_RIGHT if self.menu.is_none() => {
                    side(if rtl { &mut left } else { &mut right })
                }
                _ => {}
            }
        }
        let h = self.header();
        let (top, bottom) = if self.bottom {
            (size[1] - h + bt, size[1] - bb)
        } else {
            (bt, h - bb)
        };
        let height = (bottom - top).max(0.0);
        let width = (size[0] - left - right).max(0.0);
        let mut out = Vec::new();
        let mut bar_rect = UiRect {
            position: [left, top],
            size: [width, height],
        };
        if let Some((menu, min, _)) = self.menu {
            let w = min[0].min(width);
            bar_rect.size[0] = width - w;
            let x = if rtl { left } else { left + width - w };
            if rtl {
                bar_rect.position[0] += w;
            }
            out.push((
                menu,
                UiRect {
                    position: [x, top],
                    size: [w, height],
                },
            ));
        }
        out.push((bar, bar_rect));
        out
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing.

/// Each tab container's `draw` blob: the `tabbar_background` box behind the bar and the `panel`
/// box behind the page (over everything when the bar is hidden).
pub(crate) fn paint(world: &mut World) {
    let id = world.register_blob(DRAW_BLOB);
    for (c, t) in all::<UiTabContainer>(world) {
        if world.get::<UiNode>(c).is_none() {
            continue;
        }
        let size = world.get::<UiRect>(c).map_or([0.0; 2], |r| r.size);
        let mut l = DrawList::new();
        let sb = |name: &str| value(world, c, DATA_STYLEBOX, name).entity();
        if !t.tabs_visible {
            if let Some(p) = sb("panel") {
                l.style_box(p, [0.0, 0.0, size[0], size[1]]);
            }
        } else {
            let h = Tc::of(world, c, &t).header();
            let top = t.tabs_position == POSITION_TOP;
            let y = if top { 0.0 } else { size[1] - h };
            if let Some(bg) = sb("tabbar_background") {
                l.style_box(bg, [0.0, y, size[0], h]);
            }
            if let Some(p) = sb("panel") {
                let y = if top { h } else { 0.0 };
                l.style_box(p, [0.0, y, size[0], size[1] - h]);
            }
        }
        let bytes = l.to_bytes();
        if world.blob(c, id) != Some(&bytes[..]) {
            world.set_blob(c, id, bytes);
        }
    }
}
