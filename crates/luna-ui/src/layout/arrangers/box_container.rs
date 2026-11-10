//! `UiBox`: children in a row (or a column when `vertical`), as Godot's BoxContainer.

use luna_ecs::{Entity, Registry, component};

use super::{Kid, Me};
use crate::*;

/// `UiBox::alignment` values.
pub const ALIGN_BEGIN: u8 = 0;
pub const ALIGN_CENTER: u8 = 1;
pub const ALIGN_END: u8 = 2;

component! {
    /// Lays children out in a row, or a column when `vertical`, `separation` pixels apart
    /// (-1: the theme's `separation`). `alignment` (`ALIGN_*`) places them when none expands.
    pub struct UiBox { pub separation: i32, pub vertical: bool, pub alignment: u8 }
}

impl Default for UiBox {
    fn default() -> Self {
        UiBox {
            separation: -1,
            vertical: false,
            alignment: ALIGN_BEGIN,
        }
    }
}

/// One child during a sort.
struct Slot {
    min: i32,
    max: i32,
    stretch: bool,
    size: i32,
}

impl UiBox {
    fn sep(&self) -> i32 {
        self.separation
    }

    pub(crate) fn axis(&self) -> usize {
        self.vertical as usize
    }

    /// Child indices in the order they sit along the box: last to first for a row under RTL.
    pub(crate) fn visual_order(&self, n: usize, rtl: bool) -> Vec<usize> {
        if rtl && !self.vertical {
            (0..n).rev().collect()
        } else {
            (0..n).collect()
        }
    }

    /// Main axis: the children's ceiled minimums plus separations; cross axis: the largest.
    pub fn measure(&self, kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        let sum = |size: &dyn Fn(&Kid) -> [f32; 2]| {
            let (main, cross) = (self.axis(), 1 - self.axis());
            let mut out = [0i32; 2];
            for (i, k) in kids.iter().enumerate() {
                let s = size(k).map(|v| v.ceil() as i32);
                out[cross] = out[cross].max(s[cross]);
                out[main] += s[main] + if i == 0 { 0 } else { self.sep() };
            }
            out.map(|v| v as f32)
        };
        (sum(&|k| k.bound_min()), sum(&|k| k.measure.desired))
    }

    /// Godot's sort: expanding children share the free space by stretch ratio with an error
    /// accumulator, children that fall below their minimum or above their maximum stop
    /// expanding and the share restarts, the last expanding child reaches the end exactly.
    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        let main = self.axis();
        let len = size.map(|v| v as i32);
        let sep = self.sep();
        let propagating = me.propagate_max && me.max[main] >= 0.0;
        let mut slots: Vec<Slot> = kids
            .iter()
            .map(|k| {
                let min = k.bound_min()[main].ceil() as i32;
                let max = k.measure.max[main] as i32;
                Slot {
                    min,
                    max: if max >= 0 && max < min { min } else { max },
                    stretch: k.place.size_flags[main] & SIZE_EXPAND != 0,
                    size: min,
                }
            })
            .collect();
        if slots.is_empty() {
            return Vec::new();
        }
        let n = slots.len() as i32;
        let stretch_min: i32 = slots.iter().map(|s| s.min).sum();
        let mut avail: i32 = slots.iter().filter(|s| s.stretch).map(|s| s.min).sum();
        let mut ratio_total: f32 = kids
            .iter()
            .zip(&slots)
            .filter(|(_, s)| s.stretch)
            .map(|(k, _)| k.place.stretch_ratio)
            .sum();
        let stretch_max = len[main] - (n - 1) * sep;
        avail += (stretch_max - stretch_min).max(0);
        if propagating {
            avail = avail.min(me.max[main] as i32);
        }
        while ratio_total > 0.0 {
            let mut refit = true;
            let mut error = 0.0f32;
            for (k, s) in kids.iter().zip(&mut slots) {
                if !s.stretch {
                    continue;
                }
                let ratio = k.place.stretch_ratio;
                let px = avail as f32 * ratio / ratio_total;
                error += px - (px as i32) as f32;
                if px < s.min as f32 {
                    (s.stretch, s.size) = (false, s.min);
                    ratio_total -= ratio;
                    avail -= s.min;
                    refit = false;
                    break;
                } else if s.max >= 0 && px > s.max as f32 {
                    (s.stretch, s.size) = (false, s.max);
                    ratio_total -= ratio;
                    avail -= s.max;
                    refit = false;
                    break;
                }
                s.size = px as i32;
                if error >= 1.0 && (s.max < 0 || s.size < s.max) {
                    s.size += 1;
                    error -= 1.0;
                }
            }
            if refit {
                break;
            }
        }
        let grown: i32 = slots.iter().map(|s| s.size - s.min).sum();
        let free = (stretch_max - stretch_min - grown).max(0);
        let rtl = me.rtl && !self.vertical;
        let mut ofs = match self.alignment {
            ALIGN_CENTER => free / 2,
            ALIGN_END if !rtl => free,
            ALIGN_BEGIN if rtl => free,
            _ => 0,
        };
        let mut out = vec![UiRect::default(); slots.len()];
        let order = self.visual_order(slots.len(), me.rtl);
        for (idx, &i) in order.iter().enumerate() {
            let s = &slots[i];
            if idx > 0 {
                ofs += sep;
            }
            let from = ofs;
            // The last expanding child ends exactly at the end.
            let to = if s.stretch && idx == order.len() - 1 {
                len[main]
            } else {
                ofs + s.size
            };
            let mut r = UiRect {
                position: [0.0; 2],
                size: len.map(|v| v as f32),
            };
            r.position[main] = from as f32;
            r.size[main] = (to - from) as f32;
            out[i] = r;
            ofs = to;
        }
        out
    }
}

/// Adds an empty child that takes the free space along the box (Godot's `add_spacer`), first
/// when `begin`, else last.
pub fn add_spacer(registry: &mut Registry, b: Entity, begin: bool) -> Result<Entity, String> {
    let vertical = registry
        .get::<UiBox>(b)
        .ok_or_else(|| format!("entity {} has no UiBox", b.to_bits()))?
        .vertical;
    let first = tree::children(registry, b).first().copied();
    let e = spawn(registry, "control", Some(b))?;
    registry.get_mut::<UiMouse>(e).unwrap().filter = MOUSE_PASS;
    registry.get_mut::<UiPlace>(e).unwrap().size_flags[vertical as usize] = SIZE_FILL | SIZE_EXPAND;
    if let (true, Some(f)) = (begin, first) {
        registry.move_before(e, f).map_err(|err| err.to_string())?;
    }
    Ok(e)
}
