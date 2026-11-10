//! Virtual joystick (`virtual_joystick`): an on-screen touch stick that holds four input
//! actions of `luna.platform` pressed with analog strength while it is pushed.
//!
//! One finger drives it. A touch inside the control presses it (in `JOYSTICK_FIXED` mode only
//! inside the base's square; the other modes move the base under the finger), the finger's
//! moves push the tip, and lifting it releases the stick. The tip stays within the clamp zone;
//! inside the dead zone the stick gives no input. `JOYSTICK_FOLLOWING` drags the base along when
//! the finger goes past the clamp zone inside the control. The state is `UiJoystickState`,
//! written by `luna.ui`; the base rests at `initial_offset_ratio` of the size.

use luna_ecs::{Entity, Registry, Symbol, component};
use luna_platform_module::{INPUT_CAUSE_AGENT, INPUT_TOUCH, InputEvent};

use crate::draw::DrawList;
use crate::style::{DATA_STYLEBOX, value};
use crate::*;

/// `UiJoystick::mode` values.
pub const JOYSTICK_FIXED: u8 = 0;
pub const JOYSTICK_DYNAMIC: u8 = 1;
pub const JOYSTICK_FOLLOWING: u8 = 2;

/// `UiJoystick::visibility` values.
pub const VISIBILITY_ALWAYS: u8 = 0;
pub const VISIBILITY_WHEN_TOUCHED: u8 = 1;

component! {
    /// A virtual joystick's configuration (Godot's `VirtualJoystick`). The actions are symbols
    /// naming `luna.platform` actions (`ui_left`, `ui_right`, `ui_up`, `ui_down` by default).
    /// `joystick_size` and `tip_size` are the base's and the tip's diameters; the clamp zone's
    /// radius is `joystick_size / 2 × clampzone_ratio`, the dead zone's `deadzone_ratio` of it.
    pub struct UiJoystick {
        pub action_left: u32,
        pub action_right: u32,
        pub action_up: u32,
        pub action_down: u32,
        pub initial_offset_ratio: [f32; 2],
        pub joystick_size: f32,
        pub tip_size: f32,
        pub deadzone_ratio: f32,
        pub clampzone_ratio: f32,
        pub mode: u8,
        pub visibility: u8,
    }
}

component! {
    /// A virtual joystick's state, written by `luna.ui`: the finger driving it, the base's and
    /// the tip's centres and the resting centre (in the node's rect space), the input vector
    /// (scaled past the dead zone, length up to 1) and the raw one (the tip's offset over the
    /// clamp radius), and whether it is pressed, gives input, has moved since the press and
    /// went back into the dead zone after giving input.
    #[derive(Default)]
    pub struct UiJoystickState {
        pub touch: u64,
        pub base: [f32; 2],
        pub tip: [f32; 2],
        pub rest: [f32; 2],
        pub input: [f32; 2],
        pub raw: [f32; 2],
        pub pressed: bool,
        pub has_input: bool,
        pub has_moved: bool,
        pub flick_canceled: bool,
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiJoystick>();
    registry.register::<UiJoystickState>();
}

/// Defines the kind `virtual_joystick` when it is missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    let [action_left, action_right, action_up, action_down] =
        ["ui_left", "ui_right", "ui_up", "ui_down"].map(|a| registry.intern(a).0);
    if let Some(e) = kinds::define(registry, "virtual_joystick", "VirtualJoystick") {
        let j = UiJoystick {
            action_left,
            action_right,
            action_up,
            action_down,
            initial_offset_ratio: [0.5; 2],
            joystick_size: 100.0,
            tip_size: 50.0,
            deadzone_ratio: 0.0,
            clampzone_ratio: 1.0,
            mode: JOYSTICK_FIXED,
            visibility: VISIBILITY_ALWAYS,
        };
        registry.insert(e, (j, UiJoystickState::default()));
    }
}

/// The theme items a joystick reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    registry
        .get::<UiJoystick>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_STYLEBOX, "normal_joystick"),
                (DATA_STYLEBOX, "normal_tip"),
                (DATA_STYLEBOX, "pressed_joystick"),
                (DATA_STYLEBOX, "pressed_tip"),
            ]
        })
}

fn size_of(registry: &Registry, e: Entity) -> [f32; 2] {
    registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size)
}

/// Whether `p` lies in the rect at `origin` of `size` (Godot's half-open `Rect2::has_point`).
fn inside(p: [f32; 2], origin: [f32; 2], size: [f32; 2]) -> bool {
    (0..2).all(|i| p[i] >= origin[i] && p[i] < origin[i] + size[i])
}

fn set_state(registry: &mut Registry, e: Entity, s: UiJoystickState) {
    if registry.get::<UiJoystickState>(e) != Some(&s) {
        registry.insert(e, (s,));
    }
}

/// Presses or releases the four actions of `j` for input vector `v` (Godot's
/// `_handle_input_actions`): an axis' action is held with the strength of its component.
fn hold_actions(registry: &mut Registry, e: Entity, j: &UiJoystick, v: [f32; 2]) {
    for (neg, pos, x) in [
        (j.action_left, j.action_right, v[0]),
        (j.action_up, j.action_down, v[1]),
    ] {
        for (name, strength) in [(neg, -x), (pos, x)] {
            let Some(a) = action_entity(registry, name) else {
                continue;
            };
            if strength > 0.0 {
                luna_platform_module::press_action(registry, a, strength, Some(e));
            } else {
                luna_platform_module::release_action(registry, a, Some(e));
            }
        }
    }
}

fn action_entity(registry: &mut Registry, name: u32) -> Option<Entity> {
    let name = registry.symbol_name(Symbol(name))?.to_string();
    luna_platform_module::action(registry, &name)
}

/// Back to rest, released (Godot's `_reset`).
fn reset(registry: &mut Registry, e: Entity, j: &UiJoystick, rest: [f32; 2]) {
    hold_actions(registry, e, j, [0.0; 2]);
    let s = UiJoystickState {
        base: rest,
        tip: rest,
        rest,
        ..UiJoystickState::default()
    };
    set_state(registry, e, s);
}

fn signal(registry: &mut Registry, kind: &str, e: Entity, cause: u32, f: Option<[f32; 2]>) {
    let mut ev = events::event(registry, kind, cause, e);
    if let Some([x, y]) = f {
        ev.f[0] = x as f64;
        ev.f[1] = y as f64;
    }
    events::emit(registry, ev, &[]);
}

/// Moves the tip toward `p` (Godot's `_update_joystick`).
fn update(
    registry: &mut Registry,
    e: Entity,
    j: &UiJoystick,
    s: &mut UiJoystickState,
    p: [f32; 2],
) {
    let mut offset = [p[0] - s.base[0], p[1] - s.base[1]];
    let mut length = offset[0].hypot(offset[1]);
    let dir = if length > 0.0 {
        [offset[0] / length, offset[1] / length]
    } else {
        [0.0; 2]
    };
    let clamp = j.joystick_size * 0.5 * j.clampzone_ratio;
    if j.mode == JOYSTICK_FOLLOWING && length > clamp && inside(p, [0.0; 2], size_of(registry, e)) {
        s.base = [p[0] - dir[0] * clamp, p[1] - dir[1] * clamp];
    }
    if length > clamp {
        length = clamp;
        offset = [dir[0] * length, dir[1] * length];
    }
    s.tip = [s.base[0] + offset[0], s.base[1] + offset[1]];
    s.raw = if clamp > 0.0 {
        [offset[0] / clamp, offset[1] / clamp]
    } else {
        [0.0; 2]
    };
    let dead = j.deadzone_ratio * clamp;
    s.has_input = length > dead;
    s.input = if s.has_input {
        let scaled = (length - dead) / (clamp - dead);
        [dir[0] * scaled, dir[1] * scaled]
    } else {
        [0.0; 2]
    };
}

/// Touch input on joystick `e`; returns whether it took the record.
pub(crate) fn touch(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    if r.kind != INPUT_TOUCH {
        return false;
    }
    let (Some(&j), Some(&state)) = (
        registry.get::<UiJoystick>(e),
        registry.get::<UiJoystickState>(e),
    ) else {
        return false;
    };
    let Some(p) = input::local_point(registry, e, at) else {
        return false;
    };
    let cause = if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    };
    let mut s = state;
    match registry.symbol_name(Symbol(r.code)) {
        Some("Started") => {
            if s.pressed || !inside(p, [0.0; 2], size_of(registry, e)) {
                return false;
            }
            let half = j.joystick_size * 0.5;
            let base = [s.base[0] - half, s.base[1] - half];
            if j.mode == JOYSTICK_FIXED && !inside(p, base, [j.joystick_size; 2]) {
                return false;
            }
            if j.mode != JOYSTICK_FIXED {
                s.base = p;
            }
            set_state(registry, e, s);
            signal(registry, "pressed", e, cause, None);
            s.pressed = true;
            s.touch = r.id;
            move_tip(registry, e, &j, s, p, cause);
            true
        }
        Some("Moved") if s.pressed && r.id == s.touch => {
            s.has_moved = true;
            move_tip(registry, e, &j, s, p, cause);
            true
        }
        Some("Ended" | "Cancelled") if s.pressed && r.id == s.touch => {
            signal(registry, "released", e, cause, Some(s.input));
            if !s.flick_canceled && !s.has_moved {
                signal(registry, "tapped", e, cause, None);
            } else if s.has_input && s.has_moved {
                signal(registry, "flicked", e, cause, Some(s.input));
            }
            reset(registry, e, &j, s.rest);
            true
        }
        _ => false,
    }
}

/// Updates the tip for `p`, emits `flick_canceled` when the stick goes back into the dead
/// zone, then holds the actions.
fn move_tip(
    registry: &mut Registry,
    e: Entity,
    j: &UiJoystick,
    mut s: UiJoystickState,
    p: [f32; 2],
    cause: u32,
) {
    let had = s.has_input;
    update(registry, e, j, &mut s, p);
    if !s.flick_canceled && had && !s.has_input {
        s.flick_canceled = true;
        signal(registry, "flick_canceled", e, cause, None);
    } else if s.flick_canceled && !had && s.has_input {
        s.flick_canceled = false;
    }
    hold_actions(registry, e, j, s.input);
    set_state(registry, e, s);
}

/// After layout: a joystick at rest follows its resting point; a pressed one that was hidden,
/// left its tree or whose resting point moved (a resize) is reset, releasing its actions.
pub(crate) fn sync(registry: &mut Registry) {
    // shortcut: every joystick is visited each frame; follow change logs when they are many.
    for (e, j) in all::<UiJoystick>(registry) {
        let Some(&s) = registry.get::<UiJoystickState>(e) else {
            continue;
        };
        let size = size_of(registry, e);
        let rest = [
            size[0] * j.initial_offset_ratio[0],
            size[1] * j.initial_offset_ratio[1],
        ];
        let shown = input::shown_in(registry, e).is_some();
        if s.pressed && shown && s.rest == rest {
            continue;
        }
        if s.pressed || s.base != rest || s.tip != rest || s.rest != rest {
            reset(registry, e, &j, rest);
        }
    }
}

/// Whether `e` is a joystick (its drawing follows its state).
pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiJoystick>(e).is_some()
}

/// The base's and the tip's style boxes, under the node's own drawing; nothing while
/// `VISIBILITY_WHEN_TOUCHED` and not pressed.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    let (Some(j), Some(s)) = (
        registry.get::<UiJoystick>(e),
        registry.get::<UiJoystickState>(e),
    ) else {
        return vec![];
    };
    if registry.get::<UiNode>(e).is_none() || j.visibility == VISIBILITY_WHEN_TOUCHED && !s.pressed
    {
        return vec![];
    }
    let mut l = DrawList::new();
    let (base, tip) = if s.pressed {
        ("pressed_joystick", "pressed_tip")
    } else {
        ("normal_joystick", "normal_tip")
    };
    for (name, c, side) in [(base, s.base, j.joystick_size), (tip, s.tip, j.tip_size)] {
        if let Some(b) = value(registry, e, DATA_STYLEBOX, name).entity() {
            l.style_box(b, [c[0] - side * 0.5, c[1] - side * 0.5, side, side]);
        }
    }
    l.to_bytes()
}
