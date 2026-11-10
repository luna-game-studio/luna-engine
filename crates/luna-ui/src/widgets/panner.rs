//! View panner: turns wheel, drag, gesture and key input into pan and zoom requests (Godot's
//! `ViewPanner`). [`UiViewPanner::input`] is the interpreter, a pure step over the
//! component; widgets that pan and zoom a view (graph edits, editor views) call it. On any
//! node, the component also makes `luna.ui` feed it the node's routed input and emit the
//! results as events: `panned` (`f0`, `f1` the move) and `zoomed` (`f0` the factor, `f1`, `f2`
//! the fixed point), in the node's rect space; what it consumes is handled.

use luna_ecs::{Entity, Registry, Symbol, component};
use luna_platform::{Binding, InputEvent as Device, MouseButton, TouchPhase};
use luna_platform_module::{
    INPUT_CAUSE_AGENT, INPUT_MAGNIFY, INPUT_MOUSE_BUTTON, INPUT_PAN, INPUT_POINTER_MOVED,
    INPUT_PRESSED, INPUT_TOUCH, INPUT_WHEEL, InputEvent, KeyboardState, MOD_ALT, MOD_CTRL,
    MOD_SHIFT, PLATFORM, PointerState,
};

use crate::*;

/// `UiViewPanner::scheme` values: what the wheel does without Ctrl.
pub const SCROLL_ZOOMS: u8 = 0;
pub const SCROLL_PANS: u8 = 1;

/// `UiViewPanner::pan_axis` values: `HORIZONTAL` and `VERTICAL` fold both wheel axes onto one.
pub const PAN_AXIS_BOTH: u8 = 0;
pub const PAN_AXIS_HORIZONTAL: u8 = 1;
pub const PAN_AXIS_VERTICAL: u8 = 2;

/// `UiViewPanner::zoom_style` values: the pointer axis a Ctrl + middle drag zooms with.
pub const ZOOM_VERTICAL: u8 = 0;
pub const ZOOM_HORIZONTAL: u8 = 1;

/// `UiViewPanner::drag` values.
pub const PAN_DRAG_NONE: u8 = 0;
pub const PAN_DRAG_PAN: u8 = 1;
pub const PAN_DRAG_ZOOM: u8 = 2;

component! {
    /// A view panner's configuration and state. `shortcut` is the `UiShortcutDef` entity of
    /// the hold-to-pan key (none: Space). `scroll_speed` is the pan per wheel line, below 1
    /// counting as 1; `scroll_zoom_factor` the zoom per wheel step, at most 1 counting as 1.1.
    /// `enable_rmb` lets the right button drag, `force_drag` the left one; with
    /// `simple_panning` the pan key alone pans. Written by the interpreter: `drag`
    /// (`PAN_DRAG_*`), `pan_key` (held), `zoom_origin` (a drag zoom's fixed point), `last`
    /// (the pointer as last seen), `finger` (the touch driving a pan, its id + 1; 0 none) and
    /// `finger_at` (where it was).
    pub struct UiViewPanner {
        pub shortcut: Option<Entity>,
        pub finger: u64,
        pub zoom_origin: [f32; 2],
        pub last: [f32; 2],
        pub finger_at: [f32; 2],
        pub scroll_speed: i32,
        pub scroll_zoom_factor: f32,
        pub scheme: u8,
        pub pan_axis: u8,
        pub zoom_style: u8,
        pub enable_rmb: bool,
        pub simple_panning: bool,
        pub force_drag: bool,
        pub drag: u8,
        pub pan_key: bool,
    }
}

impl Default for UiViewPanner {
    fn default() -> Self {
        UiViewPanner {
            shortcut: None,
            finger: 0,
            zoom_origin: [0.0; 2],
            last: [0.0; 2],
            finger_at: [0.0; 2],
            scroll_speed: 32,
            scroll_zoom_factor: 1.1,
            scheme: SCROLL_ZOOMS,
            pan_axis: PAN_AXIS_BOTH,
            zoom_style: ZOOM_VERTICAL,
            enable_rmb: false,
            simple_panning: false,
            force_drag: false,
            drag: PAN_DRAG_NONE,
            pan_key: false,
        }
    }
}

/// One input for a view panner; positions in the view's space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PanInput {
    /// Scroll in lines, `y` up and `x` left positive (the platform's wheel).
    Wheel {
        lines: [f32; 2],
        at: [f32; 2],
    },
    Button {
        button: MouseButton,
        pressed: bool,
        at: [f32; 2],
    },
    Motion {
        at: [f32; 2],
    },
    /// Pinch: above 1 zooms in.
    Magnify {
        factor: f32,
        at: [f32; 2],
    },
    /// Two fingers moved by `delta`.
    PanGesture {
        delta: [f32; 2],
        at: [f32; 2],
    },
    Touch {
        id: u64,
        phase: TouchPhase,
        at: [f32; 2],
    },
    /// The pan key went down (repeats included) or up.
    PanKey {
        pressed: bool,
    },
}

/// What is held while an input arrives.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PanContext {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// The left mouse button is held.
    pub left_held: bool,
    /// Touches also drive the pointer (then the pointer's drag pans instead).
    pub touch_emulates_mouse: bool,
}

/// What a view panner asks of its view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PanOut {
    /// Move the content by this much.
    Pan([f32; 2]),
    /// Scale the content by `factor` about `origin`.
    Zoom { factor: f32, origin: [f32; 2] },
}

fn sub(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

impl UiViewPanner {
    /// Whether a drag pans or the pan key is held (Godot's `is_panning`).
    pub fn is_panning(&self) -> bool {
        self.drag == PAN_DRAG_PAN || self.pan_key
    }

    /// Lets go of the pan key and ends a pan drag (Godot's `release_pan_key`); `luna.ui` calls
    /// it when the node loses the focus.
    pub fn release_pan_key(&mut self) {
        self.pan_key = false;
        if self.drag == PAN_DRAG_PAN {
            self.drag = PAN_DRAG_NONE;
        }
    }

    fn speed(&self) -> f32 {
        self.scroll_speed.max(1) as f32
    }

    fn zoom_factor(&self) -> f32 {
        if self.scroll_zoom_factor > 1.0 {
            self.scroll_zoom_factor
        } else {
            1.1
        }
    }

    /// The pan for wheel `v` (Godot's scroll vector times its factor).
    fn wheel_pan(&self, v: [f32; 2], shift: bool) -> PanOut {
        let v = match self.pan_axis {
            PAN_AXIS_HORIZONTAL => [v[0] + v[1], 0.0],
            PAN_AXIS_VERTICAL => [0.0, v[0] + v[1]],
            _ if shift => [v[1], v[0]],
            _ => v,
        };
        PanOut::Pan([-v[0] * self.speed(), -v[1] * self.speed()])
    }

    fn wheel_zoom(&self, v: [f32; 2], at: [f32; 2]) -> PanOut {
        // Zooms one step whatever the scroll's size, as Godot.
        let f = self.zoom_factor();
        PanOut::Zoom {
            factor: if v[1] > 0.0 { 1.0 / f } else { f },
            origin: at,
        }
    }

    /// Interprets one input (Godot's `ViewPanner::gui_input`): what to do to the view, and
    /// whether the input is used up (the view should not handle it further).
    pub fn input(&mut self, input: PanInput, m: PanContext) -> (Option<PanOut>, bool) {
        if let PanInput::Wheel { at, .. } | PanInput::Button { at, .. } | PanInput::Motion { at } =
            input
        {
            let relative = sub(at, self.last);
            self.last = at;
            if let PanInput::Motion { .. } = input {
                return self.motion(relative);
            }
        }
        match input {
            PanInput::Wheel { lines, at } => {
                // Godot's scroll vector: down and right positive.
                let v = [-lines[0], -lines[1]];
                let out = match (self.scheme, m.ctrl) {
                    (SCROLL_PANS, true) => (v[1] != 0.0).then(|| self.wheel_zoom(v, at)),
                    (SCROLL_PANS, false) | (_, true) => Some(self.wheel_pan(v, m.shift)),
                    _ => (!m.shift && v[1] != 0.0).then(|| self.wheel_zoom(v, at)),
                };
                if out.is_some() {
                    return (out, true);
                }
                if !m.alt {
                    self.drag = PAN_DRAG_NONE;
                }
                (None, false)
            }
            PanInput::Button {
                button,
                pressed,
                at,
            } => (None, self.button(button, pressed, at, m)),
            PanInput::Magnify { factor, at } => (Some(PanOut::Zoom { factor, origin: at }), true),
            PanInput::PanGesture { delta, at } => {
                if !m.ctrl {
                    return (Some(PanOut::Pan(delta)), false);
                }
                let d = delta[0] - delta[1];
                let factor = if d < 0.0 { 1.0 / 1.02 } else { 1.02 };
                let out = (d != 0.0).then_some(PanOut::Zoom { factor, origin: at });
                (out, true)
            }
            PanInput::Touch { id, phase, at } => {
                if m.touch_emulates_mouse {
                    return (None, false);
                }
                let mine = self.finger == id + 1;
                match phase {
                    TouchPhase::Started if self.finger == 0 => {
                        (self.finger, self.finger_at) = (id + 1, at);
                    }
                    TouchPhase::Moved if mine => {
                        let relative = sub(at, self.finger_at);
                        self.finger_at = at;
                        return (Some(PanOut::Pan(relative)), false);
                    }
                    TouchPhase::Ended | TouchPhase::Cancelled if mine => self.finger = 0,
                    _ => {}
                }
                (None, false)
            }
            PanInput::PanKey { pressed } => {
                self.pan_key = pressed;
                if self.simple_panning || m.left_held {
                    if pressed {
                        self.drag = PAN_DRAG_PAN;
                    } else if self.drag == PAN_DRAG_PAN {
                        self.drag = PAN_DRAG_NONE;
                    }
                }
                (None, true)
            }
            PanInput::Motion { .. } => unreachable!("handled above"),
        }
    }

    fn motion(&mut self, relative: [f32; 2]) -> (Option<PanOut>, bool) {
        match self.drag {
            PAN_DRAG_PAN => (Some(PanOut::Pan(relative)), true),
            PAN_DRAG_ZOOM => {
                let d = if self.zoom_style == ZOOM_HORIZONTAL {
                    -relative[0]
                } else {
                    relative[1]
                };
                let factor = 1.0 + d * self.zoom_factor() * -0.01;
                let origin = self.zoom_origin;
                (Some(PanOut::Zoom { factor, origin }), true)
            }
            _ => (None, false),
        }
    }

    fn button(&mut self, button: MouseButton, pressed: bool, at: [f32; 2], m: PanContext) -> bool {
        if m.alt {
            return false;
        }
        self.drag = PAN_DRAG_NONE;
        let (left, middle) = (button == MouseButton::Left, button == MouseButton::Middle);
        if middle && m.ctrl {
            if pressed {
                (self.drag, self.zoom_origin) = (PAN_DRAG_ZOOM, at);
            }
            return true;
        }
        let pans = middle
            || self.enable_rmb && button == MouseButton::Right
            || !self.simple_panning && left && self.is_panning()
            || self.force_drag && left;
        if !pans {
            return false;
        }
        if pressed {
            self.drag = PAN_DRAG_PAN;
        }
        // A left release goes on to the view (it ends selections there).
        !left || pressed
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiViewPanner>();
}

/// What is held now, from the platform's singletons.
fn context(registry: &Registry) -> PanContext {
    let platform = registry.find_singleton(PLATFORM);
    // shortcut: the modifiers at the end of the frame's input, not at each record; carry them
    // in pointer records when a frame mixes modifier changes and wheel steps.
    let mods = platform
        .and_then(|p| registry.get::<KeyboardState>(p))
        .map_or(0, |k| k.modifiers);
    let buttons = platform
        .and_then(|p| registry.get::<PointerState>(p))
        .map_or(0, |p| p.buttons);
    let emulate = registry
        .find_singleton(UI)
        .and_then(|s| registry.get::<UiSettings>(s))
        .is_none_or(|s| s.emulate_mouse_from_touch);
    PanContext {
        ctrl: mods & MOD_CTRL != 0,
        shift: mods & MOD_SHIFT != 0,
        alt: mods & MOD_ALT != 0,
        left_held: buttons & 1 != 0,
        touch_emulates_mouse: emulate,
    }
}

/// Runs `input` through the panner of `e`, stores its state, emits what it asks for and
/// returns whether it used the input up.
fn feed(registry: &mut Registry, e: Entity, input: PanInput, cause: u32) -> bool {
    let Some(&before) = registry.get::<UiViewPanner>(e) else {
        return false;
    };
    let mut p = before;
    let (out, used) = p.input(input, context(registry));
    if p != before {
        *registry.get_mut::<UiViewPanner>(e).unwrap() = p;
    }
    if let Some(o) = out
        && super::graph::pan(registry, e, o, cause)
    {
        return used;
    }
    let (kind, f) = match out {
        None => return used,
        Some(PanOut::Pan([x, y])) => ("panned", [x, y, 0.0]),
        Some(PanOut::Zoom { factor, origin }) => ("zoomed", [factor, origin[0], origin[1]]),
    };
    let mut ev = events::event(registry, kind, cause, e);
    ev.f = [f[0] as f64, f[1] as f64, f[2] as f64, 0.0];
    events::emit(registry, ev, &[]);
    used
}

/// Pointer, gesture and touch input on node `e`; returns whether its panner used it up.
pub(crate) fn pointer(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    if registry.get::<UiViewPanner>(e).is_none() {
        return false;
    }
    let Some(local) = input::local_point(registry, e, at) else {
        return false;
    };
    // Gesture moves are physical pixels; the node's space is root units.
    let scale = input::shown_in(registry, e)
        .and_then(|root| registry.get::<UiRoot>(root))
        .map_or(1.0, |r| if r.scale > 0.0 { r.scale } else { 1.0 });
    let name = registry.symbol_name(Symbol(r.code)).unwrap_or("");
    let input = match r.kind {
        INPUT_WHEEL => PanInput::Wheel {
            lines: [r.dx, r.dy],
            at: local,
        },
        INPUT_MOUSE_BUTTON => PanInput::Button {
            button: match name {
                "Left" => MouseButton::Left,
                "Right" => MouseButton::Right,
                "Middle" => MouseButton::Middle,
                _ => MouseButton::Other(0),
            },
            pressed: r.flags & INPUT_PRESSED != 0,
            at: local,
        },
        INPUT_POINTER_MOVED => PanInput::Motion { at: local },
        INPUT_MAGNIFY => PanInput::Magnify {
            factor: r.dx,
            at: local,
        },
        INPUT_PAN => PanInput::PanGesture {
            delta: [r.dx / scale, r.dy / scale],
            at: local,
        },
        INPUT_TOUCH => PanInput::Touch {
            id: r.id,
            phase: match name {
                "Started" => TouchPhase::Started,
                "Moved" => TouchPhase::Moved,
                "Ended" => TouchPhase::Ended,
                _ => TouchPhase::Cancelled,
            },
            at: local,
        },
        _ => return false,
    };
    let cause = if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    };
    feed(registry, e, input, cause)
}

/// A key record `ev` delivered to focus owner `e`: the pan key goes to its panner, which uses
/// it up.
pub(crate) fn key(
    registry: &mut Registry,
    e: Entity,
    r: &InputEvent,
    ev: &Device,
    apple: bool,
) -> bool {
    let Some(p) = registry.get::<UiViewPanner>(e) else {
        return false;
    };
    let matched = match p.shortcut {
        Some(s) => input::matches_shortcut(registry, s, ev, apple),
        None => {
            let space: Binding = "Space".parse().expect("Space is a key binding");
            let action = luna_platform::Action {
                bindings: vec![space],
                deadzone: luna_platform::DEFAULT_DEADZONE,
            };
            action.matches(ev, true, apple)
        }
    };
    if !matched {
        return false;
    }
    let pressed = r.flags & INPUT_PRESSED != 0;
    let cause = if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_KEY
    };
    feed(registry, e, PanInput::PanKey { pressed }, cause)
}

/// Node `e` lost the focus: its panner lets go of the pan key.
pub(crate) fn focus_exited(registry: &mut Registry, e: Entity) {
    if let Some(&p) = registry.get::<UiViewPanner>(e) {
        let mut q = p;
        q.release_pan_key();
        if q != p {
            *registry.get_mut::<UiViewPanner>(e).unwrap() = q;
        }
    }
}
