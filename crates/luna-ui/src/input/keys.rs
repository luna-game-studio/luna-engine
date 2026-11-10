//! Key, text and gamepad input: delivered to the focus owner only (never bubbled), then focus
//! navigation, then shortcuts (Godot: `Viewport::_gui_input_event` for action-type events and
//! the shortcut stage of `push_input`).

use std::collections::HashMap;

use luna_ecs::{Entity, Registry, Symbol};
use luna_platform::winit::keyboard::NativeKey;
use luna_platform::{
    Binding, InputEvent as Device, Key, KeyInput, Modifiers, parse_key, parse_key_code,
};
use luna_platform_module::{
    Action, ActionSet, BINDINGS, INPUT_CAUSE_AGENT, INPUT_GAMEPAD_AXIS, INPUT_GAMEPAD_BUTTON,
    INPUT_KEY, INPUT_PRESSED, INPUT_REPEAT, InputEvent, MOD_ALT, MOD_CTRL, MOD_META, MOD_SHIFT,
    NONE,
};

use super::focus::{self, focus_owner};
use super::hit::{self, is_top, visible_in_tree};
use super::nav::{self, SIDE_BOTTOM, SIDE_LEFT, SIDE_RIGHT, SIDE_TOP};
use super::{record_bytes, shortcut};
use crate::events::{CAUSE_AGENT, CAUSE_KEY, emit, event};
use crate::*;

/// Blob of a node: names of the actions it consumes while it holds the focus, one per line. A
/// key or gamepad record matching one of them (extra modifiers allowed) stops at the node: it
/// neither navigates nor triggers a shortcut, and the game does not see it.
pub const CONSUMES: &str = "luna-ui::consumes";

/// The navigation actions, in Godot's order of testing them (a later match wins).
const NAV: [&str; 6] = [
    "ui_focus_next",
    "ui_focus_prev",
    "ui_up",
    "ui_left",
    "ui_right",
    "ui_down",
];

/// What key routing keeps between records.
pub(crate) struct Keys {
    /// `cmd` bindings need Meta (Apple systems) instead of Ctrl.
    pub apple: bool,
    /// The navigation actions (bits by `NAV` index) each gamepad axis (pad, axis) holds, so a
    /// stick moves the focus once per push.
    axes: HashMap<(u64, u32), u32>,
}

impl Default for Keys {
    fn default() -> Self {
        Keys {
            apple: luna_platform::command_is_meta(),
            axes: HashMap::new(),
        }
    }
}

/// A pressed key or gamepad button, not a repeat.
fn is_press(r: &InputEvent) -> bool {
    matches!(r.kind, INPUT_KEY | INPUT_GAMEPAD_BUTTON)
        && r.flags & INPUT_PRESSED != 0
        && r.flags & INPUT_REPEAT == 0
}

pub(crate) fn key_cause(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        CAUSE_AGENT
    } else {
        CAUSE_KEY
    }
}

/// The root holding the focus (the focused window, else a screen root), and its owner.
pub(crate) fn key_owner(registry: &mut Registry) -> Option<(Entity, Entity)> {
    // The focused window takes the keys.
    if let Some(w) = overlay::focused_window(registry) {
        return focus_owner(registry, w).map(|o| (w, o));
    }
    hit::screens(registry)
        .into_iter()
        .find_map(|r| focus_owner(registry, r).map(|o| (r, o)))
}

/// The device event a key or gamepad record was made from, for matching against bindings.
pub(crate) fn device_event(registry: &Registry, r: &InputEvent) -> Option<Device> {
    let name = |s: u32| registry.symbol_name(Symbol(s)).unwrap_or("");
    // Gamepad button and axis symbols are the names bindings use (`pad:south`, `pad:left_x+`).
    let pad = |s: u32, sign: &str| format!("pad:{}{sign}", name(s)).parse::<Binding>().ok();
    let pressed = r.flags & INPUT_PRESSED != 0;
    match r.kind {
        INPUT_KEY => Some(Device::Key(KeyInput {
            code: (r.code != NONE)
                .then(|| parse_key_code(name(r.code)))
                .flatten(),
            key: parse_key(name(r.key)).unwrap_or(Key::Unidentified(NativeKey::Unidentified)),
            text: None,
            pressed,
            repeat: r.flags & INPUT_REPEAT != 0,
            modifiers: Modifiers {
                shift: r.flags & MOD_SHIFT != 0,
                ctrl: r.flags & MOD_CTRL != 0,
                alt: r.flags & MOD_ALT != 0,
                meta: r.flags & MOD_META != 0,
            },
        })),
        INPUT_GAMEPAD_BUTTON => match pad(r.code, "")? {
            Binding::Button(button) => Some(Device::GamepadButton {
                gamepad: r.id as u32,
                button,
                pressed,
            }),
            _ => None,
        },
        INPUT_GAMEPAD_AXIS => match pad(r.code, "+")? {
            Binding::Axis { axis, .. } => Some(Device::GamepadAxis {
                gamepad: r.id as u32,
                axis,
                value: r.x,
            }),
            _ => None,
        },
        _ => None,
    }
}

/// Whether `ev` is an input of the action named `name` (an enabled one: its set is enabled);
/// with `exact` a key's modifiers must be the binding's.
pub(crate) fn action_matches(
    registry: &mut Registry,
    name: &str,
    ev: &Device,
    exact: bool,
    apple: bool,
) -> bool {
    let Some(e) = luna_platform_module::action(registry, name) else {
        return false;
    };
    let set = registry
        .parent(e)
        .and_then(|p| registry.get::<ActionSet>(p));
    if set.is_some_and(|s| s.enabled == 0) {
        return false;
    }
    let deadzone = registry
        .get::<Action>(e)
        .map_or(luna_platform::DEFAULT_DEADZONE, |a| a.deadzone);
    let blob = registry.register_blob(BINDINGS);
    let text = String::from_utf8_lossy(registry.blob(e, blob).unwrap_or_default()).into_owned();
    let action = luna_platform::Action {
        bindings: text.lines().filter_map(|l| l.trim().parse().ok()).collect(),
        deadzone,
    };
    action.matches(ev, exact, apple)
}

/// The record goes to the focus owner alone: logged when it has `UiInputLog`, consumed when it
/// matches one of its `CONSUMES` actions.
fn deliver(
    registry: &mut Registry,
    keys: &Keys,
    owner: Entity,
    seq: u64,
    r: &InputEvent,
    payload: &[u8],
    ev: Option<&Device>,
) -> bool {
    if registry.get::<UiInputLog>(owner).is_some() {
        let mut log = event(registry, "input", key_cause(r), owner);
        log.i = [r.kind as i64, seq as i64];
        emit(registry, log, record_bytes(r));
    }
    let mut is =
        |w: &mut Registry, n: &str| ev.is_some_and(|d| action_matches(w, n, d, false, keys.apple));
    if widgets::tree_edit::key(registry, owner, r, &mut is) {
        return true;
    }
    if widgets::line_edit::key(registry, owner, r, payload, ev, keys.apple)
        || widgets::text_edit::keys::key(registry, owner, r, payload, ev, keys.apple)
    {
        return true;
    }
    let Some(ev) = ev else {
        return false;
    };
    if widgets::panner::key(registry, owner, r, ev, keys.apple) {
        return true;
    }
    let mut matches = |w: &mut Registry, n: &str| action_matches(w, n, ev, false, keys.apple);
    widgets::range::key(registry, owner, r, &mut matches);
    if is_press(r) && widgets::split::key(registry, owner, &mut matches) {
        return true;
    }
    if registry
        .get::<widgets::button::UiPressable>(owner)
        .is_some()
    {
        let accept = action_matches(registry, "ui_accept", ev, true, keys.apple);
        if widgets::button::key(registry, owner, r, accept) {
            return true;
        }
    }
    if registry
        .get::<widgets::foldable::UiFoldable>(owner)
        .is_some()
    {
        let accept = action_matches(registry, "ui_accept", ev, true, keys.apple);
        if widgets::foldable::key(registry, owner, r, accept) {
            return true;
        }
    }
    if registry
        .get::<widgets::item_list::UiItemList>(owner)
        .is_some()
    {
        let mut is = |w: &mut Registry, n: &str| action_matches(w, n, ev, false, keys.apple);
        if widgets::item_list::key(registry, owner, r, &mut is) {
            return true;
        }
    }
    if widgets::rich_text::key(registry, owner, r, &mut matches) {
        return true;
    }
    if registry.get::<widgets::tree::UiTree>(owner).is_some() {
        let mut is = |w: &mut Registry, n: &str| action_matches(w, n, ev, false, keys.apple);
        if widgets::tree_view::key(registry, owner, r, &mut is) {
            return true;
        }
    }
    if widgets::tabs::key(registry, owner, r, &mut matches) {
        return true;
    }
    if widgets::graph::key(registry, owner, r, &mut |w, n| {
        action_matches(w, n, ev, true, keys.apple)
    }) {
        return true;
    }
    let blob = registry.register_blob(CONSUMES);
    let names =
        String::from_utf8_lossy(registry.blob(owner, blob).unwrap_or_default()).into_owned();
    names
        .lines()
        .any(|n| action_matches(registry, n.trim(), ev, false, keys.apple))
}

impl Keys {
    /// Routes a key, text, IME or gamepad record; returns whether it was handled.
    pub(crate) fn route(
        &mut self,
        registry: &mut Registry,
        root: Entity,
        seq: u64,
        r: &InputEvent,
        payload: &[u8],
    ) -> bool {
        // A native window's keys go to its own focus owner.
        let owner = match overlay::is_window(registry, root) {
            true => focus_owner(registry, root).map(|o| (root, o)),
            false => key_owner(registry),
        };
        if let Some(ev) = device_event(registry, r).filter(|_| is_press(r)) {
            let mut is = |w: &mut Registry, n: &str| action_matches(w, n, &ev, false, self.apple);
            if super::dnd::key(registry, owner.map(|o| o.1), key_cause(r), &mut is) {
                return true;
            }
        }
        let root = owner.map_or(root, |o| o.0);
        self.route_in(registry, root, owner.map(|o| o.1), seq, r, payload, true)
    }

    /// Routes a record in `root` whose focus `owner` holds. A focused sub-viewport host hands
    /// it to the root it shows first; the roots of the other hosts in `root` get it when
    /// nothing handled it (Godot's `SubViewportContainer` input and unhandled-input stages).
    /// Shortcuts fire from the outermost root only.
    #[allow(clippy::too_many_arguments)]
    fn route_in(
        &mut self,
        registry: &mut Registry,
        root: Entity,
        owner: Option<Entity>,
        seq: u64,
        r: &InputEvent,
        payload: &[u8],
        outermost: bool,
    ) -> bool {
        let inner = |registry: &mut Registry, h: Entity| {
            let shown = widgets::subviewport::hosted(registry, h)?;
            Some((shown, focus_owner(registry, shown)))
        };
        if let Some((shown, o)) = owner.and_then(|o| inner(registry, o))
            && self.route_in(registry, shown, o, seq, r, payload, false)
        {
            return true;
        }
        if self.route_here(registry, root, owner, seq, r, payload, outermost) {
            return true;
        }
        for (h, shown) in widgets::subviewport::hosts_in(registry, root) {
            if Some(h) != owner {
                let o = focus_owner(registry, shown);
                if self.route_in(registry, shown, o, seq, r, payload, false) {
                    return true;
                }
            }
        }
        false
    }

    /// The owner's delivery, navigation and (with `shortcuts`) shortcuts in `root`.
    #[allow(clippy::too_many_arguments)]
    fn route_here(
        &mut self,
        registry: &mut Registry,
        root: Entity,
        owner: Option<Entity>,
        seq: u64,
        r: &InputEvent,
        payload: &[u8],
        shortcuts: bool,
    ) -> bool {
        let ev = device_event(registry, r);
        if let Some(o) = owner
            && deliver(registry, self, o, seq, r, payload, ev.as_ref())
        {
            return true;
        }
        let Some(ev) = ev else {
            return false;
        };
        let owner = owner.map(|o| (root, o));
        if self.navigate(registry, root, owner, r, &ev) {
            return true;
        }
        let shortcut = shortcuts && matches!(r.kind, INPUT_KEY | INPUT_GAMEPAD_BUTTON);
        let mut is = |w: &mut Registry, n: &str| action_matches(w, n, &ev, true, self.apple);
        shortcut
            && (widgets::file_dialog::shortcut(registry, r, &mut is)
                || widgets::menu_button::shortcut(registry, r, &ev, self.apple)
                || shortcut::fire(registry, owner.map(|o| o.1), r, &ev, self.apple))
    }

    /// A pressed navigation action moves the focus from its owner (or the root's first child)
    /// and is handled; one that finds no node shows a hidden focus.
    fn navigate(
        &mut self,
        registry: &mut Registry,
        root: Entity,
        owner: Option<(Entity, Entity)>,
        r: &InputEvent,
        ev: &Device,
    ) -> bool {
        let mut hit = 0;
        for (i, name) in NAV.iter().enumerate() {
            if action_matches(registry, name, ev, true, self.apple) {
                hit |= 1 << i;
            }
        }
        let pressed = if r.kind == INPUT_GAMEPAD_AXIS {
            let held = self.axes.entry((r.id, r.code)).or_default();
            let fresh = hit & !*held;
            *held = hit;
            hit = fresh;
            true
        } else {
            r.flags & INPUT_PRESSED != 0
        };
        let from = owner.map(|o| o.1).or_else(|| {
            let kids = tree::children(registry, root);
            kids.into_iter()
                .find(|&c| visible_in_tree(registry, c) && !is_top(registry, c))
        });
        let Some(from) = from.filter(|_| pressed && hit != 0) else {
            return false;
        };
        let mut next = None;
        for i in (0..NAV.len()).filter(|i| hit & 1 << i != 0) {
            next = match i {
                0 => nav::find_next_valid_focus(registry, from),
                1 => nav::find_prev_valid_focus(registry, from),
                _ => {
                    let side = [SIDE_TOP, SIDE_LEFT, SIDE_RIGHT, SIDE_BOTTOM][i - 2];
                    nav::find_focus_neighbor(registry, from, side)
                }
            };
        }
        match next {
            Some(n) => {
                let _ = focus::grab(registry, n, false, key_cause(r));
                true
            }
            None => {
                if let Some((root, o)) = owner {
                    focus::set_hidden(registry, root, o, false);
                }
                false
            }
        }
    }
}
