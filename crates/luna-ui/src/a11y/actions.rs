//! A screen reader's actions, routed to the node they name (Godot's `_accessibility_action_*`
//! callbacks). Every action is also an `action` event on the node, so a game handles the ones
//! its widgets do not.

use luna_ecs::{Entity, Registry, Symbol};
use luna_platform_module::{INPUT_CAUSE_AGENT, InputEvent};

use super::entity_of;
use crate::events::{CAUSE_ACCESSIBILITY, CAUSE_AGENT, emit, event};
use crate::widgets::button::UiPressable;
use crate::widgets::menu::UiMenuItem;
use crate::widgets::range::UiRange;
use crate::widgets::tabs::UiTab;
use crate::widgets::{
    button, code_edit_assist, foldable, graph_node, item_list, line_edit, menu, range, scroll,
    spin_box, split, tabs, text_edit,
};
use crate::*;

/// Routes accessibility record `r` (data `payload`) to its node; returns whether it named a
/// UI node.
pub(crate) fn route(registry: &mut Registry, r: &InputEvent, payload: &[u8]) -> bool {
    let Some(e) = entity_of(luna_platform::accesskit::NodeId(r.id))
        .filter(|&e| registry.contains(e) && registry.get::<UiNode>(e).is_some())
        .or_else(|| row_of(registry, r.id))
    else {
        return false;
    };
    let cause = if r.cause == INPUT_CAUSE_AGENT {
        CAUSE_AGENT
    } else {
        CAUSE_ACCESSIBILITY
    };
    let action = registry
        .symbol_name(Symbol(r.code))
        .unwrap_or("")
        .to_owned();
    let value = String::from_utf8_lossy(payload).into_owned();
    // A tree row's or completion option's action comes from its tree or code edit, about it.
    let tree =
        widgets::tree::item_tree(registry, e).filter(|_| registry.get::<UiNode>(e).is_none());
    let popup = code_edit_assist::option_owner(registry, e);
    match (tree, popup) {
        (Some(_), _) => widgets::tree_a11y::act(registry, e, &action, cause),
        (_, Some(ce)) => code_edit_assist::act(registry, ce, e, &action, cause),
        _ => act(registry, e, &action, &value, [r.x, r.y], cause),
    }
    let tree = tree.or(popup);
    let mut ev = event(registry, "action", cause, tree.unwrap_or(e));
    ev.item = tree.map(|_| e);
    ev.i[0] = r.code as i64;
    emit(registry, ev, payload);
    true
}

/// The tree row or completion option with accessibility node id `id`.
fn row_of(registry: &Registry, id: u64) -> Option<Entity> {
    let e = entity_of(luna_platform::accesskit::NodeId(id))?;
    let item = |e| {
        widgets::tree::item_tree(registry, e).is_some()
            || code_edit_assist::option_owner(registry, e).is_some()
    };
    (registry.contains(e) && item(e)).then_some(e)
}

fn act(registry: &mut Registry, e: Entity, action: &str, value: &str, xy: [f32; 2], cause: u32) {
    let number = value.trim().parse::<f64>().ok();
    let parent = tree::parent(registry, e);
    match action {
        "click" => {
            if registry.get::<UiPressable>(e).is_some() {
                let _ = button::press_with(registry, e, cause);
            } else if registry.get::<UiMenuItem>(e).is_some() {
                if let Some((m, i)) = index_in(registry, e, menu::menu_items) {
                    let _ = menu::activate_item(registry, m, i, cause);
                }
            } else if registry.get::<UiFoldable>(e).is_some() {
                let folded = registry.get::<UiFoldable>(e).unwrap().folded;
                foldable::toggle_to(registry, e, !folded, cause);
            } else {
                select(registry, e, cause);
            }
        }
        "focus" => {
            if !select(registry, e, cause) && input::focus_mode(registry, e) != FOCUS_NONE {
                let _ = input::focus_grab(registry, e, false, cause);
            }
        }
        "blur" => {
            if registry.get::<item_list::UiListItem>(e).is_some() {
                if let Some(l) = parent {
                    let _ = item_list::deselect_item(registry, l, e);
                }
            } else {
                release_focus(registry, e);
            }
        }
        "expand" | "collapse" if registry.get::<UiFoldable>(e).is_some() => {
            foldable::toggle_to(registry, e, action == "collapse", cause);
        }
        "increment" | "decrement" => {
            let up = if action == "increment" { 1 } else { -1 };
            if let Some(d) = registry.get::<split::UiSplitDragger>(e).copied() {
                if let Some(s) = parent {
                    let _ = split::step_split_offset(registry, s, d.index as usize, up);
                }
            } else if let Some(r) = registry.get::<UiRange>(e).copied() {
                let arrow = registry
                    .get::<spin_box::UiSpinBox>(e)
                    .map_or(0.0, |s| s.custom_arrow_step);
                let step = if arrow != 0.0 {
                    arrow
                } else if r.step > 0.0 {
                    r.step
                } else {
                    1.0
                };
                let _ = range::set(registry, e, r.value + up as f64 * step, Some(cause));
            }
        }
        "set_value" => {
            if let (Some(d), Some(v)) = (registry.get::<split::UiSplitDragger>(e).copied(), number)
            {
                if let Some(s) = parent {
                    let _ = split::set_split_offset(registry, s, d.index as usize, v as i32);
                }
            } else if registry.get::<text_edit::UiTextArea>(e).is_some() {
                text_edit::a11y_action(registry, e, action, value, xy, cause);
            } else if registry.get::<line_edit::UiTextEdit>(e).is_some() {
                line_edit::a11y_action(registry, e, action, value, cause);
            } else if let (Some(_), Some(v)) = (registry.get::<UiRange>(e), number) {
                let _ = range::set(registry, e, v, Some(cause));
            }
        }
        "set_text_selection" | "replace_selected_text" | "show_context_menu" => {
            // A field's text run stands for the field.
            let field = registry
                .get::<UiPart>(e)
                .and_then(|p| p.owner)
                .filter(|&o| registry.get::<line_edit::UiTextEdit>(o).is_some())
                .unwrap_or(e);
            if registry.get::<text_edit::UiTextArea>(field).is_some() {
                text_edit::a11y_action(registry, field, action, value, xy, cause);
            } else if action == "set_text_selection" {
                line_edit::select(registry, field, xy[0] as i64, xy[1] as i64);
            } else {
                line_edit::a11y_action(registry, field, action, value, cause);
            }
        }
        "custom_action" if registry.get::<UiGraphNode>(e).is_some() => {
            graph_node::a11y_action(registry, e, xy[0] as i32, cause);
        }
        "scroll_up" | "scroll_down" | "scroll_left" | "scroll_right" => {
            let bars = if registry.get::<UiScroll>(e).is_some() {
                scroll::scroll_bars(registry, e).ok()
            } else if registry.get::<item_list::UiItemList>(e).is_some() {
                item_list::item_list_scroll_bars(registry, e)
                    .ok()
                    .map(|[v, h]| [h, v])
            } else if registry.get::<widgets::tree::UiTree>(e).is_some() {
                widgets::tree_view::tree_scroll_bars(registry, e)
                    .ok()
                    .map(|[v, h]| [h, v])
            } else {
                None
            };
            let Some([h, v]) = bars else { return };
            let (bar, sign) = match action {
                "scroll_up" => (v, -1.0),
                "scroll_down" => (v, 1.0),
                "scroll_left" => (h, -1.0),
                _ => (h, 1.0),
            };
            if let Some(r) = registry.get::<UiRange>(bar).copied() {
                let amount = if value == "page" {
                    r.page
                } else {
                    r.page / 4.0
                };
                let _ = range::set(registry, bar, r.value + sign * amount, Some(cause));
            }
        }
        "set_scroll_offset" => {
            if registry.get::<UiScroll>(e).is_some() {
                let _ = scroll::set_scroll(registry, e, 0, xy[0] as i32);
                let _ = scroll::set_scroll(registry, e, 1, xy[1] as i32);
            } else if let Ok([v, h]) = item_list::item_list_scroll_bars(registry, e) {
                let _ = range::set(registry, h, xy[0] as f64, Some(cause));
                let _ = range::set(registry, v, xy[1] as f64, Some(cause));
            }
        }
        "scroll_into_view" => {
            if registry.get::<UiTab>(e).is_some() {
                if let Some((bar, i)) = index_in(registry, e, tabs::tab_list) {
                    let _ = tabs::ensure_tab_visible(registry, bar, i as i32);
                }
            } else if let Some(p) = parent.filter(|&p| registry.get::<UiScroll>(p).is_some()) {
                let _ = scroll::ensure_control_visible(registry, p, e);
            }
        }
        _ => {}
    }
}

/// `e`'s parent and its index among the parent's `items`.
fn index_in(
    registry: &Registry,
    e: Entity,
    items: fn(&Registry, Entity) -> Vec<Entity>,
) -> Option<(Entity, usize)> {
    let p = tree::parent(registry, e)?;
    let i = items(registry, p).iter().position(|&x| x == e)?;
    Some((p, i))
}

/// Makes item `e` current: a tab is selected, a list item selected (alone in single mode).
/// Returns whether `e` is such an item.
fn select(registry: &mut Registry, e: Entity, cause: u32) -> bool {
    if registry.get::<UiTab>(e).is_some() {
        if let Some((bar, i)) = index_in(registry, e, tabs::tab_list) {
            tabs::select(registry, bar, i as i32, cause);
        }
        return true;
    }
    if registry.get::<item_list::UiListItem>(e).is_some() {
        if let Some(l) = tree::parent(registry, e) {
            let single = registry
                .get::<item_list::UiItemList>(l)
                .is_none_or(|l| l.select_mode == item_list::LIST_SELECT_SINGLE);
            let _ = item_list::select_item(registry, l, e, single);
        }
        return true;
    }
    false
}
