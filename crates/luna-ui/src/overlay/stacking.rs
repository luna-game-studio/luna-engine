//! The overlay manager: which windows are shown, their stacking order, the window focus and
//! modality (Godot's embedded sub-window manager in `Viewport`).

use luna_ecs::{Entity, Registry, component};

use super::window::*;
use crate::events::{emit, event};
use crate::*;

/// `UiWindowState::hide_reason` values (Godot's `Popup.HideReason`).
pub const HIDE_REASON_NONE: u8 = 0;
pub const HIDE_REASON_CANCELED: u8 = 1;
pub const HIDE_REASON_UNFOCUSED: u8 = 2;

component! {
    /// On the `luna.ui` singleton: the window holding the window focus (keys go to its focus
    /// owner); none while the screen holds it.
    #[derive(Default)]
    pub struct UiOverlays { pub focused: Option<Entity> }
}

component! {
    /// Written by `luna.ui` on each window root: the popup safe rect (empty while hidden),
    /// a placement waiting for layout, whether the window is shown (registered with the
    /// manager), a popup's state (popped up, closing at the end of the frame, why it hid) and
    /// whether a press on its close button is held there.
    #[derive(Default)]
    pub struct UiWindowState {
        pub safe_rect: [f32; 4],
        pub request: [f32; 4],
        pub shown: bool,
        pub popped_up: bool,
        pub closing: bool,
        pub close_pressed: bool,
        pub pending: u8,
        pub hide_reason: u8,
    }
}

fn signal(registry: &mut Registry, kind: &str, e: Entity, cause: u32) {
    let ev = event(registry, kind, cause, e);
    emit(registry, ev, &[]);
}

/// The root of the tree `e` is in.
fn root_of(registry: &Registry, e: Entity) -> Option<Entity> {
    let mut x = e;
    while let Some(p) = tree::parent(registry, x) {
        x = p;
    }
    registry.get::<UiRoot>(x).is_some().then_some(x)
}

/// Every window root (shown or not).
pub fn windows(registry: &mut Registry) -> Vec<Entity> {
    all::<UiWindow>(registry)
        .into_iter()
        .map(|(e, _)| e)
        .filter(|&e| is_window(registry, e))
        .collect()
}

/// Whether `e` is a window root.
pub fn is_window(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiNode>(e).is_some()
        && registry.get::<UiWindow>(e).is_some()
        && registry
            .get::<UiRoot>(e)
            .is_some_and(|r| r.kind == ROOT_WINDOW)
        && tree::parent(registry, e).is_none()
}

pub(crate) fn window_state(registry: &Registry, w: Entity) -> UiWindowState {
    registry
        .get::<UiWindowState>(w)
        .copied()
        .unwrap_or_default()
}

pub(crate) fn set_window_state(registry: &mut Registry, w: Entity, s: UiWindowState) {
    if registry.get::<UiWindowState>(w) != Some(&s) {
        registry.insert(w, (s,));
    }
}

fn flags(registry: &Registry, w: Entity) -> u32 {
    registry.get::<UiWindow>(w).map_or(0, |w| w.flags)
}

/// Whether window `w` is shown (registered with the overlay manager).
pub fn is_shown(registry: &Registry, w: Entity) -> bool {
    window_state(registry, w).shown
}

/// The shown windows, bottom first.
pub fn stack(registry: &mut Registry) -> Vec<Entity> {
    let mut list: Vec<(i32, u64, Entity)> = windows(registry)
        .into_iter()
        .filter(|&w| is_shown(registry, w))
        .map(|w| (registry.get::<UiRoot>(w).unwrap().layer, w.to_bits(), w))
        .collect();
    list.sort();
    list.into_iter().map(|(_, _, w)| w).collect()
}

/// The window holding the window focus; none while the screen holds it.
pub fn focused_window(registry: &Registry) -> Option<Entity> {
    let s = registry.find_singleton(UI)?;
    registry.get::<UiOverlays>(s)?.focused
}

fn set_focused(registry: &mut Registry, w: Option<Entity>) {
    if let Some(s) = registry.find_singleton(UI) {
        registry.insert(s, (UiOverlays { focused: w },));
    }
}

/// The screen root windows are embedded in.
pub(crate) fn embedder(registry: &mut Registry) -> Option<Entity> {
    screen_root(registry)
}

/// The nearest shown window above `w` (Godot's `get_parent_visible_window`): the window of
/// its owner, or that window's parent while it is hidden; the screen root when none.
pub fn parent_window(registry: &mut Registry, w: Entity) -> Option<Entity> {
    let screen = embedder(registry);
    let mut owner = registry.get::<UiWindow>(w).and_then(|w| w.owner);
    while let Some(o) = owner.filter(|&o| registry.contains(o)) {
        match root_of(registry, o) {
            Some(r) if r != w && is_window(registry, r) => {
                if is_shown(registry, r) {
                    return Some(r);
                }
                owner = registry.get::<UiWindow>(r).and_then(|w| w.owner);
            }
            _ => break,
        }
    }
    screen
}

/// Whether root `root` (a window or the screen) has a shown exclusive child, which blocks its
/// input and close requests.
pub fn blocked(registry: &mut Registry, root: Entity) -> bool {
    stack(registry).into_iter().any(|w| {
        registry.get::<UiWindow>(w).is_some_and(|x| x.exclusive)
            && parent_window(registry, w) == Some(root)
    })
}

/// Rewrites the layers of the shown windows from `order` (bottom first): always-on-top windows
/// (and exclusive children of always-on-top parents) go last, then each shown exclusive child
/// goes just above its parent (Godot's `_sub_window_update_order`).
fn restack(registry: &mut Registry, order: Vec<Entity>) {
    let on_top = |registry: &mut Registry, w: Entity| {
        let parent = parent_window(registry, w);
        let parent_top = parent.is_some_and(|p| flags(registry, p) & WINDOW_ALWAYS_ON_TOP != 0);
        let exclusive = registry.get::<UiWindow>(w).is_some_and(|x| x.exclusive);
        flags(registry, w) & WINDOW_ALWAYS_ON_TOP != 0 || parent_top && exclusive
    };
    let (mut list, mut top) = (Vec::new(), Vec::new());
    for w in order {
        if on_top(registry, w) {
            top.push(w);
        } else {
            list.push(w);
        }
    }
    list.extend(top);
    let mut i = 0;
    while i < list.len() {
        let p = list[i];
        let child = list[..i].iter().position(|&c| {
            registry.get::<UiWindow>(c).is_some_and(|x| x.exclusive)
                && parent_window(registry, c) == Some(p)
        });
        if let Some(k) = child {
            let c = list.remove(k);
            list.insert(i, c);
        } else {
            i += 1;
        }
    }
    for (i, w) in list.into_iter().enumerate() {
        let layer = WINDOW_LAYER + i as i32;
        if registry.get::<UiRoot>(w).is_some_and(|r| r.layer != layer) {
            registry.get_mut::<UiRoot>(w).unwrap().layer = layer;
        }
    }
}

/// Moves shown window `w` to the top of its stacking partition.
pub fn raise(registry: &mut Registry, w: Entity) {
    let mut order = stack(registry);
    order.retain(|&x| x != w);
    order.push(w);
    restack(registry, order);
}

/// Gives the window focus to `w`, or to the screen with `None` (Godot's
/// `_sub_window_grab_focus`): the window losing it emits `window_focus_exited`, the one taking
/// it `window_focus_entered` and is raised, and popups below the one taking it close. A window
/// with `WINDOW_NO_FOCUS` takes no focus: the focused window loses it and `w` is only raised.
pub fn grab_window_focus(registry: &mut Registry, w: Option<Entity>, cause: u32) {
    let focused = focused_window(registry);
    let Some(w) = w else {
        if let Some(f) = focused {
            set_focused(registry, None);
            signal(registry, "window_focus_exited", f, cause);
        }
        if let Some(screen) = embedder(registry) {
            focus_entered(registry, screen, cause);
        }
        return;
    };
    if flags(registry, w) & WINDOW_NO_FOCUS != 0 {
        if let Some(f) = focused {
            set_focused(registry, None);
            signal(registry, "window_focus_exited", f, cause);
        }
        raise(registry, w);
        return;
    }
    if focused == Some(w) {
        return;
    }
    match focused {
        Some(f) => signal(registry, "window_focus_exited", f, cause),
        None => {
            if let Some(screen) = embedder(registry) {
                signal(registry, "window_focus_exited", screen, cause);
            }
        }
    }
    set_focused(registry, Some(w));
    focus_entered(registry, w, cause);
    raise(registry, w);
}

/// `root` takes the window focus: it emits `window_focus_entered`, and every popped-up popup
/// with `root` among its parent windows starts closing (Godot's `Popup::_parent_focused`).
fn focus_entered(registry: &mut Registry, root: Entity, cause: u32) {
    signal(registry, "window_focus_entered", root, cause);
    crate::widgets::dialog::parent_focused(registry, root, cause);
    for p in stack(registry) {
        let s = window_state(registry, p);
        if !s.popped_up
            || registry.get::<UiPopup>(p).is_none()
            || flags(registry, p) & WINDOW_POPUP == 0
        {
            continue;
        }
        let mut up = parent_window(registry, p);
        let mut below = false;
        while let Some(a) = up {
            if a == root {
                below = true;
                break;
            }
            if !is_window(registry, a) {
                break;
            }
            up = parent_window(registry, a);
        }
        if below {
            close_popup(registry, p, HIDE_REASON_UNFOCUSED);
        }
    }
}

/// Starts closing popup `p`: it hides at the end of the frame (Godot's `_close_pressed`).
pub(crate) fn close_popup(registry: &mut Registry, p: Entity, reason: u8) {
    let mut s = window_state(registry, p);
    if s.hide_reason == HIDE_REASON_NONE {
        s.hide_reason = reason;
    }
    s.popped_up = false;
    s.closing = true;
    set_window_state(registry, p, s);
}

/// Registers the windows shown and unregisters the windows hidden since the last call, with
/// Godot's events: showing raises the window and takes the window focus (unless
/// `WINDOW_NO_FOCUS`) then emits `visibility_changed`; hiding hands a held focus to the parent
/// window, then a popup emits `popup_hidden`, then `visibility_changed`. A despawned focused
/// window hands the focus to the screen.
pub fn sync_windows(registry: &mut Registry, cause: u32) {
    if let Some(f) = focused_window(registry)
        && !(registry.contains(f) && is_window(registry, f))
    {
        set_focused(registry, None);
        if let Some(screen) = embedder(registry) {
            focus_entered(registry, screen, cause);
        }
    }
    for w in windows(registry) {
        let visible = registry.get::<UiCanvas>(w).is_none_or(|c| c.visible);
        let shown = is_shown(registry, w);
        if visible && !shown {
            show(registry, w, cause);
        } else if !visible && shown {
            hide(registry, w, cause);
        }
    }
}

fn show(registry: &mut Registry, w: Entity, cause: u32) {
    if crate::widgets::file_dialog::popup_native(registry, w) {
        return;
    }
    let popup = registry.get::<UiPopup>(w).is_some();
    let s = UiWindowState {
        safe_rect: [0.0; 4],
        shown: true,
        popped_up: popup,
        closing: false,
        hide_reason: HIDE_REASON_NONE,
        ..window_state(registry, w)
    };
    set_window_state(registry, w, s);
    let win = *registry.get::<UiWindow>(w).unwrap();
    if win.initial_position != INITIAL_POSITION_ABSOLUTE
        && let Some(screen) = embedder(registry)
    {
        let parent = root_frame(registry, screen).0;
        let at = std::array::from_fn(|i| ((parent[i] - win.size[i]) / 2.0).trunc());
        registry.get_mut::<UiWindow>(w).unwrap().position = at;
    }
    if win.flags & WINDOW_NO_FOCUS != 0 {
        raise(registry, w);
    } else {
        grab_window_focus(registry, Some(w), cause);
    }
    crate::widgets::dialog::shown(registry, w);
    signal(registry, "visibility_changed", w, cause);
}

fn hide(registry: &mut Registry, w: Entity, cause: u32) {
    let mut s = window_state(registry, w);
    s.shown = false;
    s.closing = false;
    // Handing the focus back below must not read as the hiding popup losing it.
    s.popped_up = false;
    s.pending = 0;
    s.safe_rect = [0.0; 4];
    set_window_state(registry, w, s);
    if focused_window(registry) == Some(w) {
        signal(registry, "window_focus_exited", w, cause);
        let parent = parent_window(registry, w);
        let window = parent.filter(|&p| is_window(registry, p));
        set_focused(registry, window);
        if let Some(p) = parent {
            focus_entered(registry, p, cause);
        }
    }
    let order = stack(registry);
    restack(registry, order);
    if registry.get::<UiPopup>(w).is_some() {
        let mut s = window_state(registry, w);
        if s.hide_reason == HIDE_REASON_NONE {
            s.hide_reason = HIDE_REASON_CANCELED;
        }
        s.popped_up = false;
        set_window_state(registry, w, s);
        signal(registry, "popup_hidden", w, cause);
    }
    signal(registry, "visibility_changed", w, cause);
}

/// Shows window `w` at once (Godot's `show`).
pub fn show_window(registry: &mut Registry, w: Entity) -> Result<(), String> {
    set_visible(registry, w, true)
}

/// Hides window `w` at once (Godot's `hide`): a popup emits `popup_hidden`, then the window
/// `visibility_changed`.
pub fn hide_window(registry: &mut Registry, w: Entity) -> Result<(), String> {
    set_visible(registry, w, false)
}

fn set_visible(registry: &mut Registry, w: Entity, on: bool) -> Result<(), String> {
    if !registry.contains(w) || !is_window(registry, w) {
        return Err(format!("entity {} is not a window root", w.to_bits()));
    }
    if registry.get::<UiCanvas>(w).is_none_or(|c| c.visible != on) {
        let c = registry.get::<UiCanvas>(w).copied().unwrap_or_default();
        registry.insert(w, (UiCanvas { visible: on, ..c },));
    }
    sync_windows(registry, events::CAUSE_API);
    Ok(())
}

/// Asks window `w` to close, as its close button does (Godot's close request): ignored while
/// it has a shown exclusive child; a popup starts closing; then `close_requested`. The window
/// stays shown unless a popup or the game hides it.
pub fn request_close(registry: &mut Registry, w: Entity, cause: u32) {
    if blocked(registry, w) {
        return;
    }
    if registry.get::<UiPopup>(w).is_some() {
        close_popup(registry, w, HIDE_REASON_UNFOCUSED);
    }
    crate::widgets::dialog::close_requested(registry, w, cause);
    signal(registry, "close_requested", w, cause);
}
