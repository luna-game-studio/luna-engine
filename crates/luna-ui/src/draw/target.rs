//! Where a root's draw list goes: the frame output, or the render-target texture of an
//! offscreen or world-panel root, cleared first, in sRGB-encoded or linear space.

use luna_ecs::{Entity, Registry};
use luna_renderer::{GpuTexture, UI_LIST_LINEAR, UiDrawList};

use crate::*;

/// `UiCanvas::clip_children` values (Godot's `ClipChildrenMode`). With `ONLY` or `AND_DRAW` a
/// node that draws something draws its children into a layer (a copy of what is under it) and
/// shows the layer through its own alpha; `ONLY` does not draw the node itself. Children with
/// another z index are not in the layer.
pub const CLIP_CHILDREN_DISABLED: u8 = 0;
pub const CLIP_CHILDREN_ONLY: u8 = 1;
pub const CLIP_CHILDREN_AND_DRAW: u8 = 2;

/// What an offscreen root without `ROOT_TRANSPARENT` is cleared to (Godot's default clear
/// colour).
pub const DEFAULT_CLEAR: [f32; 4] = [0.3, 0.3, 0.3, 1.0];

/// Spawns an offscreen root drawing into a new `width` x `height` RGBA8 texture that UI roots
/// render into and materials sample (`GpuTexture` with `SAMPLED | RENDER_TARGET`). The root's
/// logical size is the texture's divided by `scale`. Returns the root and the texture.
pub fn spawn_offscreen_root(
    registry: &mut Registry,
    [width, height]: [u32; 2],
    scale: f32,
) -> (Entity, Entity) {
    let texture = registry.spawn((GpuTexture {
        width,
        height,
        format: GpuTexture::RGBA8,
        usage: GpuTexture::SAMPLED | GpuTexture::RENDER_TARGET,
    },));
    let size = [width as f32 / scale, height as f32 / scale];
    let root = spawn_root(registry, ROOT_OFFSCREEN, size);
    let r = registry.get_mut::<UiRoot>(root).unwrap();
    r.scale = scale;
    r.target = Some(texture);
    (root, texture)
}

/// Whether `r` is a root whose draw list is published: screen and window roots, offscreen and
/// world-panel roots with a target.
pub(crate) fn drawn(r: &UiRoot) -> bool {
    match r.kind {
        ROOT_SCREEN | ROOT_WINDOW => true,
        ROOT_OFFSCREEN | ROOT_WORLD_PANEL => r.target.is_some(),
        _ => false,
    }
}

/// The draw list header of root `r` at `layer` (its version left 0).
pub(crate) fn list(r: &UiRoot, layer: i32) -> UiDrawList {
    // A native window's root draws into its own texture too.
    let offscreen = matches!(r.kind, ROOT_OFFSCREEN | ROOT_WORLD_PANEL)
        || r.kind == ROOT_WINDOW && r.target.is_some();
    let clear = if r.flags & ROOT_TRANSPARENT != 0 || !offscreen {
        [0.0; 4]
    } else {
        DEFAULT_CLEAR
    };
    UiDrawList {
        target: r.target.filter(|_| offscreen),
        clear,
        layer,
        version: 0,
        flags: if r.flags & ROOT_LINEAR_HDR != 0 {
            UI_LIST_LINEAR
        } else {
            0
        },
    }
}
