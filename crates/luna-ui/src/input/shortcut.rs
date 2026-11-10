//! Shortcuts: shortcut entities, the nodes they trigger, and the shortcut stage that runs for
//! key and gamepad button presses the focus owner and navigation left (Godot: `Shortcut`,
//! `shortcut_input` and `shortcut_context`).

use luna_ecs::{Entity, Registry, component};
use luna_platform::InputEvent as Device;
use luna_platform_module::{INPUT_PRESSED, INPUT_REPEAT, InputEvent};

use super::focus::is_ancestor;
use super::hit::{self, visible_in_tree};
use super::keys::{action_matches, key_cause};
use crate::events::{emit, event};
use crate::*;

/// Blob of a shortcut entity: its inputs, one per line, written as action bindings (`cmd+s`,
/// `code:KeyW`, `pad:south`) or as `action:<name>` for any input of that action. A press
/// matches when its modifiers are exactly the binding's.
pub const SHORTCUT_EVENTS: &str = "luna-ui::events";

component! {
    /// Tag of a shortcut entity (Godot: `Shortcut`); its inputs are the `SHORTCUT_EVENTS` blob.
    #[derive(Default)]
    pub struct UiShortcutDef {}
}

component! {
    /// On a node: the shortcut entity that triggers it. A press of one of the shortcut's inputs
    /// that nothing else handled, while the node is visible, emits `shortcut` (source the node,
    /// `item` the shortcut) and is handled. With `UiFocus::shortcut_context` set the node
    /// fires only while the focus owner is that node or inside it, and before nodes without a
    /// context; otherwise later nodes in tree order come first.
    #[derive(Default)]
    pub struct UiShortcut { pub shortcut: Option<Entity> }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiShortcutDef>();
    registry.register::<UiShortcut>();
    registry.register_blob(SHORTCUT_EVENTS);
}

/// Whether `ev` is one of the inputs of shortcut `s`.
pub(crate) fn matches(registry: &mut Registry, s: Entity, ev: &Device, apple: bool) -> bool {
    if registry.get::<UiShortcutDef>(s).is_none() {
        return false;
    }
    let blob = registry.register_blob(SHORTCUT_EVENTS);
    let text = String::from_utf8_lossy(registry.blob(s, blob).unwrap_or_default()).into_owned();
    let (actions, keys): (Vec<&str>, Vec<&str>) = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .partition(|l| l.starts_with("action:"));
    let bindings = luna_platform::Action {
        bindings: keys.iter().filter_map(|l| l.parse().ok()).collect(),
        deadzone: luna_platform::DEFAULT_DEADZONE,
    };
    bindings.matches(ev, true, apple)
        || actions
            .iter()
            .any(|a| action_matches(registry, &a["action:".len()..], ev, true, apple))
}

/// The nodes with a shortcut, in tree order (screen roots from the lowest layer).
fn holders(registry: &mut Registry) -> Vec<Entity> {
    let mut out = Vec::new();
    for root in hit::screens(registry).into_iter().rev() {
        let mut stack = vec![root];
        while let Some(e) = stack.pop() {
            if registry.get::<UiShortcut>(e).is_some() {
                out.push(e);
            }
            stack.extend(tree::children(registry, e).into_iter().rev());
        }
    }
    out
}

/// Runs the shortcut stage for a press; returns whether a node fired.
pub(crate) fn fire(
    registry: &mut Registry,
    owner: Option<Entity>,
    r: &InputEvent,
    ev: &Device,
    apple: bool,
) -> bool {
    if r.flags & INPUT_PRESSED == 0 || r.flags & INPUT_REPEAT != 0 {
        return false;
    }
    let mut without_context = Vec::new();
    for n in holders(registry).into_iter().rev() {
        let context = registry.get::<UiFocus>(n).and_then(|f| f.shortcut_context);
        match context.filter(|&c| registry.contains(c)) {
            None => without_context.push(n),
            Some(c) => {
                let inside = owner.is_some_and(|o| o == c || is_ancestor(registry, c, o));
                if inside && try_fire(registry, n, r, ev, apple) {
                    return true;
                }
            }
        }
    }
    without_context
        .into_iter()
        .any(|n| try_fire(registry, n, r, ev, apple))
}

fn try_fire(registry: &mut Registry, n: Entity, r: &InputEvent, ev: &Device, apple: bool) -> bool {
    let Some(s) = registry.get::<UiShortcut>(n).and_then(|s| s.shortcut) else {
        return false;
    };
    if !visible_in_tree(registry, n)
        || !widgets::button::takes_shortcut(registry, n)
        || !matches(registry, s, ev, apple)
    {
        return false;
    }
    let mut fired = event(registry, "shortcut", key_cause(r), n);
    fired.item = Some(s);
    emit(registry, fired, &[]);
    widgets::button::shortcut(registry, n, key_cause(r));
    true
}
