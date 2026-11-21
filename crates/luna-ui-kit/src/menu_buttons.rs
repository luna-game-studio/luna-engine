use luna_ecs::{Entity, Registry, component};
use luna_i18n::Text;
use luna_platform_module::{PLATFORM, PointerState};
use luna_ui::events::{CAUSE_API, CAUSE_KEY, CAUSE_POINTER};
use luna_ui::text;
use luna_ui::widgets::button::{self, ACTION_MODE_BUTTON_PRESS, UiButton, UiPressable};
use luna_ui::widgets::menu::{self, CHECKABLE_RADIO, UiMenuItem};
use luna_ui::{
    GLOBAL_RTL, UiCanvas, UiEvent, UiGlobal, UiMeasure, UiPart, UiPlace, UiRect, UiRoot, UiWindow,
};

use crate::{define, instances, mark_part, part, signal, spawn_part};

pub const MENU_BUTTON: &str = "luna.ui_kit.menu_button";
pub const OPTION_BUTTON: &str = "luna.ui_kit.option_button";
pub const MENU_ABOUT_TO_POPUP: &str = "luna.ui_kit.menu_button.about_to_popup";
pub const MENU_ITEM_PRESSED: &str = "luna.ui_kit.menu_button.item_pressed";
pub const OPTION_ITEM_SELECTED: &str = "luna.ui_kit.option_button.item_selected";
pub const OPTION_ITEM_FOCUSED: &str = "luna.ui_kit.option_button.item_focused";

component! {
    /// A button that opens its popup menu. Its selectable items belong to the `popup` part.
    #[derive(Default)]
    pub struct UiMenuButton { pub switch_on_hover: bool }
}

component! {
    /// The chosen item of an option button, by index (-1 = none).
    pub struct UiOptionButton {
        pub selected: i32,
        pub fit_to_longest_item: bool,
        pub allow_reselect: bool,
    }
}

impl Default for UiOptionButton {
    fn default() -> Self {
        Self {
            selected: -1,
            fit_to_longest_item: true,
            allow_reselect: false,
        }
    }
}

pub(crate) fn register(registry: &mut Registry) {
    if let Some(definition) = define(registry, MENU_BUTTON, "HBoxContainer") {
        registry.insert(
            definition,
            (UiMenuButton::default(), luna_ui::UiBox::default()),
        );
    }
    if let Some(definition) = define(registry, OPTION_BUTTON, "HBoxContainer") {
        registry.insert(
            definition,
            (UiOptionButton::default(), luna_ui::UiBox::default()),
        );
    }
}

pub fn spawn_menu_button(
    registry: &mut Registry,
    parent: Option<Entity>,
    label: impl Into<Text>,
) -> Result<Entity, String> {
    let node = luna_ui::spawn(registry, MENU_BUTTON, parent)?;
    let button = make_parts(registry, node)?;
    text::set_text(registry, button, label);
    Ok(node)
}

pub fn spawn_option_button(
    registry: &mut Registry,
    parent: Option<Entity>,
) -> Result<Entity, String> {
    let node = luna_ui::spawn(registry, OPTION_BUTTON, parent)?;
    make_parts(registry, node)?;
    Ok(node)
}

fn make_parts(registry: &mut Registry, node: Entity) -> Result<Entity, String> {
    let button = spawn_part(registry, node, node, "button", "button")?;
    let pressable = registry.get_mut::<UiPressable>(button).unwrap();
    pressable.toggle_mode = true;
    pressable.action_mode = ACTION_MODE_BUTTON_PRESS;
    luna_ui::set_size_flags(
        registry,
        button,
        0,
        luna_ui::SIZE_FILL | luna_ui::SIZE_EXPAND,
    )?;

    // A window is its own UI tree. A non-UI entity keeps it in the owner's lifetime.
    let host = registry.spawn_empty();
    mark_part(registry, node, host, "popup_host");
    registry
        .attach(host, node, None)
        .map_err(|err| err.to_string())?;
    let popup = luna_ui::spawn(registry, "popup_menu", None)?;
    mark_part(registry, node, popup, "popup");
    registry.insert(popup, (menu::UiMenuAccelerators::default(),));
    registry.get_mut::<UiWindow>(popup).unwrap().owner = Some(button);
    registry
        .attach(popup, host, None)
        .map_err(|err| err.to_string())?;
    Ok(button)
}

pub fn button_popup(registry: &Registry, node: Entity) -> Result<Entity, String> {
    part(registry, node, "popup")
        .filter(|popup| menu::is_menu(registry, *popup))
        .ok_or_else(|| "the node has no popup menu".into())
}

fn selectable(registry: &Registry, item: Entity) -> bool {
    registry
        .get::<UiMenuItem>(item)
        .is_some_and(|item| !item.disabled && !item.separator)
        && registry
            .get::<UiCanvas>(item)
            .is_none_or(|canvas| canvas.visible)
}

/// Opens the menu. A keyboard open highlights the current or first enabled item.
pub fn show_button_popup(registry: &mut Registry, node: Entity, cause: u32) -> Result<(), String> {
    let popup = button_popup(registry, node)?;
    let button = part(registry, node, "button").ok_or("the node has no button")?;
    let global = registry
        .get::<UiGlobal>(button)
        .copied()
        .unwrap_or_default();
    let [width, height] = registry
        .get::<UiRect>(button)
        .copied()
        .unwrap_or_default()
        .size;
    let option = registry.get::<UiOptionButton>(node).copied();
    let mut focus = None;
    if matches!(
        cause,
        CAUSE_API | CAUSE_KEY | luna_ui::events::CAUSE_ACCESSIBILITY
    ) {
        let items = menu::menu_items(registry, popup);
        focus = option
            .and_then(|option| usize::try_from(option.selected).ok())
            .filter(|&index| {
                items
                    .get(index)
                    .is_some_and(|&item| selectable(registry, item))
            })
            .or_else(|| items.iter().position(|&item| selectable(registry, item)));
    }
    menu::set_focused_item(registry, popup, focus)?;
    if option.is_none() {
        signal(
            registry,
            MENU_ABOUT_TO_POPUP,
            node,
            cause,
            Some(popup),
            [0; 2],
        );
    }
    let popup_width = luna_ui::window_min_size(registry, popup)[0];
    let size = if option.is_some() {
        width.max(popup_width)
    } else {
        popup_width.max(1.0)
    };
    let x = global.xform[4]
        + if global.flags & GLOBAL_RTL != 0 {
            width - size
        } else {
            0.0
        };
    luna_ui::popup(registry, popup, [x, global.xform[5] + height, size, 1.0])?;
    button::set_pressed_silent(registry, button, true);
    Ok(())
}

/// Adds an option and selects the first enabled item without emitting an event.
pub fn option_add_item(
    registry: &mut Registry,
    option: Entity,
    label: impl Into<Text>,
    id: i64,
) -> Result<Entity, String> {
    let state = *registry
        .get::<UiOptionButton>(option)
        .ok_or("the node is no option button")?;
    let popup = button_popup(registry, option)?;
    let item = menu::add_check_item(registry, popup, label, id, CHECKABLE_RADIO)?;
    if state.selected < 0 {
        let items = menu::menu_items(registry, popup);
        if let Some(first) = items.iter().position(|&item| selectable(registry, item)) {
            option_select(registry, option, first as i32)?;
        }
    }
    Ok(item)
}

/// Selects an option without emitting an event. Use -1 to clear the selection.
pub fn option_select(registry: &mut Registry, option: Entity, index: i32) -> Result<(), String> {
    let popup = button_popup(registry, option)?;
    let items = menu::menu_items(registry, popup);
    if index < -1 || index >= items.len() as i32 {
        return Err(format!("option button has no item {index}"));
    }
    registry
        .get_mut::<UiOptionButton>(option)
        .ok_or("the node is no option button")?
        .selected = index;
    sync_option(registry, option, popup);
    Ok(())
}

pub fn option_remove_item(
    registry: &mut Registry,
    option: Entity,
    index: usize,
) -> Result<(), String> {
    let popup = button_popup(registry, option)?;
    let selected = registry
        .get::<UiOptionButton>(option)
        .ok_or("the node is no option button")?
        .selected;
    menu::remove_item(registry, popup, index)?;
    let index = index as i32;
    option_select(
        registry,
        option,
        if selected == index {
            -1
        } else {
            selected - i32::from(selected > index)
        },
    )
}

fn sync_option(registry: &mut Registry, option: Entity, popup: Entity) {
    let Some(button) = part(registry, option, "button") else {
        return;
    };
    let state = *registry.get::<UiOptionButton>(option).unwrap();
    let items = menu::menu_items(registry, popup);
    let selected = usize::try_from(state.selected)
        .ok()
        .and_then(|index| items.get(index).copied());
    for item in items {
        let checked = selected == Some(item);
        if registry
            .get::<UiMenuItem>(item)
            .is_some_and(|item| item.checked != checked)
        {
            registry.get_mut::<UiMenuItem>(item).unwrap().checked = checked;
        }
    }
    let shown = selected.map_or_else(String::new, |item| text::text(registry, item));
    if text::shown(registry, button) != shown {
        text::set_text(registry, button, shown);
    }
    let icon = selected.and_then(|item| registry.get::<UiMenuItem>(item)?.icon);
    if registry
        .get::<UiButton>(button)
        .is_some_and(|button| button.icon != icon)
    {
        registry.get_mut::<UiButton>(button).unwrap().icon = icon;
    }
    let width = if state.fit_to_longest_item {
        registry
            .get::<UiMeasure>(popup)
            .map_or(0.0, |measure| measure.min[0])
    } else {
        0.0
    };
    if registry
        .get::<UiPlace>(button)
        .is_some_and(|place| place.min_size[0] != width)
    {
        registry.get_mut::<UiPlace>(button).unwrap().min_size[0] = width;
    }
}

pub(crate) fn input(registry: &mut Registry, source: Entity, node: Entity, name: u32, ev: UiEvent) {
    let option = registry.get::<UiOptionButton>(node).copied();
    let menu = registry.get::<UiMenuButton>(node).copied();
    if option.is_none() && menu.is_none() {
        return;
    }
    if name == registry.intern("button").0 {
        let Ok(popup) = button_popup(registry, node) else {
            return;
        };
        if ev.kind == registry.intern("pressed").0 {
            if luna_ui::is_shown(registry, popup) {
                let _ = luna_ui::hide_window(registry, popup);
                button::set_pressed_silent(registry, source, false);
            } else {
                let _ = show_button_popup(registry, node, ev.cause);
            }
        }
    } else if name == registry.intern("popup").0 {
        if ev.kind == registry.intern("popup_hidden").0 {
            if let Some(button) = part(registry, node, "button") {
                button::set_pressed_silent(registry, button, false);
            }
        } else if ev.kind == registry.intern("id_pressed").0 {
            if let Some(option) = option {
                let index = ev.i[1] as i32;
                if (option.selected != index || option.allow_reselect)
                    && ev.item.is_some_and(|item| selectable(registry, item))
                    && option_select(registry, node, index).is_ok()
                {
                    signal(
                        registry,
                        OPTION_ITEM_SELECTED,
                        node,
                        ev.cause,
                        ev.item,
                        [ev.i[1], ev.i[0]],
                    );
                }
            } else {
                signal(registry, MENU_ITEM_PRESSED, node, ev.cause, ev.item, ev.i);
            }
        } else if ev.kind == registry.intern("id_focused").0 && option.is_some() {
            let index = ev.item.and_then(|item| {
                menu::menu_items(registry, source)
                    .iter()
                    .position(|&e| e == item)
            });
            signal(
                registry,
                OPTION_ITEM_FOCUSED,
                node,
                ev.cause,
                ev.item,
                [index.map_or(-1, |index| index as i64), ev.i[0]],
            );
        }
    }
}

fn popup_owner(registry: &Registry, popup: Entity) -> Option<(Entity, Entity)> {
    let part = registry.get::<UiPart>(popup)?;
    let owner = part.owner?;
    let button = registry.get::<UiWindow>(popup)?.owner?;
    let kit_popup = registry
        .symbol("popup")
        .is_some_and(|name| name.0 == part.part)
        && (registry.get::<UiMenuButton>(owner).is_some()
            || registry.get::<UiOptionButton>(owner).is_some());
    kit_popup.then_some((owner, button))
}

fn switch_on_hover(registry: &mut Registry, windows: &[Entity]) -> Option<()> {
    let platform = registry.find_singleton(PLATFORM)?;
    let pointer = *registry.get::<PointerState>(platform)?;
    if pointer.inside == 0 || (pointer.dx == 0.0 && pointer.dy == 0.0) {
        return None;
    }
    let screen = luna_ui::screen_root(registry)?;
    let scale = registry.get::<UiRoot>(screen)?.scale;
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let at = [pointer.x / scale, pointer.y / scale];
    let button = luna_ui::find_control(registry, at)?;
    if registry.get::<UiPressable>(button)?.disabled {
        return None;
    }
    let node = registry.get::<UiPart>(button)?.owner?;
    if !registry.get::<UiMenuButton>(node)?.switch_on_hover {
        return None;
    }
    let parent = registry.parent(node)?;
    let previous = windows.iter().rev().copied().find(|&popup| {
        luna_ui::is_shown(registry, popup)
            && popup_owner(registry, popup).is_some_and(|(owner, _)| {
                owner != node
                    && registry.get::<UiMenuButton>(owner).is_some()
                    && registry.parent(owner) == Some(parent)
            })
    })?;
    luna_ui::hide_window(registry, previous).ok()?;
    show_button_popup(registry, node, CAUSE_POINTER).ok()
}

pub(crate) fn sync(registry: &mut Registry) {
    for (node, _) in instances::<UiOptionButton>(registry) {
        if let Ok(popup) = button_popup(registry, node) {
            sync_option(registry, node, popup);
        }
    }
    if luna_ui::focused_window(registry).is_none() {
        return;
    }
    let windows = luna_ui::stack(registry);
    for &popup in &windows {
        if let Some((_, button)) = popup_owner(registry, popup)
            && luna_ui::shown_in(registry, button).is_none()
        {
            let _ = luna_ui::hide_window(registry, popup);
            button::set_pressed_silent(registry, button, false);
        }
    }
    let _ = switch_on_hover(registry, &windows);
}
