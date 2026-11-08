//! `UiAspect`: every child at the node's aspect ratio, as Godot's AspectRatioContainer.

use luna_ecs::component;

use super::{ALIGN_BEGIN, ALIGN_CENTER, ALIGN_END, Kid, Me, largest};
use crate::*;

/// `UiAspect::stretch` values.
pub const STRETCH_WIDTH_CONTROLS_HEIGHT: u8 = 0;
pub const STRETCH_HEIGHT_CONTROLS_WIDTH: u8 = 1;
pub const STRETCH_FIT: u8 = 2;
pub const STRETCH_COVER: u8 = 3;

component! {
    /// Gives each child a `ratio` (width / height) box sized by `stretch` (`STRETCH_*`), at
    /// least the child's minimum, aligned in the node by `align_h` and `align_v` (`ALIGN_*`;
    /// horizontally mirrored under RTL).
    pub struct UiAspect { pub ratio: f32, pub stretch: u8, pub align_h: u8, pub align_v: u8 }
}

impl Default for UiAspect {
    fn default() -> Self {
        UiAspect {
            ratio: 1.0,
            stretch: STRETCH_FIT,
            align_h: ALIGN_CENTER,
            align_v: ALIGN_CENTER,
        }
    }
}

impl UiAspect {
    /// The largest child minimum; the desired size is none.
    pub fn measure(&self, kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        (largest(kids, |k| k.bound_min()), [0.0; 2])
    }

    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        let (w, h) = (size[0] / self.ratio, size[1]);
        let scale = match self.stretch {
            STRETCH_WIDTH_CONTROLS_HEIGHT => w,
            STRETCH_HEIGHT_CONTROLS_WIDTH => h,
            STRETCH_COVER => w.max(h),
            _ => w.min(h),
        };
        let align = |a| match a {
            ALIGN_BEGIN => 0.0,
            ALIGN_END => 1.0,
            _ => 0.5,
        };
        let align = [align(self.align_h), align(self.align_v)];
        kids.iter()
            .map(|k| {
                let m = k.bound_min();
                let s = [(self.ratio * scale).max(m[0]), scale.max(m[1])];
                let mut at: [f32; 2] = std::array::from_fn(|a| (size[a] - s[a]) * align[a]);
                if me.rtl {
                    at[0] = size[0] - at[0] - s[0];
                }
                UiRect {
                    position: at,
                    size: s,
                }
            })
            .collect()
    }
}
