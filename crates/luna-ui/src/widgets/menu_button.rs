//! Buttons that open popup menus: menu buttons (`menu_button`, Godot's MenuButton), option
//! buttons (`option_button`, OptionButton: a dropdown showing its selected item) and menu bars
//! (`menu_bar`, MenuBar: a row of menu buttons that switch on hover and step with the arrows).
//!
//! Each button owns a `popup_menu` window (`UiWindow::owner` the button), made when first
//! needed and despawned with the button. Pressing the button pops the menu up below it, or
//! hides it when shown; the button reads pressed while its menu is shown. An option button's
//! items are radio items of its menu: picking one selects it (`item_selected`) and the button
//! shows its text and icon.

use luna_ecs::{Entity, Registry, component};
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

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiMenuButton>();
    registry.register::<UiOptionButton>();
    registry.register::<UiMenuBar>();
}

/// Defines the kinds `menu_button`, `option_button` and `menu_bar` when they are missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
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
    if let Some(e) = kinds::define(registry, "menu_button", "MenuButton") {
        let flat = UiButton {
            flat: true,
            ..UiButton::default()
        };
        registry.insert(e, (pressable, flat, label(text::ALIGN_H_CENTER)));
        registry.insert(e, (UiMenuButton::default(), focus(FOCUS_ACCESSIBILITY)));
    }
    if let Some(e) = kinds::define(registry, "option_button", "OptionButton") {
        registry.insert(e, (pressable, UiButton::default(), label(text::ALIGN_LEFT)));
        registry.insert(e, (UiOptionButton::default(), focus(FOCUS_ALL)));
    }
    if let Some(e) = kinds::define(registry, "menu_bar", "MenuBar") {
        registry.insert(e, (UiBox::default(), UiMenuBar::default()));
        registry.insert(e, (focus(FOCUS_ACCESSIBILITY),));
    }
}

/// The theme items a menu bar reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    registry
        .get::<UiMenuBar>(e)
        .map(|_| -> &'static [(u8, &'static str)] { &[(DATA_CONSTANT, "h_separation")] })
}

fn popup_field(registry: &Registry, b: Entity) -> Option<Option<Entity>> {
    if let Some(m) = registry.get::<UiMenuButton>(b) {
        return Some(m.popup);
    }
    registry.get::<UiOptionButton>(b).map(|o| o.popup)
}

/// The popup menu of menu or option button `b`, made when it has none.
pub fn button_popup(registry: &mut Registry, b: Entity) -> Result<Entity, String> {
    let Some(p) = popup_field(registry, b) else {
        return Err(format!(
            "entity {} is no menu button or option button",
            b.to_bits()
        ));
    };
    if let Some(p) = p.filter(|&p| menu::is_menu(registry, p)) {
        return Ok(p);
    }
    let p = spawn(registry, "popup_menu", None)?;
    registry.get_mut::<UiWindow>(p).unwrap().owner = Some(b);
    if let Some(m) = registry.get_mut::<UiMenuButton>(b) {
        m.popup = Some(p);
    } else {
        registry.get_mut::<UiMenu>(p).unwrap().shrink_width = false;
        registry.get_mut::<UiOptionButton>(b).unwrap().popup = Some(p);
    }
    Ok(p)
}

/// The menu bar holding menu button `b`.
fn bar_of(registry: &Registry, b: Entity) -> Option<Entity> {
    tree::parent(registry, b).filter(|&p| registry.get::<UiMenuBar>(p).is_some())
}

/// The button owning menu `m`.
fn owner_button(registry: &Registry, m: Entity) -> Option<Entity> {
    let o = registry.get::<UiWindow>(m)?.owner?;
    (registry.get::<UiMenuButton>(o).is_some() || registry.get::<UiOptionButton>(o).is_some())
        .then_some(o)
}

/// Pops up the menu of menu or option button `b` below it (Godot's `show_popup`): not by the
/// mouse, its selected (option button) or first enabled item is highlighted. A menu button
/// emits `about_to_popup` first and reads pressed while its menu is shown.
pub fn show_popup(registry: &mut Registry, b: Entity, by_mouse: bool) -> Result<(), String> {
    let p = button_popup(registry, b)?;
    let g = registry.get::<UiGlobal>(b).copied().unwrap_or_default();
    let size = registry.get::<UiRect>(b).map_or([0.0; 2], |r| r.size);
    let mut at = [g.xform[4], g.xform[5] + size[1]];
    let option = registry.get::<UiOptionButton>(b).copied();
    let mut focus = menu::first_enabled(registry, p);
    let width = if let Some(o) = option {
        let items = menu::menu_items(registry, p);
        let current = items
            .get(o.selected.max(0) as usize)
            .filter(|_| o.selected >= 0);
        if current.is_some_and(|&c| !registry.get::<UiMenuItem>(c).unwrap().disabled) {
            focus = Some(o.selected as usize);
        }
        registry.get_mut::<UiWindow>(p).unwrap().min_size = [0.0; 2];
        Some(size[0])
    } else {
        let ev = event(registry, "about_to_popup", CAUSE_API, b);
        emit(registry, ev, &[]);
        let screen = embedder(registry).map_or([0.0; 2], |s| root_frame(registry, s).0);
        let max_h = screen[1] - at[1];
        let max = if max_h >= 4.0 * size[1] {
            [16384.0, max_h]
        } else {
            [0.0; 2]
        };
        registry.get_mut::<UiWindow>(p).unwrap().max_size = max;
        if g.flags & GLOBAL_RTL != 0 {
            at[0] += size[0] - window_min_size(registry, p)[0];
        }
        bar_of(registry, b).map(|_| size[0])
    };
    registry.get_mut::<UiWindow>(p).unwrap().position = at;
    let focused = if by_mouse { None } else { focus };
    menu::set_focused_item(registry, p, focused)?;
    menu::open_menu(registry, p, width)?;
    if option.is_none() {
        button::set_pressed(registry, b, true);
    }
    Ok(())
}

/// Button `e` was pressed (before its `pressed` event): a menu or option button hides its
/// shown menu, else pops it up.
pub(crate) fn pressed(registry: &mut Registry, e: Entity, cause: u32) {
    let Ok(p) = button_popup(registry, e) else {
        return;
    };
    if is_window(registry, p) && is_shown(registry, p) {
        let _ = hide_window(registry, p);
        menu::track(registry);
        return;
    }
    let _ = show_popup(registry, e, cause != CAUSE_KEY && cause != CAUSE_API);
}

/// Menu `m` hid: the button owning it reads unpressed again.
pub(crate) fn popup_hidden(registry: &mut Registry, m: Entity) {
    if let Some(b) = owner_button(registry, m) {
        button::set_pressed(registry, b, false);
    }
}

/// Item `x` of menu `m` was activated: an option button owning `m` selects it and emits
/// `item_selected`.
pub(crate) fn item_pressed(registry: &mut Registry, m: Entity, x: usize, cause: u32) {
    if let Some(b) =
        owner_button(registry, m).filter(|&b| registry.get::<UiOptionButton>(b).is_some())
    {
        select(registry, b, x as i32, Some(cause));
    }
}

/// Item `x` of menu `m` was highlighted from the keyboard: an option button owning `m` emits
/// `item_focused` with the index of the first item of the same id.
pub(crate) fn item_focused(registry: &mut Registry, m: Entity, x: usize, cause: u32) {
    let Some(b) =
        owner_button(registry, m).filter(|&b| registry.get::<UiOptionButton>(b).is_some())
    else {
        return;
    };
    let items = menu::menu_items(registry, m);
    let id = items.get(x).map_or(-1, |&i| {
        let it = registry.get::<UiMenuItem>(i).unwrap();
        if it.id >= 0 { it.id } else { x as i64 }
    });
    let index = menu::item_index(registry, m, id).map_or(-1, |i| i as i64);
    let mut ev = event(registry, "item_focused", cause, b);
    ev.i[0] = index;
    emit(registry, ev, &[]);
}

// --- Option buttons ----------------------------------------------------------------------------

fn option_of(registry: &Registry, b: Entity) -> Result<UiOptionButton, String> {
    registry
        .get::<UiOptionButton>(b)
        .copied()
        .ok_or_else(|| format!("entity {} is no option button", b.to_bits()))
}

/// Selects item `x` of option button `b` (-1 none): checks only it and shows its text and
/// icon (Godot's `_select`). Re-selecting does nothing unless `allow_reselect`. With `emit`
/// (its cause) the button emits `item_selected`.
fn select(registry: &mut Registry, b: Entity, x: i32, emit_cause: Option<u32>) {
    let Ok(o) = option_of(registry, b) else {
        return;
    };
    if x == o.selected && !o.allow_reselect {
        return;
    }
    let Ok(p) = button_popup(registry, b) else {
        return;
    };
    let items = menu::menu_items(registry, p);
    if x >= items.len() as i32 || x < -1 {
        return;
    }
    for (k, &i) in items.iter().enumerate() {
        let it = registry.get_mut::<UiMenuItem>(i).unwrap();
        if it.checked != (k as i32 == x) {
            it.checked = k as i32 == x;
        }
    }
    registry.get_mut::<UiOptionButton>(b).unwrap().selected = x;
    show_selected(registry, b);
    if let Some(cause) = emit_cause {
        let mut ev = event(registry, "item_selected", cause, b);
        ev.i[0] = x as i64;
        emit(registry, ev, &[]);
    }
}

/// Option button `b` shows its selected item's text and icon (none: empty).
fn show_selected(registry: &mut Registry, b: Entity) {
    let Ok(o) = option_of(registry, b) else {
        return;
    };
    let item = o.popup.and_then(|p| {
        let items = menu::menu_items(registry, p);
        items
            .get(o.selected.max(0) as usize)
            .copied()
            .filter(|_| o.selected >= 0)
    });
    let id = registry.register_blob(TEXT_BLOB);
    let text = item.map_or_else(Vec::new, |i| text::shown(registry, i).into_bytes());
    if registry.blob(b, id).unwrap_or_default() != &text[..] {
        registry.set_blob(b, id, text);
    }
    let icon = item.and_then(|i| registry.get::<UiMenuItem>(i).unwrap().icon);
    if let Some(u) = registry.get_mut::<UiButton>(b)
        && u.icon != icon
    {
        u.icon = icon;
    }
}

/// Selects item `x` of option button `b` (-1 none) without `item_selected` (Godot's `select`).
pub fn option_select(registry: &mut Registry, b: Entity, x: i32) -> Result<(), String> {
    option_of(registry, b)?;
    let n = option_item_count(registry, b) as i32;
    if x < -1 || x >= n {
        return Err(format!("option button {} has no item {x}", b.to_bits()));
    }
    select(registry, b, x, None);
    Ok(())
}

/// Adds an item showing `text` (and `icon`) to option button `b` (Godot's `add_item` and
/// `add_icon_item`); the first selectable item is selected. `id` below 0 becomes its index.
pub fn option_add_item(
    registry: &mut Registry,
    b: Entity,
    text: impl Into<luna_i18n::Text>,
    icon: Option<Entity>,
    id: i64,
) -> Result<Entity, String> {
    option_of(registry, b)?;
    let first = !option_has_selectable_items(registry, b);
    let p = button_popup(registry, b)?;
    let i = menu::add_check_item(registry, p, text, id, CHECKABLE_RADIO)?;
    registry.get_mut::<UiMenuItem>(i).unwrap().icon = icon;
    if first {
        let n = option_item_count(registry, b) as i32;
        select(registry, b, n - 1, None);
    }
    Ok(i)
}

/// Adds a separator (labelled by `text` when not empty) to option button `b`.
pub fn option_add_separator(
    registry: &mut Registry,
    b: Entity,
    text: &str,
) -> Result<Entity, String> {
    option_of(registry, b)?;
    let p = button_popup(registry, b)?;
    menu::add_separator(registry, p, text, -1)
}

/// Removes item `x` of option button `b`; removing the selected item selects none (Godot keeps
/// the selected index when an earlier item goes).
pub fn option_remove_item(registry: &mut Registry, b: Entity, x: usize) -> Result<(), String> {
    let o = option_of(registry, b)?;
    let p = button_popup(registry, b)?;
    menu::remove_item(registry, p, x)?;
    if o.selected == x as i32 {
        select(registry, b, -1, None);
    }
    Ok(())
}

/// Removes every item of option button `b` and selects none.
pub fn option_clear(registry: &mut Registry, b: Entity) -> Result<(), String> {
    option_of(registry, b)?;
    let p = button_popup(registry, b)?;
    menu::clear_menu(registry, p)?;
    select(registry, b, -1, None);
    Ok(())
}

/// The items of option button `b`.
pub fn option_items(registry: &Registry, b: Entity) -> Vec<Entity> {
    let p = registry.get::<UiOptionButton>(b).and_then(|o| o.popup);
    p.map_or(vec![], |p| menu::menu_items(registry, p))
}

/// How many items option button `b` has.
pub fn option_item_count(registry: &Registry, b: Entity) -> usize {
    option_items(registry, b).len()
}

/// The index of the first item of option button `b` with `id`.
pub fn option_item_index(registry: &Registry, b: Entity, id: i64) -> Option<usize> {
    let p = registry.get::<UiOptionButton>(b).and_then(|o| o.popup)?;
    menu::item_index(registry, p, id)
}

/// The id of item `x` of option button `b` (-1 for none).
pub fn option_item_id(registry: &Registry, b: Entity, x: i32) -> i64 {
    let items = option_items(registry, b);
    match items.get(x.max(0) as usize).filter(|_| x >= 0) {
        Some(&i) => registry.get::<UiMenuItem>(i).unwrap().id,
        None => -1,
    }
}

/// The id of option button `b`'s selected item (-1 for none).
pub fn option_selected_id(registry: &Registry, b: Entity) -> i64 {
    let x = registry.get::<UiOptionButton>(b).map_or(-1, |o| o.selected);
    option_item_id(registry, b, x)
}

/// The first (or with `from_last` the last) item that is enabled and not a separator.
pub fn option_selectable_item(registry: &Registry, b: Entity, from_last: bool) -> Option<usize> {
    let items = option_items(registry, b);
    let ok = |&(_, &i): &(usize, &Entity)| {
        let it = registry.get::<UiMenuItem>(i).unwrap();
        !it.disabled && !it.separator
    };
    if from_last {
        items.iter().enumerate().rev().find(ok).map(|(x, _)| x)
    } else {
        items.iter().enumerate().find(ok).map(|(x, _)| x)
    }
}

/// Whether option button `b` has an item that is enabled and not a separator.
pub fn option_has_selectable_items(registry: &Registry, b: Entity) -> bool {
    option_selectable_item(registry, b, false).is_some()
}

// --- Menu bars ---------------------------------------------------------------------------------

/// Adds a menu titled `title` to menu bar `bar`: a menu button themed as `MenuBar`, after the
/// bar's other menus. Returns the button; its menu is `button_popup`.
pub fn menu_bar_add_menu(
    registry: &mut Registry,
    bar: Entity,
    title: impl Into<luna_i18n::Text>,
) -> Result<Entity, String> {
    if registry.get::<UiMenuBar>(bar).is_none() {
        return Err(format!("entity {} is no menu bar", bar.to_bits()));
    }
    let b = spawn(registry, "menu_button", Some(bar))?;
    let style = registry.intern("MenuBar").0;
    registry.get_mut::<UiStyle>(b).unwrap().type_name = style;
    text::set_text(registry, b, title);
    button_popup(registry, b)?;
    Ok(b)
}

/// The menu buttons of menu bar `bar`, in order (Godot's menus).
pub fn menu_bar_menus(registry: &Registry, bar: Entity) -> Vec<Entity> {
    let kids = tree::children(registry, bar);
    kids.into_iter()
        .filter(|&k| registry.get::<UiMenuButton>(k).is_some())
        .collect()
}

fn usable(registry: &Registry, b: Entity) -> bool {
    let visible = registry.get::<UiCanvas>(b).is_none_or(|c| c.visible);
    let disabled = registry.get::<UiPressable>(b).is_some_and(|p| p.disabled);
    visible && !disabled
}

/// `ui_left` (`dir` -1) or `ui_right` (1) in menu `m` of a menu bar: the bar's next shown,
/// enabled menu opens with its first item highlighted and `m` hides (Godot's MenuBar
/// `gui_input`). Returns whether `m` belongs to a bar.
pub(crate) fn bar_step(registry: &mut Registry, m: Entity, dir: i32) -> bool {
    let Some(b) = owner_button(registry, m) else {
        return false;
    };
    let Some(bar) = bar_of(registry, b) else {
        return false;
    };
    let menus = menu_bar_menus(registry, bar);
    let n = menus.len() as i32;
    let Some(at) = menus.iter().position(|&x| x == b) else {
        return false;
    };
    let mut next = at as i32;
    loop {
        next = (next + dir).rem_euclid(n);
        if next == at as i32 || usable(registry, menus[next as usize]) {
            break;
        }
    }
    let _ = hide_window(registry, m);
    menu::track(registry);
    let _ = show_popup(registry, menus[next as usize], false);
    true
}

/// While a menu button's menu is shown and the pointer is over no window: hovering another
/// enabled menu button with `switch_on_hover` in the same parent opens its menu instead
/// (Godot's MenuButton internal process).
pub(crate) fn switch_on_hover(registry: &mut Registry, at: [f32; 2]) {
    if stack(registry).into_iter().any(|w| {
        let x = registry.get::<UiWindow>(w).copied().unwrap_or_default();
        let r = [x.position[0], x.position[1], x.size[0], x.size[1]];
        at[0] >= r[0] && at[1] >= r[1] && at[0] < r[0] + r[2] && at[1] < r[1] + r[3]
    }) {
        return;
    }
    let Some(other) = find_control(registry, at) else {
        return;
    };
    let Some(&o) = registry.get::<UiMenuButton>(other) else {
        return;
    };
    if !o.switch_on_hover || !usable(registry, other) {
        return;
    }
    for (b, mb) in all::<UiMenuButton>(registry) {
        let Some(p) = mb
            .popup
            .filter(|&p| b != other && is_window(registry, p) && is_shown(registry, p))
        else {
            continue;
        };
        let inside = tree::parent(registry, b).is_some_and(|parent| {
            std::iter::successors(Some(other), |&x| tree::parent(registry, x)).any(|x| x == parent)
        });
        if !inside {
            continue;
        }
        let _ = hide_window(registry, p);
        menu::track(registry);
        let _ = show_popup(registry, other, true);
        return;
    }
}

/// The shortcut stage for menus: a pressed key or gamepad button activates the first matching
/// item of a shown, enabled menu or option button's menu.
pub(crate) fn shortcut(registry: &mut Registry, r: &InputEvent, ev: &Device, apple: bool) -> bool {
    if r.flags & INPUT_PRESSED == 0 {
        return false;
    }
    let mut owners: Vec<(Entity, Option<Entity>, bool)> = all::<UiMenuButton>(registry)
        .into_iter()
        .map(|(b, m)| (b, m.popup, m.disable_shortcuts))
        .collect();
    owners.extend(
        all::<UiOptionButton>(registry)
            .into_iter()
            .map(|(b, o)| (b, o.popup, o.disable_shortcuts)),
    );
    for (b, p, off) in owners {
        let Some(p) = p.filter(|&p| menu::is_menu(registry, p)) else {
            continue;
        };
        if off || !usable(registry, b) || input::shown_in(registry, b).is_none() {
            continue;
        }
        if menu::activate_by_event(registry, p, r, ev, false, apple) {
            return true;
        }
    }
    false
}

/// Before each layout: menu bars pass their settings to their menu buttons and their spacing to
/// their row; option buttons show their selected item and note their widest item; menus of
/// buttons that are hidden close.
pub(crate) fn sync(registry: &mut Registry) {
    for (bar, u) in all::<UiMenuBar>(registry) {
        if registry.get::<UiNode>(bar).is_none() {
            continue;
        }
        let sep = value(registry, bar, DATA_CONSTANT, "h_separation").int();
        if let Some(b) = registry.get_mut::<UiBox>(bar)
            && b.separation != sep
        {
            b.separation = sep;
        }
        for b in menu_bar_menus(registry, bar) {
            let mb = *registry.get::<UiMenuButton>(b).unwrap();
            let want = UiMenuButton {
                switch_on_hover: u.switch_on_hover,
                disable_shortcuts: u.disable_shortcuts,
                ..mb
            };
            if want != mb {
                registry.insert(b, (want,));
            }
            if let Some(x) = registry.get_mut::<UiButton>(b)
                && x.flat != u.flat
            {
                x.flat = u.flat;
            }
            if let Some(x) = registry.get_mut::<UiPressable>(b)
                && x.button_mask != MOUSE_MASK_LEFT | MOUSE_MASK_RIGHT
            {
                x.button_mask = MOUSE_MASK_LEFT | MOUSE_MASK_RIGHT;
            }
        }
    }
    for (b, o) in all::<UiOptionButton>(registry) {
        let Some(p) = o.popup.filter(|&p| menu::is_menu(registry, p)) else {
            continue;
        };
        show_selected(registry, b);
        let mut longest = [0.0f32; 2];
        for i in menu::menu_items(registry, p) {
            let it = *registry.get::<UiMenuItem>(i).unwrap();
            if it.separator {
                continue;
            }
            let t = menu::text_size(registry, i);
            let icon =
                crate::layout::arrangers::split::texture_size(registry, it.icon).map(|v| v as f32);
            let sep = value(registry, b, DATA_CONSTANT, "h_separation").int() as f32;
            let w = t[0] + if icon[0] > 0.0 { icon[0] + sep } else { 0.0 };
            longest = [longest[0].max(w), longest[1].max(t[1]).max(icon[1])];
        }
        let width = registry.get::<UiMeasure>(p).map_or(0.0, |m| m.min[0]);
        let want = UiOptionButton {
            longest,
            popup_width: width,
            ..o
        };
        if want != o {
            registry.insert(b, (want,));
        }
    }
    let buttons: Vec<(Entity, Option<Entity>)> = all::<UiMenuButton>(registry)
        .into_iter()
        .map(|(b, m)| (b, m.popup))
        .chain(
            all::<UiOptionButton>(registry)
                .into_iter()
                .map(|(b, o)| (b, o.popup)),
        )
        .collect();
    for (b, p) in buttons {
        if let Some(p) = p.filter(|&p| is_window(registry, p) && is_shown(registry, p))
            && input::shown_in(registry, b).is_none()
        {
            let _ = hide_window(registry, p);
        }
    }
}

/// The arrow of option button `e` and its size, when its theme has one.
pub(crate) fn option_arrow(registry: &Registry, e: Entity) -> Option<(Entity, [f32; 2])> {
    registry.get::<UiOptionButton>(e)?;
    let t = value(registry, e, crate::style::DATA_ICON, "arrow").entity()?;
    let s = crate::layout::arrangers::split::texture_size(registry, Some(t)).map(|v| v as f32);
    (s[0] > 0.0 || s[1] > 0.0).then_some((t, s))
}
