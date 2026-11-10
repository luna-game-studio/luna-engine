//! The popup family, size limits and `wrap_controls`, and the end-of-frame hides: windows are
//! placed after layout, when their content's minimum size is known.

use luna_ecs::{Entity, Registry};

use super::stacking::*;
use super::window::*;
use crate::events::{CAUSE_API, emit, event};
use crate::*;

/// `UiWindowState::pending` values: the popup call whose rect is resolved after layout.
const PLACE_NONE: u8 = 0;
const PLACE_RECT: u8 = 1;
const PLACE_CENTERED: u8 = 2;
const PLACE_CENTERED_RATIO: u8 = 3;
const PLACE_CENTERED_CLAMPED: u8 = 4;
const PLACE_TOOLTIP: u8 = 5;

/// Shows window `w` at `rect` (x, y, width, height in the screen's logical units; an empty rect
/// keeps its rect), as Godot's `popup`: `about_to_popup` now, then the window is shown, and
/// after this frame's layout its size grows to its minimum (`wrap_controls`), shrinks to the
/// screen and, for a popup, moves inside the screen.
pub fn popup(registry: &mut Registry, w: Entity, rect: [f32; 4]) -> Result<(), String> {
    open(registry, w, PLACE_RECT, rect)
}

/// Shows window `w` centred in the screen with at least `size` (zero: its own size), as
/// Godot's `popup_centered`.
pub fn popup_centered(registry: &mut Registry, w: Entity, size: [f32; 2]) -> Result<(), String> {
    open(registry, w, PLACE_CENTERED, [size[0], size[1], 0.0, 0.0])
}

/// Shows window `w` centred in the screen at `ratio` (0 < ratio <= 1) of its size, as Godot's
/// `popup_centered_ratio`.
pub fn popup_centered_ratio(registry: &mut Registry, w: Entity, ratio: f32) -> Result<(), String> {
    if !(ratio > 0.0 && ratio <= 1.0) {
        return Err(format!("ratio {ratio} is not in (0, 1]"));
    }
    open(registry, w, PLACE_CENTERED_RATIO, [0.0, 0.0, ratio, 0.0])
}

/// Shows window `w` centred in the screen at `size` (zero: its own size) but at most `fallback`
/// of the screen, as Godot's `popup_centered_clamped`.
pub fn popup_centered_clamped(
    registry: &mut Registry,
    w: Entity,
    size: [f32; 2],
    fallback: f32,
) -> Result<(), String> {
    open(
        registry,
        w,
        PLACE_CENTERED_CLAMPED,
        [size[0], size[1], fallback, 0.0],
    )
}

/// Shows tooltip window `w` at the pointer `at` plus `UiSettings::tooltip_offset`, flipped to the
/// other side of the pointer where it would leave the screen.
pub(crate) fn popup_tooltip(
    registry: &mut Registry,
    w: Entity,
    at: [f32; 2],
) -> Result<(), String> {
    open(registry, w, PLACE_TOOLTIP, [at[0], at[1], 0.0, 0.0])
}

fn open(registry: &mut Registry, w: Entity, place: u8, request: [f32; 4]) -> Result<(), String> {
    if !registry.contains(w) || !is_window(registry, w) {
        return Err(format!("entity {} is not a window root", w.to_bits()));
    }
    let ev = event(registry, "about_to_popup", CAUSE_API, w);
    emit(registry, ev, &[]);
    let s = UiWindowState {
        pending: place,
        request,
        ..window_state(registry, w)
    };
    set_window_state(registry, w, s);
    show_window(registry, w)
}

/// Sets the popup safe rect of shown window `w` (Godot's `subwindow_set_popup_safe_rect`); it
/// reads empty again once the window hides.
pub fn set_popup_safe_rect(
    registry: &mut Registry,
    w: Entity,
    rect: [f32; 4],
) -> Result<(), String> {
    if !registry.contains(w) || !is_window(registry, w) || !is_shown(registry, w) {
        return Err(format!("entity {} is not a shown window", w.to_bits()));
    }
    let s = UiWindowState {
        safe_rect: rect,
        ..window_state(registry, w)
    };
    set_window_state(registry, w, s);
    Ok(())
}

/// The popup safe rect of window `w`; empty unless it is shown.
pub fn popup_safe_rect(registry: &Registry, w: Entity) -> [f32; 4] {
    if registry.contains(w) && is_shown(registry, w) {
        window_state(registry, w).safe_rect
    } else {
        [0.0; 4]
    }
}

/// The minimum size of window `w`: `min_size`, or with `wrap_controls` at least its content's
/// minimum times its content scale factor (Godot's `get_clamped_minimum_size`). The content's
/// minimum is the root's own (its arranger's) and each child's position plus minimum.
pub fn window_min_size(registry: &Registry, w: Entity) -> [f32; 2] {
    let win = registry.get::<UiWindow>(w).copied().unwrap_or_default();
    if !win.wrap_controls {
        return win.min_size;
    }
    let mut content = registry.get::<UiMeasure>(w).map_or([0.0; 2], |m| m.min);
    for c in tree::children(registry, w) {
        if registry
            .get::<UiNode>(c)
            .is_some_and(|n| n.flags & (NODE_TOP_LEVEL | NODE_PART) != 0)
        {
            continue;
        }
        let at = registry.get::<UiRect>(c).map_or([0.0; 2], |r| r.position);
        let min = registry.get::<UiMeasure>(c).map_or([0.0; 2], |m| m.min);
        content = std::array::from_fn(|i| content[i].max(at[i] + min[i]));
    }
    let factor = registry
        .get::<UiContentScale>(w)
        .map_or(1.0, |c| if c.factor > 0.0 { c.factor } else { 1.0 });
    std::array::from_fn(|i| win.min_size[i].max(content[i] * factor))
}

/// The maximum size in use: `max_size` when set on an axis and not below `min_size`.
fn max_used(win: &UiWindow) -> Option<[f32; 2]> {
    let m = win.max_size;
    let valid = (m[0] > 0.0 || m[1] > 0.0) && m[0] >= win.min_size[0] && m[1] >= win.min_size[1];
    valid.then_some(m)
}

/// `size` within the window's limits (Godot's `_clamp_window_size`).
fn clamp_size(registry: &Registry, w: Entity, size: [f32; 2]) -> [f32; 2] {
    let win = registry.get::<UiWindow>(w).copied().unwrap_or_default();
    let min = window_min_size(registry, w);
    let mut s: [f32; 2] = std::array::from_fn(|i| size[i].max(min[i]));
    if let Some(m) = max_used(&win) {
        s = std::array::from_fn(|i| s[i].min(m[i]));
    }
    s
}

/// `size` as Godot's `_update_window_size` leaves an embedded window: clamped, at least 1.
fn fit_size(registry: &Registry, w: Entity, size: [f32; 2]) -> [f32; 2] {
    clamp_size(registry, w, size).map(|v| v.max(1.0))
}

fn has_area(r: [f32; 4]) -> bool {
    r[2] > 0.0 && r[3] > 0.0
}

fn intersects(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

/// `rect` moved inside `parent` at its right and bottom edges, then at its left edge and below
/// the title bar (Godot's `Window::fit_rect_in_parent`; it never shrinks).
pub(crate) fn fit_rect_in_parent(
    registry: &Registry,
    w: Entity,
    mut r: [f32; 4],
    parent: [f32; 2],
) -> [f32; 4] {
    for i in 0..2 {
        if r[i] + r[i + 2] > parent[i] {
            r[i] = parent[i] - r[i + 2];
        }
    }
    r[0] = r[0].max(0.0);
    let borderless = registry
        .get::<UiWindow>(w)
        .is_none_or(|x| x.flags & WINDOW_BORDERLESS != 0);
    let title = if borderless {
        0.0
    } else {
        super::decor::title_height(registry, w)
    };
    r[1] = r[1].max(title);
    r
}

/// A popup's rect kept inside `parent` and below its maximum (Godot's `_popup_adjust_rect`).
fn adjust_popup(win: &UiWindow, mut r: [f32; 4], parent: [f32; 4]) -> [f32; 4] {
    for i in 0..2 {
        if r[i] + r[i + 2] > parent[i] + parent[i + 2] {
            r[i] = parent[i] + parent[i + 2] - r[i + 2];
        }
        if r[i] < parent[i] {
            r[i] = parent[i];
        }
        r[i + 2] = r[i + 2].min(parent[i + 2]);
    }
    let m = win.max_size;
    if m[0] > 0.0 && m[1] > 0.0 {
        r[2] = r[2].min(m[0]);
        r[3] = r[3].min(m[1]);
    }
    r
}

/// The rect a pending popup call asks for (empty: keep the window's rect).
fn requested(registry: &Registry, w: Entity, s: &UiWindowState, parent: [f32; 2]) -> [f32; 4] {
    let win = registry.get::<UiWindow>(w).copied().unwrap_or_default();
    let req = s.request;
    let centred = |size: [f32; 2]| {
        let size = clamp_size(registry, w, size.map(f32::trunc));
        [
            ((parent[0] - size[0]) / 2.0).trunc(),
            ((parent[1] - size[1]) / 2.0).trunc(),
            size[0],
            size[1],
        ]
    };
    let or_own = |s: [f32; 2]| if s == [0.0; 2] { win.size } else { s };
    match s.pending {
        PLACE_RECT => req,
        PLACE_CENTERED => centred(or_own([req[0], req[1]])),
        PLACE_CENTERED_RATIO => centred(parent.map(|p| p * req[2])),
        PLACE_CENTERED_CLAMPED => {
            let expected = or_own([req[0], req[1]]);
            centred(std::array::from_fn(|i| {
                (parent[i] * req[2]).trunc().min(expected[i])
            }))
        }
        PLACE_TOOLTIP => tooltip_rect(registry, w, [req[0], req[1]], parent),
        _ => [0.0; 4],
    }
}

/// Godot's tooltip placement: at the pointer plus the offset, its content's minimum size; past
/// the right (bottom) edge it goes to the other side of the pointer, or hugs the edge.
fn tooltip_rect(registry: &Registry, w: Entity, at: [f32; 2], parent: [f32; 2]) -> [f32; 4] {
    let settings = registry
        .find_singleton(UI)
        .and_then(|s| registry.get::<UiSettings>(s).copied());
    let offset = settings.map_or([10.0, 10.0], |s| s.tooltip_offset);
    let win = registry.get::<UiWindow>(w).copied().unwrap_or_default();
    let mut min = window_min_size(registry, w).map(f32::ceil);
    if let Some(m) = max_used(&win) {
        min = std::array::from_fn(|i| min[i].min(m[i]));
    }
    let mut r = [at[0] + offset[0], at[1] + offset[1], min[0], min[1]];
    for i in 0..2 {
        if r[i] + r[i + 2] > parent[i] {
            r[i] = at[i] - r[i + 2] - offset[i];
            if r[i] < 0.0 {
                r[i] = parent[i] - r[i + 2];
            }
        } else if r[i] < 0.0 {
            r[i] = 0.0;
        }
    }
    r
}

/// Resolves a pending popup call for shown window `w` (Godot's `_popup_base` after the size).
fn place_popup(registry: &mut Registry, w: Entity, s: &UiWindowState, parent: [f32; 2]) {
    let rect = requested(registry, w, s, parent);
    let mut win = *registry.get::<UiWindow>(w).unwrap();
    if has_area(rect) {
        win.size = fit_size(registry, w, [rect[2], rect[3]]);
    }
    win.size = fit_size(registry, w, win.size);
    if has_area(rect) {
        win.position = [rect[0], rect[1]];
        win.size = fit_size(
            registry,
            w,
            std::array::from_fn(|i| rect[i + 2].min(parent[i])),
        );
    }
    let screen = [0.0, 0.0, parent[0], parent[1]];
    if registry.get::<UiPopup>(w).is_some() {
        let r = [win.position[0], win.position[1], win.size[0], win.size[1]];
        let a = adjust_popup(&win, r, screen);
        if has_area(a) {
            win.position = [a[0], a[1]];
            win.size = fit_size(registry, w, [a[2], a[3]]);
        }
    }
    let r = [win.position[0], win.position[1], win.size[0], win.size[1]];
    if has_area(screen) && !intersects(screen, r) {
        log::error!(
            "window {} popped up outside the screen at {:?}",
            w.to_bits(),
            win.position
        );
        win.position = std::array::from_fn(|i| ((parent[i] - win.size[i]) / 2.0).trunc());
    }
    if win.clamp_to_embedder {
        let r = [win.position[0], win.position[1], win.size[0], win.size[1]];
        let f = fit_rect_in_parent(registry, w, r, parent);
        win.position = [f[0], f[1]];
    }
    *registry.get_mut::<UiWindow>(w).unwrap() = win;
}

/// Hides the popups closing this frame, resolves pending popup calls and keeps every shown
/// window within its limits; mirrors each window's size and the screen's scale into its root.
/// Returns whether a window's rect or visibility changed.
pub(crate) fn place(registry: &mut Registry) -> bool {
    let mut changed = false;
    for w in windows(registry) {
        if window_state(registry, w).closing {
            hide_window(registry, w).expect("a window root");
            changed = true;
        }
    }
    let Some(screen) = embedder(registry) else {
        return changed;
    };
    let parent = root_frame(registry, screen).0;
    let scale = registry.get::<UiRoot>(screen).map_or(1.0, |r| r.scale);
    for w in stack(registry) {
        let before = *registry.get::<UiWindow>(w).unwrap();
        let mut s = window_state(registry, w);
        if s.pending != PLACE_NONE {
            place_popup(registry, w, &s, parent);
            s.pending = PLACE_NONE;
            set_window_state(registry, w, s);
        } else {
            let size = fit_size(registry, w, before.size);
            if size != before.size {
                registry.get_mut::<UiWindow>(w).unwrap().size = size;
            }
        }
        let win = *registry.get::<UiWindow>(w).unwrap();
        changed |= win.size != before.size || win.position != before.position;
        let root = *registry.get::<UiRoot>(w).unwrap();
        if root.size != win.size || root.scale != scale {
            *registry.get_mut::<UiRoot>(w).unwrap() = UiRoot {
                size: win.size,
                scale,
                ..root
            };
        }
    }
    changed
}
