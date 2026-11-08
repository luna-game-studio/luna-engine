//! `UiPanelBox`: every child inside the theme's `panel` style box, as Godot's PanelContainer,
//! which also draws that box behind them.

use luna_ecs::{Entity, World, component};

use super::{Kid, Me};
use crate::draw::DrawList;
use crate::style::{DATA_STYLEBOX, StyleBox, value};
use crate::*;

component! {
    /// Lays every child over the node inside its `panel` style box's content margins and
    /// draws the box.
    pub struct UiPanelBox {}
}

/// The panel's style box insets: its minimum size and the offset of its content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panel {
    pub min: [f32; 2],
    pub offset: [f32; 2],
}

fn style_box(world: &World, e: Entity) -> Option<(Entity, StyleBox)> {
    let b = value(world, e, DATA_STYLEBOX, "panel").entity()?;
    Some((b, StyleBox::get(world, b)?))
}

impl Panel {
    pub fn of(world: &World, e: Entity) -> Panel {
        let b = style_box(world, e).map(|(_, b)| b);
        Panel {
            min: b.map_or([0.0; 2], |b| b.min_size()),
            offset: b.map_or([0.0; 2], |b| b.offset()),
        }
    }

    pub fn measure(&self, kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        let largest = |size: &dyn Fn(&Kid) -> [f32; 2]| {
            let m = kids
                .iter()
                .map(size)
                .fold([0.0f32; 2], |a, s| [a[0].max(s[0]), a[1].max(s[1])]);
            [m[0] + self.min[0], m[1] + self.min[1]]
        };
        (largest(&|k| k.bound_min()), largest(&|k| k.measure.desired))
    }

    pub fn slots(&self, size: [f32; 2], _: &Me, kids: &[Kid]) -> Vec<UiRect> {
        let slot = UiRect {
            position: self.offset,
            size: [size[0] - self.min[0], size[1] - self.min[1]],
        };
        vec![slot; kids.len()]
    }
}

/// What a panel container draws behind its own drawing: its style box over its rect.
pub(crate) fn drawing(world: &World, e: Entity) -> Vec<u8> {
    let (Some(_), Some((b, _))) = (world.get::<UiPanelBox>(e), style_box(world, e)) else {
        return vec![];
    };
    let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let mut l = DrawList::new();
    l.style_box(b, [0.0, 0.0, size[0], size[1]]);
    l.to_bytes()
}
