//! Placement of a node in its parent rect, and the setters that rewrite `UiPlace` the way
//! Godot's `Control` setters do.

use luna_ecs::{Entity, Registry};

use super::current;
use crate::*;

/// The rect of a node with placement `p` in a parent of `parent_size`: each edge is
/// `offset + anchor × parent size`; below `min` the grow direction decides which edge moves,
/// then `max` (negative = none) is applied the same way and wins. Under RTL the rect is
/// mirrored inside the parent.
pub fn place(
    p: &UiPlace,
    min: [f32; 2],
    max: [f32; 2],
    parent_size: [f32; 2],
    rtl: bool,
) -> UiRect {
    let edge: [f32; 4] = std::array::from_fn(|i| p.offsets[i] + p.anchors[i] * parent_size[i & 1]);
    let mut pos = [edge[0], edge[1]];
    let mut size = [edge[2] - edge[0], edge[3] - edge[1]];
    for a in 0..2 {
        let grow = |pos: &mut f32, deficit: f32| match p.grow[a] {
            GROW_BEGIN => *pos += deficit,
            GROW_BOTH => *pos += 0.5 * deficit,
            _ => {}
        };
        if min[a] > size[a] {
            grow(&mut pos[a], size[a] - min[a]);
            size[a] = min[a];
        }
        if max[a] >= 0.0 && max[a] < size[a] {
            grow(&mut pos[a], size[a] - max[a]);
            size[a] = max[a];
        }
        if a == 0 && rtl {
            pos[0] = parent_size[0] - pos[0] - size[0];
        }
    }
    UiRect {
        position: pos,
        size,
    }
}

/// Godot's layout presets, with Godot's numbering.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutPreset {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    CenterLeft,
    CenterTop,
    CenterRight,
    CenterBottom,
    Center,
    LeftWide,
    TopWide,
    RightWide,
    BottomWide,
    VCenterWide,
    HCenterWide,
    FullRect,
}

impl LayoutPreset {
    pub const ALL: [LayoutPreset; 16] = {
        use LayoutPreset::*;
        [
            TopLeft,
            TopRight,
            BottomLeft,
            BottomRight,
            CenterLeft,
            CenterTop,
            CenterRight,
            CenterBottom,
            Center,
            LeftWide,
            TopWide,
            RightWide,
            BottomWide,
            VCenterWide,
            HCenterWide,
            FullRect,
        ]
    };

    /// Anchors (left, top, right, bottom) the preset puts the node at.
    pub fn anchors(self) -> [f32; 4] {
        use LayoutPreset::*;
        match self {
            TopLeft => [0.0, 0.0, 0.0, 0.0],
            TopRight => [1.0, 0.0, 1.0, 0.0],
            BottomLeft => [0.0, 1.0, 0.0, 1.0],
            BottomRight => [1.0, 1.0, 1.0, 1.0],
            CenterLeft => [0.0, 0.5, 0.0, 0.5],
            CenterTop => [0.5, 0.0, 0.5, 0.0],
            CenterRight => [1.0, 0.5, 1.0, 0.5],
            CenterBottom => [0.5, 1.0, 0.5, 1.0],
            Center => [0.5; 4],
            LeftWide => [0.0, 0.0, 0.0, 1.0],
            TopWide => [0.0, 0.0, 1.0, 0.0],
            RightWide => [1.0, 0.0, 1.0, 1.0],
            BottomWide => [0.0, 1.0, 1.0, 1.0],
            VCenterWide => [0.5, 0.0, 0.5, 1.0],
            HCenterWide => [0.0, 0.5, 1.0, 0.5],
            FullRect => [0.0, 0.0, 1.0, 1.0],
        }
    }
}

/// Which size `set_offsets_preset` keeps; the other axes take the minimum size.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetMode {
    MinSize,
    KeepWidth,
    KeepHeight,
    KeepSize,
}

fn edit(registry: &mut Registry, e: Entity, f: impl FnOnce(&mut UiPlace)) {
    let mut p = registry.get::<UiPlace>(e).copied().unwrap_or_default();
    f(&mut p);
    super::write(registry, e, p);
}

/// Sets one anchor (side 0 left, 1 top, 2 right, 3 bottom). An anchor that crosses the
/// opposite one pushes it along (`push_opposite`) or stops at it. Without `keep_offset` the
/// offsets change so the edges stay where they are.
pub fn set_anchor(
    registry: &mut Registry,
    e: Entity,
    side: usize,
    anchor: f32,
    keep_offset: bool,
    push_opposite: bool,
) -> Result<(), String> {
    if side > 3 {
        return Err(format!("side {side} is not 0 to 3"));
    }
    let (_, parent) = current(registry, e)?;
    let range = parent.rect.size[side & 1];
    let opp = (side + 2) % 4;
    edit(registry, e, |p| {
        let prev = p.offsets[side] + p.anchors[side] * range;
        let prev_opp = p.offsets[opp] + p.anchors[opp] * range;
        p.anchors[side] = anchor;
        let crossed = if side < 2 {
            p.anchors[side] > p.anchors[opp]
        } else {
            p.anchors[side] < p.anchors[opp]
        };
        if crossed {
            if push_opposite {
                p.anchors[opp] = p.anchors[side];
            } else {
                p.anchors[side] = p.anchors[opp];
            }
        }
        if !keep_offset {
            p.offsets[side] = prev - p.anchors[side] * range;
            if push_opposite {
                p.offsets[opp] = prev_opp - p.anchors[opp] * range;
            }
        }
    });
    Ok(())
}

/// The left x of `r` before RTL mirroring.
fn logical_x(r: &UiRect, parent_size: [f32; 2], rtl: bool) -> f32 {
    if rtl {
        parent_size[0] - r.position[0] - r.size[0]
    } else {
        r.position[0]
    }
}

fn offsets_for(r: &UiRect, anchors: [f32; 4], ps: [f32; 2], rtl: bool) -> [f32; 4] {
    let x = logical_x(r, ps, rtl);
    let y = r.position[1];
    [
        x - anchors[0] * ps[0],
        y - anchors[1] * ps[1],
        x + r.size[0] - anchors[2] * ps[0],
        y + r.size[1] - anchors[3] * ps[1],
    ]
}

/// `None` when the parent has no area to anchor to.
fn anchors_for(r: &UiRect, offsets: [f32; 4], ps: [f32; 2], rtl: bool) -> Option<[f32; 4]> {
    if ps[0] == 0.0 || ps[1] == 0.0 {
        return None;
    }
    let x = logical_x(r, ps, rtl);
    let y = r.position[1];
    Some([
        (x - offsets[0]) / ps[0],
        (y - offsets[1]) / ps[1],
        (x + r.size[0] - offsets[2]) / ps[0],
        (y + r.size[1] - offsets[3]) / ps[1],
    ])
}

/// Moves the node to `rect`: with `keep_offsets` by changing its anchors (unless the parent
/// has no area), else by changing its offsets.
fn move_to(
    registry: &mut Registry,
    e: Entity,
    rect: UiRect,
    keep_offsets: bool,
) -> Result<(), String> {
    let (me, parent) = current(registry, e)?;
    let (ps, rtl) = (parent.rect.size, me.g.flags & GLOBAL_RTL != 0);
    edit(registry, e, |p| {
        if !keep_offsets {
            p.offsets = offsets_for(&rect, p.anchors, ps, rtl);
        } else if let Some(a) = anchors_for(&rect, p.offsets, ps, rtl) {
            p.anchors = a;
        }
    });
    Ok(())
}

/// Moves the node's rect to `position` in its parent, keeping its size.
pub fn set_position(
    registry: &mut Registry,
    e: Entity,
    position: [f32; 2],
    keep_offsets: bool,
) -> Result<(), String> {
    let (me, _) = current(registry, e)?;
    let rect = UiRect {
        position,
        size: me.rect.size,
    };
    move_to(registry, e, rect, keep_offsets)
}

/// Resizes the node's rect from its current position, clamped to its minimum and maximum.
pub fn set_size(
    registry: &mut Registry,
    e: Entity,
    size: [f32; 2],
    keep_offsets: bool,
) -> Result<(), String> {
    if !size.iter().all(|v| v.is_finite()) {
        return Err(format!("size {size:?} is not finite"));
    }
    let (me, _) = current(registry, e)?;
    let custom = registry.get::<UiPlace>(e).map_or([0.0; 2], |p| p.min_size);
    let content = super::content_min(registry, e);
    let min: [f32; 2] = std::array::from_fn(|i| custom[i].max(content[i]));
    let size = std::array::from_fn(|i| {
        let s = size[i].max(min[i]);
        if me.max[i] >= 0.0 {
            s.min(me.max[i])
        } else {
            s
        }
    });
    let rect = UiRect {
        position: me.rect.position,
        size,
    };
    move_to(registry, e, rect, keep_offsets)
}

/// Sets all anchors to the parent's top left and the offsets to `rect`.
pub fn set_rect(registry: &mut Registry, e: Entity, rect: UiRect) -> Result<(), String> {
    edit(registry, e, |p| p.anchors = [0.0; 4]);
    move_to(registry, e, rect, false)
}

/// Sets the anchors of `preset` one side at a time (left, top, right, bottom).
pub fn set_anchors_preset(
    registry: &mut Registry,
    e: Entity,
    preset: LayoutPreset,
    keep_offsets: bool,
) -> Result<(), String> {
    for (side, a) in preset.anchors().into_iter().enumerate() {
        set_anchor(registry, e, side, a, keep_offsets, true)?;
    }
    Ok(())
}

/// Sets the offsets that put the node at `preset`'s place in its parent with its current
/// anchors, inset by `margin`, keeping the size `mode` names.
pub fn set_offsets_preset(
    registry: &mut Registry,
    e: Entity,
    preset: LayoutPreset,
    mode: PresetMode,
    margin: i32,
) -> Result<(), String> {
    let (me, parent) = current(registry, e)?;
    let min_size = super::content_min(registry, e);
    let mut n = me.rect.size;
    if matches!(mode, PresetMode::MinSize | PresetMode::KeepHeight) {
        n[0] = min_size[0];
    }
    if matches!(mode, PresetMode::MinSize | PresetMode::KeepWidth) {
        n[1] = min_size[1];
    }
    let ps = parent.rect.size;
    // Godot mirrors the parent width this way under RTL; kept for identical offsets.
    let x = if me.g.flags & GLOBAL_RTL != 0 {
        -n[0]
    } else {
        ps[0]
    };
    let m = margin as f32;
    let k = preset.anchors();
    edit(registry, e, |p| {
        for (side, k) in k.into_iter().enumerate() {
            let (range, size) = if side % 2 == 0 {
                (x, n[0])
            } else {
                (ps[1], n[1])
            };
            let shift = match (side < 2, k) {
                (true, 0.0) => m,
                (true, 0.5) => -size / 2.0,
                (true, _) => -size - m,
                (false, 0.0) => size + m,
                (false, 0.5) => size / 2.0,
                (false, _) => -m,
            };
            p.offsets[side] = range * (k - p.anchors[side]) + shift;
        }
    });
    Ok(())
}

/// `set_anchors_preset` keeping offsets, then `set_offsets_preset`.
pub fn set_anchors_and_offsets_preset(
    registry: &mut Registry,
    e: Entity,
    preset: LayoutPreset,
    mode: PresetMode,
    margin: i32,
) -> Result<(), String> {
    set_anchors_preset(registry, e, preset, true)?;
    set_offsets_preset(registry, e, preset, mode, margin)
}

/// Grow directions matching `preset`: away from the edges it anchors to.
pub fn set_grow_direction_preset(
    registry: &mut Registry,
    e: Entity,
    preset: LayoutPreset,
) -> Result<(), String> {
    tree::node(registry, e)?;
    let [l, t, r, b] = preset.anchors();
    let grow = |begin: f32, end: f32| match (begin, end) {
        (_, 0.0) => GROW_END,
        (1.0, _) => GROW_BEGIN,
        _ => GROW_BOTH,
    };
    edit(registry, e, |p| p.grow = [grow(l, r), grow(t, b)]);
    Ok(())
}

/// Changes `UiPlace` by `f` and, if that changed it, emits `size_flags_changed`.
fn edit_size_flags(
    registry: &mut Registry,
    e: Entity,
    f: impl FnOnce(&mut UiPlace),
) -> Result<(), String> {
    tree::node(registry, e)?;
    let old = registry.get::<UiPlace>(e).copied().unwrap_or_default();
    edit(registry, e, f);
    if registry.get::<UiPlace>(e) != Some(&old) {
        let ev = events::event(registry, "size_flags_changed", events::CAUSE_API, e);
        events::emit(registry, ev, &[]);
    }
    Ok(())
}

/// Sets the size flags of one axis (0 horizontal, 1 vertical); a change emits
/// `size_flags_changed`.
pub fn set_size_flags(
    registry: &mut Registry,
    e: Entity,
    axis: usize,
    flags: u8,
) -> Result<(), String> {
    if axis > 1 {
        return Err(format!("axis {axis} is not 0 or 1"));
    }
    edit_size_flags(registry, e, |p| p.size_flags[axis] = flags)
}

/// Sets the stretch ratio; a change emits `size_flags_changed`.
pub fn set_stretch_ratio(registry: &mut Registry, e: Entity, ratio: f32) -> Result<(), String> {
    edit_size_flags(registry, e, |p| p.stretch_ratio = ratio)
}
