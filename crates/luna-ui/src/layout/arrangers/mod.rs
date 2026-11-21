//! Arrangers: a node with an arranger component measures itself from its children and gives
//! each child a slot. Built-in arrangers are ports of their Godot containers, including rounding.
//! Registered arrangers use the same measure and slot passes.

pub mod aspect;
pub mod box_container;
pub mod center;
pub mod flow;
pub mod grid;
pub mod margin;
pub mod panel;

pub use aspect::{
    STRETCH_COVER, STRETCH_FIT, STRETCH_HEIGHT_CONTROLS_WIDTH, STRETCH_WIDTH_CONTROLS_HEIGHT,
    UiAspect,
};
pub use box_container::{ALIGN_BEGIN, ALIGN_CENTER, ALIGN_END, UiBox, add_spacer};
pub use center::UiCenter;
pub use flow::{
    Flow, LAST_WRAP_BEGIN, LAST_WRAP_CENTER, LAST_WRAP_END, LAST_WRAP_INHERIT, UiFlow, flow_lines,
};
pub use grid::{Grid, UiGrid};
pub use margin::{Margin, UiMargin};
pub use panel::{Panel, UiPanelBox};

use luna_ecs::{Entity, Registry};

use super::extensions::{self, ArrangerChild};
use super::valid_size;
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

/// The per-axis largest of `size` over the children.
pub(crate) fn largest(kids: &[Kid], size: impl Fn(&Kid) -> [f32; 2]) -> [f32; 2] {
    kids.iter()
        .map(size)
        .fold([0.0f32; 2], |a, s| [a[0].max(s[0]), a[1].max(s[1])])
}

/// The smaller of two maximum sizes where a negative value is no maximum.
pub(crate) fn min_max(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    std::array::from_fn(|i| match (a[i] < 0.0, b[i] < 0.0) {
        (true, _) => b[i].max(-1.0),
        (_, true) => a[i],
        _ => a[i].min(b[i]),
    })
}

/// The arranger of a node.
#[derive(Clone, Debug, PartialEq)]
pub enum Arranger {
    Box(UiBox),
    Center(UiCenter),
    Panel(Panel),
    Margin(Margin),
    Aspect(UiAspect),
    Grid(Grid),
    Flow(Flow),
    Menu(crate::widgets::menu::Menu),
    Scroll(crate::widgets::scroll::Scroll),
    Registered(u32),
}

/// The components [`Arranger::of`] arranges by, sorted: a node with none of them has no
/// arranger.
pub(crate) fn components(registry: &mut Registry) -> Vec<luna_ecs::ComponentId> {
    use crate::widgets::*;
    let mut ids = vec![
        registry.register::<UiArranger>(),
        registry.register::<menu::UiMenu>(),
        registry.register::<UiBox>(),
        registry.register::<UiPanelBox>(),
        registry.register::<UiMargin>(),
        registry.register::<UiFlow>(),
        registry.register::<UiGrid>(),
        registry.register::<UiAspect>(),
        registry.register::<scroll::UiScroll>(),
        registry.register::<UiCenter>(),
    ];
    ids.sort_unstable();
    ids
}

impl Arranger {
    pub fn of(registry: &Registry, e: Entity) -> Option<Arranger> {
        if let Some(a) = registry.get::<UiArranger>(e)
            && extensions::arranger(registry, a.arranger).is_some()
        {
            return Some(Arranger::Registered(a.arranger));
        }
        if registry.get::<crate::widgets::menu::UiMenu>(e).is_some() {
            return Some(Arranger::Menu(crate::widgets::menu::Menu::of(registry, e)));
        }
        if let Some(&b) = registry.get::<UiBox>(e) {
            let separation = match b.separation {
                s if s < 0 => style::value(registry, e, style::DATA_CONSTANT, "separation").int(),
                s => s,
            };
            return Some(Arranger::Box(UiBox { separation, ..b }));
        }
        if registry.get::<UiPanelBox>(e).is_some() {
            return Some(Arranger::Panel(Panel::of(registry, e)));
        }
        if registry.get::<UiMargin>(e).is_some() {
            return Some(Arranger::Margin(Margin::of(registry, e)));
        }
        if let Some(f) = registry.get::<UiFlow>(e) {
            return Some(Arranger::Flow(Flow::of(registry, e, f)));
        }
        if let Some(g) = registry.get::<UiGrid>(e) {
            return Some(Arranger::Grid(Grid::of(registry, e, g)));
        }
        if let Some(&a) = registry.get::<UiAspect>(e) {
            return Some(Arranger::Aspect(a));
        }
        if let Some(s) = registry.get::<crate::widgets::scroll::UiScroll>(e) {
            return Some(Arranger::Scroll(crate::widgets::scroll::Scroll::of(
                registry, e, s,
            )));
        }
        registry.get::<UiCenter>(e).map(|c| Arranger::Center(*c))
    }

    pub fn name(&self) -> &'static str {
        match self {
            Arranger::Box(_) => "box",
            Arranger::Center(_) => "center",
            Arranger::Panel(_) => "panel",
            Arranger::Margin(_) => "margin",
            Arranger::Aspect(_) => "aspect",
            Arranger::Grid(_) => "grid",
            Arranger::Flow(_) => "flow",
            Arranger::Menu(_) => "menu",
            Arranger::Scroll(_) => "scroll",
            Arranger::Registered(_) => "registered",
        }
    }

    /// The children this arranger places, in tree order.
    pub fn children(&self, registry: &Registry, e: Entity) -> Vec<Entity> {
        match self {
            Arranger::Registered(_) => selected(registry, e, NODE_TOP_LEVEL),
            _ => arranged(registry, e),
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
            Arranger::Margin(_) => {
                "margin: every child gets the node's rect less the margin constants, its size \
                 truncated to whole pixels; the child is then fitted into that slot"
            }
            Arranger::Aspect(_) => {
                "aspect: each child gets a box of the ratio scaled by the stretch mode, at least \
                 its minimum, offset by (size - box) × alignment, all unrounded; the child is \
                 then fitted into that box"
            }
            Arranger::Grid(_) => {
                "grid: child minimums are truncated to whole pixels; expanded columns and rows \
                 share the free space truncated, the first ones taking a leftover pixel each; \
                 the child is then fitted into its cell"
            }
            Arranger::Flow(_) => {
                "flow: child minimums are truncated to whole pixels; each line's expanding \
                 children share its free space by stretch ratio, truncated, with no remainder \
                 pass; the alignment offset is truncated; the child is then fitted into its slot"
            }
            Arranger::Menu(_) => {
                "menu: each shown item gets a row as wide as the inside of the panel style box \
                 and as tall as its height plus the separation, unrounded; the minimum height \
                 is ceiled"
            }
            Arranger::Registered(_) => "the registered arranger supplies each child slot",
            Arranger::Scroll(_) => {
                "scroll: every child gets its minimum size (the view's along an expanding axis) at \
                 the margins less the scroll position, floored; the room of the vertical bar is \
                 truncated to whole pixels; the child is then fitted into that slot"
            }
        }
    }

    pub(crate) fn measure_node(
        &self,
        registry: &Registry,
        node: Entity,
        size: [f32; 2],
        children: &[Entity],
    ) -> ([f32; 2], [f32; 2]) {
        if let Arranger::Registered(name) = self {
            let Some(f) = extensions::arranger(registry, *name) else {
                return Default::default();
            };
            let kids: Vec<_> = children
                .iter()
                .map(|&entity| ArrangerChild {
                    entity,
                    kid: kid(registry, entity),
                })
                .collect();
            return f
                .measure(registry, node, size, kids)
                .filter(|(min, desired)| valid_size(*min) && valid_size(*desired))
                .unwrap_or_default();
        }
        let kids: Vec<_> = children.iter().map(|&e| kid(registry, e)).collect();
        self.measure(size, &kids)
    }

    /// A built-in arranger's content minimum and desired size. For a UI node,
    /// including registered arrangers, use [`super::content_min`].
    pub fn measure(&self, size: [f32; 2], kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        match self {
            Arranger::Box(b) => b.measure(kids),
            Arranger::Center(c) => c.measure(kids),
            Arranger::Panel(p) => p.measure(kids),
            Arranger::Margin(m) => m.measure(kids),
            Arranger::Aspect(a) => a.measure(kids),
            Arranger::Grid(g) => g.measure(kids),
            Arranger::Flow(f) => f.measure(size, kids),
            Arranger::Menu(m) => m.measure(),
            Arranger::Scroll(s) => s.measure(size, kids),
            Arranger::Registered(_) => Default::default(),
        }
    }

    /// A built-in arranger's slot for each child in a node of `size`.
    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        match self {
            Arranger::Box(b) => b.slots(size, me, kids),
            Arranger::Center(c) => c.slots(size, me, kids),
            Arranger::Panel(p) => p.slots(size, me, kids),
            Arranger::Margin(m) => m.slots(size, me, kids),
            Arranger::Aspect(a) => a.slots(size, me, kids),
            Arranger::Grid(g) => g.slots(size, me, kids),
            Arranger::Flow(f) => f.slots(size, me, kids),
            Arranger::Menu(m) => m.slots(size, me, kids),
            Arranger::Scroll(s) => s.slots(size, me, kids),
            Arranger::Registered(_) => Vec::new(),
        }
    }

    /// The axis along which the node's size changes its measure (a flow's lines).
    pub fn wraps_along(&self) -> Option<usize> {
        match self {
            Arranger::Flow(f) => Some(f.axis()),
            _ => None,
        }
    }

    /// The maximum every child gets from the node before any per-child shrinking: none unless
    /// the node propagates its maximum, else its maximum less its insets (Godot's inner combined
    /// maximum, where an inset larger than the maximum leaves no maximum).
    pub fn inner_max(&self, me: &Me) -> [f32; 2] {
        if !me.propagate_max {
            return [-1.0; 2];
        }
        let less = match self {
            Arranger::Margin(m) => m.total(),
            Arranger::Panel(p) => p.min,
            Arranger::Scroll(s) => s.inner_less(),
            // A grid passes its maximum in whole pixels.
            Arranger::Grid(_) => return me.max.map(|v| (v as i32) as f32),
            _ => [0.0; 2],
        };
        std::array::from_fn(|a| (me.max[a] - less[a]).min(me.max[a]).max(-1.0))
    }

    /// The maximum each child gets from the node, given the children's `slots`: the inner
    /// maximum, which a box shrinks along its axis by the space before each child.
    fn kid_maxes(&self, me: &Me, slots: &[UiRect]) -> Vec<[f32; 2]> {
        let inner = self.inner_max(me);
        match self {
            Arranger::Box(b) if me.propagate_max && me.max[b.axis()] >= 0.0 => {
                let main = b.axis();
                let mut out = vec![inner; slots.len()];
                let mut acc = 0.0;
                for i in b.visual_order(slots.len(), me.rtl) {
                    out[i][main] = (inner[main] - acc).max(0.0);
                    acc += slots[i].size[main] + b.separation as f32;
                }
                out
            }
            Arranger::Grid(g) if me.propagate_max => {
                let cols = g.columns as usize;
                let mut acc = [0.0f32; 2];
                let mut out = Vec::with_capacity(slots.len());
                for (i, s) in slots.iter().enumerate() {
                    out.push(std::array::from_fn(|a| match inner[a] {
                        m if m >= 0.0 => (m - acc[a]).max(0.0),
                        m => m,
                    }));
                    if i % cols == cols - 1 {
                        acc = [0.0, acc[1] + s.size[1] + g.sep[1] as f32];
                    } else {
                        acc[0] += s.size[0] + g.sep[0] as f32;
                    }
                }
                out
            }
            _ => vec![inner; slots.len()],
        }
    }

    /// Each built-in slot and the maximum it receives. The slot uses the inner maximum
    /// before the arranger applies any rule that gives individual children a smaller one.
    pub fn sort(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<(UiRect, [f32; 2])> {
        let inner = self.inner_max(me);
        let kids: Vec<_> = kids.iter().map(|&k| with_inner_max(k, inner)).collect();
        let slots = self.slots(size, me, &kids);
        let maxes = self.kid_maxes(me, &slots);
        slots.into_iter().zip(maxes).collect()
    }

    pub(crate) fn sort_node(
        &self,
        registry: &Registry,
        node: Entity,
        size: [f32; 2],
        me: &Me,
        entities: &[Entity],
        kids: &[Kid],
    ) -> Vec<(UiRect, [f32; 2])> {
        let Arranger::Registered(name) = self else {
            return self.sort(size, me, kids);
        };
        let Some(f) = extensions::arranger(registry, *name) else {
            return Vec::new();
        };
        let inner = self.inner_max(me);
        let inputs = entities
            .iter()
            .zip(kids)
            .map(|(&entity, &kid)| ArrangerChild {
                entity,
                kid: with_inner_max(kid, inner),
            })
            .collect();
        let Some(slots) = f.slots(registry, node, size, me, inputs) else {
            return Vec::new();
        };
        let valid = |r: &UiRect| r.position.iter().all(|p| p.is_finite()) && valid_size(r.size);
        if slots.len() != kids.len() || !slots.iter().all(valid) {
            return Vec::new();
        }
        slots.into_iter().map(|r| (r, inner)).collect()
    }
}

fn with_inner_max(mut child: Kid, inner: [f32; 2]) -> Kid {
    child.measure.max = min_max(child.place.max_size, inner);
    child
}

/// The arranging node's own state an arranger reads.
#[derive(Clone, Copy, Debug)]
pub struct Me {
    pub max: [f32; 2],
    pub propagate_max: bool,
    pub rtl: bool,
}

/// The children a built-in arranger lays out: visible ordinary children.
pub fn arranged(registry: &Registry, e: Entity) -> Vec<Entity> {
    selected(registry, e, NODE_TOP_LEVEL | NODE_PART)
}

fn selected(registry: &Registry, e: Entity, exclude: u32) -> Vec<Entity> {
    let mut kids = tree::children(registry, e);
    kids.retain(|&k| {
        let flags = registry.get::<UiNode>(k).map_or(0, |n| n.flags);
        let visible = registry.get::<UiCanvas>(k).is_none_or(|c| c.visible);
        flags & exclude == 0 && visible
    });
    kids
}

pub(crate) fn kid(registry: &Registry, e: Entity) -> Kid {
    Kid {
        measure: registry.get::<UiMeasure>(e).copied().unwrap_or_default(),
        place: registry.get::<UiPlace>(e).copied().unwrap_or_default(),
    }
}
