//! `UiCenter`: every child at its minimum size, centred, as Godot's CenterContainer.

use luna_ecs::component;

use super::{Kid, Me};
use crate::*;

component! {
    /// Centres each child at its minimum size; with `use_top_left` centres it on the top-left
    /// corner (the top-right one under RTL) and measures as zero.
    #[derive(Default)]
    pub struct UiCenter { pub use_top_left: bool }
}

impl UiCenter {
    pub fn measure(&self, kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        if self.use_top_left {
            return ([0.0; 2], [0.0; 2]);
        }
        let largest = |size: &dyn Fn(&Kid) -> [f32; 2]| {
            kids.iter()
                .map(size)
                .fold([0.0f32; 2], |a, s| [a[0].max(s[0]), a[1].max(s[1])])
        };
        (largest(&|k| k.bound_min()), largest(&|k| k.measure.desired))
    }

    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        kids.iter()
            .map(|k| {
                let m = k.bound_min();
                let mut ofs: [f32; 2] = std::array::from_fn(|a| {
                    if self.use_top_left {
                        (-m[a] * 0.5).floor()
                    } else {
                        ((size[a] - m[a]) / 2.0).floor()
                    }
                });
                if self.use_top_left && me.rtl {
                    ofs[0] = size[0] - ofs[0] - m[0];
                }
                UiRect {
                    position: ofs,
                    size: m,
                }
            })
            .collect()
    }
}
