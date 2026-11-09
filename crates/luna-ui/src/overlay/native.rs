//! Native windows: a shown window that wants one (`UiWindow::force_native`, or every window
//! while `UiSettings::embed_subwindows` is off) becomes its own OS window where `luna.platform`
//! opens them (the `NativeWindows` tag on its singleton); elsewhere (the browser, headless) it
//! stays embedded.
//!
//! A native window keeps its place in the screen's logical space, so layout, popups and menus
//! work as for embedded ones. Its root carries `NativeWindow`, the platform's request; the root
//! draws into its own `GpuTexture` (in the window's pixels), which the renderer shows in the OS
//! window. Pointer input from the OS window is moved by the window's position into the
//! screen's space and reaches only its nodes; the main window's input never reaches it.

use luna_ecs::{ChangeCursor, Component, Entity, World};
use luna_platform_module::{
    InputEvent, NATIVE_ALWAYS_ON_TOP, NATIVE_BORDERLESS, NATIVE_NO_FOCUS, NATIVE_POPUP,
    NATIVE_RESIZABLE, NATIVE_TRANSPARENT, NativeWindow, NativeWindows, PLATFORM, Window,
};
use luna_renderer::GpuTexture;

use super::stacking::*;
use super::window::*;
use crate::*;

/// Whether window `w` is shown as its own OS window.
pub fn is_native(world: &World, w: Entity) -> bool {
    world.get::<NativeWindow>(w).is_some()
}

/// Where root `root`'s draw list starts in the screen's logical space: a native window's
/// position (it draws in its own pixels), else the origin.
pub(crate) fn draw_origin(world: &World, root: Entity) -> [f32; 2] {
    match (is_native(world, root), world.get::<UiWindow>(root)) {
        (true, Some(w)) => w.position,
        _ => [0.0; 2],
    }
}

/// Moves the pointer of record `r`, which native window `w` sent in its own physical pixels,
/// into the screen's.
pub(crate) fn to_screen(world: &World, w: Entity, r: &mut InputEvent) {
    use luna_platform_module::{INPUT_MAGNIFY, INPUT_PAN, INPUT_POINTER_MOVED, INPUT_TOUCH};
    if !matches!(
        r.kind,
        INPUT_POINTER_MOVED | INPUT_TOUCH | INPUT_MAGNIFY | INPUT_PAN
    ) {
        return;
    }
    let (Some(win), Some(root)) = (world.get::<UiWindow>(w), world.get::<UiRoot>(w)) else {
        return;
    };
    let scale = if root.scale > 0.0 { root.scale } else { 1.0 };
    r.x += win.position[0] * scale;
    r.y += win.position[1] * scale;
}

/// The platform's `NATIVE_*` flags for window `w`.
fn native_flags(w: &UiWindow) -> u32 {
    let map = [
        (WINDOW_BORDERLESS, NATIVE_BORDERLESS),
        (WINDOW_ALWAYS_ON_TOP, NATIVE_ALWAYS_ON_TOP),
        (WINDOW_TRANSPARENT, NATIVE_TRANSPARENT),
        (WINDOW_NO_FOCUS, NATIVE_NO_FOCUS),
        (WINDOW_POPUP, NATIVE_POPUP),
    ];
    let mut flags = map
        .iter()
        .filter(|(ui, _)| w.flags & ui != 0)
        .fold(0, |f, (_, n)| f | n);
    if w.flags & (WINDOW_RESIZE_DISABLED | WINDOW_BORDERLESS) == 0 {
        flags |= NATIVE_RESIZABLE;
    }
    flags
}

/// Whether shown window `w` should be an OS window. A window the pointer passes through stays
/// embedded (OS windows cannot be opened without the focus on every platform).
fn wants(world: &World, w: Entity, embed: bool) -> bool {
    world.get::<UiWindow>(w).is_some_and(|x| {
        is_shown(world, w) && (x.force_native || !embed) && x.flags & WINDOW_MOUSE_PASSTHROUGH == 0
    })
}

/// After layout and placement: asks for an OS window for each shown window that wants one
/// (with a texture of its size in pixels to draw into), updates their requests, and gives up
/// those that hid or no longer want one.
pub(crate) fn sync(world: &mut World) {
    let supported = world
        .find_singleton(PLATFORM)
        .is_some_and(|p| world.get::<NativeWindows>(p).is_some());
    let embed = all::<UiSettings>(world)
        .first()
        .is_none_or(|(_, s)| s.embed_subwindows);
    for w in windows(world) {
        let had = world.get::<NativeWindow>(w).copied();
        if supported && wants(world, w, embed) {
            let win = *world.get::<UiWindow>(w).unwrap();
            let scale = world.get::<UiRoot>(w).map_or(1.0, |r| r.scale);
            let scale = if scale > 0.0 { scale } else { 1.0 };
            let [width, height] = win.size.map(|v| (v * scale).round().max(1.0) as u32);
            let texture = GpuTexture {
                width,
                height,
                format: GpuTexture::RGBA8,
                usage: GpuTexture::SAMPLED | GpuTexture::RENDER_TARGET,
            };
            let present = match had.and_then(|n| n.present).filter(|&t| world.contains(t)) {
                Some(t) => {
                    set(world, t, texture);
                    t
                }
                None => world.spawn((texture,)),
            };
            if let Some(r) = world
                .get::<UiRoot>(w)
                .copied()
                .filter(|r| r.target != Some(present))
            {
                set(
                    world,
                    w,
                    UiRoot {
                        target: Some(present),
                        ..r
                    },
                );
            }
            let n = NativeWindow {
                present: Some(present),
                position: win.position,
                size: win.size,
                flags: native_flags(&win),
            };
            set(world, w, n);
        } else if let Some(n) = had {
            world.remove::<NativeWindow>(w);
            if let Some(t) = n.present {
                world.despawn(t);
            }
            if let Some(r) = world.get::<UiRoot>(w).copied() {
                set(world, w, UiRoot { target: None, ..r });
            }
        }
    }
}

fn set<T: Component + PartialEq>(world: &mut World, e: Entity, v: T) {
    if world.get::<T>(e) != Some(&v) {
        world.insert(e, (v,));
    }
}

/// `luna.ui.native` (`PreUpdate`): a native window the OS resized (its `Window`, written by
/// `luna.platform`, changed to another size than asked) takes that size, unless `luna.ui` or
/// the game changed its size since asking.
pub(crate) struct OsSizes(ChangeCursor);

impl OsSizes {
    pub fn new(world: &mut World) -> Self {
        let id = world.register::<Window>();
        OsSizes(world.track_changes(id))
    }

    pub fn run(&mut self, world: &mut World) {
        let changed = world.read_changes(&mut self.0).map(<[Entity]>::to_vec);
        for e in changed.unwrap_or_default() {
            let (Some(&n), Some(&os)) = (world.get::<NativeWindow>(e), world.get::<Window>(e))
            else {
                continue;
            };
            let size = [os.width, os.height];
            let asked = world.get::<UiWindow>(e).is_some_and(|w| w.size == n.size);
            if size != n.size && asked {
                world.get_mut::<UiWindow>(e).unwrap().size = size;
            }
        }
    }
}
