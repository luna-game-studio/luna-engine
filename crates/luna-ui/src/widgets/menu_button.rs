//! Buttons that open popup menus: menu buttons (`menu_button`, Godot's MenuButton), option
//! buttons (`option_button`, OptionButton: a dropdown showing its selected item) and menu bars
//! (`menu_bar`, MenuBar: a row of menu buttons that switch on hover and step with the arrows).
//!
//! Each button owns a `popup_menu` window (`UiWindow::owner` the button), made when first
//! needed and despawned with the button. Pressing the button pops the menu up below it, or
//! hides it when shown; the button reads pressed while its menu is shown. An option button's
//! items are radio items of its menu: picking one selects it (`item_selected`) and the button
//! shows its text and icon.

use luna_ecs::{Entity, World, component};
use luna_platform::InputEvent as Device;
use luna_platform_module::{INPUT_PRESSED, InputEvent};

use super::button::{self, MOUSE_MASK_LEFT, MOUSE_MASK_RIGHT, UiButton, UiPressable};
use super::menu::{self, CHECKABLE_RADIO, UiMenu, UiMenuItem};
use crate::events::{CAUSE_API, CAUSE_KEY, emit, event};
use crate::overlay::*;
use crate::style::{DATA_CONSTANT, value};
use crate::text::{self, TEXT_BLOB, UiLabel};
use crate::*;

component! {
    /// A menu button (Godot's MenuButton): `popup` is its `popup_menu` (made when missing).
    /// With `switch_on_hover`, hovering it while a sibling's menu is open opens its menu
    /// instead. With `disable_shortcuts` its menu's shortcuts do not fire.
    #[derive(Default)]
    pub struct UiMenuButton {
        pub popup: Option<Entity>,
        pub switch_on_hover: bool,
        pub disable_shortcuts: bool,
    }
}

component! {
    /// An option button (Godot's OptionButton): `popup` holds its items, `selected` the
    /// selected index (-1 none). With `fit_to_longest_item` it is as wide as its widest item
    /// and its menu. Written by `luna.ui`: `longest` (the widest item's text and icon) and
    /// `popup_width` (its menu's minimum width).
    pub struct UiOptionButton {
        pub popup: Option<Entity>,
        pub longest: [f32; 2],
        pub popup_width: f32,
        pub selected: i32,
        pub allow_reselect: bool,
        pub fit_to_longest_item: bool,
        pub disable_shortcuts: bool,
    }
}

impl Default for UiOptionButton {
    fn default() -> Self {
        UiOptionButton {
            popup: None,
            longest: [0.0; 2],
            popup_width: 0.0,
            selected: -1,
            allow_reselect: false,
            fit_to_longest_item: true,
            disable_shortcuts: false,
        }
    }
}

component! {
    /// A menu bar (Godot's MenuBar): a row of the menu buttons among its children, laid out
    /// `h_separation` apart. Its `flat`, `switch_on_hover` and `disable_shortcuts` reach every
    /// menu button in it.
    pub struct UiMenuBar {
        pub flat: bool,
        pub switch_on_hover: bool,
        pub disable_shortcuts: bool,
    }
}

impl Default for UiMenuBar {
    fn default() -> Self {
        UiMenuBar {
            flat: false,
            switch_on_hover: true,
            disable_shortcuts: false,
        }
    }
}

pub(crate) fn register(world: &mut World) {
    world.register::<UiMenuButton>();
    world.register::<UiOptionButton>();
    world.register::<UiMenuBar>();
}

/// Defines the kinds `menu_button`, `option_button` and `menu_bar` when they are missing.
pub(crate) fn define_kinds(world: &mut World) {
    let pressable = UiPressable {
        toggle_mode: true,
        action_mode: button::ACTION_MODE_BUTTON_PRESS,
        ..UiPressable::default()
    };
    let label = |h_align| UiLabel {
        h_align,
        trim_flags: 128,
        ..UiLabel::default()
    };
    let focus = |mode| UiFocus {
        mode,
        ..UiFocus::default()
    };
    if let Some(e) = kinds::define(world, "menu_button", "MenuButton") {
        let flat = UiButton {
            flat: true,
            ..UiButton::default()
        };
        world.insert(e, (pressable, flat, label(text::ALIGN_H_CENTER)));
        world.insert(e, (UiMenuButton::default(), focus(FOCUS_ACCESSIBILITY)));
    }
    if let Some(e) = kinds::define(world, "option_button", "OptionButton") {
        world.insert(e, (pressable, UiButton::default(), label(text::ALIGN_LEFT)));
        world.insert(e, (UiOptionButton::default(), focus(FOCUS_ALL)));
    }
    if let Some(e) = kinds::define(world, "menu_bar", "MenuBar") {
        world.insert(e, (UiBox::default(), UiMenuBar::default()));
        world.insert(e, (focus(FOCUS_ACCESSIBILITY),));
    }
}

/// The theme items a menu bar reads.
pub(crate) fn theme_items(world: &World, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    world
        .get::<UiMenuBar>(e)
        .map(|_| -> &'static [(u8, &'static str)] { &[(DATA_CONSTANT, "h_separation")] })
}

fn popup_field(world: &World, b: Entity) -> Option<Option<Entity>> {
    if let Some(m) = world.get::<UiMenuButton>(b) {
        return Some(m.popup);
    }
    world.get::<UiOptionButton>(b).map(|o| o.popup)
}

/// The popup menu of menu or option button `b`, made when it has none.
pub fn button_popup(world: &mut World, b: Entity) -> Result<Entity, String> {
    let Some(p) = popup_field(world, b) else {
        return Err(format!(
            "entity {} is no menu button or option button",
            b.to_bits()
        ));
    };
    if let Some(p) = p.filter(|&p| menu::is_menu(world, p)) {
        return Ok(p);
    }
    let p = spawn(world, "popup_menu", None)?;
    world.get_mut::<UiWindow>(p).unwrap().owner = Some(b);
    if let Some(m) = world.get_mut::<UiMenuButton>(b) {
        m.popup = Some(p);
    } else {
        world.get_mut::<UiMenu>(p).unwrap().shrink_width = false;
        world.get_mut::<UiOptionButton>(b).unwrap().popup = Some(p);
    }
    Ok(p)
}

/// The menu bar holding menu button `b`.
fn bar_of(world: &World, b: Entity) -> Option<Entity> {
    tree::parent(world, b).filter(|&p| world.get::<UiMenuBar>(p).is_some())
}

/// The button owning menu `m`.
fn owner_button(world: &World, m: Entity) -> Option<Entity> {
    let o = world.get::<UiWindow>(m)?.owner?;
    (world.get::<UiMenuButton>(o).is_some() || world.get::<UiOptionButton>(o).is_some())
        .then_some(o)
}

/// Pops up the menu of menu or option button `b` below it (Godot's `show_popup`): not by the
/// mouse, its selected (option button) or first enabled item is highlighted. A menu button
/// emits `about_to_popup` first and reads pressed while its menu is shown.
pub fn show_popup(world: &mut World, b: Entity, by_mouse: bool) -> Result<(), String> {
    let p = button_popup(world, b)?;
    let g = world.get::<UiGlobal>(b).copied().unwrap_or_default();
    let size = world.get::<UiRect>(b).map_or([0.0; 2], |r| r.size);
    let mut at = [g.xform[4], g.xform[5] + size[1]];
    let option = world.get::<UiOptionButton>(b).copied();
    let mut focus = menu::first_enabled(world, p);
    let width = if let Some(o) = option {
        let items = menu::menu_items(world, p);
        let current = items
            .get(o.selected.max(0) as usize)
            .filter(|_| o.selected >= 0);
        if current.is_some_and(|&c| !world.get::<UiMenuItem>(c).unwrap().disabled) {
            focus = Some(o.selected as usize);
        }
        world.get_mut::<UiWindow>(p).unwrap().min_size = [0.0; 2];
        Some(size[0])
    } else {
        let ev = event(world, "about_to_popup", CAUSE_API, b);
        emit(world, ev, &[]);
        let screen = embedder(world).map_or([0.0; 2], |s| root_frame(world, s).0);
        let max_h = screen[1] - at[1];
        let max = if max_h >= 4.0 * size[1] {
            [16384.0, max_h]
        } else {
            [0.0; 2]
        };
        world.get_mut::<UiWindow>(p).unwrap().max_size = max;
        if g.flags & GLOBAL_RTL != 0 {
            at[0] += size[0] - window_min_size(world, p)[0];
        }
        bar_of(world, b).map(|_| size[0])
    };
    world.get_mut::<UiWindow>(p).unwrap().position = at;
    let focused = if by_mouse { None } else { focus };
    menu::set_focused_item(world, p, focused)?;
    menu::open_menu(world, p, width)?;
    if option.is_none() {
        button::set_pressed(world, b, true);
    }
    Ok(())
}

/// Button `e` was pressed (before its `pressed` event): a menu or option button hides its
/// shown menu, else pops it up.
pub(crate) fn pressed(world: &mut World, e: Entity, cause: u32) {
    let Ok(p) = button_popup(world, e) else {
        return;
    };
    if is_window(world, p) && is_shown(world, p) {
        let _ = hide_window(world, p);
        menu::track(world);
        return;
    }
    let _ = show_popup(world, e, cause != CAUSE_KEY && cause != CAUSE_API);
}

/// Menu `m` hid: the button owning it reads unpressed again.
pub(crate) fn popup_hidden(world: &mut World, m: Entity) {
    if let Some(b) = owner_button(world, m) {
        button::set_pressed(world, b, false);
    }
}

/// Item `x` of menu `m` was activated: an option button owning `m` selects it and emits
/// `item_selected`.
pub(crate) fn item_pressed(world: &mut World, m: Entity, x: usize, cause: u32) {
    if let Some(b) = owner_button(world, m).filter(|&b| world.get::<UiOptionButton>(b).is_some()) {
        select(world, b, x as i32, Some(cause));
    }
}

/// Item `x` of menu `m` was highlighted from the keyboard: an option button owning `m` emits
/// `item_focused` with the index of the first item of the same id.
pub(crate) fn item_focused(world: &mut World, m: Entity, x: usize, cause: u32) {
    let Some(b) = owner_button(world, m).filter(|&b| world.get::<UiOptionButton>(b).is_some())
    else {
        return;
    };
    let items = menu::menu_items(world, m);
    let id = items.get(x).map_or(-1, |&i| {
        let it = world.get::<UiMenuItem>(i).unwrap();
        if it.id >= 0 { it.id } else { x as i64 }
    });
    let index = menu::item_index(world, m, id).map_or(-1, |i| i as i64);
    let mut ev = event(world, "item_focused", cause, b);
    ev.i[0] = index;
    emit(world, ev, &[]);
}

// --- Option buttons ----------------------------------------------------------------------------

fn option_of(world: &World, b: Entity) -> Result<UiOptionButton, String> {
    world
        .get::<UiOptionButton>(b)
        .copied()
        .ok_or_else(|| format!("entity {} is no option button", b.to_bits()))
}

/// Selects item `x` of option button `b` (-1 none): checks only it and shows its text and
/// icon (Godot's `_select`). Re-selecting does nothing unless `allow_reselect`. With `emit`
/// (its cause) the button emits `item_selected`.
fn select(world: &mut World, b: Entity, x: i32, emit_cause: Option<u32>) {
    let Ok(o) = option_of(world, b) else { return };
    if x == o.selected && !o.allow_reselect {
        return;
    }
    let Ok(p) = button_popup(world, b) else {
        return;
    };
    let items = menu::menu_items(world, p);
    if x >= items.len() as i32 || x < -1 {
        return;
    }
    for (k, &i) in items.iter().enumerate() {
        let it = world.get_mut::<UiMenuItem>(i).unwrap();
        if it.checked != (k as i32 == x) {
            it.checked = k as i32 == x;
        }
    }
    world.get_mut::<UiOptionButton>(b).unwrap().selected = x;
    show_selected(world, b);
    if let Some(cause) = emit_cause {
        let mut ev = event(world, "item_selected", cause, b);
        ev.i[0] = x as i64;
        emit(world, ev, &[]);
    }
}

/// Option button `b` shows its selected item's text and icon (none: empty).
fn show_selected(world: &mut World, b: Entity) {
    let Ok(o) = option_of(world, b) else { return };
    let item = o.popup.and_then(|p| {
        let items = menu::menu_items(world, p);
        items
            .get(o.selected.max(0) as usize)
            .copied()
            .filter(|_| o.selected >= 0)
    });
    let id = world.register_blob(TEXT_BLOB);
    let text = item
        .and_then(|i| world.blob(i, id).map(<[u8]>::to_vec))
        .unwrap_or_default();
    if world.blob(b, id).unwrap_or_default() != &text[..] {
        world.set_blob(b, id, text);
    }
    let icon = item.and_then(|i| world.get::<UiMenuItem>(i).unwrap().icon);
    if let Some(u) = world.get_mut::<UiButton>(b)
        && u.icon != icon
    {
        u.icon = icon;
    }
}

/// Selects item `x` of option button `b` (-1 none) without `item_selected` (Godot's `select`).
pub fn option_select(world: &mut World, b: Entity, x: i32) -> Result<(), String> {
    option_of(world, b)?;
    let n = option_item_count(world, b) as i32;
    if x < -1 || x >= n {
        return Err(format!("option button {} has no item {x}", b.to_bits()));
    }
    select(world, b, x, None);
    Ok(())
}

/// Adds an item showing `text` (and `icon`) to option button `b` (Godot's `add_item` and
/// `add_icon_item`); the first selectable item is selected. `id` below 0 becomes its index.
pub fn option_add_item(
    world: &mut World,
    b: Entity,
    text: &str,
    icon: Option<Entity>,
    id: i64,
) -> Result<Entity, String> {
    option_of(world, b)?;
    let first = !option_has_selectable_items(world, b);
    let p = button_popup(world, b)?;
    let i = menu::add_check_item(world, p, text, id, CHECKABLE_RADIO)?;
    world.get_mut::<UiMenuItem>(i).unwrap().icon = icon;
    if first {
        let n = option_item_count(world, b) as i32;
        select(world, b, n - 1, None);
    }
    Ok(i)
}

/// Adds a separator (labelled by `text` when not empty) to option button `b`.
pub fn option_add_separator(world: &mut World, b: Entity, text: &str) -> Result<Entity, String> {
    option_of(world, b)?;
    let p = button_popup(world, b)?;
    menu::add_separator(world, p, text, -1)
}

/// Removes item `x` of option button `b`; removing the selected item selects none (Godot keeps
/// the selected index when an earlier item goes).
pub fn option_remove_item(world: &mut World, b: Entity, x: usize) -> Result<(), String> {
    let o = option_of(world, b)?;
    let p = button_popup(world, b)?;
    menu::remove_item(world, p, x)?;
    if o.selected == x as i32 {
        select(world, b, -1, None);
    }
    Ok(())
}

/// Removes every item of option button `b` and selects none.
pub fn option_clear(world: &mut World, b: Entity) -> Result<(), String> {
    option_of(world, b)?;
    let p = button_popup(world, b)?;
    menu::clear_menu(world, p)?;
    select(world, b, -1, None);
    Ok(())
}

/// The items of option button `b`.
pub fn option_items(world: &World, b: Entity) -> Vec<Entity> {
    let p = world.get::<UiOptionButton>(b).and_then(|o| o.popup);
    p.map_or(vec![], |p| menu::menu_items(world, p))
}

/// How many items option button `b` has.
pub fn option_item_count(world: &World, b: Entity) -> usize {
    option_items(world, b).len()
}

/// The index of the first item of option button `b` with `id`.
pub fn option_item_index(world: &World, b: Entity, id: i64) -> Option<usize> {
    let p = world.get::<UiOptionButton>(b).and_then(|o| o.popup)?;
    menu::item_index(world, p, id)
}

/// The id of item `x` of option button `b` (-1 for none).
pub fn option_item_id(world: &World, b: Entity, x: i32) -> i64 {
    let items = option_items(world, b);
    match items.get(x.max(0) as usize).filter(|_| x >= 0) {
        Some(&i) => world.get::<UiMenuItem>(i).unwrap().id,
        None => -1,
    }
}

/// The id of option button `b`'s selected item (-1 for none).
pub fn option_selected_id(world: &World, b: Entity) -> i64 {
    let x = world.get::<UiOptionButton>(b).map_or(-1, |o| o.selected);
    option_item_id(world, b, x)
}

/// The first (or with `from_last` the last) item that is enabled and not a separator.
pub fn option_selectable_item(world: &World, b: Entity, from_last: bool) -> Option<usize> {
    let items = option_items(world, b);
    let ok = |&(_, &i): &(usize, &Entity)| {
        let it = world.get::<UiMenuItem>(i).unwrap();
        !it.disabled && !it.separator
    };
    if from_last {
        items.iter().enumerate().rev().find(ok).map(|(x, _)| x)
    } else {
        items.iter().enumerate().find(ok).map(|(x, _)| x)
    }
}

/// Whether option button `b` has an item that is enabled and not a separator.
pub fn option_has_selectable_items(world: &World, b: Entity) -> bool {
    option_selectable_item(world, b, false).is_some()
}

// --- Menu bars ---------------------------------------------------------------------------------

/// Adds a menu titled `title` to menu bar `bar`: a menu button themed as `MenuBar`, after the
/// bar's other menus. Returns the button; its menu is `button_popup`.
pub fn menu_bar_add_menu(world: &mut World, bar: Entity, title: &str) -> Result<Entity, String> {
    if world.get::<UiMenuBar>(bar).is_none() {
        return Err(format!("entity {} is no menu bar", bar.to_bits()));
    }
    let b = spawn(world, "menu_button", Some(bar))?;
    let style = world.intern("MenuBar").0;
    world.get_mut::<UiStyle>(b).unwrap().type_name = style;
    text::set_text(world, b, title);
    button_popup(world, b)?;
    Ok(b)
}

/// The menu buttons of menu bar `bar`, in order (Godot's menus).
pub fn menu_bar_menus(world: &World, bar: Entity) -> Vec<Entity> {
    let kids = tree::children(world, bar);
    kids.into_iter()
        .filter(|&k| world.get::<UiMenuButton>(k).is_some())
        .collect()
}

fn usable(world: &World, b: Entity) -> bool {
    let visible = world.get::<UiCanvas>(b).is_none_or(|c| c.visible);
    let disabled = world.get::<UiPressable>(b).is_some_and(|p| p.disabled);
    visible && !disabled
}

/// `ui_left` (`dir` -1) or `ui_right` (1) in menu `m` of a menu bar: the bar's next shown,
/// enabled menu opens with its first item highlighted and `m` hides (Godot's MenuBar
/// `gui_input`). Returns whether `m` belongs to a bar.
pub(crate) fn bar_step(world: &mut World, m: Entity, dir: i32) -> bool {
    let Some(b) = owner_button(world, m) else {
        return false;
    };
    let Some(bar) = bar_of(world, b) else {
        return false;
    };
    let menus = menu_bar_menus(world, bar);
    let n = menus.len() as i32;
    let Some(at) = menus.iter().position(|&x| x == b) else {
        return false;
    };
    let mut next = at as i32;
    loop {
        next = (next + dir).rem_euclid(n);
        if next == at as i32 || usable(world, menus[next as usize]) {
            break;
        }
    }
    let _ = hide_window(world, m);
    menu::track(world);
    let _ = show_popup(world, menus[next as usize], false);
    true
}

/// While a menu button's menu is shown and the pointer is over no window: hovering another
/// enabled menu button with `switch_on_hover` in the same parent opens its menu instead
/// (Godot's MenuButton internal process).
pub(crate) fn switch_on_hover(world: &mut World, at: [f32; 2]) {
    if stack(world).into_iter().any(|w| {
        let x = world.get::<UiWindow>(w).copied().unwrap_or_default();
        let r = [x.position[0], x.position[1], x.size[0], x.size[1]];
        at[0] >= r[0] && at[1] >= r[1] && at[0] < r[0] + r[2] && at[1] < r[1] + r[3]
    }) {
        return;
    }
    let Some(other) = find_control(world, at) else {
        return;
    };
    let Some(&o) = world.get::<UiMenuButton>(other) else {
        return;
    };
    if !o.switch_on_hover || !usable(world, other) {
        return;
    }
    for (b, mb) in all::<UiMenuButton>(world) {
        let Some(p) = mb
            .popup
            .filter(|&p| b != other && is_window(world, p) && is_shown(world, p))
        else {
            continue;
        };
        let inside = tree::parent(world, b).is_some_and(|parent| {
            std::iter::successors(Some(other), |&x| tree::parent(world, x)).any(|x| x == parent)
        });
        if !inside {
            continue;
        }
        let _ = hide_window(world, p);
        menu::track(world);
        let _ = show_popup(world, other, true);
        return;
    }
}

/// The shortcut stage for menus: a pressed key or gamepad button activates the first matching
/// item of a shown, enabled menu or option button's menu.
pub(crate) fn shortcut(world: &mut World, r: &InputEvent, ev: &Device, apple: bool) -> bool {
    if r.flags & INPUT_PRESSED == 0 {
        return false;
    }
    let mut owners: Vec<(Entity, Option<Entity>, bool)> = all::<UiMenuButton>(world)
        .into_iter()
        .map(|(b, m)| (b, m.popup, m.disable_shortcuts))
        .collect();
    owners.extend(
        all::<UiOptionButton>(world)
            .into_iter()
            .map(|(b, o)| (b, o.popup, o.disable_shortcuts)),
    );
    for (b, p, off) in owners {
        let Some(p) = p.filter(|&p| menu::is_menu(world, p)) else {
            continue;
        };
        if off || !usable(world, b) || input::shown_in(world, b).is_none() {
            continue;
        }
        if menu::activate_by_event(world, p, r, ev, false, apple) {
            return true;
        }
    }
    false
}

/// Before each layout: menu bars pass their settings to their menu buttons and their spacing to
/// their row; option buttons show their selected item and note their widest item; menus of
/// buttons that are hidden close.
pub(crate) fn sync(world: &mut World) {
    for (bar, u) in all::<UiMenuBar>(world) {
        if world.get::<UiNode>(bar).is_none() {
            continue;
        }
        let sep = value(world, bar, DATA_CONSTANT, "h_separation").int();
        if let Some(b) = world.get_mut::<UiBox>(bar)
            && b.separation != sep
        {
            b.separation = sep;
        }
        for b in menu_bar_menus(world, bar) {
            let mb = *world.get::<UiMenuButton>(b).unwrap();
            let want = UiMenuButton {
                switch_on_hover: u.switch_on_hover,
                disable_shortcuts: u.disable_shortcuts,
                ..mb
            };
            if want != mb {
                world.insert(b, (want,));
            }
            if let Some(x) = world.get_mut::<UiButton>(b)
                && x.flat != u.flat
            {
                x.flat = u.flat;
            }
            if let Some(x) = world.get_mut::<UiPressable>(b)
                && x.button_mask != MOUSE_MASK_LEFT | MOUSE_MASK_RIGHT
            {
                x.button_mask = MOUSE_MASK_LEFT | MOUSE_MASK_RIGHT;
            }
        }
    }
    for (b, o) in all::<UiOptionButton>(world) {
        let Some(p) = o.popup.filter(|&p| menu::is_menu(world, p)) else {
            continue;
        };
        show_selected(world, b);
        let mut longest = [0.0f32; 2];
        for i in menu::menu_items(world, p) {
            let it = *world.get::<UiMenuItem>(i).unwrap();
            if it.separator {
                continue;
            }
            let t = menu::text_size(world, i);
            let icon =
                crate::layout::arrangers::split::texture_size(world, it.icon).map(|v| v as f32);
            let sep = value(world, b, DATA_CONSTANT, "h_separation").int() as f32;
            let w = t[0] + if icon[0] > 0.0 { icon[0] + sep } else { 0.0 };
            longest = [longest[0].max(w), longest[1].max(t[1]).max(icon[1])];
        }
        let width = world.get::<UiMeasure>(p).map_or(0.0, |m| m.min[0]);
        let want = UiOptionButton {
            longest,
            popup_width: width,
            ..o
        };
        if want != o {
            world.insert(b, (want,));
        }
    }
    let buttons: Vec<(Entity, Option<Entity>)> = all::<UiMenuButton>(world)
        .into_iter()
        .map(|(b, m)| (b, m.popup))
        .chain(
            all::<UiOptionButton>(world)
                .into_iter()
                .map(|(b, o)| (b, o.popup)),
        )
        .collect();
    for (b, p) in buttons {
        if let Some(p) = p.filter(|&p| is_window(world, p) && is_shown(world, p))
            && input::shown_in(world, b).is_none()
        {
            let _ = hide_window(world, p);
        }
    }
}

/// The arrow of option button `e` and its size, when its theme has one.
pub(crate) fn option_arrow(world: &World, e: Entity) -> Option<(Entity, [f32; 2])> {
    world.get::<UiOptionButton>(e)?;
    let t = value(world, e, crate::style::DATA_ICON, "arrow").entity()?;
    let s = crate::layout::arrangers::split::texture_size(world, Some(t)).map(|v| v as f32);
    (s[0] > 0.0 || s[1] > 0.0).then_some((t, s))
}
