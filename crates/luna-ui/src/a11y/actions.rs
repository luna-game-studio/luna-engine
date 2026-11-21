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
use crate::widgets::{button, line_edit, menu, range, scroll, text_edit};
use crate::*;

/// Routes accessibility record `r` (data `payload`) to its node; returns whether it named a
/// UI node.
pub(crate) fn route(registry: &mut Registry, r: &InputEvent, payload: &[u8]) -> bool {
    let Some(e) = entity_of(luna_platform::accesskit::NodeId(r.id))
        .filter(|&e| registry.contains(e) && registry.get::<UiNode>(e).is_some())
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
    act(registry, e, &action, &value, [r.x, r.y], cause);
    let mut ev = event(registry, "action", cause, e);
    ev.i[0] = r.code as i64;
    ev.f[..2].copy_from_slice(&[f64::from(r.x), f64::from(r.y)]);
    emit(registry, ev, payload);
    true
}

fn act(registry: &mut Registry, e: Entity, action: &str, value: &str, xy: [f32; 2], cause: u32) {
    let number = value.trim().parse::<f64>().ok();
    let parent = tree::parent(registry, e);
    match action {
        "click" => {
            if registry.get::<UiPressable>(e).is_some() {
                let _ = button::press_with(registry, e, cause);
            } else if registry.get::<UiMenuItem>(e).is_some()
                && let Some((m, i)) = index_in(registry, e, menu::menu_items)
            {
                let _ = menu::activate_item(registry, m, i, cause);
            }
        }
        "focus" => {
            if input::focus_mode(registry, e) != FOCUS_NONE {
                let _ = input::focus_grab(registry, e, false, cause);
            }
        }
        "blur" => release_focus(registry, e),
        "increment" | "decrement" => {
            let up = if action == "increment" { 1 } else { -1 };
            if let Some(r) = registry.get::<UiRange>(e).copied() {
                let step = if r.step > 0.0 { r.step } else { 1.0 };
                let _ = range::set(registry, e, r.value + up as f64 * step, Some(cause));
            }
        }
        "set_value" => {
            if registry.get::<text_edit::UiTextArea>(e).is_some() {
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
        "scroll_up" | "scroll_down" | "scroll_left" | "scroll_right" => {
            let Ok([h, v]) = scroll::scroll_bars(registry, e) else {
                return;
            };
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
            }
        }
        "scroll_into_view" => {
            if let Some(p) = parent.filter(|&p| registry.get::<UiScroll>(p).is_some()) {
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
