//! `UiMargin`: every child inside the theme's `margin_*` constants, as Godot's MarginContainer.

use luna_ecs::{Entity, Registry, component};

use super::{Kid, Me, largest};
use crate::style::{DATA_CONSTANT, value};
use crate::*;

component! {
    /// Lays every child over the node inset by the theme constants `margin_left`, `margin_top`,
    /// `margin_right` and `margin_bottom` (not mirrored under RTL; negative values enlarge).
    pub struct UiMargin {}
}

/// The resolved margins: left, top, right, bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Margin(pub [i32; 4]);

impl Margin {
    pub fn of(registry: &Registry, e: Entity) -> Margin {
        let side = ["margin_left", "margin_top", "margin_right", "margin_bottom"];
        Margin(side.map(|n| value(registry, e, DATA_CONSTANT, n).int()))
    }

    /// Left + right, top + bottom.
    pub fn total(&self) -> [f32; 2] {
        let [l, t, r, b] = self.0;
        [(l + r) as f32, (t + b) as f32]
    }

    pub fn measure(&self, kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        let t = self.total();
        let add = |m: [f32; 2]| [m[0] + t[0], m[1] + t[1]];
        (
            add(largest(kids, |k| k.bound_min())),
            add(largest(kids, |k| k.measure.desired)),
        )
    }

    pub fn slots(&self, size: [f32; 2], _: &Me, kids: &[Kid]) -> Vec<UiRect> {
        let [l, t, r, b] = self.0.map(|v| v as f32);
        let slot = UiRect {
            position: [l, t],
            size: [
                (size[0] - l - r) as i32 as f32,
                (size[1] - t - b) as i32 as f32,
            ],
        };
        vec![slot; kids.len()]
    }
}
