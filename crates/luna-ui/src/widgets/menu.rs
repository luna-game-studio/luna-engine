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

use luna_ecs::{Entity, Symbol, World, component};
use luna_platform::InputEvent as Device;
use luna_platform_module::{
    INPUT_GAMEPAD_AXIS, INPUT_GAMEPAD_BUTTON, INPUT_KEY, INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED,
    INPUT_PRESSED, InputEvent, PointerState,
};

use crate::draw::DrawList;
use crate::events::{CAUSE_API, emit, event};
use crate::layout::arrangers::split::texture_size;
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

pub(crate) fn register(world: &mut World) {
    world.register::<UiMenuRow>();
    world.register::<UiMenu>();
    world.register::<UiMenuState>();
    world.register::<UiMenuItem>();
    world.register_blob(METADATA_BLOB);
    world.register_blob(SEARCH_BLOB);
}

/// Defines the kinds `popup_menu` and `menu_item` when they are missing.
pub(crate) fn define_kinds(world: &mut World) {
    if let Some(e) = kinds::define(world, "popup_menu", "PopupMenu") {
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
        world.insert(e, (root, window, hidden, UiPopup {}));
        world.insert(e, (UiMenu::default(), UiMenuState::default()));
    }
    if let Some(e) = kinds::define(world, "menu_item", "PopupMenu") {
        let mouse = UiMouse {
            filter: MOUSE_STOP,
            ..UiMouse::default()
        };
        world.insert(e, (UiMenuItem::default(), mouse));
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

/// The theme items a menu, a menu item or a menu bar reads.
pub(crate) fn theme_items(world: &World, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    if world.get::<UiMenu>(e).is_some() || world.get::<UiMenuItem>(e).is_some() {
        return Some(MENU_ITEMS);
    }
    super::menu_button::theme_items(world, e)
}

fn now(world: &World) -> f64 {
    let core = world.find_singleton(luna_ecs::CORE);
    core.and_then(|c| world.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.elapsed)
}

fn int(world: &World, e: Entity, name: &str) -> i32 {
    value(world, e, DATA_CONSTANT, name).int()
}

fn icon(world: &World, e: Entity, name: &str) -> Option<Entity> {
    value(world, e, DATA_ICON, name).entity()
}

fn tex_size(world: &World, t: Option<Entity>) -> [f32; 2] {
    texture_size(world, t).map(|v| v as f32)
}

/// Style box `name` of `e` and its margins (left, top, right, bottom).
fn style_box(world: &World, e: Entity, name: &str) -> (Option<Entity>, [f32; 4]) {
    let b = value(world, e, DATA_STYLEBOX, name).entity();
    let sb = b.and_then(|b| StyleBox::get(world, b));
    (
        b,
        std::array::from_fn(|s| sb.map_or(0.0, |sb| sb.margin(s))),
    )
}

fn box_min_h(world: &World, e: Entity, name: &str) -> f32 {
    let (_, m) = style_box(world, e, name);
    m[1] + m[3]
}

fn is_rtl(world: &World, e: Entity) -> bool {
    world
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

fn state(world: &World, m: Entity) -> UiMenuState {
    world.get::<UiMenuState>(m).copied().unwrap_or_default()
}

fn set_state(world: &mut World, m: Entity, s: UiMenuState) {
    if world.get::<UiMenuState>(m) != Some(&s) {
        world.insert(m, (s,));
    }
}

fn edit_state(world: &mut World, m: Entity, f: impl FnOnce(&mut UiMenuState)) {
    let mut s = state(world, m);
    f(&mut s);
    set_state(world, m, s);
}

fn item_of(world: &World, i: Entity) -> UiMenuItem {
    world.get::<UiMenuItem>(i).copied().unwrap_or_default()
}

/// Whether `m` is a popup menu window.
pub fn is_menu(world: &World, m: Entity) -> bool {
    world.contains(m) && world.get::<UiMenu>(m).is_some() && world.get::<UiNode>(m).is_some()
}

/// The items of popup menu `m`, in order (Godot's item indices).
pub fn menu_items(world: &World, m: Entity) -> Vec<Entity> {
    let kids = tree::children(world, m);
    kids.into_iter()
        .filter(|&k| world.get::<UiMenuItem>(k).is_some())
        .collect()
}

fn shown_item(world: &World, i: Entity) -> bool {
    world.get::<UiCanvas>(i).is_none_or(|c| c.visible)
}

/// The id item `i` reports: its own, or its index when below 0.
fn reported_id(world: &World, m: Entity, i: Entity) -> i64 {
    let id = item_of(world, i).id;
    if id >= 0 {
        id
    } else {
        index_of(world, m, i).map_or(-1, |x| x as i64)
    }
}

fn index_of(world: &World, m: Entity, i: Entity) -> Option<usize> {
    menu_items(world, m).iter().position(|&x| x == i)
}

/// The menu whose item opened submenu `m` (through `UiWindow::owner`).
pub fn parent_menu(world: &World, m: Entity) -> Option<Entity> {
    let owner = world.get::<UiWindow>(m)?.owner?;
    let item = world.get::<UiMenuItem>(owner)?;
    let p = tree::parent(world, owner)?;
    (item.submenu == Some(m) && is_menu(world, p)).then_some(p)
}

fn shown(world: &World, w: Entity) -> bool {
    world.contains(w) && is_shown(world, w)
}

/// The text of `e`'s `luna-ui::text` blob.
fn text_of(world: &World, e: Entity) -> String {
    let id = world.blob_id(TEXT_BLOB);
    let bytes = id.and_then(|id| world.blob(e, id)).unwrap_or_default();
    String::from_utf8_lossy(bytes).into_owned()
}

// --- Items -------------------------------------------------------------------------------------

fn changed(world: &mut World, m: Entity) {
    let ev = event(world, "menu_changed", CAUSE_API, m);
    emit(world, ev, &[]);
}

fn menu_of(world: &World, m: Entity) -> Result<(), String> {
    if is_menu(world, m) {
        Ok(())
    } else {
        Err(format!("entity {} is no popup menu", m.to_bits()))
    }
}

/// Adds an item showing `text` to popup menu `m` (Godot's `add_item`); `id` below 0 becomes the
/// item's index. Emits `menu_changed`.
pub fn add_item(world: &mut World, m: Entity, text: &str, id: i64) -> Result<Entity, String> {
    menu_of(world, m)?;
    let id = if id < 0 {
        menu_items(world, m).len() as i64
    } else {
        id
    };
    let i = spawn(world, "menu_item", Some(m))?;
    world.get_mut::<UiMenuItem>(i).unwrap().id = id;
    text::set_text(world, i, text);
    changed(world, m);
    Ok(i)
}

/// Adds a check-box (`CHECKABLE_CHECK_BOX`) or radio (`CHECKABLE_RADIO`) item.
pub fn add_check_item(
    world: &mut World,
    m: Entity,
    text: &str,
    id: i64,
    checkable: u8,
) -> Result<Entity, String> {
    let i = add_item(world, m, text, id)?;
    world.get_mut::<UiMenuItem>(i).unwrap().checkable = checkable;
    Ok(i)
}

/// Adds a separator, labelled by `text` when not empty; its id stays `id` (Godot keeps -1).
pub fn add_separator(world: &mut World, m: Entity, text: &str, id: i64) -> Result<Entity, String> {
    menu_of(world, m)?;
    let i = spawn(world, "menu_item", Some(m))?;
    let it = world.get_mut::<UiMenuItem>(i).unwrap();
    it.id = id;
    it.separator = true;
    text::set_text(world, i, text);
    changed(world, m);
    Ok(i)
}

/// Adds an item opening popup menu `submenu`; the submenu belongs to the item from then on.
pub fn add_submenu_item(
    world: &mut World,
    m: Entity,
    text: &str,
    submenu: Entity,
    id: i64,
) -> Result<Entity, String> {
    menu_of(world, submenu)?;
    if submenu == m {
        return Err("a menu cannot be its own submenu".into());
    }
    let i = add_item(world, m, text, id)?;
    world.get_mut::<UiMenuItem>(i).unwrap().submenu = Some(submenu);
    world.get_mut::<UiWindow>(submenu).unwrap().owner = Some(i);
    Ok(i)
}

/// Removes item `index` of popup menu `m` (its submenu stays); emits `menu_changed`.
pub fn remove_item(world: &mut World, m: Entity, index: usize) -> Result<(), String> {
    menu_of(world, m)?;
    let items = menu_items(world, m);
    let i = *items
        .get(index)
        .ok_or_else(|| format!("menu {} has no item {index}", m.to_bits()))?;
    if let Some(s) = item_of(world, i).submenu.filter(|&s| world.contains(s))
        && let Some(w) = world.get_mut::<UiWindow>(s)
        && w.owner == Some(i)
    {
        w.owner = None;
    }
    world.despawn(i);
    changed(world, m);
    Ok(())
}

/// Removes every item of popup menu `m`; emits `menu_changed`.
pub fn clear_menu(world: &mut World, m: Entity) -> Result<(), String> {
    menu_of(world, m)?;
    while !menu_items(world, m).is_empty() {
        remove_item(world, m, 0)?;
    }
    Ok(())
}

/// The index of the first item of `m` with `id` (Godot's `get_item_index`).
pub fn item_index(world: &World, m: Entity, id: i64) -> Option<usize> {
    menu_items(world, m)
        .into_iter()
        .position(|i| item_of(world, i).id == id)
}

/// Highlights item `index` of `m` (`None` clears), emitting nothing (Godot's
/// `set_focused_item`).
pub fn set_focused_item(world: &mut World, m: Entity, index: Option<usize>) -> Result<(), String> {
    menu_of(world, m)?;
    let n = menu_items(world, m).len();
    let focused = match index {
        Some(x) if x >= n => return Err(format!("menu {} has no item {x}", m.to_bits())),
        Some(x) => x as i32,
        None => -1,
    };
    edit_state(world, m, |s| s.focused = focused);
    Ok(())
}

/// The highlighted item of `m` (Godot's `get_focused_item`).
pub fn focused_item(world: &World, m: Entity) -> Option<usize> {
    let f = state(world, m).focused;
    (f >= 0).then_some(f as usize)
}

/// Flips a check item; a multistate item steps to its next state, wrapping to 0 (Godot's
/// `toggle_item_checked` and `toggle_item_multistate`). Emits nothing.
pub fn toggle_item(world: &mut World, item: Entity) {
    if let Some(it) = world.get_mut::<UiMenuItem>(item) {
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
    fn of(world: &World, m: Entity, items: &[Entity]) -> Gutters {
        let mut g = Gutters {
            icon_max: 0.0,
            check_w: 0.0,
            has_check: false,
            compact: int(world, m, "gutter_compact") != 0,
            h_sep: int(world, m, "h_separation") as f32,
            v_sep: int(world, m, "v_separation"),
            start: int(world, m, "item_start_padding") as f32,
            end: int(world, m, "item_end_padding") as f32,
            indent: int(world, m, "indent") as f32,
        };
        for &i in items {
            let it = item_of(world, i);
            if it.separator || !shown_item(world, i) {
                continue;
            }
            g.icon_max = g.icon_max.max(icon_size(world, m, &it)[0]);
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
                g.check_w = g.check_w.max(tex_size(world, icon(world, m, n))[0]);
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
fn icon_size(world: &World, m: Entity, it: &UiMenuItem) -> [f32; 2] {
    let mut s = tex_size(world, it.icon);
    let mut max = int(world, m, "icon_max_width").max(0);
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
fn part(world: &World, i: Entity, part: &str) -> Option<Entity> {
    let name = world.symbol(part)?.0;
    let kids = tree::children(world, i);
    kids.into_iter().find(|&k| {
        world
            .get::<UiPart>(k)
            .is_some_and(|p| p.owner == Some(i) && p.part == name)
    })
}

/// The measured size of item `i`'s label part `name` (zero while it is hidden).
fn part_size(world: &World, i: Entity, name: &str) -> [f32; 2] {
    let Some(p) = part(world, i, name).filter(|&p| shown_item(world, p)) else {
        return [0.0; 2];
    };
    world.get::<UiMeasure>(p).map_or([0.0; 2], |m| m.min)
}

/// The measured size of item `i`'s text.
pub(crate) fn text_size(world: &World, i: Entity) -> [f32; 2] {
    part_size(world, i, ITEM_TEXT_PART)
}

/// The height of item `i`'s row without the separation (Godot's `_get_item_height`).
fn item_height(world: &World, m: Entity, i: Entity) -> f32 {
    let it = item_of(world, i);
    let mut icon_h = icon_size(world, m, &it)[1].trunc();
    if it.checkable != CHECKABLE_NONE && !it.separator {
        let c = tex_size(world, icon(world, m, "checked"))[1];
        let r = tex_size(world, icon(world, m, "radio_checked"))[1];
        icon_h = icon_h.max(c.max(r));
    }
    let text_h = part_size(world, i, ITEM_TEXT_PART)[1].trunc();
    let sep_h = if it.separator {
        box_min_h(world, m, "separator")
            .max(box_min_h(world, m, "labeled_separator_left"))
            .max(box_min_h(world, m, "labeled_separator_right"))
    } else {
        0.0
    };
    sep_h.max(text_h).max(icon_h)
}

/// The width of item `i`'s accelerator column (0 without one).
fn accel_width(world: &World, i: Entity, g: &Gutters) -> f32 {
    let w = part_size(world, i, ITEM_ACCEL_PART)[0];
    if w > 0.0 { g.h_sep * 2.0 + w } else { 0.0 }
}

/// Indentation, text and submenu arrow of item `i`.
fn body_width(world: &World, m: Entity, i: Entity, g: &Gutters) -> f32 {
    let it = item_of(world, i);
    let mut w = it.indent as f32 * g.indent + part_size(world, i, ITEM_TEXT_PART)[0];
    if it.submenu.is_some() {
        w += tex_size(world, icon(world, m, "submenu"))[0];
    }
    w
}

/// A menu item's own minimum: its row's natural width and its height with the separation.
fn item_min(world: &World, i: Entity, _width: f32) -> [f32; 2] {
    let Some(m) = tree::parent(world, i).filter(|&m| world.get::<UiMenu>(m).is_some()) else {
        return [0.0; 2];
    };
    let g = Gutters::of(world, m, &[i]);
    let w = g.start + g.width() + body_width(world, m, i, &g) + accel_width(world, i, &g) + g.end;
    [w, item_height(world, m, i) + g.v_sep as f32]
}

/// The content minimum of a menu item.
pub(crate) fn measure_fn(world: &World, e: Entity) -> Option<layout::MeasureFn> {
    world.get::<UiMenuItem>(e).map(|_| layout::MeasureFn {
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
    pub fn of(world: &World, m: Entity) -> Menu {
        let (_, panel) = style_box(world, m, "panel");
        let items: Vec<Entity> = menu_items(world, m)
            .into_iter()
            .filter(|&i| shown_item(world, i))
            .collect();
        let g = Gutters::of(world, m, &items);
        let (mut body, mut accel, mut height) = (0.0f32, 0.0f32, 0.0f32);
        for &i in &items {
            body = body.max(body_width(world, m, i, &g));
            accel = accel.max(accel_width(world, i, &g));
            height += item_height(world, m, i) + g.v_sep as f32;
        }
        // Godot reserves the check gutter's width in compact mode even without check items.
        let check = tex_size(world, icon(world, m, "checked"))[0]
            .max(tex_size(world, icon(world, m, "radio_checked"))[0]);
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
fn spawn_part(world: &mut World, i: Entity, name: &str) -> Entity {
    let l = spawn(world, "label", Some(i)).expect("a menu item is a node");
    world.get_mut::<UiNode>(l).unwrap().flags |= NODE_PART;
    let part = world.intern(name).0;
    world.insert(
        l,
        (UiPart {
            owner: Some(i),
            part,
        },),
    );
    l
}

fn set_visible(world: &mut World, e: Entity, on: bool) {
    if let Some(&c) = world.get::<UiCanvas>(e).filter(|c| c.visible != on) {
        world.insert(e, (UiCanvas { visible: on, ..c },));
    }
}

/// Godot's accelerator text of a binding (`ctrl+s` → `Ctrl+S`).
fn binding_text(binding: &str) -> String {
    let apple = luna_platform::command_is_meta();
    let parts: Vec<String> = binding
        .split('+')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let p = p.trim_start_matches("code:").trim_start_matches("Key");
            match p {
                "ctrl" => "Ctrl".into(),
                "shift" => "Shift".into(),
                "alt" => "Alt".into(),
                "meta" => "Meta".into(),
                "cmd" if apple => "Command".into(),
                "cmd" => "Ctrl".into(),
                k if k.chars().count() == 1 => k.to_uppercase(),
                k => k.to_string(),
            }
        })
        .collect();
    parts.join("+")
}

/// The accelerator text of item `it`: its shortcut's first input, else its `accel` (Godot's
/// `_get_accel_text`).
fn accel_text(world: &mut World, it: &UiMenuItem) -> String {
    if let Some(s) = it.shortcut.filter(|&s| world.contains(s)) {
        let blob = world.register_blob(input::SHORTCUT_EVENTS);
        let events = String::from_utf8_lossy(world.blob(s, blob).unwrap_or_default()).into_owned();
        return events
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map_or(String::new(), binding_text);
    }
    if it.accel != 0 {
        let name = world
            .symbol_name(Symbol(it.accel))
            .unwrap_or("")
            .to_string();
        return binding_text(&name);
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
fn sync_item(world: &mut World, m: Entity, i: Entity, x: usize, g: &Gutters, s: &UiMenuState) {
    let it = item_of(world, i);
    let text_id = world.register_blob(TEXT_BLOB);
    let label =
        part(world, i, ITEM_TEXT_PART).unwrap_or_else(|| spawn_part(world, i, ITEM_TEXT_PART));
    let accel =
        part(world, i, ITEM_ACCEL_PART).unwrap_or_else(|| spawn_part(world, i, ITEM_ACCEL_PART));
    let title = world.blob(i, text_id).unwrap_or_default().to_vec();
    if world.blob(label, text_id) != Some(&title[..]) {
        world.set_blob(label, text_id, title.clone());
    }
    let a = if it.separator {
        String::new()
    } else {
        accel_text(world, &it)
    };
    if world.blob(accel, text_id) != Some(a.as_bytes()) {
        world.set_blob(accel, text_id, a.as_bytes().to_vec());
    }
    set_visible(world, label, !(it.separator && title.is_empty()));
    set_visible(world, accel, !a.is_empty());
    let v2 = (g.v_sep / 2) as f32;
    let below = (g.v_sep - g.v_sep / 2) as f32;
    let left = if it.separator {
        let icon = icon_size(world, m, &it)[0];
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
        let old = *world.get::<UiPlace>(p).unwrap();
        let want = UiPlace {
            anchors: [0.0, 0.0, 1.0, 1.0],
            offsets,
            ..old
        };
        if want != old {
            world.insert(p, (want,));
        }
        let old = *world.get::<UiLabel>(p).unwrap();
        let l = UiLabel {
            h_align: align,
            v_align: text::VALIGN_CENTER,
            ..old
        };
        if l != old {
            world.insert(p, (l,));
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
    if world.get::<UiMenuRow>(i) != Some(&row) {
        world.insert(i, (row,));
    }
    let own = |dt, name| style::resolve(world, i, dt, name, "");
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
            style::set_override(world, p, name, v).expect("a label part is a node");
        }
    }
}

/// Before each layout: despawns menus whose owner is gone, keeps every menu's item parts, links
/// submenus to their items and runs the submenu timers.
pub(crate) fn sync(world: &mut World) {
    // shortcut: every menu and item is visited each frame; follow change logs when menus are
    // many.
    track(world);
    let t = now(world);
    for (m, _) in all::<UiMenu>(world) {
        if !world.contains(m) || world.get::<UiNode>(m).is_none() {
            continue;
        }
        let owner = world.get::<UiWindow>(m).and_then(|w| w.owner);
        if owner.is_some_and(|o| !world.contains(o)) {
            world.despawn(m);
            continue;
        }
        timers(world, m, t);
        let items = menu_items(world, m);
        let g = Gutters::of(world, m, &items);
        let s = state(world, m);
        for (x, &i) in items.iter().enumerate() {
            sync_item(world, m, i, x, &g, &s);
            if let Some(sub) = item_of(world, i).submenu.filter(|&s| is_menu(world, s))
                && world
                    .get::<UiWindow>(sub)
                    .is_some_and(|w| w.owner != Some(i))
            {
                world.get_mut::<UiWindow>(sub).unwrap().owner = Some(i);
            }
        }
    }
    super::menu_button::sync(world);
}

/// The submenu timer opens the submenu still under the pointer; the close-suspended timer
/// closes a submenu the pointer stopped short of.
fn timers(world: &mut World, m: Entity, t: f64) {
    let s = state(world, m);
    if s.submenu_since >= 0.0 {
        let delay = world
            .get::<UiMenu>(m)
            .map_or(0.2, |u| u.submenu_popup_delay);
        let delay = if delay <= 0.0 { 0.01 } else { delay as f64 };
        if t - s.submenu_since >= delay {
            edit_state(world, m, |s| s.submenu_since = -1.0);
            if s.focused == s.submenu_over && s.focused >= 0 {
                activate_submenu(world, m, s.focused as usize, false);
            }
        }
    }
    let s = state(world, m);
    if s.suspend_since >= 0.0 && t - s.suspend_since >= CLOSE_SUSPENDED {
        edit_state(world, m, |s| s.suspend_since = -1.0);
        let items = menu_items(world, m);
        let sub_of = |x: i32| {
            items
                .get(x.max(0) as usize)
                .filter(|_| x >= 0)
                .and_then(|&i| item_of(world, i).submenu)
                .filter(|&sub| shown(world, sub))
        };
        let (over, active) = (sub_of(s.submenu_over), sub_of(s.active_submenu));
        if let Some(sub) = over {
            let at = state(world, sub).last_at;
            close_or_suspend(world, sub, at);
        }
        if let Some(sub) = active.filter(|&sub| shown(world, sub)) {
            close_popup(world, sub, HIDE_REASON_CANCELED);
        }
    }
}

/// Follows menus opening and closing: an opened menu notes when and under which held buttons it
/// opened; a closed one drops its highlight, closes its submenus, frees its parent's submenu
/// state and turns its menu button off.
pub(crate) fn track(world: &mut World) {
    for (m, _) in all::<UiMenu>(world) {
        if !world.contains(m) {
            continue;
        }
        let s = state(world, m);
        let open = is_window(world, m) && is_shown(world, m);
        if open && !s.open {
            let mask = world
                .find_singleton(luna_platform_module::PLATFORM)
                .and_then(|p| world.get::<PointerState>(p))
                .map_or(0, |p| p.buttons);
            let t = now(world);
            edit_state(world, m, |s| {
                s.open = true;
                s.popup_at = t;
                s.initial_mask = mask;
                s.grabbed = mask != 0;
                s.inside = false;
            });
        } else if !open && s.open {
            let index = s.index;
            edit_state(world, m, |s| {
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
            let search = world.register_blob(SEARCH_BLOB);
            if world.blob(m, search).is_some_and(|b| !b.is_empty()) {
                world.set_blob(m, search, vec![]);
            }
            for i in menu_items(world, m) {
                if let Some(sub) = item_of(world, i).submenu.filter(|&s| shown(world, s)) {
                    let _ = hide_window(world, sub);
                }
            }
            if let Some(p) = parent_menu(world, m).filter(|_| index >= 0) {
                edit_state(world, p, |ps| {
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
            super::menu_button::popup_hidden(world, m);
        }
    }
}

// --- Opening -----------------------------------------------------------------------------------

/// Pops menu `m` up at its position, shrunk to its content (Godot's `_pre_popup`); `width` sets
/// its width first (still at least its minimum).
pub(crate) fn open_menu(world: &mut World, m: Entity, width: Option<f32>) -> Result<(), String> {
    menu_of(world, m)?;
    let u = *world.get::<UiMenu>(m).unwrap();
    let w = world.get_mut::<UiWindow>(m).unwrap();
    w.size = [
        if u.shrink_width { 0.0 } else { w.size[0] },
        if u.shrink_height { 0.0 } else { w.size[1] },
    ];
    if let Some(width) = width {
        w.size = [width, 0.0];
    }
    popup(world, m, [0.0; 4])?;
    track(world);
    Ok(())
}

/// The first item of `m` that is enabled, not a separator and shown, from `from` on (wrapping
/// back to 0 when `wrap`), searching forward or backward.
fn selectable(world: &World, m: Entity, from: i32, forward: bool) -> Option<usize> {
    let items = menu_items(world, m);
    let n = items.len() as i32;
    if n == 0 {
        return None;
    }
    let ok = |x: i32| {
        let i = items[x as usize];
        let it = item_of(world, i);
        !it.separator && !it.disabled && shown_item(world, i)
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
pub(crate) fn first_enabled(world: &World, m: Entity) -> Option<usize> {
    menu_items(world, m)
        .iter()
        .position(|&i| !item_of(world, i).disabled)
}

/// The window rect of `w` in the screen's logical units.
fn window_rect(world: &World, w: Entity) -> [f32; 4] {
    let x = world.get::<UiWindow>(w).copied().unwrap_or_default();
    [x.position[0], x.position[1], x.size[0], x.size[1]]
}

fn has(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[1] >= r[1] && p[0] < r[0] + r[2] && p[1] < r[1] + r[3]
}

/// Opens the submenu of item `x` of `m` beside it (Godot's `_activate_submenu`): right of the
/// menu (left under RTL), on the other side when it would leave the screen, its first item
/// level with the item; by keyboard its first enabled item is highlighted. The submenu's safe
/// rect is `m`'s rect, and the strips of `m` above and below the item close it.
fn activate_submenu(world: &mut World, m: Entity, x: usize, by_keyboard: bool) {
    let items = menu_items(world, m);
    let Some(&i) = items.get(x) else { return };
    let Some(sub) = item_of(world, i).submenu.filter(|&s| is_menu(world, s)) else {
        return;
    };
    if shown(world, sub) {
        return;
    }
    edit_state(world, m, |s| s.active_submenu = x as i32);
    {
        let w = world.get_mut::<UiWindow>(sub).unwrap();
        w.exclusive = false;
        w.owner = Some(i);
    }
    let this = window_rect(world, m);
    let size = window_min_size(world, sub);
    let screen = embedder(world).map_or([0.0; 2], |s| root_frame(world, s).0);
    let mut left = is_rtl(world, m);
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
    let item_top = world.get::<UiRect>(i).map_or(0.0, |r| r.position[1]);
    let (_, sub_panel) = style_box(world, sub, "panel");
    let py = this[1] + item_top - sub_panel[1];
    world.get_mut::<UiWindow>(sub).unwrap().position = [px, py];
    let first = if by_keyboard {
        first_enabled(world, sub).map_or(-1, |f| f as i32)
    } else {
        -1
    };
    edit_state(world, sub, |s| {
        s.index = x as i32;
        s.keyboard = by_keyboard;
        s.focused = first;
    });
    if open_menu(world, sub, None).is_err() {
        return;
    }
    let _ = set_popup_safe_rect(world, sub, this);
    let tx = if left { px + size[0] } else { px };
    let h = item_height(world, m, i) + int(world, m, "v_separation") as f32;
    let mut auto = [0.0; 8];
    if x != 0 {
        auto[..4].copy_from_slice(&[this[0], this[1], this[2], item_top]);
    }
    if x + 1 != items.len() {
        let bottom = item_top + h;
        auto[4..].copy_from_slice(&[this[0], this[1] + bottom, this[2], this[3] - bottom]);
    }
    edit_state(world, sub, |s| s.autohide = auto);
    edit_state(world, m, |s| {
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
/// (`item` the item, `i0` its id, `i1` its index). Check state is left alone. An option button
/// owning `m` selects the item.
pub fn activate_item(world: &mut World, m: Entity, x: usize, cause: u32) -> Result<(), String> {
    menu_of(world, m)?;
    let items = menu_items(world, m);
    let i = *items
        .get(x)
        .ok_or_else(|| format!("menu {} has no item {x}", m.to_bits()))?;
    let it = item_of(world, i);
    if it.separator {
        return Err(format!("item {x} of menu {} is a separator", m.to_bits()));
    }
    let id = reported_id(world, m, i);
    let own = *world.get::<UiMenu>(m).unwrap();
    let mut next = parent_menu(world, m);
    while let Some(p) = next {
        let pu = world.get::<UiMenu>(p).copied().unwrap_or_default();
        if !(hides_on(&own, &it) && hides_on(&pu, &it)) {
            break;
        }
        next = parent_menu(world, p);
        let _ = hide_window(world, p);
    }
    if hides_on(&own, &it) && shown(world, m) {
        let _ = hide_window(world, m);
    }
    track(world);
    let mut ev = event(world, "id_pressed", cause, m);
    ev.item = Some(i);
    ev.i = [id, x as i64];
    emit(world, ev, &[]);
    super::menu_button::item_pressed(world, m, x, cause);
    Ok(())
}

/// Activates the first enabled item of `m` (or of its submenus) whose shortcut, or accelerator,
/// matches `ev` (Godot's `activate_item_by_event`); shortcuts not global are skipped with
/// `global_only`.
pub(crate) fn activate_by_event(
    world: &mut World,
    m: Entity,
    r: &InputEvent,
    ev: &Device,
    global_only: bool,
    apple: bool,
) -> bool {
    let repeat = r.flags & luna_platform_module::INPUT_REPEAT != 0;
    for (x, i) in menu_items(world, m).into_iter().enumerate() {
        let it = item_of(world, i);
        if it.disabled || it.shortcut_disabled || (!it.allow_echo && repeat) {
            continue;
        }
        if let Some(s) = it.shortcut.filter(|&s| world.contains(s))
            && input::matches_shortcut(world, s, ev, apple)
            && (it.shortcut_global || !global_only)
        {
            let _ = activate_item(world, m, x, input::key_cause(r));
            return true;
        }
        if it.accel != 0
            && let Some(b) = world
                .symbol_name(Symbol(it.accel))
                .and_then(|n| n.parse::<luna_platform::Binding>().ok())
        {
            let action = luna_platform::Action {
                bindings: vec![b],
                deadzone: luna_platform::DEFAULT_DEADZONE,
            };
            if it.shortcut.is_none() && action.matches(ev, true, apple) {
                let _ = activate_item(world, m, x, input::key_cause(r));
                return true;
            }
        }
        if let Some(sub) = it.submenu.filter(|&s| is_menu(world, s))
            && sub != m
            && activate_by_event(world, sub, r, ev, global_only, apple)
        {
            return true;
        }
    }
    false
}

// --- Input -------------------------------------------------------------------------------------

/// The item area of `m` in the screen's units: its rect less the panel's margins.
fn clickable(world: &World, m: Entity) -> [f32; 4] {
    let r = window_rect(world, m);
    let (_, p) = style_box(world, m, "panel");
    [
        r[0] + p[0],
        r[1] + p[1],
        r[2] - p[0] - p[2],
        r[3] - p[1] - p[3],
    ]
}

/// The index of the shown item of `m` whose row holds `at` (Godot's `_get_mouse_over`).
fn item_at(world: &World, m: Entity, at: [f32; 2]) -> Option<usize> {
    if !has(clickable(world, m), at) {
        return None;
    }
    let origin = world.get::<UiWindow>(m).map_or([0.0; 2], |w| w.position);
    let y = at[1] - origin[1];
    menu_items(world, m).iter().position(|&i| {
        let r = world.get::<UiRect>(i).copied().unwrap_or_default();
        shown_item(world, i) && y >= r.position[1] && y < r.position[1] + r.size[1]
    })
}

fn emit_focused(world: &mut World, m: Entity, x: usize, cause: u32) {
    let items = menu_items(world, m);
    let id = reported_id(world, m, items[x]);
    let mut ev = event(world, "id_focused", cause, m);
    ev.item = Some(items[x]);
    ev.i[0] = id;
    emit(world, ev, &[]);
    super::menu_button::item_focused(world, m, x, cause);
}

/// The pointer over `at` in menu `m` (Godot's `_mouse_over_update`): highlights the item under
/// it, starting the submenu timer on a submenu item.
fn mouse_over_update(world: &mut World, m: Entity, at: [f32; 2]) {
    let over = item_at(world, m, at);
    let items = menu_items(world, m);
    let valid = over.filter(|&x| {
        let it = item_of(world, items[x]);
        !it.separator && !it.disabled
    });
    let Some(x) = valid else {
        edit_state(world, m, |s| {
            s.focused = -1;
            s.submenu_over = -1;
            s.submenu_since = -1.0;
        });
        return;
    };
    let s = state(world, m);
    let t = now(world);
    match item_of(world, items[x])
        .submenu
        .filter(|&s| is_menu(world, s))
    {
        Some(sub) if shown(world, sub) => {
            if s.submenu_over == x as i32 {
                edit_state(world, m, |s| s.last_submenu_at = at);
            }
            let ss = state(world, sub);
            if ss.active_submenu >= 0
                && let Some(second) = menu_items(world, sub)
                    .get(ss.active_submenu as usize)
                    .and_then(|&i| item_of(world, i).submenu)
                    .filter(|&s| shown(world, s))
            {
                close_popup(world, second, HIDE_REASON_CANCELED);
            }
        }
        Some(_) => {
            if s.submenu_over != x as i32 && !s.was_suspended && s.active_submenu == -1 {
                edit_state(world, m, |s| {
                    s.submenu_since = t;
                    s.submenu_over = x as i32;
                });
            }
        }
        None => edit_state(world, m, |s| {
            s.submenu_since = -1.0;
            s.submenu_over = -1;
        }),
    }
    edit_state(world, m, |s| s.focused = x as i32);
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
fn close_or_suspend(world: &mut World, sub: Entity, at: [f32; 2]) {
    let s = state(world, sub);
    let Some(p) = parent_menu(world, sub).filter(|_| s.index >= 0) else {
        close_popup(world, sub, HIDE_REASON_CANCELED);
        return;
    };
    if item_at(world, p, at) == Some(s.index as usize) {
        edit_state(world, p, |ps| {
            ps.exited_at = -1.0;
            ps.tested = false;
            ps.suspend_since = -1.0;
            ps.was_suspended = false;
            ps.submenu_since = -1.0;
        });
        return;
    }
    let t = now(world);
    let mut ps = state(world, p);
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
            set_state(world, p, ps);
            close_popup(world, sub, HIDE_REASON_CANCELED);
            return;
        }
    } else if ps.tested && t - ps.exited_at > CLOSE_SUSPENDED {
        set_state(world, p, ps);
        close_popup(world, sub, HIDE_REASON_CANCELED);
        return;
    }
    set_state(world, p, ps);
}

/// A popup that a parent's window focus closed stays open and takes the focus back while the
/// pointer is in its safe rect (Godot's `PopupMenu::_parent_focused`).
fn keep_safe(world: &mut World, at: [f32; 2]) {
    for w in stack(world) {
        let s = window_state(world, w);
        let safe = s.safe_rect;
        if s.closing && s.hide_reason == HIDE_REASON_UNFOCUSED && safe[2] > 0.0 && has(safe, at) {
            let s = UiWindowState {
                closing: false,
                popped_up: true,
                hide_reason: HIDE_REASON_NONE,
                ..s
            };
            set_window_state(world, w, s);
            grab_window_focus(world, Some(w), CAUSE_API);
        }
    }
}

/// The pointer entering a shown menu gives it the window focus; leaving it drops its highlight
/// (Godot's `NOTIFICATION_WM_MOUSE_ENTER` / `_EXIT`).
fn enter_exit(world: &mut World, at: [f32; 2], cause: u32) {
    let under = stack(world)
        .into_iter()
        .rev()
        .find(|&w| has(window_rect(world, w), at));
    for (m, _) in all::<UiMenu>(world) {
        if !world.contains(m) || !is_window(world, m) || !is_shown(world, m) {
            continue;
        }
        let inside = under == Some(m);
        let s = state(world, m);
        if inside && !s.inside {
            edit_state(world, m, |s| s.inside = true);
            if focused_window(world) != Some(m) {
                grab_window_focus(world, Some(m), cause);
            }
        } else if !inside && s.inside {
            edit_state(world, m, |s| {
                s.inside = false;
                s.focused = -1;
            });
        }
    }
}

/// Routes record `r` to the menu holding the window focus, before the nodes (Godot's
/// `_input_from_window`); returns whether the menu took it. `at` is the pointer in the screen's
/// logical units.
pub(crate) fn route(world: &mut World, r: &InputEvent, at: [f32; 2], apple: bool) -> bool {
    track(world);
    let cause = if r.cause == luna_platform_module::INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    };
    let pointer = matches!(r.kind, INPUT_POINTER_MOVED | INPUT_MOUSE_BUTTON);
    if pointer {
        keep_safe(world, at);
        if r.kind == INPUT_POINTER_MOVED {
            enter_exit(world, at, cause);
            keep_safe(world, at);
            super::menu_button::switch_on_hover(world, at);
        }
    }
    let Some(m) = focused_window(world).filter(|&w| is_menu(world, w)) else {
        return false;
    };
    match r.kind {
        INPUT_MOUSE_BUTTON => {
            button(world, m, r, at, cause);
            false
        }
        INPUT_POINTER_MOVED => {
            motion(world, m, at);
            false
        }
        INPUT_KEY | INPUT_GAMEPAD_BUTTON | INPUT_GAMEPAD_AXIS => keys(world, m, r, apple),
        _ => false,
    }
}

fn button(world: &mut World, m: Entity, r: &InputEvent, at: [f32; 2], cause: u32) {
    let bit = input::button_bit(world, r.code);
    let s = state(world, m);
    if bit != 1 && s.initial_mask & bit == 0 {
        return;
    }
    let area = clickable(world, m);
    if r.flags & INPUT_PRESSED != 0 {
        edit_state(world, m, |s| s.grabbed = false);
        // A press outside the panel closes the menu.
        if !has(window_rect(world, m), at) {
            close_popup(world, m, HIDE_REASON_CANCELED);
            return;
        }
        if !has(area, at) {
            return;
        }
        let items = menu_items(world, m);
        let Some(x) = item_at(world, m, at) else {
            return;
        };
        let it = item_of(world, items[x]);
        if it.separator || it.disabled || it.submenu.is_some_and(|s| shown(world, s)) {
            return;
        }
        mouse_over_update(world, m, at);
        return;
    }
    let grabbed = s.grabbed;
    edit_state(world, m, |s| {
        s.grabbed = false;
        s.initial_mask = 0;
    });
    if !has(area, at) {
        return;
    }
    if grabbed && now(world) - s.popup_at < GRAB_CLICK {
        return;
    }
    let Some(x) = item_at(world, m, at) else {
        if !grabbed {
            let _ = hide_window(world, m);
            track(world);
        }
        return;
    };
    let items = menu_items(world, m);
    let it = item_of(world, items[x]);
    if it.separator || it.disabled {
        return;
    }
    if let Some(sub) = it.submenu.filter(|&s| is_menu(world, s)) {
        if !shown(world, sub) {
            activate_submenu(world, m, x, false);
        }
        return;
    }
    let _ = activate_item(world, m, x, cause);
}

fn motion(world: &mut World, m: Entity, at: [f32; 2]) {
    let s = state(world, m);
    if s.last_at == at {
        return;
    }
    edit_state(world, m, |s| {
        s.last_at = at;
        s.keyboard = false;
    });
    let area = clickable(world, m);
    if s.index >= 0
        && let Some(p) = parent_menu(world, m)
    {
        let a = s.autohide;
        for r in [[a[0], a[1], a[2], a[3]], [a[4], a[5], a[6], a[7]]] {
            if r[2] > 0.0 && r[3] > 0.0 && !has(area, at) && has(r, at) {
                close_or_suspend(world, m, at);
                return;
            }
        }
        if state(world, p).suspend_since >= 0.0 {
            edit_state(world, p, |ps| ps.suspend_since = -1.0);
        }
    }
    if state(world, m).focused == -1 && !has(area, at) {
        let holder = parent_menu(world, m).filter(|_| s.index >= 0).unwrap_or(m);
        edit_state(world, holder, |s| s.last_submenu_at = at);
        return;
    }
    mouse_over_update(world, m, at);
}

/// Keys and gamepad input for focused menu `m`; returns whether it took them.
fn keys(world: &mut World, m: Entity, r: &InputEvent, apple: bool) -> bool {
    let Some(ev) = input::device_event(world, r) else {
        return false;
    };
    let items = menu_items(world, m);
    let cause = input::key_cause(r);
    if !items.is_empty() {
        let pressed = r.flags & INPUT_PRESSED != 0;
        let names = ["ui_down", "ui_up", "ui_left", "ui_right", "ui_accept"];
        let mut hit = 0u32;
        for (b, n) in names.iter().enumerate() {
            if input::action_matches(world, n, &ev, true, apple) {
                hit |= 1 << b;
            }
        }
        let fresh = if r.kind == INPUT_GAMEPAD_AXIS {
            let held = state(world, m).pad;
            edit_state(world, m, |s| s.pad = hit);
            hit & !held
        } else if pressed {
            hit
        } else {
            0
        };
        let s = state(world, m);
        let first = (0..names.len()).find(|b| fresh & (1 << b) != 0);
        match first {
            Some(0 | 1) => {
                let down = first == Some(0);
                let from = if down { s.focused + 1 } else { s.focused - 1 };
                let next = selectable(world, m, from, down);
                if let Some(x) = next {
                    edit_state(world, m, |s| s.focused = x as i32);
                    emit_focused(world, m, x, cause);
                    return true;
                }
                return false;
            }
            Some(2) => {
                if let Some(p) = parent_menu(world, m) {
                    edit_state(world, p, |s| s.keyboard = true);
                    let _ = hide_window(world, m);
                    track(world);
                    return true;
                }
                return super::menu_button::bar_step(world, m, -1);
            }
            Some(3) => {
                let f = s.focused;
                let opens = f >= 0
                    && items.get(f as usize).is_some_and(|&i| {
                        let it = item_of(world, i);
                        !it.separator && it.submenu.is_some()
                    })
                    && s.submenu_over != f;
                if opens {
                    activate_submenu(world, m, f as usize, true);
                    return true;
                }
                return super::menu_button::bar_step(world, m, 1);
            }
            Some(_) => {
                let f = s.focused;
                let Some(&i) = items.get(f.max(0) as usize).filter(|_| f >= 0) else {
                    return false;
                };
                let it = item_of(world, i);
                if it.separator {
                    return false;
                }
                if it.submenu.is_some() && s.submenu_over != f {
                    activate_submenu(world, m, f as usize, true);
                } else {
                    let _ = activate_item(world, m, f as usize, cause);
                }
                return true;
            }
            None => {}
        }
    }
    search(world, m, r)
}

/// Type-to-search: a typed character extends the search text (typed again alone, it cycles)
/// and highlights the next item whose text starts with it, ignoring case.
fn search(world: &mut World, m: Entity, r: &InputEvent) -> bool {
    let allow = world.get::<UiMenu>(m).is_some_and(|u| u.allow_search);
    if !allow || r.kind != INPUT_KEY || r.flags & INPUT_PRESSED == 0 {
        return false;
    }
    let Some(key) = world.symbol_name(Symbol(r.key)).map(str::to_string) else {
        return false;
    };
    let mut chars = key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return false;
    };
    if c.is_control() {
        return false;
    }
    let t = now(world);
    let s = state(world, m);
    let blob = world.register_blob(SEARCH_BLOB);
    let mut text = String::from_utf8_lossy(world.blob(m, blob).unwrap_or_default()).into_owned();
    if s.search_at < 0.0 || t - s.search_at > SEARCH_INTERVAL {
        text.clear();
    }
    edit_state(world, m, |s| s.search_at = t);
    if text != c.to_string() {
        text.push(c);
    }
    world.set_blob(m, blob, text.as_bytes().to_vec());
    let needle = text.to_lowercase();
    let items = menu_items(world, m);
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
        if text_of(world, items[x as usize])
            .to_lowercase()
            .starts_with(&needle)
        {
            edit_state(world, m, |s| s.focused = x);
            emit_focused(world, m, x as usize, input::key_cause(r));
            return true;
        }
        x += 1;
    }
    false
}

// --- Drawing -----------------------------------------------------------------------------------

/// Whether node `e` draws as a menu or a menu item.
pub(crate) fn draws(world: &World, e: Entity) -> bool {
    world.get::<UiMenu>(e).is_some() || world.get::<UiMenuItem>(e).is_some()
}

/// What a menu (its panel) or a menu item (hover box, separator, check box, icon, submenu
/// arrow) draws under its labels (Godot's `_draw_items`).
pub(crate) fn drawing(world: &World, e: Entity) -> Vec<u8> {
    if world.get::<UiNode>(e).is_none() {
        return vec![];
    }
    let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let mut l = DrawList::new();
    if world.get::<UiMenu>(e).is_some() {
        if let (Some(b), _) = style_box(world, e, "panel") {
            l.style_box(b, [0.0, 0.0, size[0], size[1]]);
        }
        return l.to_bytes();
    }
    let Some(&it) = world.get::<UiMenuItem>(e) else {
        return vec![];
    };
    let Some(m) = tree::parent(world, e).filter(|&m| world.get::<UiMenu>(m).is_some()) else {
        return vec![];
    };
    let items = menu_items(world, m);
    let Some(x) = items.iter().position(|&i| i == e) else {
        return vec![];
    };
    let shown_items: Vec<Entity> = items
        .iter()
        .copied()
        .filter(|&i| shown_item(world, i))
        .collect();
    let g = Gutters::of(world, m, &shown_items);
    let s = state(world, m);
    let rtl = is_rtl(world, m);
    let w = size[0];
    let v2 = (g.v_sep / 2) as f32;
    let h = size[1] - g.v_sep as f32;
    if highlighted(&s, x)
        && let (Some(b), _) = style_box(world, e, "hover")
    {
        l.style_box(b, [0.0, 0.0, w, size[1]]);
    }
    let mut ox = it.indent as f32 * g.indent;
    let isz = icon_size(world, m, &it);
    if it.separator {
        let text_w = part_size(world, e, ITEM_TEXT_PART)[0];
        let has_text = !text_of(world, e).is_empty();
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
                if let (true, (Some(b), _)) = (draw, style_box(world, e, name)) {
                    let sh = box_min_h(world, e, name);
                    let y = v2 + ((h - sh) / 2.0).floor();
                    l.style_box(b, [rect.0, y, rect.1, sh]);
                }
            }
        } else if let (Some(b), _) = style_box(world, e, "separator") {
            let sh = box_min_h(world, e, "separator");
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
        if let Some(t) = icon(world, e, &format!("{radio}{on}{dis}")) {
            let ts = tex_size(world, Some(t));
            let px = if rtl { w - ox - ts[0] } else { ox };
            l.texture(t, [px, v2 + ((h - ts[1]) / 2.0).floor()], it.icon_modulate);
        }
    }
    if let Some(t) = it.icon {
        let y = v2 + ((h - isz[1]) / 2.0).floor();
        let px = if it.separator {
            let text_w = part_size(world, e, ITEM_TEXT_PART)[0];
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
        if let Some(t) = icon(world, e, name) {
            let ts = tex_size(world, Some(t));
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
    /// Input of `luna.ui.menu.v1` `show_popup`: a menu button, an option button or a popup menu.
    #[derive(Default)]
    pub struct MenuNode { pub node: Option<Entity> }
}

component! {
    /// Input of `luna.ui.menu.v1` `option_select`: an option button and an item index (-1
    /// none).
    #[derive(Default)]
    pub struct OptionSelect { pub node: Option<Entity>, pub index: i32 }
}

component! {
    /// Output of the `luna.ui.menu.v1` entries.
    #[derive(Default)]
    pub struct MenuDone {}
}

luna_app::api_facade! {
    /// Typed calls into `luna.ui.menu.v1`: activating and highlighting menu items, popping
    /// menus up and selecting options from any module.
    pub mod menu_api = "luna.ui.menu.v1" {
        0 => fn activate_item(MenuIndex) -> MenuDone;
        1 => fn set_focused_item(MenuIndex) -> MenuDone;
        2 => fn show_popup(MenuNode) -> MenuDone;
        3 => fn option_select(OptionSelect) -> MenuDone;
    }
}

/// Provides `luna.ui.menu.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide_api(include_str!("../../api/luna.ui.menu.v1.luna"), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, OK, WRONG_PHASE};
    let done = match call.entry {
        0 | 1 => {
            let Ok(i) = call.input::<MenuIndex>() else {
                return INVALID;
            };
            let entry = call.entry;
            let Some(w) = call.world.write() else {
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
            let Some(w) = call.world.write() else {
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
                Some(n) => match super::menu_button::show_popup(w, n, false) {
                    Ok(()) => OK,
                    Err(_) => NOT_FOUND,
                },
                None => NOT_FOUND,
            }
        }
        _ => {
            let Ok(i) = call.input::<OptionSelect>() else {
                return INVALID;
            };
            let Some(w) = call.world.write() else {
                return WRONG_PHASE;
            };
            let Some(n) = i.node.filter(|&n| {
                w.contains(n) && w.get::<super::menu_button::UiOptionButton>(n).is_some()
            }) else {
                return NOT_FOUND;
            };
            match super::menu_button::option_select(w, n, i.index) {
                Ok(()) => OK,
                Err(_) => INVALID,
            }
        }
    };
    if done != OK {
        return done;
    }
    call.output(&MenuDone {})
}
