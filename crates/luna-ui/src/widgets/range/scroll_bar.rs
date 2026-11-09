//! Scroll bars (`hscroll_bar`, `vscroll_bar`; Godot's ScrollBar): a grabber as long as the
//! page over a track between two step buttons; dragged, paged, stepped and wheeled.

use luna_ecs::{Entity, Symbol, World, component};
use luna_platform_module::{
    INPUT_MOUSE_BUTTON, INPUT_PAN, INPUT_POINTER_MOVED, INPUT_PRESSED, INPUT_WHEEL, InputEvent,
};

use super::*;
use crate::draw::DrawList;
use crate::input::FOCUS_ACCESSIBILITY;
use crate::style::DATA_CONSTANT;

/// `UiScrollBar::highlight` values: the part under the pointer.
const HIGHLIGHT_NONE: u8 = 0;
const HIGHLIGHT_DECR: u8 = 1;
const HIGHLIGHT_INCR: u8 = 2;
const HIGHLIGHT_RANGE: u8 = 3;

/// The key actions of a scroll bar, in the order Godot tests them.
const KEYS: [&str; 6] = [
    "ui_left", "ui_right", "ui_up", "ui_down", "ui_home", "ui_end",
];

/// Smooth scrolling speed, units per second.
const SMOOTH_SPEED: f64 = 500.0;

component! {
    /// A scroll bar over the node's `UiRange` (Godot's ScrollBar; the minimum is at the left,
    /// or the top when `vertical`); the grabber is as long as the page. A left press on the
    /// `decrement` / `increment` buttons steps by `custom_step` (the range's step while below
    /// 0), before or after the grabber pages (smoothly at 500 units a second with
    /// `smooth_scroll`), on the grabber drags it; the wheel scrolls an eighth of the page (a
    /// sixteenth of the range without one) per line; the focused bar steps with its arrows and
    /// jumps with `ui_home` / `ui_end` without consuming them. Each change from these emits
    /// `scrolling` after `value_changed`. `luna.ui` writes `target`, `drag_ratio`, `drag_from`,
    /// `dragging`, `scrolling`, `incr_active`, `decr_active`, `highlight` and `held`.
    pub struct UiScrollBar {
        pub custom_step: f64,
        pub target: f64,
        pub drag_ratio: f64,
        pub drag_from: f32,
        pub vertical: bool,
        pub smooth_scroll: bool,
        pub dragging: bool,
        pub scrolling: bool,
        pub incr_active: bool,
        pub decr_active: bool,
        pub highlight: u8,
        pub held: u8,
    }
}

impl Default for UiScrollBar {
    fn default() -> Self {
        UiScrollBar {
            custom_step: -1.0,
            target: 0.0,
            drag_ratio: 0.0,
            drag_from: 0.0,
            vertical: false,
            smooth_scroll: false,
            dragging: false,
            scrolling: false,
            incr_active: false,
            decr_active: false,
            highlight: HIGHLIGHT_NONE,
            held: 0,
        }
    }
}

pub(super) fn register(world: &mut World) {
    world.register::<UiScrollBar>();
}

pub(super) fn define_kinds(world: &mut World) {
    for (name, class, vertical) in [
        ("hscroll_bar", "HScrollBar", false),
        ("vscroll_bar", "VScrollBar", true),
    ] {
        if let Some(e) = kinds::define(world, name, class) {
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
                mode: FOCUS_ACCESSIBILITY,
                ..UiFocus::default()
            };
            let range = UiRange {
                step: 0.0,
                ..UiRange::default()
            };
            let s = UiScrollBar {
                vertical,
                ..UiScrollBar::default()
            };
            world.insert(e, (range, s, place, focus));
        }
    }
}

pub(super) fn theme_items(world: &World, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    world
        .get::<UiScrollBar>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_STYLEBOX, "scroll"),
                (DATA_STYLEBOX, "scroll_focus"),
                (DATA_STYLEBOX, "grabber"),
                (DATA_STYLEBOX, "grabber_highlight"),
                (DATA_STYLEBOX, "grabber_pressed"),
                (DATA_ICON, "increment"),
                (DATA_ICON, "increment_highlight"),
                (DATA_ICON, "increment_pressed"),
                (DATA_ICON, "decrement"),
                (DATA_ICON, "decrement_highlight"),
                (DATA_ICON, "decrement_pressed"),
                (DATA_CONSTANT, "padding_left"),
                (DATA_CONSTANT, "padding_right"),
                (DATA_CONSTANT, "padding_top"),
                (DATA_CONSTANT, "padding_bottom"),
            ]
        })
}

fn padding(world: &World, e: Entity, name: &str) -> f32 {
    value(world, e, DATA_CONSTANT, name).int().max(0) as f32
}

/// The bar's lengths along its axis, as Godot computes them.
struct Bar {
    axis: usize,
    decr: f64,
    incr: f64,
    /// The track's start margin.
    margin: f64,
    grab_min: f64,
    /// Where the grabber can move (Godot's `get_area_size`).
    area: f64,
}

impl Bar {
    fn of(world: &World, e: Entity, vertical: bool) -> Bar {
        let axis = vertical as usize;
        let len = |name| texture_size(world, icon(world, e, name))[axis] as f64;
        let (decr, incr) = (len("decrement"), len("increment"));
        let scroll = style_box(world, e, "scroll");
        let margin = scroll.map_or(0.0, |b| b.1.margin(axis)) as f64;
        let track = scroll.map_or(0.0, |b| b.1.min_size()[axis]) as f64;
        let grab_min = box_min(world, e, "grabber")[axis] as f64;
        let area = size_of(world, e)[axis] as f64 - track - incr - decr - grab_min;
        Bar {
            axis,
            decr,
            incr,
            margin,
            grab_min,
            area,
        }
    }

    /// The grabber's length: the page's share of the area, plus the grabber's minimum; 0 for
    /// an empty range.
    fn grabber(&self, r: &UiRange) -> f64 {
        // Godot computes the share in single precision.
        let range = (r.max - r.min) as f32;
        if range <= 0.0 {
            return 0.0;
        }
        let page = r.page.max(0.0) as f32;
        (page / range) as f64 * self.area + self.grab_min
    }

    fn offset(&self, r: &UiRange) -> f64 {
        self.area * r.ratio()
    }
}

/// Godot's scroll bar minimum: the buttons, the track and the grabber's minimum along the
/// axis; the widest of button and track (plus padding) across it.
pub(super) fn minimum(world: &World, e: Entity, _: f32) -> [f32; 2] {
    let s = world.get::<UiScrollBar>(e).unwrap();
    let (a, c) = (s.vertical as usize, !s.vertical as usize);
    let incr = texture_size(world, icon(world, e, "increment"));
    let decr = texture_size(world, icon(world, e, "decrement"));
    let bg = box_min(world, e, "scroll");
    let grab = box_min(world, e, "grabber");
    let pads = if s.vertical {
        padding(world, e, "padding_left") + padding(world, e, "padding_right")
    } else {
        padding(world, e, "padding_top") + padding(world, e, "padding_bottom")
    };
    let mut m = [0.0; 2];
    m[c] = incr[c].max(bg[c]) + pads;
    m[a] = incr[a] + decr[a] + bg[a] + grab[a];
    m
}

fn delta(world: &World) -> f64 {
    let core = world.find_singleton(luna_ecs::CORE);
    core.and_then(|c| world.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.delta)
}

/// Clears the pressed state of hidden scroll bars and moves smooth scrolls toward their
/// target.
pub(super) fn sync(world: &mut World) {
    let dt = delta(world);
    for (e, s) in all::<UiScrollBar>(world) {
        if !visible(world, e) {
            put(
                world,
                e,
                UiScrollBar {
                    dragging: false,
                    incr_active: false,
                    decr_active: false,
                    ..s
                },
            );
        }
        if !s.scrolling {
            continue;
        }
        let Ok(r) = model(world, e) else { continue };
        let cause = events::CAUSE_API;
        if r.value == s.target {
            stop_scrolling(world, e);
            continue;
        }
        let to = s.target - r.value;
        let dist = to.abs();
        let vel = to / dist * SMOOTH_SPEED * dt;
        if vel.abs() >= dist {
            scroll_to(world, e, s.target, cause);
            stop_scrolling(world, e);
        } else {
            scroll_to(world, e, r.value + vel, cause);
        }
    }
}

fn stop_scrolling(world: &mut World, e: Entity) {
    let s = *world.get::<UiScrollBar>(e).unwrap();
    put(
        world,
        e,
        UiScrollBar {
            scrolling: false,
            ..s
        },
    );
}

/// Godot's `scroll_to`: sets the value and emits `scrolling` when it moved.
pub(crate) fn scroll_to(world: &mut World, e: Entity, v: f64, cause: u32) {
    let Ok(before) = model(world, e).map(|r| r.value) else {
        return;
    };
    let _ = set(world, e, v, Some(cause));
    let after = model(world, e).map_or(before, |r| r.value);
    if !approx(before, after) {
        let ev = events::event(world, "scrolling", cause, e);
        events::emit(world, ev, &[]);
    }
}

/// Godot's `scroll`: `scroll_to` the value plus `amount`.
pub(crate) fn scroll(world: &mut World, e: Entity, amount: f64, cause: u32) {
    if let Ok(r) = model(world, e) {
        scroll_to(world, e, r.value + amount, cause);
    }
}

/// The step of a button or arrow.
fn step(s: &UiScrollBar, r: &UiRange) -> f64 {
    if s.custom_step >= 0.0 {
        s.custom_step
    } else {
        r.step
    }
}

/// Pages by `dir` (-1 back, 1 on): at once, or toward a target with `smooth_scroll`.
fn page(world: &mut World, e: Entity, s: UiScrollBar, r: &UiRange, dir: f64, cause: u32) {
    let target = if s.scrolling {
        clamp(s.target + dir * r.page, r.min, r.max - r.page)
    } else {
        let change = if r.page != 0.0 {
            r.page
        } else {
            (r.max - r.min) / 16.0
        };
        clamp(r.value + dir * change, r.min, r.max - r.page)
    };
    if s.smooth_scroll {
        put(
            world,
            e,
            UiScrollBar {
                scrolling: true,
                target,
                ..s
            },
        );
    } else {
        put(world, e, UiScrollBar { target, ..s });
        scroll_to(world, e, target, cause);
    }
}

/// Pointer input on scroll bar `e`; Godot's scroll bar accepts every button, motion and pan.
pub(super) fn pointer(world: &mut World, e: Entity, rec: &InputEvent, at: [f32; 2]) -> bool {
    let Some(&s) = world.get::<UiScrollBar>(e) else {
        return false;
    };
    let Ok(r) = model(world, e) else { return false };
    let bar = Bar::of(world, e, s.vertical);
    let ofs = input::local_point(world, e, at).unwrap_or_default()[bar.axis] as f64;
    let cause = cause_of(rec);
    match rec.kind {
        INPUT_PAN => {
            let d = [rec.dx as f64, rec.dy as f64];
            let d = if !s.vertical && d[0] != 0.0 {
                d[0]
            } else {
                d[1]
            };
            if d != 0.0 {
                scroll(world, e, d.signum() * d.abs().max(r.step), cause);
            }
            true
        }
        INPUT_WHEEL => {
            if rec.dy != 0.0 {
                let change = if r.page != 0.0 {
                    r.page / 8.0
                } else {
                    (r.max - r.min) / 16.0
                } * rec.dy.abs() as f64;
                // A wheel turned up scrolls back.
                scroll(
                    world,
                    e,
                    -rec.dy.signum() as f64 * change.max(r.step),
                    cause,
                );
            }
            true
        }
        INPUT_MOUSE_BUTTON => {
            if world.symbol_name(Symbol(rec.code)) != Some("Left") {
                return true;
            }
            if rec.flags & INPUT_PRESSED == 0 {
                put(
                    world,
                    e,
                    UiScrollBar {
                        incr_active: false,
                        decr_active: false,
                        dragging: false,
                        ..s
                    },
                );
                return true;
            }
            let total = size_of(world, e)[bar.axis] as f64;
            let (grab_ofs, grab_len) = (bar.offset(&r), bar.grabber(&r));
            if ofs < bar.decr {
                put(
                    world,
                    e,
                    UiScrollBar {
                        decr_active: true,
                        ..s
                    },
                );
                scroll(world, e, -step(&s, &r), cause);
            } else if ofs > total - bar.incr {
                put(
                    world,
                    e,
                    UiScrollBar {
                        incr_active: true,
                        ..s
                    },
                );
                scroll(world, e, step(&s, &r), cause);
            } else {
                let ofs = ofs - bar.decr - bar.margin;
                if ofs < grab_ofs {
                    page(world, e, s, &r, -1.0, cause);
                } else if ofs - grab_ofs < grab_len {
                    put(
                        world,
                        e,
                        UiScrollBar {
                            dragging: true,
                            drag_from: ofs as f32,
                            drag_ratio: r.ratio(),
                            ..s
                        },
                    );
                } else {
                    page(world, e, s, &r, 1.0, cause);
                }
            }
            true
        }
        INPUT_POINTER_MOVED => {
            if s.dragging {
                let ofs = ofs - bar.decr - bar.margin;
                let diff = (ofs - s.drag_from as f64) / bar.area;
                scroll_to(world, e, r.value_at_ratio(s.drag_ratio + diff), cause);
            } else {
                let total = size_of(world, e)[bar.axis] as f64;
                let highlight = if ofs < bar.decr {
                    HIGHLIGHT_DECR
                } else if ofs > total - bar.incr {
                    HIGHLIGHT_INCR
                } else {
                    HIGHLIGHT_RANGE
                };
                put(world, e, UiScrollBar { highlight, ..s });
            }
            true
        }
        _ => false,
    }
}

/// A key or gamepad record delivered to scroll bar `e` while it has the focus: the arrows of
/// its axis step it and `ui_home` / `ui_end` jump; the record goes on (Godot does not accept
/// it).
pub(super) fn key(
    world: &mut World,
    e: Entity,
    rec: &InputEvent,
    matches: &mut dyn FnMut(&mut World, &str) -> bool,
) {
    let Some(&s) = world.get::<UiScrollBar>(e) else {
        return;
    };
    let mut held = s.held;
    let hit = actions(world, rec, &KEYS, &mut held, matches);
    put(world, e, UiScrollBar { held, ..s });
    let Some(i) = (0..KEYS.len()).find(|i| hit & 1 << i != 0) else {
        return;
    };
    let Ok(r) = model(world, e) else { return };
    let cause = if rec.cause == luna_platform_module::INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_KEY
    };
    let st = step(&s, &r);
    match (i, s.vertical) {
        (0, false) | (2, true) => scroll(world, e, -st, cause),
        (1, false) | (3, true) => scroll(world, e, st, cause),
        (4, _) => scroll_to(world, e, r.min, cause),
        (5, _) => scroll_to(world, e, r.max, cause),
        _ => {}
    }
}

/// Godot's scroll bar drawing: the decrement button, the track (its focus look while focused),
/// the increment button, then the grabber.
pub(super) fn draw(world: &World, e: Entity, l: &mut DrawList) {
    let Some(&s) = world.get::<UiScrollBar>(e) else {
        return;
    };
    let Ok(r) = model(world, e) else { return };
    let bar = Bar::of(world, e, s.vertical);
    let a = bar.axis;
    // The highlight ends when the pointer leaves (Godot's mouse exit).
    let hl = if state(world, e, STATE_HOVERED) {
        s.highlight
    } else {
        HIGHLIGHT_NONE
    };
    let button = |name: &str, active: bool, lit: bool| {
        let suffix = if active {
            "_pressed"
        } else if lit {
            "_highlight"
        } else {
            ""
        };
        icon(world, e, &format!("{name}{suffix}"))
    };
    let decr = button("decrement", s.decr_active, hl == HIGHLIGHT_DECR);
    let incr = button("increment", s.incr_active, hl == HIGHLIGHT_INCR);
    let grabber = style_box(
        world,
        e,
        if s.dragging {
            "grabber_pressed"
        } else if hl == HIGHLIGHT_RANGE {
            "grabber_highlight"
        } else {
            "grabber"
        },
    );
    let size = size_of(world, e);
    let (ds, is) = (texture_size(world, decr), texture_size(world, incr));
    if let Some(t) = decr {
        l.texture(t, [0.0; 2], [1.0; 4]);
    }
    let mut ofs = [0.0f32; 2];
    ofs[a] = ds[a];
    let mut area = size;
    area[a] -= is[a] + ds[a];
    let track = if state(world, e, STATE_FOCUSED) {
        "scroll_focus"
    } else {
        "scroll"
    };
    if let Some((b, _)) = style_box(world, e, track) {
        l.style_box(b, [ofs[0], ofs[1], area[0], area[1]]);
    }
    ofs[a] += area[a];
    if let Some(t) = incr {
        l.texture(t, ofs, [1.0; 4]);
    }
    let along = (bar.offset(&r) + bar.decr + bar.margin) as f32;
    let len = bar.grabber(&r) as f32;
    let rect = if s.vertical {
        let (pl, pr) = (
            padding(world, e, "padding_left"),
            padding(world, e, "padding_right"),
        );
        [pl, along, size[0] - pl - pr, len]
    } else {
        let (pt, pb) = (
            padding(world, e, "padding_top"),
            padding(world, e, "padding_bottom"),
        );
        [along, pt, len, size[1] - pt - pb]
    };
    if let Some((b, _)) = grabber {
        l.style_box(b, rect);
    }
}
