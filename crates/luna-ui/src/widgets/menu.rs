//! Popup menus (`popup_menu`, Godot's PopupMenu): a popup window whose `menu_item` children are
//! its items, one row each, with check and radio boxes, icons, accelerators, separators and
//! cascading submenus.
//!
//! An item's text is its `luna-ui::text` blob, shown by a label part `text`; its accelerator
//! (from `accel` or its shortcut) by a label part `accel`. Before each layout `sync` keeps the
//! parts (text, colour by state, place in the row), links each submenu to the item opening it
//! (`UiWindow::owner`) and runs the submenu timers. The menu's arranger stacks the visible items
//! inside its `panel` box with Godot's metrics; `drawing` paints the panel, the hover box,
//! separators, check boxes, icons and submenu arrows.
//!
//! Input reaches the menu holding the window focus before the nodes do (Godot's
//! `_input_from_window`): `ui_up` / `ui_down` move the highlight, `ui_right` / `ui_accept` open a
//! submenu, `ui_left` closes one, `ui_accept` and a button release activate an item, typed
//! characters search item texts, and pointer motion highlights the item under it.

use luna_ecs::{Entity, Registry, Symbol, component};
use luna_platform::InputEvent as Device;
use luna_platform_module::{
    INPUT_GAMEPAD_AXIS, INPUT_GAMEPAD_BUTTON, INPUT_KEY, INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED,
    INPUT_PRESSED, InputEvent, PointerState,
};

use crate::draw::DrawList;
use crate::draw::texture_size;
use crate::events::{CAUSE_API, emit, event};
use crate::overlay::*;
use crate::style::{
    DATA_COLOR, DATA_CONSTANT, DATA_FONT, DATA_FONT_SIZE, DATA_ICON, DATA_STYLEBOX, StyleBox,
    ThemeValue, value,
};
use crate::text::{TEXT_BLOB, UiLabel};
use crate::*;

/// `UiMenuItem::checkable` values.
pub const CHECKABLE_NONE: u8 = 0;
pub const CHECKABLE_CHECK_BOX: u8 = 1;
pub const CHECKABLE_RADIO: u8 = 2;

/// Part name of the label showing a menu item's text.
pub const ITEM_TEXT_PART: &str = "text";
/// Part name of the label showing a menu item's accelerator.
pub const ITEM_ACCEL_PART: &str = "accel";
/// Blob of a menu item: data the game attaches to it (Godot's item metadata).
pub const METADATA_BLOB: &str = "luna-ui::metadata";
/// Blob of a menu: the typed search text.
const SEARCH_BLOB: &str = "luna-ui::menu_search";

/// Typed characters further apart than this start a new search (Godot's
/// `gui/timers/incremental_search_max_interval_msec`).
const SEARCH_INTERVAL: f64 = 2.0;
/// How long a submenu's closing is suspended while the pointer heads for it.
const CLOSE_SUSPENDED: f64 = 0.5;
/// A release this soon after a menu opened under a held button does not activate.
const GRAB_CLICK: f64 = 0.4;

component! {
    /// A popup menu's configuration (Godot's PopupMenu properties).
    pub struct UiMenu {
        pub submenu_popup_delay: f32,
        pub allow_search: bool,
        pub hide_on_item_selection: bool,
        pub hide_on_checkable_item_selection: bool,
        pub hide_on_state_item_selection: bool,
        pub shrink_width: bool,
        pub shrink_height: bool,
    }
}

impl Default for UiMenu {
    fn default() -> Self {
        UiMenu {
            submenu_popup_delay: 0.2,
            allow_search: true,
            hide_on_item_selection: true,
            hide_on_checkable_item_selection: true,
            hide_on_state_item_selection: false,
            shrink_width: true,
            shrink_height: true,
        }
    }
}

component! {
    /// Routes item and submenu shortcuts through a popup menu with a visible window owner.
    /// This works when the popup is closed. Set `disabled` to block routing through the owner.
    #[derive(Default)]
    pub struct UiMenuAccelerators { pub disabled: bool }
}

component! {
    /// A popup menu's state, written by `luna.ui`. `focused` is the highlighted item (index, -1
    /// none); `active_submenu` the item whose submenu is open; `submenu_over` the submenu item
    /// the timer runs for; `index` this menu's item in its parent menu while open as a submenu.
    /// Times are `Time::elapsed` seconds (below 0: the timer is stopped).
    pub struct UiMenuState {
        pub submenu_since: f64,
        pub suspend_since: f64,
        pub exited_at: f64,
        pub search_at: f64,
        pub popup_at: f64,
        pub autohide: [f32; 8],
        pub target: [f32; 4],
        pub last_submenu_at: [f32; 2],
        pub last_at: [f32; 2],
        pub focused: i32,
        pub submenu_over: i32,
        pub active_submenu: i32,
        pub index: i32,
        pub initial_mask: u32,
        pub pad: u32,
        pub open: bool,
        pub grabbed: bool,
        pub keyboard: bool,
        pub inside: bool,
        pub was_suspended: bool,
        pub tested: bool,
        pub target_left: bool,
    }
}

impl Default for UiMenuState {
    fn default() -> Self {
        UiMenuState {
            submenu_since: -1.0,
            suspend_since: -1.0,
            exited_at: -1.0,
            search_at: -1.0,
            popup_at: 0.0,
            autohide: [0.0; 8],
            target: [0.0; 4],
            last_submenu_at: [0.0; 2],
            last_at: [f32::NAN; 2],
            focused: -1,
            submenu_over: -1,
            active_submenu: -1,
            index: -1,
            initial_mask: 0,
            pad: 0,
            open: false,
            grabbed: false,
            keyboard: false,
            inside: false,
            was_suspended: false,
            tested: false,
            target_left: false,
        }
    }
}

component! {
    /// An item of the popup menu it is a child of (Godot's PopupMenu item). `id` below 0 makes
    /// the item report its index. `checkable` is `CHECKABLE_*`; `max_states` above 0 makes it a
    /// multistate item. `accel` is the symbol of a key binding (`ctrl+s`) shown and matched
    /// unless `shortcut` (a `UiShortcutDef` entity) is set. `submenu` is a `popup_menu` window
    /// it opens. Its text is its `luna-ui::text` blob, its tooltip its `luna-ui::tooltip` blob.
    pub struct UiMenuItem {
        pub icon: Option<Entity>,
        pub shortcut: Option<Entity>,
        pub submenu: Option<Entity>,
        pub id: i64,
        #[color(srgb)] pub icon_modulate: [f32; 4],
        pub accel: u32,
        pub icon_max_width: i32,
        pub indent: i32,
        pub max_states: i32,
        pub state: i32,
        pub checkable: u8,
        pub checked: bool,
        pub separator: bool,
        pub disabled: bool,
        pub shortcut_disabled: bool,
        pub shortcut_global: bool,
        pub allow_echo: bool,
    }
}

impl Default for UiMenuItem {
    fn default() -> Self {
        UiMenuItem {
            icon: None,
            shortcut: None,
            submenu: None,
            id: -1,
            icon_modulate: [1.0; 4],
            accel: 0,
            icon_max_width: 0,
            indent: 0,
            max_states: 0,
            state: 0,
            checkable: CHECKABLE_NONE,
            checked: false,
            separator: false,
            disabled: false,
            shortcut_disabled: false,
            shortcut_global: false,
            allow_echo: false,
        }
    }
}

component! {
    /// What a menu item's row shows, written by `luna.ui` so the row repaints when it changes:
    /// whether it is lit and its menu's gutters (widest icon, check box width, whether any item
    /// has a check box, compact).
    #[derive(Default)]
    pub struct UiMenuRow { pub gutters: [f32; 4], pub lit: bool }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiMenuRow>();
    registry.register::<UiMenu>();
    registry.register::<UiMenuAccelerators>();
    registry.register::<UiMenuState>();
    registry.register::<UiMenuItem>();
    registry.register_blob(METADATA_BLOB);
    registry.register_blob(SEARCH_BLOB);
}

/// Defines the kinds `popup_menu` and `menu_item` when they are missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "popup_menu", "PopupMenu") {
        let root = UiRoot {
            kind: ROOT_WINDOW,
            layer: WINDOW_LAYER,
            ..UiRoot::default()
        };
        let window = UiWindow {
            flags: WINDOW_BORDERLESS | WINDOW_RESIZE_DISABLED | WINDOW_POPUP | WINDOW_TRANSPARENT,
            wrap_controls: true,
            ..UiWindow::default()
        };
        let hidden = UiCanvas {
            visible: false,
            ..UiCanvas::default()
        };
        registry.insert(e, (root, window, hidden, UiPopup {}));
        registry.insert(e, (UiMenu::default(), UiMenuState::default()));
    }
    if let Some(e) = kinds::define(registry, "menu_item", "PopupMenu") {
        let mouse = UiMouse {
            filter: MOUSE_STOP,
            ..UiMouse::default()
        };
        registry.insert(e, (UiMenuItem::default(), mouse));
    }
}

const MENU_ITEMS: &[(u8, &str)] = &[
    (DATA_STYLEBOX, "panel"),
    (DATA_STYLEBOX, "hover"),
    (DATA_STYLEBOX, "separator"),
    (DATA_STYLEBOX, "labeled_separator_left"),
    (DATA_STYLEBOX, "labeled_separator_right"),
    (DATA_FONT, "font"),
    (DATA_FONT, "font_separator"),
    (DATA_FONT_SIZE, "font_size"),
    (DATA_FONT_SIZE, "font_separator_size"),
    (DATA_COLOR, "font_color"),
    (DATA_COLOR, "font_hover_color"),
    (DATA_COLOR, "font_disabled_color"),
    (DATA_COLOR, "font_accelerator_color"),
    (DATA_COLOR, "font_outline_color"),
    (DATA_COLOR, "font_separator_color"),
    (DATA_COLOR, "font_separator_outline_color"),
    (DATA_CONSTANT, "v_separation"),
    (DATA_CONSTANT, "h_separation"),
    (DATA_CONSTANT, "indent"),
    (DATA_CONSTANT, "item_start_padding"),
    (DATA_CONSTANT, "item_end_padding"),
    (DATA_CONSTANT, "icon_max_width"),
    (DATA_CONSTANT, "gutter_compact"),
    (DATA_CONSTANT, "outline_size"),
    (DATA_CONSTANT, "separator_outline_size"),
    (DATA_ICON, "checked"),
    (DATA_ICON, "checked_disabled"),
    (DATA_ICON, "unchecked"),
    (DATA_ICON, "unchecked_disabled"),
    (DATA_ICON, "radio_checked"),
    (DATA_ICON, "radio_checked_disabled"),
    (DATA_ICON, "radio_unchecked"),
    (DATA_ICON, "radio_unchecked_disabled"),
    (DATA_ICON, "submenu"),
    (DATA_ICON, "submenu_mirrored"),
];

/// The theme items a popup menu and its items read.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    (registry.get::<UiMenu>(e).is_some() || registry.get::<UiMenuItem>(e).is_some())
        .then_some(MENU_ITEMS)
}

fn now(registry: &Registry) -> f64 {
    let core = registry.find_singleton(luna_ecs::CORE);
    core.and_then(|c| registry.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.elapsed)
}

fn int(registry: &Registry, e: Entity, name: &str) -> i32 {
    value(registry, e, DATA_CONSTANT, name).int()
}

fn icon(registry: &Registry, e: Entity, name: &str) -> Option<Entity> {
    value(registry, e, DATA_ICON, name).entity()
}

fn tex_size(registry: &Registry, t: Option<Entity>) -> [f32; 2] {
    texture_size(registry, t).map(|v| v as f32)
}

/// Style box `name` of `e` and its margins (left, top, right, bottom).
fn style_box(registry: &Registry, e: Entity, name: &str) -> (Option<Entity>, [f32; 4]) {
    let b = value(registry, e, DATA_STYLEBOX, name).entity();
    let sb = b.and_then(|b| StyleBox::get(registry, b));
    (
        b,
        std::array::from_fn(|s| sb.map_or(0.0, |sb| sb.margin(s))),
    )
}

fn box_min_h(registry: &Registry, e: Entity, name: &str) -> f32 {
    let (_, m) = style_box(registry, e, name);
    m[1] + m[3]
}

fn is_rtl(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

fn state(registry: &Registry, m: Entity) -> UiMenuState {
    registry.get::<UiMenuState>(m).copied().unwrap_or_default()
}

fn set_state(registry: &mut Registry, m: Entity, s: UiMenuState) {
    if registry.get::<UiMenuState>(m) != Some(&s) {
        registry.insert(m, (s,));
    }
}

fn edit_state(registry: &mut Registry, m: Entity, f: impl FnOnce(&mut UiMenuState)) {
    let mut s = state(registry, m);
    f(&mut s);
    set_state(registry, m, s);
}

fn item_of(registry: &Registry, i: Entity) -> UiMenuItem {
    registry.get::<UiMenuItem>(i).copied().unwrap_or_default()
}

/// Whether `m` is a popup menu window.
pub fn is_menu(registry: &Registry, m: Entity) -> bool {
    registry.contains(m)
        && registry.get::<UiMenu>(m).is_some()
        && registry.get::<UiNode>(m).is_some()
}

/// The items of popup menu `m`, in order (Godot's item indices).
pub fn menu_items(registry: &Registry, m: Entity) -> Vec<Entity> {
    let kids = tree::children(registry, m);
    kids.into_iter()
        .filter(|&k| registry.get::<UiMenuItem>(k).is_some())
        .collect()
}

fn shown_item(registry: &Registry, i: Entity) -> bool {
    registry.get::<UiCanvas>(i).is_none_or(|c| c.visible)
}

/// The id item `i` reports: its own, or its index when below 0.
fn reported_id(registry: &Registry, m: Entity, i: Entity) -> i64 {
    let id = item_of(registry, i).id;
    if id >= 0 {
        id
    } else {
        index_of(registry, m, i).map_or(-1, |x| x as i64)
    }
}

fn index_of(registry: &Registry, m: Entity, i: Entity) -> Option<usize> {
    menu_items(registry, m).iter().position(|&x| x == i)
}

/// The menu whose item opened submenu `m` (through `UiWindow::owner`).
pub fn parent_menu(registry: &Registry, m: Entity) -> Option<Entity> {
    let owner = registry.get::<UiWindow>(m)?.owner?;
    let item = registry.get::<UiMenuItem>(owner)?;
    let p = tree::parent(registry, owner)?;
    (item.submenu == Some(m) && is_menu(registry, p)).then_some(p)
}

fn shown(registry: &Registry, w: Entity) -> bool {
    registry.contains(w) && is_shown(registry, w)
}

/// What `e` shows: its bound text, else its `luna-ui::text` blob.
fn text_of(registry: &Registry, e: Entity) -> String {
    text::shown(registry, e)
}

// --- Items -------------------------------------------------------------------------------------

fn changed(registry: &mut Registry, m: Entity) {
    let ev = event(registry, "menu_changed", CAUSE_API, m);
    emit(registry, ev, &[]);
}

fn menu_of(registry: &Registry, m: Entity) -> Result<(), String> {
    if is_menu(registry, m) {
        Ok(())
    } else {
        Err(format!("entity {} is no popup menu", m.to_bits()))
    }
}

/// Adds an item showing `text` (plain, or a message it binds) to popup menu `m` (Godot's
/// `add_item`); `id` below 0 becomes the item's index. Emits `menu_changed`.
pub fn add_item(
    registry: &mut Registry,
    m: Entity,
    text: impl Into<luna_i18n::Text>,
    id: i64,
) -> Result<Entity, String> {
    menu_of(registry, m)?;
    let id = if id < 0 {
        menu_items(registry, m).len() as i64
    } else {
        id
    };
    let i = spawn(registry, "menu_item", Some(m))?;
    registry.get_mut::<UiMenuItem>(i).unwrap().id = id;
    text::set_text(registry, i, text);
    changed(registry, m);
    Ok(i)
}

/// Adds a check-box (`CHECKABLE_CHECK_BOX`) or radio (`CHECKABLE_RADIO`) item.
pub fn add_check_item(
    registry: &mut Registry,
    m: Entity,
    text: impl Into<luna_i18n::Text>,
    id: i64,
    checkable: u8,
) -> Result<Entity, String> {
    let i = add_item(registry, m, text, id)?;
    registry.get_mut::<UiMenuItem>(i).unwrap().checkable = checkable;
    Ok(i)
}

/// Adds a separator, labelled by `text` when not empty; its id stays `id` (Godot keeps -1).
pub fn add_separator(
    registry: &mut Registry,
    m: Entity,
    text: impl Into<luna_i18n::Text>,
    id: i64,
) -> Result<Entity, String> {
    menu_of(registry, m)?;
    let i = spawn(registry, "menu_item", Some(m))?;
    let it = registry.get_mut::<UiMenuItem>(i).unwrap();
    it.id = id;
    it.separator = true;
    text::set_text(registry, i, text);
    changed(registry, m);
    Ok(i)
}

/// Adds an item opening popup menu `submenu`; the submenu belongs to the item from then on.
pub fn add_submenu_item(
    registry: &mut Registry,
    m: Entity,
    text: impl Into<luna_i18n::Text>,
    submenu: Entity,
    id: i64,
) -> Result<Entity, String> {
    menu_of(registry, submenu)?;
    if submenu == m {
        return Err("a menu cannot be its own submenu".into());
    }
    let i = add_item(registry, m, text, id)?;
    registry.get_mut::<UiMenuItem>(i).unwrap().submenu = Some(submenu);
    registry.get_mut::<UiWindow>(submenu).unwrap().owner = Some(i);
    Ok(i)
}

/// Removes item `index` of popup menu `m` (its submenu stays); emits `menu_changed`.
pub fn remove_item(registry: &mut Registry, m: Entity, index: usize) -> Result<(), String> {
    menu_of(registry, m)?;
    let items = menu_items(registry, m);
    let i = *items
        .get(index)
        .ok_or_else(|| format!("menu {} has no item {index}", m.to_bits()))?;
    if let Some(s) = item_of(registry, i)
        .submenu
        .filter(|&s| registry.contains(s))
        && let Some(w) = registry.get_mut::<UiWindow>(s)
        && w.owner == Some(i)
    {
        w.owner = None;
    }
    registry.despawn(i);
    changed(registry, m);
    Ok(())
}

/// Removes every item of popup menu `m`; emits `menu_changed`.
pub fn clear_menu(registry: &mut Registry, m: Entity) -> Result<(), String> {
    menu_of(registry, m)?;
    while !menu_items(registry, m).is_empty() {
        remove_item(registry, m, 0)?;
    }
    Ok(())
}

/// The index of the first item of `m` with `id` (Godot's `get_item_index`).
pub fn item_index(registry: &Registry, m: Entity, id: i64) -> Option<usize> {
    menu_items(registry, m)
        .into_iter()
        .position(|i| item_of(registry, i).id == id)
}

/// Highlights item `index` of `m` (`None` clears), emitting nothing (Godot's
/// `set_focused_item`).
pub fn set_focused_item(
    registry: &mut Registry,
    m: Entity,
    index: Option<usize>,
) -> Result<(), String> {
    menu_of(registry, m)?;
    let n = menu_items(registry, m).len();
    let focused = match index {
        Some(x) if x >= n => return Err(format!("menu {} has no item {x}", m.to_bits())),
        Some(x) => x as i32,
        None => -1,
    };
    edit_state(registry, m, |s| s.focused = focused);
    Ok(())
}

/// The highlighted item of `m` (Godot's `get_focused_item`).
pub fn focused_item(registry: &Registry, m: Entity) -> Option<usize> {
    let f = state(registry, m).focused;
    (f >= 0).then_some(f as usize)
}

/// Flips a check item; a multistate item steps to its next state, wrapping to 0 (Godot's
/// `toggle_item_checked` and `toggle_item_multistate`). Emits nothing.
pub fn toggle_item(registry: &mut Registry, item: Entity) {
    if let Some(it) = registry.get_mut::<UiMenuItem>(item) {
        if it.max_states > 0 {
            it.state = (it.state + 1) % it.max_states;
        } else {
            it.checked = !it.checked;
        }
    }
}

// --- Metrics -----------------------------------------------------------------------------------

/// What a menu's rows share: the gutters before the text and the theme's spacings.
struct Gutters {
    icon_max: f32,
    check_w: f32,
    has_check: bool,
    compact: bool,
    h_sep: f32,
    v_sep: i32,
    start: f32,
    end: f32,
    indent: f32,
}

impl Gutters {
    fn of(registry: &Registry, m: Entity, items: &[Entity]) -> Gutters {
        let mut g = Gutters {
            icon_max: 0.0,
            check_w: 0.0,
            has_check: false,
            compact: int(registry, m, "gutter_compact") != 0,
            h_sep: int(registry, m, "h_separation") as f32,
            v_sep: int(registry, m, "v_separation"),
            start: int(registry, m, "item_start_padding") as f32,
            end: int(registry, m, "item_end_padding") as f32,
            indent: int(registry, m, "indent") as f32,
        };
        for &i in items {
            let it = item_of(registry, i);
            if it.separator || !shown_item(registry, i) {
                continue;
            }
            g.icon_max = g.icon_max.max(icon_size(registry, m, &it)[0]);
            if it.checkable != CHECKABLE_NONE {
                g.has_check = true;
                if it.icon.is_some() {
                    g.compact = false;
                }
            }
        }
        if g.has_check {
            for n in [
                "checked",
                "radio_checked",
                "checked_disabled",
                "radio_checked_disabled",
                "unchecked",
                "radio_unchecked",
                "unchecked_disabled",
                "radio_unchecked_disabled",
            ] {
                g.check_w = g.check_w.max(tex_size(registry, icon(registry, m, n))[0]);
            }
        }
        g
    }

    /// The width of the gutters before an item's text.
    fn width(&self) -> f32 {
        if self.compact {
            return self.icon_max.max(self.check_w) + self.h_sep;
        }
        let icon = if self.icon_max > 0.0 {
            self.icon_max + self.h_sep
        } else {
            0.0
        };
        let check = if self.has_check {
            self.check_w + self.h_sep
        } else {
            0.0
        };
        icon + check
    }
}

/// Item `it`'s icon size, shrunk to the narrower of the theme's and its own `icon_max_width`
/// keeping its aspect (Godot's `_get_item_icon_size`).
fn icon_size(registry: &Registry, m: Entity, it: &UiMenuItem) -> [f32; 2] {
    let mut s = tex_size(registry, it.icon);
    let mut max = int(registry, m, "icon_max_width").max(0);
    if it.icon_max_width > 0 && (max == 0 || it.icon_max_width < max) {
        max = it.icon_max_width;
    }
    if max > 0 && s[0] > max as f32 {
        s[1] = s[1] * max as f32 / s[0];
        s[0] = max as f32;
    }
    s
}

/// The label part `part` of item `i`.
fn part(registry: &Registry, i: Entity, part: &str) -> Option<Entity> {
    let name = registry.symbol(part)?.0;
    let kids = tree::children(registry, i);
    kids.into_iter().find(|&k| {
        registry
            .get::<UiPart>(k)
            .is_some_and(|p| p.owner == Some(i) && p.part == name)
    })
}

/// The measured size of item `i`'s label part `name` (zero while it is hidden).
fn part_size(registry: &Registry, i: Entity, name: &str) -> [f32; 2] {
    let Some(p) = part(registry, i, name).filter(|&p| shown_item(registry, p)) else {
        return [0.0; 2];
    };
    registry.get::<UiMeasure>(p).map_or([0.0; 2], |m| m.min)
}

/// The height of item `i`'s row without the separation (Godot's `_get_item_height`).
fn item_height(registry: &Registry, m: Entity, i: Entity) -> f32 {
    let it = item_of(registry, i);
    let mut icon_h = icon_size(registry, m, &it)[1].trunc();
    if it.checkable != CHECKABLE_NONE && !it.separator {
        let c = tex_size(registry, icon(registry, m, "checked"))[1];
        let r = tex_size(registry, icon(registry, m, "radio_checked"))[1];
        icon_h = icon_h.max(c.max(r));
    }
    let text_h = part_size(registry, i, ITEM_TEXT_PART)[1].trunc();
    let sep_h = if it.separator {
        box_min_h(registry, m, "separator")
            .max(box_min_h(registry, m, "labeled_separator_left"))
            .max(box_min_h(registry, m, "labeled_separator_right"))
    } else {
        0.0
    };
    sep_h.max(text_h).max(icon_h)
}

/// The width of item `i`'s accelerator column (0 without one).
fn accel_width(registry: &Registry, i: Entity, g: &Gutters) -> f32 {
    let w = part_size(registry, i, ITEM_ACCEL_PART)[0];
    if w > 0.0 { g.h_sep * 2.0 + w } else { 0.0 }
}

/// Indentation, text and submenu arrow of item `i`.
fn body_width(registry: &Registry, m: Entity, i: Entity, g: &Gutters) -> f32 {
    let it = item_of(registry, i);
    let mut w = it.indent as f32 * g.indent + part_size(registry, i, ITEM_TEXT_PART)[0];
    if it.submenu.is_some() {
        w += tex_size(registry, icon(registry, m, "submenu"))[0];
    }
    w
}

/// A menu item's own minimum: its row's natural width and its height with the separation.
fn item_min(registry: &Registry, i: Entity, _width: f32) -> [f32; 2] {
    let Some(m) = tree::parent(registry, i).filter(|&m| registry.get::<UiMenu>(m).is_some()) else {
        return [0.0; 2];
    };
    let g = Gutters::of(registry, m, &[i]);
    let w =
        g.start + g.width() + body_width(registry, m, i, &g) + accel_width(registry, i, &g) + g.end;
    [w, item_height(registry, m, i) + g.v_sep as f32]
}

/// The content minimum of a menu item.
pub(crate) fn measure_fn(registry: &Registry, e: Entity) -> Option<layout::MeasureFn> {
    registry.get::<UiMenuItem>(e).map(|_| layout::MeasureFn {
        min: item_min,
        height_for_width: false,
    })
}

/// A popup menu's arrangement: its items stacked inside its `panel` box, one row each of the
/// item's height plus the theme's `v_separation` (Godot's `_get_contents_minimum_size` and
/// `_draw_items`).
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    /// The `panel` box's margins (left, top, right, bottom).
    pub panel: [f32; 4],
    pub min: [f32; 2],
}

impl Menu {
    pub fn of(registry: &Registry, m: Entity) -> Menu {
        let (_, panel) = style_box(registry, m, "panel");
        let items: Vec<Entity> = menu_items(registry, m)
            .into_iter()
            .filter(|&i| shown_item(registry, i))
            .collect();
        let g = Gutters::of(registry, m, &items);
        let (mut body, mut accel, mut height) = (0.0f32, 0.0f32, 0.0f32);
        for &i in &items {
            body = body.max(body_width(registry, m, i, &g));
            accel = accel.max(accel_width(registry, i, &g));
            height += item_height(registry, m, i) + g.v_sep as f32;
        }
        // Godot reserves the check gutter's width in compact mode even without check items.
        let check = tex_size(registry, icon(registry, m, "checked"))[0]
            .max(tex_size(registry, icon(registry, m, "radio_checked"))[0]);
        let gutter = if g.compact {
            g.icon_max.max(check) + g.h_sep
        } else {
            let icon = if g.icon_max > 0.0 {
                g.icon_max + g.h_sep
            } else {
                0.0
            };
            icon + if g.has_check { check + g.h_sep } else { 0.0 }
        };
        let width = g.start + body + accel + g.end + gutter;
        let min = [
            panel[0] + panel[2] + width,
            (panel[1] + panel[3] + height).ceil(),
        ];
        Menu { panel, min }
    }

    pub fn measure(&self) -> ([f32; 2], [f32; 2]) {
        (self.min, self.min)
    }

    /// Each item gets a row as wide as the inside of the panel.
    pub fn slots(
        &self,
        size: [f32; 2],
        me: &layout::arrangers::Me,
        kids: &[layout::arrangers::Kid],
    ) -> Vec<UiRect> {
        let [l, t, r, _] = self.panel;
        let mut y = t;
        kids.iter()
            .map(|k| {
                let h = k.measure.min[1];
                let rect = UiRect {
                    position: [if me.rtl { r } else { l }, y],
                    size: [(size[0] - l - r).max(0.0), h],
                };
                y += h;
                rect
            })
            .collect()
    }
}

// --- Sync --------------------------------------------------------------------------------------

/// Spawns label part `name` of item `i`.
fn spawn_part(registry: &mut Registry, i: Entity, name: &str) -> Entity {
    let l = spawn(registry, "label", Some(i)).expect("a menu item is a node");
    registry.get_mut::<UiNode>(l).unwrap().flags |= NODE_PART;
    let part = registry.intern(name).0;
    registry.insert(
        l,
        (UiPart {
            owner: Some(i),
            part,
        },),
    );
    l
}

fn set_visible(registry: &mut Registry, e: Entity, on: bool) {
    if let Some(&c) = registry.get::<UiCanvas>(e).filter(|c| c.visible != on) {
        registry.insert(e, (UiCanvas { visible: on, ..c },));
    }
}

/// Godot's accelerator text of a binding (`ctrl+s` → `Ctrl+S`), the modifiers' names in the
/// active language.
fn binding_text(registry: &Registry, binding: &str) -> String {
    let apple = luna_platform::command_is_meta();
    let key = |name: &str| text::message(registry, name, luna_i18n::Args::default());
    let parts: Vec<String> = binding
        .split('+')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let p = p.trim_start_matches("code:").trim_start_matches("Key");
            match p {
                "ctrl" => key("ui.key.ctrl"),
                "shift" => key("ui.key.shift"),
                "alt" => key("ui.key.alt"),
                "meta" => key("ui.key.meta"),
                "cmd" if apple => key("ui.key.command"),
                "cmd" => key("ui.key.ctrl"),
                k if k.chars().count() == 1 => k.to_uppercase(),
                k => k.to_string(),
            }
        })
        .collect();
    parts.join("+")
}

/// The accelerator text of item `it`: its shortcut's first input, else its `accel` (Godot's
/// `_get_accel_text`).
fn accel_text(registry: &mut Registry, it: &UiMenuItem) -> String {
    if let Some(s) = it.shortcut.filter(|&s| registry.contains(s)) {
        let blob = registry.register_blob(input::SHORTCUT_EVENTS);
        let events =
            String::from_utf8_lossy(registry.blob(s, blob).unwrap_or_default()).into_owned();
        return events
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map_or(String::new(), |b| binding_text(registry, b));
    }
    if it.accel != 0 {
        let name = registry
            .symbol_name(Symbol(it.accel))
            .unwrap_or("")
            .to_string();
        return binding_text(registry, &name);
    }
    String::new()
}

/// Whether item index `x` shows highlighted: the focused item while no submenu is open, or the
/// item whose submenu is open.
fn highlighted(s: &UiMenuState, x: usize) -> bool {
    let x = x as i32;
    (s.active_submenu == -1 && s.focused == x) || s.active_submenu == x
}

/// Keeps item `i`'s label parts: their text, colour and place in the row.
fn sync_item(
    registry: &mut Registry,
    m: Entity,
    i: Entity,
    x: usize,
    g: &Gutters,
    s: &UiMenuState,
) {
    let it = item_of(registry, i);
    let text_id = registry.register_blob(TEXT_BLOB);
    let label = part(registry, i, ITEM_TEXT_PART)
        .unwrap_or_else(|| spawn_part(registry, i, ITEM_TEXT_PART));
    let accel = part(registry, i, ITEM_ACCEL_PART)
        .unwrap_or_else(|| spawn_part(registry, i, ITEM_ACCEL_PART));
    let title = text::shown(registry, i).into_bytes();
    if registry.blob(label, text_id) != Some(&title[..]) {
        registry.set_blob(label, text_id, title.clone());
    }
    let a = if it.separator {
        String::new()
    } else {
        accel_text(registry, &it)
    };
    if registry.blob(accel, text_id) != Some(a.as_bytes()) {
        registry.set_blob(accel, text_id, a.as_bytes().to_vec());
    }
    set_visible(registry, label, !(it.separator && title.is_empty()));
    set_visible(registry, accel, !a.is_empty());
    let v2 = (g.v_sep / 2) as f32;
    let below = (g.v_sep - g.v_sep / 2) as f32;
    let left = if it.separator {
        let icon = icon_size(registry, m, &it)[0];
        if it.icon.is_some() {
            icon + g.h_sep
        } else {
            0.0
        }
    } else {
        it.indent as f32 * g.indent + g.start + g.width()
    };
    let h_align = if it.separator {
        text::ALIGN_H_CENTER
    } else {
        text::ALIGN_LEFT
    };
    for (p, offsets, align) in [
        (label, [left, v2, -g.end, -below], h_align),
        (accel, [0.0, v2, -g.end, -below], text::ALIGN_RIGHT),
    ] {
        let old = *registry.get::<UiPlace>(p).unwrap();
        let want = UiPlace {
            anchors: [0.0, 0.0, 1.0, 1.0],
            offsets,
            ..old
        };
        if want != old {
            registry.insert(p, (want,));
        }
        let old = *registry.get::<UiLabel>(p).unwrap();
        let l = UiLabel {
            h_align: align,
            v_align: text::VALIGN_CENTER,
            ..old
        };
        if l != old {
            registry.insert(p, (l,));
        }
    }
    let lit = highlighted(s, x);
    let row = UiMenuRow {
        gutters: [
            g.icon_max,
            g.check_w,
            g.has_check as u8 as f32,
            g.compact as u8 as f32,
        ],
        lit,
    };
    if registry.get::<UiMenuRow>(i) != Some(&row) {
        registry.insert(i, (row,));
    }
    let own = |dt, name| style::resolve(registry, i, dt, name, "");
    let (font, size, outline, outline_color) = if it.separator {
        (
            own(DATA_FONT, "font_separator"),
            own(DATA_FONT_SIZE, "font_separator_size"),
            own(DATA_CONSTANT, "separator_outline_size"),
            own(DATA_COLOR, "font_separator_outline_color"),
        )
    } else {
        (
            own(DATA_FONT, "font"),
            own(DATA_FONT_SIZE, "font_size"),
            own(DATA_CONSTANT, "outline_size"),
            own(DATA_COLOR, "font_outline_color"),
        )
    };
    let colour = if it.separator {
        "font_separator_color"
    } else if it.disabled {
        "font_disabled_color"
    } else if lit {
        "font_hover_color"
    } else {
        "font_color"
    };
    let accel_colour = if lit {
        "font_hover_color"
    } else {
        "font_accelerator_color"
    };
    let colours = [own(DATA_COLOR, colour), own(DATA_COLOR, accel_colour)];
    for (p, c) in [label, accel].into_iter().zip(colours) {
        let items: [(&str, ThemeValue); 5] = [
            ("font", font),
            ("font_size", size),
            ("outline_size", outline),
            ("font_outline_color", outline_color),
            ("font_color", c),
        ];
        for (name, v) in items {
            style::set_override(registry, p, name, v).expect("a label part is a node");
        }
    }
}

/// Before each layout: despawns menus whose owner is gone, keeps every menu's item parts, links
/// submenus to their items and runs the submenu timers.
pub(crate) fn sync(registry: &mut Registry) {
    // shortcut: every menu and item is visited each frame; follow change logs when menus are
    // many.
    track(registry);
    let t = now(registry);
    for (m, _) in all::<UiMenu>(registry) {
        if !registry.contains(m) || registry.get::<UiNode>(m).is_none() {
            continue;
        }
        let owner = registry.get::<UiWindow>(m).and_then(|w| w.owner);
        if owner.is_some_and(|o| !registry.contains(o)) {
            registry.despawn(m);
            continue;
        }
        timers(registry, m, t);
        let items = menu_items(registry, m);
        let g = Gutters::of(registry, m, &items);
        let s = state(registry, m);
        for (x, &i) in items.iter().enumerate() {
            sync_item(registry, m, i, x, &g, &s);
            if let Some(sub) = item_of(registry, i)
                .submenu
                .filter(|&s| is_menu(registry, s))
                && registry
                    .get::<UiWindow>(sub)
                    .is_some_and(|w| w.owner != Some(i))
            {
                registry.get_mut::<UiWindow>(sub).unwrap().owner = Some(i);
            }
        }
    }
}

/// The submenu timer opens the submenu still under the pointer; the close-suspended timer
/// closes a submenu the pointer stopped short of.
fn timers(registry: &mut Registry, m: Entity, t: f64) {
    let s = state(registry, m);
    if s.submenu_since >= 0.0 {
        let delay = registry
            .get::<UiMenu>(m)
            .map_or(0.2, |u| u.submenu_popup_delay);
        let delay = if delay <= 0.0 { 0.01 } else { delay as f64 };
        if t - s.submenu_since >= delay {
            edit_state(registry, m, |s| s.submenu_since = -1.0);
            if s.focused == s.submenu_over && s.focused >= 0 {
                activate_submenu(registry, m, s.focused as usize, false);
            }
        }
    }
    let s = state(registry, m);
    if s.suspend_since >= 0.0 && t - s.suspend_since >= CLOSE_SUSPENDED {
        edit_state(registry, m, |s| s.suspend_since = -1.0);
        let items = menu_items(registry, m);
        let sub_of = |x: i32| {
            items
                .get(x.max(0) as usize)
                .filter(|_| x >= 0)
                .and_then(|&i| item_of(registry, i).submenu)
                .filter(|&sub| shown(registry, sub))
        };
        let (over, active) = (sub_of(s.submenu_over), sub_of(s.active_submenu));
        if let Some(sub) = over {
            let at = state(registry, sub).last_at;
            close_or_suspend(registry, sub, at);
        }
        if let Some(sub) = active.filter(|&sub| shown(registry, sub)) {
            close_popup(registry, sub, HIDE_REASON_CANCELED);
        }
    }
}

/// Follows menus opening and closing: an opened menu notes when and under which held buttons it
/// opened. A closed menu drops its highlight, closes its submenus and clears its parent's
/// active submenu state.
pub(crate) fn track(registry: &mut Registry) {
    for (m, _) in all::<UiMenu>(registry) {
        if !registry.contains(m) {
            continue;
        }
        let s = state(registry, m);
        let open = is_window(registry, m) && is_shown(registry, m);
        if open && !s.open {
            let mask = registry
                .find_singleton(luna_platform_module::PLATFORM)
                .and_then(|p| registry.get::<PointerState>(p))
                .map_or(0, |p| p.buttons);
            let t = now(registry);
            edit_state(registry, m, |s| {
                s.open = true;
                s.popup_at = t;
                s.initial_mask = mask;
                s.grabbed = mask != 0;
                s.inside = false;
            });
        } else if !open && s.open {
            let index = s.index;
            edit_state(registry, m, |s| {
                *s = UiMenuState {
                    focused: -1,
                    index: -1,
                    open: false,
                    keyboard: false,
                    ..*s
                };
                s.submenu_over = -1;
                s.active_submenu = -1;
                s.submenu_since = -1.0;
                s.suspend_since = -1.0;
            });
            let search = registry.register_blob(SEARCH_BLOB);
            if registry.blob(m, search).is_some_and(|b| !b.is_empty()) {
                registry.set_blob(m, search, vec![]);
            }
            for i in menu_items(registry, m) {
                if let Some(sub) = item_of(registry, i).submenu.filter(|&s| shown(registry, s)) {
                    let _ = hide_window(registry, sub);
                }
            }
            if let Some(p) = parent_menu(registry, m).filter(|_| index >= 0) {
                edit_state(registry, p, |ps| {
                    if ps.active_submenu == index {
                        ps.active_submenu = -1;
                    }
                    ps.submenu_over = -1;
                    ps.submenu_since = -1.0;
                    ps.suspend_since = -1.0;
                    ps.exited_at = -1.0;
                    ps.was_suspended = false;
                    ps.tested = false;
                });
            }
        }
    }
}

// --- Opening -----------------------------------------------------------------------------------

/// Pops menu `m` up at its position, shrunk to its content (Godot's `_pre_popup`); `width` sets
/// its width first (still at least its minimum).
pub(crate) fn open_menu(
    registry: &mut Registry,
    m: Entity,
    width: Option<f32>,
) -> Result<(), String> {
    menu_of(registry, m)?;
    let u = *registry.get::<UiMenu>(m).unwrap();
    let w = registry.get_mut::<UiWindow>(m).unwrap();
    w.size = [
        if u.shrink_width { 0.0 } else { w.size[0] },
        if u.shrink_height { 0.0 } else { w.size[1] },
    ];
    if let Some(width) = width {
        w.size = [width, 0.0];
    }
    popup(registry, m, [0.0; 4])?;
    track(registry);
    Ok(())
}

/// The first item of `m` that is enabled, not a separator and shown, from `from` on (wrapping
/// back to 0 when `wrap`), searching forward or backward.
fn selectable(registry: &Registry, m: Entity, from: i32, forward: bool) -> Option<usize> {
    let items = menu_items(registry, m);
    let n = items.len() as i32;
    if n == 0 {
        return None;
    }
    let ok = |x: i32| {
        let i = items[x as usize];
        let it = item_of(registry, i);
        !it.separator && !it.disabled && shown_item(registry, i)
    };
    let order: Vec<i32> = if forward {
        let start = if from >= n { 0 } else { from.max(0) };
        (start..n).chain(0..start).collect()
    } else {
        let start = if from < 0 { n - 1 } else { from.min(n - 1) };
        (0..=start).rev().chain((start + 1..n).rev()).collect()
    };
    order.into_iter().find(|&x| ok(x)).map(|x| x as usize)
}

/// The first enabled item of `m` (Godot's loop over `is_item_disabled`).
pub(crate) fn first_enabled(registry: &Registry, m: Entity) -> Option<usize> {
    menu_items(registry, m)
        .iter()
        .position(|&i| !item_of(registry, i).disabled)
}

/// The window rect of `w` in the screen's logical units.
fn window_rect(registry: &Registry, w: Entity) -> [f32; 4] {
    let x = registry.get::<UiWindow>(w).copied().unwrap_or_default();
    [x.position[0], x.position[1], x.size[0], x.size[1]]
}

fn has(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[1] >= r[1] && p[0] < r[0] + r[2] && p[1] < r[1] + r[3]
}

/// Opens the submenu of item `x` of `m` beside it (Godot's `_activate_submenu`): right of the
/// menu (left under RTL), on the other side when it would leave the screen, its first item
/// level with the item; by keyboard its first enabled item is highlighted. The submenu's safe
/// rect is `m`'s rect, and the strips of `m` above and below the item close it.
fn activate_submenu(registry: &mut Registry, m: Entity, x: usize, by_keyboard: bool) {
    let items = menu_items(registry, m);
    let Some(&i) = items.get(x) else { return };
    let Some(sub) = item_of(registry, i)
        .submenu
        .filter(|&s| is_menu(registry, s))
    else {
        return;
    };
    if shown(registry, sub) {
        return;
    }
    edit_state(registry, m, |s| s.active_submenu = x as i32);
    {
        let w = registry.get_mut::<UiWindow>(sub).unwrap();
        w.exclusive = false;
        w.owner = Some(i);
    }
    let this = window_rect(registry, m);
    let size = window_min_size(registry, sub);
    let screen = embedder(registry).map_or([0.0; 2], |s| root_frame(registry, s).0);
    let mut left = is_rtl(registry, m);
    let mut px = if left {
        this[0] - size[0]
    } else {
        this[0] + this[2]
    };
    if left && px < 0.0 {
        px = this[0] + this[2];
        left = false;
    } else if !left && px + size[0] > screen[0] {
        px = this[0] - size[0];
        left = true;
    }
    let item_top = registry.get::<UiRect>(i).map_or(0.0, |r| r.position[1]);
    let (_, sub_panel) = style_box(registry, sub, "panel");
    let py = this[1] + item_top - sub_panel[1];
    registry.get_mut::<UiWindow>(sub).unwrap().position = [px, py];
    let first = if by_keyboard {
        first_enabled(registry, sub).map_or(-1, |f| f as i32)
    } else {
        -1
    };
    edit_state(registry, sub, |s| {
        s.index = x as i32;
        s.keyboard = by_keyboard;
        s.focused = first;
    });
    if open_menu(registry, sub, None).is_err() {
        return;
    }
    let _ = set_popup_safe_rect(registry, sub, this);
    let tx = if left { px + size[0] } else { px };
    let h = item_height(registry, m, i) + int(registry, m, "v_separation") as f32;
    let mut auto = [0.0; 8];
    if x != 0 {
        auto[..4].copy_from_slice(&[this[0], this[1], this[2], item_top]);
    }
    if x + 1 != items.len() {
        let bottom = item_top + h;
        auto[4..].copy_from_slice(&[this[0], this[1] + bottom, this[2], this[3] - bottom]);
    }
    edit_state(registry, sub, |s| s.autohide = auto);
    edit_state(registry, m, |s| {
        s.target = [tx, py, tx, py + size[1]];
        s.target_left = left;
    });
}

// --- Activation --------------------------------------------------------------------------------

/// The `hide_on_*` flag of `u` for an item like `it`.
fn hides_on(u: &UiMenu, it: &UiMenuItem) -> bool {
    if it.checkable != CHECKABLE_NONE {
        u.hide_on_checkable_item_selection
    } else if it.max_states > 0 {
        u.hide_on_state_item_selection
    } else {
        u.hide_on_item_selection
    }
}

/// Activates item `x` of menu `m` (Godot's `activate_item`): hides the parent menus up to the
/// first that keeps open for such items, then `m` unless it keeps open, then emits `id_pressed`
/// (`item` the item, `i0` its id, `i1` its index).
pub fn activate_item(
    registry: &mut Registry,
    m: Entity,
    x: usize,
    cause: u32,
) -> Result<(), String> {
    menu_of(registry, m)?;
    let items = menu_items(registry, m);
    let i = *items
        .get(x)
        .ok_or_else(|| format!("menu {} has no item {x}", m.to_bits()))?;
    let it = item_of(registry, i);
    if it.separator {
        return Err(format!("item {x} of menu {} is a separator", m.to_bits()));
    }
    let id = reported_id(registry, m, i);
    let own = *registry.get::<UiMenu>(m).unwrap();
    let mut next = parent_menu(registry, m);
    while let Some(p) = next {
        let pu = registry.get::<UiMenu>(p).copied().unwrap_or_default();
        if !(hides_on(&own, &it) && hides_on(&pu, &it)) {
            break;
        }
        next = parent_menu(registry, p);
        let _ = hide_window(registry, p);
    }
    if hides_on(&own, &it) && shown(registry, m) {
        let _ = hide_window(registry, m);
    }
    track(registry);
    let mut ev = event(registry, "id_pressed", cause, m);
    ev.item = Some(i);
    ev.i = [id, x as i64];
    emit(registry, ev, &[]);
    Ok(())
}

/// The item area of `m` in the screen's units: its rect less the panel's margins.
fn clickable(registry: &Registry, m: Entity) -> [f32; 4] {
    let r = window_rect(registry, m);
    let (_, p) = style_box(registry, m, "panel");
    [
        r[0] + p[0],
        r[1] + p[1],
        r[2] - p[0] - p[2],
        r[3] - p[1] - p[3],
    ]
}

/// The index of the shown item of `m` whose row holds `at` (Godot's `_get_mouse_over`).
fn item_at(registry: &Registry, m: Entity, at: [f32; 2]) -> Option<usize> {
    if !has(clickable(registry, m), at) {
        return None;
    }
    let origin = registry.get::<UiWindow>(m).map_or([0.0; 2], |w| w.position);
    let y = at[1] - origin[1];
    menu_items(registry, m).iter().position(|&i| {
        let r = registry.get::<UiRect>(i).copied().unwrap_or_default();
        shown_item(registry, i) && y >= r.position[1] && y < r.position[1] + r.size[1]
    })
}

fn emit_focused(registry: &mut Registry, m: Entity, x: usize, cause: u32) {
    let items = menu_items(registry, m);
    let id = reported_id(registry, m, items[x]);
    let mut ev = event(registry, "id_focused", cause, m);
    ev.item = Some(items[x]);
    ev.i[0] = id;
    emit(registry, ev, &[]);
}

/// The pointer over `at` in menu `m` (Godot's `_mouse_over_update`): highlights the item under
/// it, starting the submenu timer on a submenu item.
fn mouse_over_update(registry: &mut Registry, m: Entity, at: [f32; 2]) {
    let over = item_at(registry, m, at);
    let items = menu_items(registry, m);
    let valid = over.filter(|&x| {
        let it = item_of(registry, items[x]);
        !it.separator && !it.disabled
    });
    let Some(x) = valid else {
        edit_state(registry, m, |s| {
            s.focused = -1;
            s.submenu_over = -1;
            s.submenu_since = -1.0;
        });
        return;
    };
    let s = state(registry, m);
    let t = now(registry);
    match item_of(registry, items[x])
        .submenu
        .filter(|&s| is_menu(registry, s))
    {
        Some(sub) if shown(registry, sub) => {
            if s.submenu_over == x as i32 {
                edit_state(registry, m, |s| s.last_submenu_at = at);
            }
            let ss = state(registry, sub);
            if ss.active_submenu >= 0
                && let Some(second) = menu_items(registry, sub)
                    .get(ss.active_submenu as usize)
                    .and_then(|&i| item_of(registry, i).submenu)
                    .filter(|&s| shown(registry, s))
            {
                close_popup(registry, second, HIDE_REASON_CANCELED);
            }
        }
        Some(_) => {
            if s.submenu_over != x as i32 && !s.was_suspended && s.active_submenu == -1 {
                edit_state(registry, m, |s| {
                    s.submenu_since = t;
                    s.submenu_over = x as i32;
                });
            }
        }
        None => edit_state(registry, m, |s| {
            s.submenu_since = -1.0;
            s.submenu_over = -1;
        }),
    }
    edit_state(registry, m, |s| s.focused = x as i32);
}

/// Whether moving by `rel` from `at` heads for the target line `t` (Godot's
/// `_is_mouse_moving_toward_submenu`).
fn toward(rel: [f32; 2], left: bool, at: [f32; 2], t: [f32; 4]) -> bool {
    let rot = |v: [f32; 2], ccw: bool| if ccw { [-v[1], v[0]] } else { [v[1], -v[0]] };
    let top = rot([t[0] - at[0], t[1] - at[1]], !left);
    let bottom = rot([t[2] - at[0], t[3] - at[1]], left);
    let dot = |a: [f32; 2], b: [f32; 2]| a[0] * b[0] + a[1] * b[1];
    dot(bottom, rel) > 0.0 && dot(top, rel) > 0.0
}

/// The pointer left submenu `sub` over its parent's strips (Godot's `_close_or_suspend`):
/// back over its own item keeps it; else closing is suspended for a moment, then the pointer's
/// heading decides.
fn close_or_suspend(registry: &mut Registry, sub: Entity, at: [f32; 2]) {
    let s = state(registry, sub);
    let Some(p) = parent_menu(registry, sub).filter(|_| s.index >= 0) else {
        close_popup(registry, sub, HIDE_REASON_CANCELED);
        return;
    };
    if item_at(registry, p, at) == Some(s.index as usize) {
        edit_state(registry, p, |ps| {
            ps.exited_at = -1.0;
            ps.tested = false;
            ps.suspend_since = -1.0;
            ps.was_suspended = false;
            ps.submenu_since = -1.0;
        });
        return;
    }
    let t = now(registry);
    let mut ps = state(registry, p);
    if ps.exited_at < 0.0 {
        ps.exited_at = t;
    }
    if !ps.was_suspended && ps.suspend_since < 0.0 {
        ps.suspend_since = t;
        ps.was_suspended = true;
        ps.submenu_since = -1.0;
    } else if !ps.tested && t - ps.exited_at > 0.03 {
        ps.tested = true;
        let rel = [at[0] - ps.last_submenu_at[0], at[1] - ps.last_submenu_at[1]];
        if !toward(rel, ps.target_left, at, ps.target) {
            ps.suspend_since = -1.0;
            ps.was_suspended = false;
            set_state(registry, p, ps);
            close_popup(registry, sub, HIDE_REASON_CANCELED);
            return;
        }
    } else if ps.tested && t - ps.exited_at > CLOSE_SUSPENDED {
        set_state(registry, p, ps);
        close_popup(registry, sub, HIDE_REASON_CANCELED);
        return;
    }
    set_state(registry, p, ps);
}

/// A popup that a parent's window focus closed stays open and takes the focus back while the
/// pointer is in its safe rect (Godot's `PopupMenu::_parent_focused`).
fn keep_safe(registry: &mut Registry, at: [f32; 2]) {
    for w in stack(registry) {
        let s = window_state(registry, w);
        let safe = s.safe_rect;
        if s.closing && s.hide_reason == HIDE_REASON_UNFOCUSED && safe[2] > 0.0 && has(safe, at) {
            let s = UiWindowState {
                closing: false,
                popped_up: true,
                hide_reason: HIDE_REASON_NONE,
                ..s
            };
            set_window_state(registry, w, s);
            grab_window_focus(registry, Some(w), CAUSE_API);
        }
    }
}

/// The pointer entering a shown menu gives it the window focus; leaving it drops its highlight
/// (Godot's `NOTIFICATION_WM_MOUSE_ENTER` / `_EXIT`).
fn enter_exit(registry: &mut Registry, at: [f32; 2], cause: u32) {
    let under = stack(registry)
        .into_iter()
        .rev()
        .find(|&w| has(window_rect(registry, w), at));
    for (m, _) in all::<UiMenu>(registry) {
        if !registry.contains(m) || !is_window(registry, m) || !is_shown(registry, m) {
            continue;
        }
        let inside = under == Some(m);
        let s = state(registry, m);
        if inside && !s.inside {
            edit_state(registry, m, |s| s.inside = true);
            if focused_window(registry) != Some(m) {
                grab_window_focus(registry, Some(m), cause);
            }
        } else if !inside && s.inside {
            edit_state(registry, m, |s| {
                s.inside = false;
                s.focused = -1;
            });
        }
    }
}

/// Routes record `r` to the menu holding the window focus, before the nodes (Godot's
/// `_input_from_window`); returns whether the menu took it. `at` is the pointer in the screen's
/// logical units.
pub(crate) fn route(registry: &mut Registry, r: &InputEvent, at: [f32; 2], apple: bool) -> bool {
    track(registry);
    let cause = if r.cause == luna_platform_module::INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    };
    let pointer = matches!(r.kind, INPUT_POINTER_MOVED | INPUT_MOUSE_BUTTON);
    if pointer {
        keep_safe(registry, at);
        if r.kind == INPUT_POINTER_MOVED {
            enter_exit(registry, at, cause);
            keep_safe(registry, at);
        }
    }
    let Some(m) = focused_window(registry).filter(|&w| is_menu(registry, w)) else {
        return false;
    };
    match r.kind {
        INPUT_MOUSE_BUTTON => {
            button(registry, m, r, at, cause);
            false
        }
        INPUT_POINTER_MOVED => {
            motion(registry, m, at);
            false
        }
        INPUT_KEY | INPUT_GAMEPAD_BUTTON | INPUT_GAMEPAD_AXIS => keys(registry, m, r, apple),
        _ => false,
    }
}

fn button(registry: &mut Registry, m: Entity, r: &InputEvent, at: [f32; 2], cause: u32) {
    let bit = input::button_bit(registry, r.code);
    let s = state(registry, m);
    if bit != 1 && s.initial_mask & bit == 0 {
        return;
    }
    let area = clickable(registry, m);
    if r.flags & INPUT_PRESSED != 0 {
        edit_state(registry, m, |s| s.grabbed = false);
        // A press outside the panel closes the menu.
        if !has(window_rect(registry, m), at) {
            close_popup(registry, m, HIDE_REASON_CANCELED);
            return;
        }
        if !has(area, at) {
            return;
        }
        let items = menu_items(registry, m);
        let Some(x) = item_at(registry, m, at) else {
            return;
        };
        let it = item_of(registry, items[x]);
        if it.separator || it.disabled || it.submenu.is_some_and(|s| shown(registry, s)) {
            return;
        }
        mouse_over_update(registry, m, at);
        return;
    }
    let grabbed = s.grabbed;
    edit_state(registry, m, |s| {
        s.grabbed = false;
        s.initial_mask = 0;
    });
    if !has(area, at) {
        return;
    }
    if grabbed && now(registry) - s.popup_at < GRAB_CLICK {
        return;
    }
    let Some(x) = item_at(registry, m, at) else {
        if !grabbed {
            let _ = hide_window(registry, m);
            track(registry);
        }
        return;
    };
    let items = menu_items(registry, m);
    let it = item_of(registry, items[x]);
    if it.separator || it.disabled {
        return;
    }
    if let Some(sub) = it.submenu.filter(|&s| is_menu(registry, s)) {
        if !shown(registry, sub) {
            activate_submenu(registry, m, x, false);
        }
        return;
    }
    let _ = activate_item(registry, m, x, cause);
}

fn motion(registry: &mut Registry, m: Entity, at: [f32; 2]) {
    let s = state(registry, m);
    if s.last_at == at {
        return;
    }
    edit_state(registry, m, |s| {
        s.last_at = at;
        s.keyboard = false;
    });
    let area = clickable(registry, m);
    if s.index >= 0
        && let Some(p) = parent_menu(registry, m)
    {
        let a = s.autohide;
        for r in [[a[0], a[1], a[2], a[3]], [a[4], a[5], a[6], a[7]]] {
            if r[2] > 0.0 && r[3] > 0.0 && !has(area, at) && has(r, at) {
                close_or_suspend(registry, m, at);
                return;
            }
        }
        if state(registry, p).suspend_since >= 0.0 {
            edit_state(registry, p, |ps| ps.suspend_since = -1.0);
        }
    }
    if state(registry, m).focused == -1 && !has(area, at) {
        let holder = parent_menu(registry, m)
            .filter(|_| s.index >= 0)
            .unwrap_or(m);
        edit_state(registry, holder, |s| s.last_submenu_at = at);
        return;
    }
    mouse_over_update(registry, m, at);
}

/// Keys and gamepad input for focused menu `m`; returns whether it took them.
fn keys(registry: &mut Registry, m: Entity, r: &InputEvent, apple: bool) -> bool {
    let Some(ev) = input::device_event(registry, r) else {
        return false;
    };
    let items = menu_items(registry, m);
    let cause = input::key_cause(r);
    if !items.is_empty() {
        let pressed = r.flags & INPUT_PRESSED != 0;
        let names = ["ui_down", "ui_up", "ui_left", "ui_right", "ui_accept"];
        let mut hit = 0u32;
        for (b, n) in names.iter().enumerate() {
            if input::action_matches(registry, n, &ev, true, apple) {
                hit |= 1 << b;
            }
        }
        let fresh = if r.kind == INPUT_GAMEPAD_AXIS {
            let held = state(registry, m).pad;
            edit_state(registry, m, |s| s.pad = hit);
            hit & !held
        } else if pressed {
            hit
        } else {
            0
        };
        let s = state(registry, m);
        let first = (0..names.len()).find(|b| fresh & (1 << b) != 0);
        match first {
            Some(0 | 1) => {
                let down = first == Some(0);
                let from = if down { s.focused + 1 } else { s.focused - 1 };
                let next = selectable(registry, m, from, down);
                if let Some(x) = next {
                    edit_state(registry, m, |s| s.focused = x as i32);
                    emit_focused(registry, m, x, cause);
                    return true;
                }
                return false;
            }
            Some(2) => {
                if let Some(p) = parent_menu(registry, m) {
                    edit_state(registry, p, |s| s.keyboard = true);
                    let _ = hide_window(registry, m);
                    track(registry);
                    return true;
                }
                return false;
            }
            Some(3) => {
                let f = s.focused;
                let opens = f >= 0
                    && items.get(f as usize).is_some_and(|&i| {
                        let it = item_of(registry, i);
                        !it.separator && it.submenu.is_some()
                    })
                    && s.submenu_over != f;
                if opens {
                    activate_submenu(registry, m, f as usize, true);
                    return true;
                }
                return false;
            }
            Some(_) => {
                let f = s.focused;
                let Some(&i) = items.get(f.max(0) as usize).filter(|_| f >= 0) else {
                    return false;
                };
                let it = item_of(registry, i);
                if it.separator {
                    return false;
                }
                if it.submenu.is_some() && s.submenu_over != f {
                    activate_submenu(registry, m, f as usize, true);
                } else {
                    let _ = activate_item(registry, m, f as usize, cause);
                }
                return true;
            }
            None => {}
        }
    }
    activate_shortcut(registry, m, &items, r, &ev, apple, None) || search(registry, m, r)
}

/// Routes an accelerator when a composition has attached a popup menu to a visible owner.
pub(crate) fn shortcut(registry: &mut Registry, r: &InputEvent, ev: &Device, apple: bool) -> bool {
    if r.flags & INPUT_PRESSED == 0 {
        return false;
    }
    for (menu, config) in all::<UiMenuAccelerators>(registry) {
        if config.disabled || !is_menu(registry, menu) {
            continue;
        }
        let Some(owner) = registry.get::<UiWindow>(menu).and_then(|w| w.owner) else {
            continue;
        };
        if input::shown_in(registry, owner).is_none()
            || registry
                .get::<widgets::button::UiPressable>(owner)
                .is_some_and(|button| button.disabled)
        {
            continue;
        }
        let items = menu_items(registry, menu);
        if activate_shortcut(registry, menu, &items, r, ev, apple, Some(&mut vec![menu])) {
            return true;
        }
    }
    false
}

/// Tries item shortcuts in row order and follows submenus when routing through the owner.
fn activate_shortcut(
    registry: &mut Registry,
    m: Entity,
    items: &[Entity],
    r: &InputEvent,
    ev: &Device,
    apple: bool,
    mut path: Option<&mut Vec<Entity>>,
) -> bool {
    if r.flags & INPUT_PRESSED == 0 {
        return false;
    }
    let repeat = r.flags & luna_platform_module::INPUT_REPEAT != 0;
    for (index, &item) in items.iter().enumerate() {
        let it = item_of(registry, item);
        if it.separator || it.disabled || it.shortcut_disabled || (repeat && !it.allow_echo) {
            continue;
        }
        let matches = if let Some(shortcut) = it.shortcut.filter(|&s| registry.contains(s)) {
            input::matches_shortcut(registry, shortcut, ev, apple)
        } else {
            registry
                .symbol_name(Symbol(it.accel))
                .and_then(|name| name.parse::<luna_platform::Binding>().ok())
                .is_some_and(|binding| {
                    luna_platform::Action {
                        bindings: vec![binding],
                        deadzone: luna_platform::DEFAULT_DEADZONE,
                    }
                    .matches(ev, true, apple)
                })
        };
        if matches {
            let _ = activate_item(registry, m, index, input::key_cause(r));
            return true;
        }
        if let Some(path) = path.as_deref_mut()
            && let Some(child) = it.submenu.filter(|&child| is_menu(registry, child))
            && !path.contains(&child)
        {
            path.push(child);
            let items = menu_items(registry, child);
            let activated = activate_shortcut(registry, child, &items, r, ev, apple, Some(path));
            path.pop();
            if activated {
                return true;
            }
        }
    }
    false
}

/// Type-to-search: a typed character extends the search text (typed again alone, it cycles)
/// and highlights the next item whose text starts with it, ignoring case.
fn search(registry: &mut Registry, m: Entity, r: &InputEvent) -> bool {
    let allow = registry.get::<UiMenu>(m).is_some_and(|u| u.allow_search);
    if !allow || r.kind != INPUT_KEY || r.flags & INPUT_PRESSED == 0 {
        return false;
    }
    let Some(key) = registry.symbol_name(Symbol(r.key)).map(str::to_string) else {
        return false;
    };
    let mut chars = key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return false;
    };
    if c.is_control() {
        return false;
    }
    let t = now(registry);
    let s = state(registry, m);
    let blob = registry.register_blob(SEARCH_BLOB);
    let mut text = String::from_utf8_lossy(registry.blob(m, blob).unwrap_or_default()).into_owned();
    if s.search_at < 0.0 || t - s.search_at > SEARCH_INTERVAL {
        text.clear();
    }
    edit_state(registry, m, |s| s.search_at = t);
    if text != c.to_string() {
        text.push(c);
    }
    registry.set_blob(m, blob, text.as_bytes().to_vec());
    let needle = text.to_lowercase();
    let items = menu_items(registry, m);
    let n = items.len() as i32;
    let mut x = s.focused + 1;
    loop {
        if x == n {
            if s.focused <= 0 {
                break;
            }
            x = 0;
        }
        if x == s.focused {
            break;
        }
        if text_of(registry, items[x as usize])
            .to_lowercase()
            .starts_with(&needle)
        {
            edit_state(registry, m, |s| s.focused = x);
            emit_focused(registry, m, x as usize, input::key_cause(r));
            return true;
        }
        x += 1;
    }
    false
}

// --- Drawing -----------------------------------------------------------------------------------

/// Whether node `e` draws as a menu or a menu item.
pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiMenu>(e).is_some() || registry.get::<UiMenuItem>(e).is_some()
}

/// What a menu (its panel) or a menu item (hover box, separator, check box, icon, submenu
/// arrow) draws under its labels (Godot's `_draw_items`).
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    if registry.get::<UiNode>(e).is_none() {
        return vec![];
    }
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let mut l = DrawList::new();
    if registry.get::<UiMenu>(e).is_some() {
        if let (Some(b), _) = style_box(registry, e, "panel") {
            l.style_box(b, [0.0, 0.0, size[0], size[1]]);
        }
        return l.to_bytes();
    }
    let Some(&it) = registry.get::<UiMenuItem>(e) else {
        return vec![];
    };
    let Some(m) = tree::parent(registry, e).filter(|&m| registry.get::<UiMenu>(m).is_some()) else {
        return vec![];
    };
    let items = menu_items(registry, m);
    let Some(x) = items.iter().position(|&i| i == e) else {
        return vec![];
    };
    let shown_items: Vec<Entity> = items
        .iter()
        .copied()
        .filter(|&i| shown_item(registry, i))
        .collect();
    let g = Gutters::of(registry, m, &shown_items);
    let s = state(registry, m);
    let rtl = is_rtl(registry, m);
    let w = size[0];
    let v2 = (g.v_sep / 2) as f32;
    let h = size[1] - g.v_sep as f32;
    if highlighted(&s, x)
        && let (Some(b), _) = style_box(registry, e, "hover")
    {
        l.style_box(b, [0.0, 0.0, w, size[1]]);
    }
    let mut ox = it.indent as f32 * g.indent;
    let isz = icon_size(registry, m, &it);
    if it.separator {
        let text_w = part_size(registry, e, ITEM_TEXT_PART)[0];
        let has_text = !text_of(registry, e).is_empty();
        if has_text || it.icon.is_some() {
            let mut content = (text_w + g.h_sep * 2.0) as i32;
            if it.icon.is_some() {
                content += (isz[0] + g.h_sep) as i32;
            }
            let centre = (w as i32) / 2;
            let (cl, cr) = (centre - content / 2, centre + content / 2);
            for (name, rect) in [
                ("labeled_separator_left", (ox, (cl as f32 - ox).max(0.0))),
                (
                    "labeled_separator_right",
                    (cr as f32, (w - cr as f32).max(0.0)),
                ),
            ] {
                let draw = if name.ends_with("left") {
                    cl as f32 > ox
                } else {
                    (cr as f32) < w
                };
                if let (true, (Some(b), _)) = (draw, style_box(registry, e, name)) {
                    let sh = box_min_h(registry, e, name);
                    let y = v2 + ((h - sh) / 2.0).floor();
                    l.style_box(b, [rect.0, y, rect.1, sh]);
                }
            }
        } else if let (Some(b), _) = style_box(registry, e, "separator") {
            let sh = box_min_h(registry, e, "separator");
            l.style_box(b, [ox, v2 + ((h - sh) / 2.0).floor(), w, sh]);
        }
    } else {
        ox += g.start;
    }
    if it.checkable != CHECKABLE_NONE && !it.separator {
        let radio = if it.checkable == CHECKABLE_RADIO {
            "radio_"
        } else {
            ""
        };
        let on = if it.checked { "checked" } else { "unchecked" };
        let dis = if it.disabled { "_disabled" } else { "" };
        if let Some(t) = icon(registry, e, &format!("{radio}{on}{dis}")) {
            let ts = tex_size(registry, Some(t));
            let px = if rtl { w - ox - ts[0] } else { ox };
            l.texture(t, [px, v2 + ((h - ts[1]) / 2.0).floor()], it.icon_modulate);
        }
    }
    if let Some(t) = it.icon {
        let y = v2 + ((h - isz[1]) / 2.0).floor();
        let px = if it.separator {
            let text_w = part_size(registry, e, ITEM_TEXT_PART)[0];
            let sep_ofs = ((w - text_w) / 2.0).trunc() - ((isz[0] + g.h_sep) / 2.0).trunc();
            if rtl {
                w - ox - sep_ofs - isz[0]
            } else {
                ox + sep_ofs
            }
        } else {
            let check = if g.compact || !g.has_check {
                0.0
            } else {
                g.check_w + g.h_sep
            };
            if rtl {
                w - ox - check - isz[0]
            } else {
                ox + check
            }
        };
        l.texture_rect(t, [px, y, isz[0], isz[1]], false, it.icon_modulate, false);
    }
    if it.submenu.is_some() {
        let name = if rtl { "submenu_mirrored" } else { "submenu" };
        if let Some(t) = icon(registry, e, name) {
            let ts = tex_size(registry, Some(t));
            let px = if rtl { g.end } else { w - ts[0] - g.end };
            l.texture(t, [px, v2 + ((h - ts[1]).floor() / 2.0)], it.icon_modulate);
        }
    }
    l.to_bytes()
}

// --- API table ---------------------------------------------------------------------------------

component! {
    /// Input of `luna.ui.menu.v1` `activate_item` and `set_focused_item`: a popup menu and an
    /// item index (-1 clears the highlight).
    #[derive(Default)]
    pub struct MenuIndex { pub menu: Option<Entity>, pub index: i32 }
}

component! {
    /// Input of `luna.ui.menu.v1` `show_popup`: the popup menu.
    #[derive(Default)]
    pub struct MenuNode { pub node: Option<Entity> }
}

component! {
    /// Output of the `luna.ui.menu.v1` entries.
    #[derive(Default)]
    pub struct MenuDone {}
}

component! {
    /// Retained ABI input of `luna.ui.menu.v1` `option_select`: an option button and an item index (-1
    /// none).
    #[derive(Default)]
    pub struct OptionSelect { pub node: Option<Entity>, pub index: i32 }
}

luna_app::api! {
    /// Typed calls into `luna.ui.menu.v1`: activating and highlighting menu items, popping
    /// menus up from any module.
    pub mod menu_api = "luna.ui.menu.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn activate_item(MenuIndex) -> MenuDone;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn set_focused_item(MenuIndex) -> MenuDone;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn show_popup(MenuNode) -> MenuDone;
        3 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            #[deprecated(note = "Use the option button in luna.ui_kit.")]
            fn option_select(OptionSelect) -> MenuDone;
    }
}

/// Provides `luna.ui.menu.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide(menu_api::table(), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, OK, WRONG_PHASE};
    let done = match call.entry {
        0 | 1 => {
            let Ok(i) = call.input::<MenuIndex>() else {
                return INVALID;
            };
            let entry = call.entry;
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            match i.menu.filter(|&m| is_menu(w, m)) {
                None => NOT_FOUND,
                Some(m) if entry == 0 => {
                    let ok =
                        i.index >= 0 && activate_item(w, m, i.index as usize, CAUSE_API).is_ok();
                    if ok { OK } else { INVALID }
                }
                Some(m) => {
                    let index = (i.index >= 0).then_some(i.index as usize);
                    if set_focused_item(w, m, index).is_ok() {
                        OK
                    } else {
                        INVALID
                    }
                }
            }
        }
        2 => {
            let Ok(i) = call.input::<MenuNode>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return WRONG_PHASE;
            };
            match i.node.filter(|&n| w.contains(n)) {
                Some(n) if is_menu(w, n) => {
                    if open_menu(w, n, None).is_ok() {
                        OK
                    } else {
                        INVALID
                    }
                }
                _ => NOT_FOUND,
            }
        }
        3 => return NOT_FOUND,
        _ => return INVALID,
    };
    if done != OK {
        return done;
    }
    call.output(&MenuDone {})
}
