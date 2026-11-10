//! Sliders (`hslider`, `vslider`; Godot's Slider): a grabber over a track, dragged with the
//! pointer, stepped by the wheel and by the arrow keys of the focused slider.

use luna_ecs::{Entity, Registry, Symbol, component};
use luna_platform_module::{
    INPUT_CAUSE_AGENT, INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_PRESSED, INPUT_WHEEL,
    InputEvent,
};

use super::*;
use crate::draw::DrawList;
use crate::input::{CONSUMES, FOCUS_ALL};
use crate::style::DATA_CONSTANT;

/// `UiSlider::ticks_position` values: where ticks go beside the track.
pub const TICK_POSITION_BOTTOM_RIGHT: u8 = 0;
pub const TICK_POSITION_TOP_LEFT: u8 = 1;
pub const TICK_POSITION_BOTH: u8 = 2;
pub const TICK_POSITION_CENTER: u8 = 3;

/// The key actions of a slider, in the order Godot tests them.
const KEYS: [&str; 6] = [
    "ui_left", "ui_right", "ui_up", "ui_down", "ui_home", "ui_end",
];

component! {
    /// A slider over the node's `UiRange` (Godot's Slider; the minimum is at the left, or at
    /// the bottom when `vertical`). While `editable`: a left press jumps the value under the
    /// pointer and drags it (`drag_started`, `value_changed` even when the value stays, then
    /// `value_changed` per move, `drag_ended` with `i0` 1 when the value moved), the wheel steps
    /// it while `scrollable`, and the focused slider steps it with `ui_left` / `ui_right` (or
    /// `ui_up` / `ui_down`) by `custom_step` (the range's step while below 0) and jumps to the
    /// ends with `ui_home` / `ui_end`; it consumes those actions. `tick_count` ticks (2 or more)
    /// are drawn at `ticks_position` (`TICK_POSITION_*`), the end ones only with
    /// `ticks_on_borders`. `luna.ui` writes `dragging`, `grab_pos`, `grab_ratio`,
    /// `ratio_before` and `held`.
    pub struct UiSlider {
        pub custom_step: f64,
        pub grab_ratio: f64,
        pub ratio_before: f64,
        pub grab_pos: f32,
        pub tick_count: i32,
        pub vertical: bool,
        pub editable: bool,
        pub scrollable: bool,
        pub ticks_on_borders: bool,
        pub ticks_position: u8,
        pub dragging: bool,
        pub held: u8,
    }
}

impl Default for UiSlider {
    fn default() -> Self {
        UiSlider {
            custom_step: -1.0,
            grab_ratio: 0.0,
            ratio_before: 0.0,
            grab_pos: 0.0,
            tick_count: 0,
            vertical: false,
            editable: true,
            scrollable: true,
            ticks_on_borders: false,
            ticks_position: TICK_POSITION_BOTTOM_RIGHT,
            dragging: false,
            held: 0,
        }
    }
}

pub(super) fn register(registry: &mut Registry) {
    registry.register::<UiSlider>();
}

pub(super) fn define_kinds(registry: &mut Registry) {
    for (name, class, vertical) in [("hslider", "HSlider", false), ("vslider", "VSlider", true)] {
        if let Some(e) = kinds::define(registry, name, class) {
            // Godot's sliders do not fill across their axis.
            let flags = if vertical {
                [0, SIZE_FILL]
            } else {
                [SIZE_FILL, 0]
            };
            let place = UiPlace {
                size_flags: flags,
                ..UiPlace::default()
            };
            let focus = UiFocus {
                mode: FOCUS_ALL,
                ..UiFocus::default()
            };
            let s = UiSlider {
                vertical,
                ..UiSlider::default()
            };
            registry.insert(e, (UiRange::default(), s, place, focus));
        }
    }
}

pub(super) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    registry
        .get::<UiSlider>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_STYLEBOX, "slider"),
                (DATA_STYLEBOX, "grabber_area"),
                (DATA_STYLEBOX, "grabber_area_highlight"),
                (DATA_ICON, "grabber"),
                (DATA_ICON, "grabber_highlight"),
                (DATA_ICON, "grabber_disabled"),
                (DATA_ICON, "tick"),
                (DATA_CONSTANT, "center_grabber"),
                (DATA_CONSTANT, "grabber_offset"),
                (DATA_CONSTANT, "tick_offset"),
            ]
        })
}

/// Godot's slider minimum: the track's minimum, across the axis at least the grabber.
pub(super) fn minimum(registry: &Registry, e: Entity, _: f32) -> [f32; 2] {
    let s = registry.get::<UiSlider>(e).unwrap();
    let ss = box_min(registry, e, "slider").map(|v| v as i32 as f32);
    let rs = texture_size(registry, icon(registry, e, "grabber"));
    if s.vertical {
        [ss[0].max(rs[0]), ss[1]]
    } else {
        [ss[0], ss[1].max(rs[1])]
    }
}

/// Keeps the consumed actions of each slider in `changed` in step with its orientation and
/// `editable`, and ends the drag of a hidden slider; `dragging` holds the sliders dragged.
pub(super) fn sync(
    registry: &mut Registry,
    changed: &[Entity],
    dragging: &mut std::collections::HashSet<Entity>,
) {
    let blob = registry.register_blob(CONSUMES);
    for &e in changed {
        let Some(&s) = registry.get::<UiSlider>(e) else {
            continue;
        };
        let want: &[u8] = match (s.editable, s.vertical) {
            (false, _) => b"",
            (true, false) => b"ui_left\nui_right\nui_home\nui_end",
            (true, true) => b"ui_up\nui_down\nui_home\nui_end",
        };
        if registry.blob(e, blob).unwrap_or(&[]) != want {
            registry.set_blob(e, blob, want.to_vec());
        }
        if s.dragging {
            dragging.insert(e);
        }
    }
    let mut held: Vec<Entity> = dragging.drain().collect();
    held.sort_unstable();
    for e in held {
        let Some(&s) = registry.get::<UiSlider>(e).filter(|s| s.dragging) else {
            continue;
        };
        dragging.insert(e);
        if !visible(registry, e) {
            put(
                registry,
                e,
                UiSlider {
                    dragging: false,
                    ..s
                },
            );
        }
    }
}

fn ratio(registry: &Registry, e: Entity) -> f64 {
    model(registry, e).map_or(0.0, |r| r.ratio())
}

fn center_grabber(registry: &Registry, e: Entity) -> bool {
    value(registry, e, DATA_CONSTANT, "center_grabber").int() != 0
}

/// Pointer input on slider `e`: the press, drag and release of the left button, and the
/// wheel. Godot's slider does not accept them, so this never takes the record.
pub(super) fn pointer(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    let Some(&s) = registry.get::<UiSlider>(e) else {
        return false;
    };
    if !s.editable {
        return false;
    }
    let a = s.vertical as usize;
    let pos = input::local_point(registry, e, at).unwrap_or_default()[a];
    let cause = cause_of(r);
    let left = registry.symbol_name(Symbol(r.code)) == Some("Left");
    match r.kind {
        INPUT_MOUSE_BUTTON if left && r.flags & INPUT_PRESSED != 0 => {
            let highlighted =
                state(registry, e, STATE_HOVERED) || state(registry, e, STATE_FOCUSED);
            let name = if highlighted {
                "grabber_highlight"
            } else {
                "grabber"
            };
            let grab = if center_grabber(registry, e) {
                [0.0; 2]
            } else {
                texture_size(registry, icon(registry, e, name))
            };
            let before = ratio(registry, e);
            let ev = events::event(registry, "drag_started", cause, e);
            events::emit(registry, ev, &[]);
            let size = size_of(registry, e);
            let max = (size[a] - grab[a]) as f64;
            let v = (pos as f64 - grab[a] as f64 / 2.0) / max;
            // Vertical sliders grow upward, right-to-left ones leftward.
            let jump = if s.vertical || is_rtl(registry, e) {
                1.0 - v
            } else {
                v
            };
            let target = model(registry, e).map_or(0.0, |m| m.value_at_ratio(jump));
            let _ = set(registry, e, target, None);
            put(
                registry,
                e,
                UiSlider {
                    dragging: true,
                    grab_pos: pos,
                    ratio_before: before,
                    grab_ratio: ratio(registry, e),
                    ..s
                },
            );
            // Godot reports the jump to every sharer even when the value stayed.
            notify(registry, e, "value_changed", cause);
        }
        INPUT_MOUSE_BUTTON if left => {
            put(
                registry,
                e,
                UiSlider {
                    dragging: false,
                    ..s
                },
            );
            let mut ev = events::event(registry, "drag_ended", cause, e);
            ev.i[0] = !approx(s.ratio_before, ratio(registry, e)) as i64;
            events::emit(registry, ev, &[]);
        }
        INPUT_WHEEL if s.scrollable && r.dy != 0.0 => {
            let _ = grab_focus(registry, e);
            if let Ok(m) = model(registry, e) {
                let step = if r.dy > 0.0 { m.step } else { -m.step };
                let _ = set(registry, e, m.value + step, Some(cause));
            }
        }
        INPUT_POINTER_MOVED if s.dragging => {
            // Godot measures the drag in whole pixels with the highlighted grabber.
            let size = size_of(registry, e).map(|v| v as i32 as f64);
            let grab = if center_grabber(registry, e) {
                [0.0; 2]
            } else {
                texture_size(registry, icon(registry, e, "grabber_highlight")).map(f64::from)
            };
            let mut motion = (pos - s.grab_pos) as f64;
            if s.vertical || is_rtl(registry, e) {
                motion = -motion;
            }
            let area = size[a] - grab[a];
            if area > 0.0
                && let Ok(m) = model(registry, e)
            {
                let v = m.value_at_ratio(s.grab_ratio + motion / area);
                let _ = set(registry, e, v, Some(cause));
            }
        }
        _ => {}
    }
    false
}

/// A key or gamepad record delivered to slider `e` while it has the focus.
pub(super) fn key(
    registry: &mut Registry,
    e: Entity,
    r: &InputEvent,
    matches: &mut dyn FnMut(&mut Registry, &str) -> bool,
) {
    let Some(&s) = registry.get::<UiSlider>(e) else {
        return;
    };
    if !s.editable {
        return;
    }
    let mut held = s.held;
    let hit = actions(registry, r, &KEYS, &mut held, matches);
    put(registry, e, UiSlider { held, ..s });
    let Some(i) = (0..KEYS.len()).find(|i| hit & 1 << i != 0) else {
        return;
    };
    let Ok(m) = model(registry, e) else { return };
    let step = if s.custom_step >= 0.0 {
        s.custom_step
    } else {
        m.step
    };
    let back = if is_rtl(registry, e) { step } else { -step };
    let v = match (i, s.vertical) {
        (0, false) => m.value + back,
        (1, false) => m.value - back,
        (2, true) => m.value + step,
        (3, true) => m.value - step,
        (4, _) => m.min,
        (5, _) => m.max,
        // An arrow across the slider's axis is not its own (Godot returns).
        _ => return,
    };
    let cause = if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_KEY
    };
    let _ = set(registry, e, v, Some(cause));
}

/// Godot's slider drawing: the track, the filled part up to the grabber, the ticks and the
/// grabber, in its integer arithmetic.
pub(super) fn draw(registry: &Registry, e: Entity, l: &mut DrawList) {
    let Some(&s) = registry.get::<UiSlider>(e) else {
        return;
    };
    let size = size_of(registry, e).map(|v| v as i32);
    let r = ratio(registry, e);
    let ratio = if r.is_nan() { 0.0 } else { r };
    let highlighted =
        s.editable && (state(registry, e, STATE_HOVERED) || state(registry, e, STATE_FOCUSED));
    let grabber = icon(
        registry,
        e,
        match (s.editable, highlighted) {
            (false, _) => "grabber_disabled",
            (true, true) => "grabber_highlight",
            (true, false) => "grabber",
        },
    );
    let area_box = style_box(
        registry,
        e,
        if highlighted {
            "grabber_area_highlight"
        } else {
            "grabber_area"
        },
    );
    let track = style_box(registry, e, "slider");
    let track_min = track.map_or([0.0; 2], |t| t.1.min_size()).map(|v| v as i32);
    let [gw, gh] = texture_size(registry, grabber).map(|v| v as i32);
    let tick = icon(registry, e, "tick");
    let [tw, th] = texture_size(registry, tick).map(|v| v as i32);
    let center = center_grabber(registry, e);
    let constant = |name| value(registry, e, DATA_CONSTANT, name).int();
    let (tick_offset, grabber_offset) = (constant("tick_offset"), constant("grabber_offset"));
    let rect = |x: i32, y: i32, w: i32, h: i32| [x, y, w, h].map(|v| v as f32);
    let tick_at = |l: &mut DrawList, r: [f32; 4]| {
        if let Some(t) = tick {
            l.texture_rect(t, r, false, [1.0; 4], false);
        }
    };
    let ticks = s.tick_count;
    let shown = |i: i32| s.ticks_on_borders || (i != 0 && i + 1 != ticks);
    let (bottom_right, top_left) = (
        matches!(
            s.ticks_position,
            TICK_POSITION_BOTTOM_RIGHT | TICK_POSITION_BOTH
        ),
        matches!(
            s.ticks_position,
            TICK_POSITION_TOP_LEFT | TICK_POSITION_BOTH
        ),
    );
    if s.vertical {
        let ww = track_min[0];
        let area = size[1] as f64 - if center { 0.0 } else { gh as f64 };
        let shift = if center { gh / 2 } else { 0 };
        if let Some((b, _)) = track {
            l.style_box(b, rect(size[0] / 2 - ww / 2, 0, ww, size[1]));
        }
        if let Some((b, _)) = area_box {
            let y = (size[1] as f64 - area * ratio - (gh / 2) as f64 + shift as f64).round();
            let h = (area * ratio + (gh / 2) as f64 - shift as f64).round();
            l.style_box(b, rect((size[0] - ww) / 2, y as i32, ww, h as i32));
        }
        if ticks > 1 {
            let offset = gh / 2 - th / 2;
            for i in (0..ticks).filter(|&i| shown(i)) {
                let ofs = (i as f64 * area / (ticks - 1) as f64) as i32 + offset - shift;
                if bottom_right {
                    let x = ww + (size[0] - ww) / 2 + tick_offset;
                    tick_at(l, rect(x, ofs, tw, th));
                }
                if top_left {
                    let x = (size[0] - ww) / 2 - tw - tick_offset;
                    tick_at(l, rect(x, ofs, -tw, th));
                }
                if s.ticks_position == TICK_POSITION_CENTER {
                    tick_at(l, rect((size[0] - tw) / 2 + tick_offset, ofs, tw, th));
                }
            }
        }
        if let Some(g) = grabber {
            let x = size[0] / 2 - gw / 2 + grabber_offset;
            let y = (size[1] as f64 - ratio * area - gh as f64 + shift as f64) as i32;
            l.texture(g, [x as f32, y as f32], [1.0; 4]);
        }
    } else {
        let wh = track_min[1];
        let area = size[0] as f64 - if center { 0.0 } else { gw as f64 };
        let shift = if center { -gw / 2 } else { 0 };
        let rtl = is_rtl(registry, e);
        let along = if rtl { 1.0 - ratio } else { ratio };
        if let Some((b, _)) = track {
            l.style_box(b, rect(0, (size[1] - wh) / 2, size[0], wh));
        }
        if let Some((b, _)) = area_box {
            let p = (area * along + (gw / 2) as f64 + shift as f64) as i32;
            let y = (size[1] - wh) / 2;
            let r = if rtl {
                rect(p, y, size[0] - p, wh)
            } else {
                rect(0, y, p, wh)
            };
            l.style_box(b, r);
        }
        if ticks > 1 {
            let offset = gw / 2 - tw / 2;
            for i in (0..ticks).filter(|&i| shown(i)) {
                let ofs = (i as f64 * area / (ticks - 1) as f64) as i32 + offset + shift;
                if bottom_right {
                    let y = wh + (size[1] - wh) / 2 + tick_offset;
                    tick_at(l, rect(ofs, y, tw, th));
                }
                if top_left {
                    let y = (size[1] - wh) / 2 - th - tick_offset;
                    tick_at(l, rect(ofs, y, tw, -th));
                }
                if s.ticks_position == TICK_POSITION_CENTER {
                    tick_at(l, rect(ofs, (size[1] - th) / 2 + tick_offset, tw, th));
                }
            }
        }
        if let Some(g) = grabber {
            let x = (along * area + shift as f64) as i32;
            let y = size[1] / 2 - gh / 2 + grabber_offset;
            l.texture(g, [x as f32, y as f32], [1.0; 4]);
        }
    }
}
