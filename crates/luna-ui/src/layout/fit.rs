//! Fitting a child into the slot its parent's arranger gives it.

use super::place;
use crate::*;

/// The rect of a child with measure `m` and placement `p` in `slot` of a parent of
/// `parent_size`. Per axis, FILL takes the slot; otherwise the size is
/// `max(min(desired, slot), min)` capped by the maximum, aligned to the slot's begin, center
/// (floored) or end, horizontally mirrored when `parent_rtl`. The result is then clamped to the
/// child's minimum and maximum, growing in its grow directions (`child_rtl` mirrors that).
pub fn fit(
    m: &UiMeasure,
    p: &UiPlace,
    slot: UiRect,
    parent_size: [f32; 2],
    parent_rtl: bool,
    child_rtl: bool,
) -> UiRect {
    let mut r = slot;
    for a in 0..2 {
        let flags = p.size_flags[a];
        if flags & SIZE_FILL != 0 {
            continue;
        }
        let mut w = m.desired[a].min(slot.size[a]).max(m.min[a]);
        if m.max[a] >= 0.0 {
            w = w.min(m.max[a]);
        }
        r.size[a] = w;
        let free = slot.size[a] - w;
        let rtl = a == 0 && parent_rtl;
        r.position[a] += if flags & SIZE_SHRINK_END != 0 {
            if rtl { 0.0 } else { free }
        } else if flags & SIZE_SHRINK_CENTER != 0 {
            (free / 2.0).floor()
        } else if rtl {
            free
        } else {
            0.0
        };
    }
    // The child stores the rect as offsets from its top left (mirrored under RTL) and is then
    // placed like any anchored node, which applies its minimum, maximum and grow directions.
    let x = if child_rtl {
        parent_size[0] - r.position[0] - r.size[0]
    } else {
        r.position[0]
    };
    let at = UiPlace {
        anchors: [0.0; 4],
        offsets: [x, r.position[1], x + r.size[0], r.position[1] + r.size[1]],
        ..*p
    };
    place::place(&at, m.min, m.max, parent_size, child_rtl)
}
