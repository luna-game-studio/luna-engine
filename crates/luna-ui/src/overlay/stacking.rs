//! The overlay manager: which windows are shown, their stacking order, the window focus and
//! modality (Godot's embedded sub-window manager in `Viewport`).

use luna_ecs::{Entity, World, component};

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

fn signal(world: &mut World, kind: &str, e: Entity, cause: u32) {
    let ev = event(world, kind, cause, e);
    emit(world, ev, &[]);
}

/// The root of the tree `e` is in.
fn root_of(world: &World, e: Entity) -> Option<Entity> {
    let mut x = e;
    while let Some(p) = tree::parent(world, x) {
        x = p;
    }
    world.get::<UiRoot>(x).is_some().then_some(x)
}

/// Every window root (shown or not).
pub fn windows(world: &mut World) -> Vec<Entity> {
    all::<UiWindow>(world)
        .into_iter()
        .map(|(e, _)| e)
        .filter(|&e| is_window(world, e))
        .collect()
}

/// Whether `e` is a window root.
pub fn is_window(world: &World, e: Entity) -> bool {
    world.get::<UiNode>(e).is_some()
        && world.get::<UiWindow>(e).is_some()
        && world
            .get::<UiRoot>(e)
            .is_some_and(|r| r.kind == ROOT_WINDOW)
        && tree::parent(world, e).is_none()
}

pub(crate) fn window_state(world: &World, w: Entity) -> UiWindowState {
    world.get::<UiWindowState>(w).copied().unwrap_or_default()
}

pub(crate) fn set_window_state(world: &mut World, w: Entity, s: UiWindowState) {
    if world.get::<UiWindowState>(w) != Some(&s) {
        world.insert(w, (s,));
    }
}

fn flags(world: &World, w: Entity) -> u32 {
    world.get::<UiWindow>(w).map_or(0, |w| w.flags)
}

/// Whether window `w` is shown (registered with the overlay manager).
pub fn is_shown(world: &World, w: Entity) -> bool {
    window_state(world, w).shown
}

/// The shown windows, bottom first.
pub fn stack(world: &mut World) -> Vec<Entity> {
    let mut list: Vec<(i32, u64, Entity)> = windows(world)
        .into_iter()
        .filter(|&w| is_shown(world, w))
        .map(|w| (world.get::<UiRoot>(w).unwrap().layer, w.to_bits(), w))
        .collect();
    list.sort();
    list.into_iter().map(|(_, _, w)| w).collect()
}

/// The window holding the window focus; none while the screen holds it.
pub fn focused_window(world: &World) -> Option<Entity> {
    let s = world.find_singleton(UI)?;
    world.get::<UiOverlays>(s)?.focused
}

fn set_focused(world: &mut World, w: Option<Entity>) {
    if let Some(s) = world.find_singleton(UI) {
        world.insert(s, (UiOverlays { focused: w },));
    }
}

/// The screen root windows are embedded in.
pub(crate) fn embedder(world: &mut World) -> Option<Entity> {
    screen_root(world)
}

/// The nearest shown window above `w` (Godot's `get_parent_visible_window`): the window of
/// its owner, or that window's parent while it is hidden; the screen root when none.
pub fn parent_window(world: &mut World, w: Entity) -> Option<Entity> {
    let screen = embedder(world);
    let mut owner = world.get::<UiWindow>(w).and_then(|w| w.owner);
    while let Some(o) = owner.filter(|&o| world.contains(o)) {
        match root_of(world, o) {
            Some(r) if r != w && is_window(world, r) => {
                if is_shown(world, r) {
                    return Some(r);
                }
                owner = world.get::<UiWindow>(r).and_then(|w| w.owner);
            }
            _ => break,
        }
    }
    screen
}

/// Whether root `root` (a window or the screen) has a shown exclusive child, which blocks its
/// input and close requests.
pub fn blocked(world: &mut World, root: Entity) -> bool {
    stack(world).into_iter().any(|w| {
        world.get::<UiWindow>(w).is_some_and(|x| x.exclusive)
            && parent_window(world, w) == Some(root)
    })
}

/// Rewrites the layers of the shown windows from `order` (bottom first): always-on-top windows
/// (and exclusive children of always-on-top parents) go last, then each shown exclusive child
/// goes just above its parent (Godot's `_sub_window_update_order`).
fn restack(world: &mut World, order: Vec<Entity>) {
    let on_top = |world: &mut World, w: Entity| {
        let parent = parent_window(world, w);
        let parent_top = parent.is_some_and(|p| flags(world, p) & WINDOW_ALWAYS_ON_TOP != 0);
        let exclusive = world.get::<UiWindow>(w).is_some_and(|x| x.exclusive);
        flags(world, w) & WINDOW_ALWAYS_ON_TOP != 0 || parent_top && exclusive
    };
    let (mut list, mut top) = (Vec::new(), Vec::new());
    for w in order {
        if on_top(world, w) {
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
            world.get::<UiWindow>(c).is_some_and(|x| x.exclusive)
                && parent_window(world, c) == Some(p)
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
        if world.get::<UiRoot>(w).is_some_and(|r| r.layer != layer) {
            world.get_mut::<UiRoot>(w).unwrap().layer = layer;
        }
    }
}

/// Moves shown window `w` to the top of its stacking partition.
pub fn raise(world: &mut World, w: Entity) {
    let mut order = stack(world);
    order.retain(|&x| x != w);
    order.push(w);
    restack(world, order);
}

/// Gives the window focus to `w`, or to the screen with `None` (Godot's
/// `_sub_window_grab_focus`): the window losing it emits `window_focus_exited`, the one taking
/// it `window_focus_entered` and is raised, and popups below the one taking it close. A window
/// with `WINDOW_NO_FOCUS` takes no focus: the focused window loses it and `w` is only raised.
pub fn grab_window_focus(world: &mut World, w: Option<Entity>, cause: u32) {
    let focused = focused_window(world);
    let Some(w) = w else {
        if let Some(f) = focused {
            set_focused(world, None);
            signal(world, "window_focus_exited", f, cause);
        }
        if let Some(screen) = embedder(world) {
            focus_entered(world, screen, cause);
        }
        return;
    };
    if flags(world, w) & WINDOW_NO_FOCUS != 0 {
        if let Some(f) = focused {
            set_focused(world, None);
            signal(world, "window_focus_exited", f, cause);
        }
        raise(world, w);
        return;
    }
    if focused == Some(w) {
        return;
    }
    match focused {
        Some(f) => signal(world, "window_focus_exited", f, cause),
        None => {
            if let Some(screen) = embedder(world) {
                signal(world, "window_focus_exited", screen, cause);
            }
        }
    }
    set_focused(world, Some(w));
    focus_entered(world, w, cause);
    raise(world, w);
}

/// `root` takes the window focus: it emits `window_focus_entered`, and every popped-up popup
/// with `root` among its parent windows starts closing (Godot's `Popup::_parent_focused`).
fn focus_entered(world: &mut World, root: Entity, cause: u32) {
    signal(world, "window_focus_entered", root, cause);
    crate::widgets::dialog::parent_focused(world, root, cause);
    for p in stack(world) {
        let s = window_state(world, p);
        if !s.popped_up || world.get::<UiPopup>(p).is_none() || flags(world, p) & WINDOW_POPUP == 0
        {
            continue;
        }
        let mut up = parent_window(world, p);
        let mut below = false;
        while let Some(a) = up {
            if a == root {
                below = true;
                break;
            }
            if !is_window(world, a) {
                break;
            }
            up = parent_window(world, a);
        }
        if below {
            close_popup(world, p, HIDE_REASON_UNFOCUSED);
        }
    }
}

/// Starts closing popup `p`: it hides at the end of the frame (Godot's `_close_pressed`).
pub(crate) fn close_popup(world: &mut World, p: Entity, reason: u8) {
    let mut s = window_state(world, p);
    if s.hide_reason == HIDE_REASON_NONE {
        s.hide_reason = reason;
    }
    s.popped_up = false;
    s.closing = true;
    set_window_state(world, p, s);
}

/// Registers the windows shown and unregisters the windows hidden since the last call, with
/// Godot's events: showing raises the window and takes the window focus (unless
/// `WINDOW_NO_FOCUS`) then emits `visibility_changed`; hiding hands a held focus to the parent
/// window, then a popup emits `popup_hidden`, then `visibility_changed`. A despawned focused
/// window hands the focus to the screen.
pub fn sync_windows(world: &mut World, cause: u32) {
    if let Some(f) = focused_window(world)
        && !(world.contains(f) && is_window(world, f))
    {
        set_focused(world, None);
        if let Some(screen) = embedder(world) {
            focus_entered(world, screen, cause);
        }
    }
    for w in windows(world) {
        let visible = world.get::<UiCanvas>(w).is_none_or(|c| c.visible);
        let shown = is_shown(world, w);
        if visible && !shown {
            show(world, w, cause);
        } else if !visible && shown {
            hide(world, w, cause);
        }
    }
}

fn show(world: &mut World, w: Entity, cause: u32) {
    if crate::widgets::file_dialog::popup_native(world, w) {
        return;
    }
    let popup = world.get::<UiPopup>(w).is_some();
    let s = UiWindowState {
        safe_rect: [0.0; 4],
        shown: true,
        popped_up: popup,
        closing: false,
        hide_reason: HIDE_REASON_NONE,
        ..window_state(world, w)
    };
    set_window_state(world, w, s);
    let win = *world.get::<UiWindow>(w).unwrap();
    if win.initial_position != INITIAL_POSITION_ABSOLUTE
        && let Some(screen) = embedder(world)
    {
        let parent = root_frame(world, screen).0;
        let at = std::array::from_fn(|i| ((parent[i] - win.size[i]) / 2.0).trunc());
        world.get_mut::<UiWindow>(w).unwrap().position = at;
    }
    if win.flags & WINDOW_NO_FOCUS != 0 {
        raise(world, w);
    } else {
        grab_window_focus(world, Some(w), cause);
    }
    crate::widgets::dialog::shown(world, w);
    signal(world, "visibility_changed", w, cause);
}

fn hide(world: &mut World, w: Entity, cause: u32) {
    let mut s = window_state(world, w);
    s.shown = false;
    s.closing = false;
    // Handing the focus back below must not read as the hiding popup losing it.
    s.popped_up = false;
    s.pending = 0;
    s.safe_rect = [0.0; 4];
    set_window_state(world, w, s);
    if focused_window(world) == Some(w) {
        signal(world, "window_focus_exited", w, cause);
        let parent = parent_window(world, w);
        let window = parent.filter(|&p| is_window(world, p));
        set_focused(world, window);
        if let Some(p) = parent {
            focus_entered(world, p, cause);
        }
    }
    let order = stack(world);
    restack(world, order);
    if world.get::<UiPopup>(w).is_some() {
        let mut s = window_state(world, w);
        if s.hide_reason == HIDE_REASON_NONE {
            s.hide_reason = HIDE_REASON_CANCELED;
        }
        s.popped_up = false;
        set_window_state(world, w, s);
        signal(world, "popup_hidden", w, cause);
    }
    signal(world, "visibility_changed", w, cause);
}

/// Shows window `w` at once (Godot's `show`).
pub fn show_window(world: &mut World, w: Entity) -> Result<(), String> {
    set_visible(world, w, true)
}

/// Hides window `w` at once (Godot's `hide`): a popup emits `popup_hidden`, then the window
/// `visibility_changed`.
pub fn hide_window(world: &mut World, w: Entity) -> Result<(), String> {
    set_visible(world, w, false)
}

fn set_visible(world: &mut World, w: Entity, on: bool) -> Result<(), String> {
    if !world.contains(w) || !is_window(world, w) {
        return Err(format!("entity {} is not a window root", w.to_bits()));
    }
    if world.get::<UiCanvas>(w).is_none_or(|c| c.visible != on) {
        let c = world.get::<UiCanvas>(w).copied().unwrap_or_default();
        world.insert(w, (UiCanvas { visible: on, ..c },));
    }
    sync_windows(world, events::CAUSE_API);
    Ok(())
}

/// Asks window `w` to close, as its close button does (Godot's close request): ignored while
/// it has a shown exclusive child; a popup starts closing; then `close_requested`. The window
/// stays shown unless a popup or the game hides it.
pub fn request_close(world: &mut World, w: Entity, cause: u32) {
    if blocked(world, w) {
        return;
    }
    if world.get::<UiPopup>(w).is_some() {
        close_popup(world, w, HIDE_REASON_UNFOCUSED);
    }
    crate::widgets::dialog::close_requested(world, w, cause);
    signal(world, "close_requested", w, cause);
}
