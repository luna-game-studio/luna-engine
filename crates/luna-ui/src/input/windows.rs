//! Routing with windows (Godot's `_sub_windows_forward_input` and the exclusive-child block):
//! a left press focuses the window under it (or the screen); presses on a title bar, close
//! button or resize margin move, close or resize the window; input for a window or the screen
//! with a shown exclusive child goes nowhere; a popup with the focus closes on `ui_cancel`.
//! Native windows are left to the OS: the manager only gives one the window focus on a press
//! and blocks it while it has an exclusive child.

use luna_ecs::{Entity, Registry};
use luna_platform_module::{
    INPUT_CLOSE_REQUESTED, INPUT_FOCUS_LOST, INPUT_GAMEPAD_AXIS, INPUT_GAMEPAD_BUTTON,
    INPUT_IME_DELETE_SURROUNDING, INPUT_IME_START, INPUT_KEY, INPUT_MAGNIFY, INPUT_MOUSE_BUTTON,
    INPUT_PAN, INPUT_POINTER_MOVED, INPUT_PRESSED, INPUT_REPEAT, INPUT_TEXT, INPUT_TOUCH,
    INPUT_WHEEL, InputEvent,
};

use super::hit::{find_in, has_point, screens};
use super::keys::{action_matches, device_event};
use super::{LEFT, Router, button_bit, cause_of, signal, to_root};
use crate::overlay::*;
use crate::*;

/// Godot's cursor shapes the window manager shows.
const CURSOR_VSIZE: u8 = 9;
const CURSOR_HSIZE: u8 = 10;
const CURSOR_BDIAGSIZE: u8 = 11;
const CURSOR_FDIAGSIZE: u8 = 12;
const CURSOR_MOVE: u8 = 13;

/// Resize edges (Godot's `SubWindowResize`), 0 for none.
const TOP_LEFT: u8 = 1;
const TOP: u8 = 2;
const TOP_RIGHT: u8 = 3;
const LEFT_EDGE: u8 = 4;
const RIGHT: u8 = 5;
const BOTTOM_LEFT: u8 = 6;
const BOTTOM: u8 = 7;
const BOTTOM_RIGHT: u8 = 8;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Move,
    Close,
    Resize(u8),
}

/// A window being moved, closed or resized with the left button held.
#[derive(Clone, Copy)]
struct Drag {
    window: Entity,
    mode: Mode,
    /// Where the press was.
    from: [f32; 2],
    /// The window's rect at the press.
    rect: [f32; 4],
}

/// What the window manager keeps between records (part of routing's module cache).
#[derive(Default)]
pub(crate) struct Wm {
    drag: Option<Drag>,
    /// The window whose content the pointer is over.
    pub over: Option<Entity>,
}

fn has(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[1] >= r[1] && p[0] < r[0] + r[2] && p[1] < r[1] + r[3]
}

fn rect_of(registry: &Registry, w: Entity) -> [f32; 4] {
    let x = registry.get::<UiWindow>(w).copied().unwrap_or_default();
    [x.position[0], x.position[1], x.size[0], x.size[1]]
}

/// The shown embedded windows, bottom first: the main window's pointer reaches no native one.
fn embedded(registry: &mut Registry) -> Vec<Entity> {
    let mut list = stack(registry);
    list.retain(|&w| !is_native(registry, w));
    list
}

/// The focused window when it is embedded.
fn focused_embedded(registry: &Registry) -> Option<Entity> {
    focused_window(registry).filter(|&w| !is_native(registry, w))
}

/// Whether `p` lies in window `w`'s rect.
pub(crate) fn in_rect(registry: &Registry, w: Entity, p: [f32; 2]) -> bool {
    has(rect_of(registry, w), p)
}

/// Whether `p` lies in window `w`'s content.
pub(crate) fn in_content(registry: &Registry, w: Entity, p: [f32; 2]) -> bool {
    in_rect(registry, w, p) && has_point(registry, w, p)
}

fn decorated(registry: &Registry, w: Entity) -> bool {
    registry
        .get::<UiWindow>(w)
        .is_some_and(|x| x.flags & WINDOW_BORDERLESS == 0)
}

/// The resize edge of window `w` at `p` (Godot's `_sub_window_get_resize_margin`).
fn resize_edge(registry: &Registry, w: Entity, p: [f32; 2]) -> u8 {
    let flags = registry.get::<UiWindow>(w).map_or(0, |x| x.flags);
    if flags & (WINDOW_BORDERLESS | WINDOW_RESIZE_DISABLED) != 0 {
        return 0;
    }
    let d = crate::overlay::decor_of(registry, w);
    let mut r = rect_of(registry, w);
    r[1] -= d.title_height;
    r[3] += d.title_height;
    if has(r, p) {
        return 0;
    }
    let dist = |i: usize| {
        if p[i] < r[i] {
            p[i] - r[i]
        } else if p[i] > r[i] + r[i + 2] {
            p[i] - (r[i] + r[i + 2])
        } else {
            0.0
        }
    };
    let (dx, dy) = (dist(0), dist(1));
    if dx.abs() > d.resize_margin || dy.abs() > d.resize_margin {
        return 0;
    }
    match (dx.partial_cmp(&0.0), dy.partial_cmp(&0.0)) {
        (Some(std::cmp::Ordering::Less), Some(std::cmp::Ordering::Less)) => TOP_LEFT,
        (Some(std::cmp::Ordering::Equal), Some(std::cmp::Ordering::Less)) => TOP,
        (Some(std::cmp::Ordering::Greater), Some(std::cmp::Ordering::Less)) => TOP_RIGHT,
        (Some(std::cmp::Ordering::Less), Some(std::cmp::Ordering::Equal)) => LEFT_EDGE,
        (Some(std::cmp::Ordering::Greater), Some(std::cmp::Ordering::Equal)) => RIGHT,
        (Some(std::cmp::Ordering::Less), Some(std::cmp::Ordering::Greater)) => BOTTOM_LEFT,
        (Some(std::cmp::Ordering::Equal), Some(std::cmp::Ordering::Greater)) => BOTTOM,
        (Some(std::cmp::Ordering::Greater), Some(std::cmp::Ordering::Greater)) => BOTTOM_RIGHT,
        _ => 0,
    }
}

fn resize_cursor(edge: u8) -> u8 {
    match edge {
        TOP_LEFT | BOTTOM_RIGHT => CURSOR_FDIAGSIZE,
        TOP | BOTTOM => CURSOR_VSIZE,
        TOP_RIGHT | BOTTOM_LEFT => CURSOR_BDIAGSIZE,
        _ => CURSOR_HSIZE,
    }
}

/// The window whose rect, grown by its title bar and resize margin, holds `p` (the topmost),
/// and whether `p` lies in its content; such a window hides what is below it from the pointer.
pub(crate) fn window_under(registry: &mut Registry, p: [f32; 2]) -> Option<(Entity, bool)> {
    for w in embedded(registry).into_iter().rev() {
        let r = rect_of(registry, w);
        let mut border = r;
        if decorated(registry, w) {
            let d = decor_of(registry, w);
            let (t, m) = (d.title_height, d.resize_margin);
            border = [r[0] - m, r[1] - t - m, r[2] + 2.0 * m, r[3] + t + 2.0 * m];
        }
        if has(border, p) {
            return Some((w, in_content(registry, w, p)));
        }
    }
    None
}

/// The node under `p` that receives pointer input: in the focused window; with none, in a
/// window that takes no focus and lets the pointer through no further, else in the screen.
pub(crate) fn target(registry: &mut Registry, p: [f32; 2]) -> Option<Entity> {
    if let Some(f) = focused_embedded(registry) {
        return find_in(registry, f, p);
    }
    for w in embedded(registry).into_iter().rev() {
        let flags = registry.get::<UiWindow>(w).map_or(0, |x| x.flags);
        if flags & WINDOW_NO_FOCUS != 0
            && flags & WINDOW_MOUSE_PASSTHROUGH == 0
            && has(rect_of(registry, w), p)
        {
            return find_in(registry, w, p);
        }
    }
    screens(registry)
        .into_iter()
        .find_map(|r| find_in(registry, r, p))
}

/// The root receiving pointer input at `p`: the focused window, a window that takes no focus
/// under `p`, else the screen.
fn input_root(registry: &mut Registry, screen: Entity, p: [f32; 2]) -> Entity {
    if let Some(f) = focused_embedded(registry) {
        return f;
    }
    let under = embedded(registry).into_iter().rev().find(|&w| {
        let flags = registry.get::<UiWindow>(w).map_or(0, |x| x.flags);
        flags & WINDOW_NO_FOCUS != 0
            && flags & WINDOW_MOUSE_PASSTHROUGH == 0
            && has(rect_of(registry, w), p)
    });
    under.unwrap_or(screen)
}

fn is_pointer(kind: u32) -> bool {
    matches!(
        kind,
        INPUT_POINTER_MOVED
            | INPUT_MOUSE_BUTTON
            | INPUT_WHEEL
            | INPUT_MAGNIFY
            | INPUT_PAN
            | INPUT_TOUCH
    )
}

fn is_key(kind: u32) -> bool {
    matches!(
        kind,
        INPUT_KEY | INPUT_TEXT | INPUT_IME_START
            ..=INPUT_IME_DELETE_SURROUNDING | INPUT_GAMEPAD_BUTTON | INPUT_GAMEPAD_AXIS
    )
}

impl Router {
    /// The window manager's part of record `r`; `Some(handled)` ends its routing.
    pub(super) fn windows(
        &mut self,
        registry: &mut Registry,
        root: Entity,
        r: &InputEvent,
    ) -> Option<bool> {
        let cause = cause_of(r);
        let pressed = r.flags & INPUT_PRESSED != 0;
        match r.kind {
            INPUT_FOCUS_LOST => {
                // Godot's application focus out closes popups.
                for w in stack(registry) {
                    let popup = registry
                        .get::<UiWindow>(w)
                        .is_some_and(|x| x.flags & WINDOW_POPUP != 0);
                    if popup
                        && registry.get::<UiPopup>(w).is_some()
                        && window_state(registry, w).popped_up
                    {
                        close_popup(registry, w, HIDE_REASON_UNFOCUSED);
                    }
                }
                self.cancel_tooltip(registry);
                return None;
            }
            INPUT_MOUSE_BUTTON if pressed => {
                self.cancel_tooltip(registry);
            }
            INPUT_MAGNIFY | INPUT_PAN => {
                self.cancel_tooltip(registry);
            }
            INPUT_CLOSE_REQUESTED => {
                if let Some(w) = self.native(registry) {
                    request_close(registry, w, cause);
                }
                return Some(true);
            }
            k if is_key(k) => return self.window_keys(registry, root, r),
            _ => {}
        }
        if !is_pointer(r.kind) {
            return None;
        }
        if let Some(w) = self.native(registry) {
            return self.native_pointer(registry, root, w, r);
        }
        let at = match r.kind {
            INPUT_MOUSE_BUTTON | INPUT_WHEEL => self.at(registry, root),
            _ => to_root(registry, root, [r.x, r.y]),
        };
        let left = r.kind == INPUT_MOUSE_BUTTON && button_bit(registry, r.code) == LEFT;
        if let Some(d) = self.wm.drag {
            if r.kind == INPUT_POINTER_MOVED {
                self.pos = [r.x, r.y];
                self.update_hover(registry, root, cause);
                self.drag_window(registry, d, at);
            } else if left && !pressed {
                self.wm.drag = None;
                if d.mode == Mode::Close && registry.contains(d.window) {
                    set_close_pressed(registry, d.window, false);
                    if has(
                        decor_of(registry, d.window).close_in(rect_of(registry, d.window)),
                        at,
                    ) {
                        request_close(registry, d.window, cause);
                    }
                }
            }
            return Some(true);
        }
        if left && pressed && self.mask == 0 {
            self.update_hover(registry, root, cause);
            if self.press_window(registry, at, cause) {
                return Some(true);
            }
        }
        if r.kind == INPUT_POINTER_MOVED
            && let Some(f) = focused_embedded(registry)
        {
            let edge = resize_edge(registry, f, at);
            if edge != 0 {
                self.pos = [r.x, r.y];
                self.update_hover(registry, root, cause);
                self.show_cursor(registry, resize_cursor(edge));
                return Some(true);
            }
        }
        let target = input_root(registry, root, at);
        if blocked(registry, target) {
            if r.kind == INPUT_POINTER_MOVED {
                self.pos = [r.x, r.y];
            }
            self.update_hover(registry, root, cause);
            return Some(true);
        }
        None
    }

    /// A left press: the topmost window whose title bar, resize margin or content holds `at`
    /// takes the window focus, and a press on a title bar or margin starts moving, closing or
    /// resizing it (returns true: the press goes no further). A press on no window gives the
    /// focus back to the screen.
    fn press_window(&mut self, registry: &mut Registry, at: [f32; 2], cause: u32) -> bool {
        for w in embedded(registry).into_iter().rev() {
            let r = rect_of(registry, w);
            let mut mode = None;
            if decorated(registry, w) {
                let d = decor_of(registry, w);
                let title = [r[0], r[1] - d.title_height, r[2], d.title_height];
                if d.title_height > 0.0 && has(title, at) {
                    mode = Some(if has(d.close_in(r), at) {
                        Mode::Close
                    } else {
                        Mode::Move
                    });
                } else {
                    let edge = resize_edge(registry, w, at);
                    mode = (edge != 0).then_some(Mode::Resize(edge));
                }
            }
            if mode.is_none() && !has(r, at) {
                continue;
            }
            if focused_window(registry) != Some(w) {
                grab_window_focus(registry, Some(w), cause);
            }
            let Some(mode) = mode else {
                return false;
            };
            if mode == Mode::Close {
                set_close_pressed(registry, w, true);
            }
            self.wm.drag = Some(Drag {
                window: w,
                mode,
                from: at,
                rect: r,
            });
            return true;
        }
        if focused_window(registry).is_some() {
            grab_window_focus(registry, None, cause);
        }
        false
    }

    /// A pointer record from native window `w`: a left press gives it the window focus; none
    /// reach it while it has a shown exclusive child.
    fn native_pointer(
        &mut self,
        registry: &mut Registry,
        root: Entity,
        w: Entity,
        r: &InputEvent,
    ) -> Option<bool> {
        let cause = cause_of(r);
        let left = r.kind == INPUT_MOUSE_BUTTON && button_bit(registry, r.code) == LEFT;
        if left
            && r.flags & INPUT_PRESSED != 0
            && self.mask == 0
            && focused_window(registry) != Some(w)
        {
            grab_window_focus(registry, Some(w), cause);
        }
        if !blocked(registry, w) {
            return None;
        }
        if r.kind == INPUT_POINTER_MOVED {
            self.pos = [r.x, r.y];
        }
        self.update_hover(registry, root, cause);
        Some(true)
    }

    /// Pointer motion while a window is moved, closed or resized.
    fn drag_window(&mut self, registry: &mut Registry, d: Drag, at: [f32; 2]) {
        let w = d.window;
        if !registry.contains(w) {
            self.wm.drag = None;
            return;
        }
        let diff = [at[0] - d.from[0], at[1] - d.from[1]];
        let mut win = *registry.get::<UiWindow>(w).unwrap();
        match d.mode {
            Mode::Move => {
                let mut r = [
                    d.rect[0] + diff[0],
                    d.rect[1] + diff[1],
                    d.rect[2],
                    d.rect[3],
                ];
                if win.clamp_to_embedder
                    && let Some(screen) = screen_root(registry)
                {
                    let parent = root_frame(registry, screen).0;
                    r = fit_rect_in_parent(registry, w, r, parent);
                }
                win.position = [r[0], r[1]];
                self.show_cursor(registry, CURSOR_MOVE);
            }
            Mode::Close => {
                let inside = has(decor_of(registry, w).close_in(rect_of(registry, w)), at);
                set_close_pressed(registry, w, inside);
            }
            Mode::Resize(edge) => {
                let min = window_min_size(registry, w).map(|v| v.max(1.0));
                let mut r = d.rect;
                let limit = [r[2] - min[0], r[3] - min[1]];
                let (mut dx, mut dy) = (diff[0], diff[1]);
                if matches!(edge, TOP_LEFT | LEFT_EDGE | BOTTOM_LEFT) {
                    dx = dx.min(limit[0]);
                    r[0] += dx;
                    r[2] -= dx;
                }
                if matches!(edge, TOP_RIGHT | RIGHT | BOTTOM_RIGHT) {
                    dx = dx.max(-limit[0]);
                    r[2] += dx;
                }
                if matches!(edge, TOP_LEFT | TOP | TOP_RIGHT) {
                    dy = dy.min(limit[1]);
                    r[1] += dy;
                    r[3] -= dy;
                }
                if matches!(edge, BOTTOM_LEFT | BOTTOM | BOTTOM_RIGHT) {
                    dy = dy.max(-limit[1]);
                    r[3] += dy;
                }
                let m = win.max_size;
                if (m[0] > 0.0 || m[1] > 0.0) && m[0] >= win.min_size[0] && m[1] >= win.min_size[1]
                {
                    r[2] = r[2].min(m[0].max(1.0));
                    r[3] = r[3].min(m[1].max(1.0));
                }
                win.position = [r[0], r[1]];
                win.size = [r[2], r[3]];
            }
        }
        if registry.get::<UiWindow>(w) != Some(&win) {
            *registry.get_mut::<UiWindow>(w).unwrap() = win;
        }
    }

    /// Keys for a window: none reach a window (or the screen) with a shown exclusive child; a
    /// focused popup closes on `ui_cancel`; `ui_cancel` hides a tooltip and is handled then.
    fn window_keys(
        &mut self,
        registry: &mut Registry,
        root: Entity,
        r: &InputEvent,
    ) -> Option<bool> {
        let focused = self.native(registry).or_else(|| focused_window(registry));
        if blocked(registry, focused.unwrap_or(root)) {
            return Some(true);
        }
        let close = r.flags & INPUT_PRESSED != 0
            && r.flags & INPUT_REPEAT == 0
            && device_event(registry, r).is_some_and(|ev| {
                action_matches(registry, "ui_close_dialog", &ev, true, self.keys.apple)
            });
        if let Some(f) = focused.filter(|_| close)
            && crate::widgets::dialog::escape(registry, f, super::key_cause(r))
        {
            return Some(true);
        }
        let cancel = r.flags & INPUT_PRESSED != 0
            && device_event(registry, r).is_some_and(|ev| {
                action_matches(registry, "ui_cancel", &ev, true, self.keys.apple)
            });
        if !cancel {
            return None;
        }
        if let Some(f) = focused {
            let popup = registry
                .get::<UiWindow>(f)
                .is_some_and(|x| x.flags & WINDOW_POPUP != 0);
            if popup && registry.get::<UiPopup>(f).is_some() && r.flags & INPUT_REPEAT == 0 {
                close_popup(registry, f, HIDE_REASON_CANCELED);
            }
        }
        self.cancel_tooltip(registry).then_some(true)
    }

    /// Follows the window whose content the pointer is over: entering one emits its
    /// `window_mouse_entered`, leaving it `window_mouse_exited`.
    pub(super) fn track_window(
        &mut self,
        registry: &mut Registry,
        over: Option<Entity>,
        cause: u32,
    ) {
        if self.wm.over == over {
            return;
        }
        if let Some(old) = self.wm.over.take()
            && registry.contains(old)
        {
            signal(registry, "window_mouse_exited", old, cause);
        }
        if let Some(w) = over {
            self.wm.over = Some(w);
            signal(registry, "window_mouse_entered", w, cause);
            if self.tooltip.window == Some(w) {
                self.cancel_tooltip(registry);
            }
        }
    }
}

fn set_close_pressed(registry: &mut Registry, w: Entity, on: bool) {
    let s = UiWindowState {
        close_pressed: on,
        ..window_state(registry, w)
    };
    set_window_state(registry, w, s);
}
