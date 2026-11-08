//! Arrangers: a node with an arranger component measures itself from its children and gives
//! each child a slot. Each arranger is a pure function ported from its Godot container,
//! rounding included.

pub mod box_container;
pub mod center;
pub mod panel;

pub use box_container::{ALIGN_BEGIN, ALIGN_CENTER, ALIGN_END, UiBox, add_spacer};
pub use center::UiCenter;
pub use panel::{Panel, UiPanelBox};

use luna_ecs::{Entity, World};

use crate::*;

/// What an arranger knows of one child.
#[derive(Clone, Copy, Debug)]
pub struct Kid {
    pub measure: UiMeasure,
    pub place: UiPlace,
}

impl Kid {
    /// The combined minimum capped by the maximum.
    pub fn bound_min(&self) -> [f32; 2] {
        let m = &self.measure;
        std::array::from_fn(|a| {
            if m.max[a] >= 0.0 {
                m.min[a].min(m.max[a])
            } else {
                m.min[a]
            }
        })
    }
}

/// The arranger of a node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arranger {
    Box(UiBox),
    Center(UiCenter),
    Panel(Panel),
}

impl Arranger {
    pub fn of(world: &World, e: Entity) -> Option<Arranger> {
        if let Some(&b) = world.get::<UiBox>(e) {
            let separation = match b.separation {
                s if s < 0 => style::value(world, e, style::DATA_CONSTANT, "separation").int(),
                s => s,
            };
            return Some(Arranger::Box(UiBox { separation, ..b }));
        }
        if world.get::<UiPanelBox>(e).is_some() {
            return Some(Arranger::Panel(Panel::of(world, e)));
        }
        world.get::<UiCenter>(e).map(|c| Arranger::Center(*c))
    }

    pub fn name(&self) -> &'static str {
        match self {
            Arranger::Box(_) => "box",
            Arranger::Center(_) => "center",
            Arranger::Panel(_) => "panel",
        }
    }

    /// How the arranger rounds, for explanations.
    pub fn rounding(&self) -> &'static str {
        match self {
            Arranger::Box(_) => {
                "box: child minimums are ceiled to whole pixels; expanding children share the \
                 free space by stretch ratio, truncated, with an error accumulator adding a pixel \
                 once it reaches 1; the last expanding child ends exactly at the box's end; the \
                 child is then fitted into its slot (not FILL: its desired size, centred with floor)"
            }
            Arranger::Center(_) => {
                "center: each child gets its minimum size at floor((size - minimum) / 2), or at \
                 floor(-minimum / 2) with use_top_left; the child is then fitted into that slot"
            }
            Arranger::Panel(_) => {
                "panel: every child gets the node's rect less the panel style box's content \
                 margins, unrounded; the child is then fitted into that slot"
            }
        }
    }

    /// Content minimum and desired size from the children.
    pub fn measure(&self, kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        match self {
            Arranger::Box(b) => b.measure(kids),
            Arranger::Center(c) => c.measure(kids),
            Arranger::Panel(p) => p.measure(kids),
        }
    }

    /// The slot of each child in a node of `size`.
    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        match self {
            Arranger::Box(b) => b.slots(size, me, kids),
            Arranger::Center(c) => c.slots(size, me, kids),
            Arranger::Panel(p) => p.slots(size, me, kids),
        }
    }
}

/// The arranging node's own state an arranger reads.
#[derive(Clone, Copy, Debug)]
pub struct Me {
    pub max: [f32; 2],
    pub propagate_max: bool,
    pub rtl: bool,
}

/// The children an arranger lays out: not top-level, not parts, visible.
pub fn arranged(world: &World, e: Entity) -> Vec<Entity> {
    let mut kids = tree::children(world, e);
    kids.retain(|&k| {
        let flags = world.get::<UiNode>(k).map_or(0, |n| n.flags);
        let visible = world.get::<UiCanvas>(k).is_none_or(|c| c.visible);
        flags & (NODE_TOP_LEVEL | NODE_PART) == 0 && visible
    });
    kids
}

pub(crate) fn kid(world: &World, e: Entity) -> Kid {
    Kid {
        measure: world.get::<UiMeasure>(e).copied().unwrap_or_default(),
        place: world.get::<UiPlace>(e).copied().unwrap_or_default(),
    }
}
