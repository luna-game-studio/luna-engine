//! Arrangers: a node with an arranger component measures itself from its children and gives
//! each child a slot. Each arranger is a pure function ported from its Godot container,
//! rounding included.

pub mod aspect;
pub mod box_container;
pub mod center;
pub mod flow;
pub mod grid;
pub mod margin;
pub mod panel;
pub mod split;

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
pub use split::{
    DRAGGER_HIDDEN, DRAGGER_HIDDEN_COLLAPSED, DRAGGER_VISIBLE, SPLIT_OFFSETS_BLOB, Split, UiSplit,
};

use luna_ecs::{Entity, Registry};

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
    Split(Split),
    Foldable(crate::widgets::foldable::Foldable),
    Dialog(crate::widgets::dialog::Dialog),
    TabBar(crate::widgets::tabs::Bar),
    TabContainer(crate::widgets::tab_container::Tc),
    Menu(crate::widgets::menu::Menu),
    Scroll(crate::widgets::scroll::Scroll),
    ItemList(crate::widgets::item_list::ItemList),
    GraphEdit(crate::widgets::graph::GraphEdit),
    GraphElement,
    GraphNode(crate::widgets::graph_node::GraphNode),
    GraphFrame(crate::widgets::graph_frame::GraphFrame),
}

/// The components [`Arranger::of`] arranges by, sorted: a node with none of them has no
/// arranger.
pub(crate) fn components(registry: &mut Registry) -> Vec<luna_ecs::ComponentId> {
    use crate::widgets::*;
    let mut ids = vec![
        registry.register::<menu::UiMenu>(),
        registry.register::<UiBox>(),
        registry.register::<UiPanelBox>(),
        registry.register::<UiMargin>(),
        registry.register::<UiFlow>(),
        registry.register::<UiGrid>(),
        registry.register::<UiAspect>(),
        registry.register::<UiSplit>(),
        registry.register::<foldable::UiFoldable>(),
        registry.register::<dialog::UiDialog>(),
        registry.register::<tabs::UiTabBar>(),
        registry.register::<tab_container::UiTabContainer>(),
        registry.register::<scroll::UiScroll>(),
        registry.register::<item_list::UiItemList>(),
        registry.register::<graph::UiGraphEdit>(),
        registry.register::<graph_node::UiGraphNode>(),
        registry.register::<graph_frame::UiGraphFrame>(),
        registry.register::<graph::UiGraphElement>(),
        registry.register::<UiCenter>(),
    ];
    ids.sort_unstable();
    ids
}

impl Arranger {
    pub fn of(registry: &Registry, e: Entity) -> Option<Arranger> {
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
        if let Some(s) = registry.get::<UiSplit>(e) {
            return Some(Arranger::Split(Split::of(registry, e, s)));
        }
        if let Some(f) = registry.get::<crate::widgets::foldable::UiFoldable>(e) {
            let f = crate::widgets::foldable::Foldable::of(registry, e, f);
            return Some(Arranger::Foldable(f));
        }
        if registry
            .get::<crate::widgets::dialog::UiDialog>(e)
            .is_some()
        {
            return Some(Arranger::Dialog(crate::widgets::dialog::Dialog::of(
                registry, e,
            )));
        }
        if registry.get::<crate::widgets::tabs::UiTabBar>(e).is_some() {
            return Some(Arranger::TabBar(crate::widgets::tabs::Bar::of(registry, e)));
        }
        if let Some(t) = registry.get::<crate::widgets::tab_container::UiTabContainer>(e) {
            let t = crate::widgets::tab_container::Tc::of(registry, e, t);
            return Some(Arranger::TabContainer(t));
        }
        if let Some(s) = registry.get::<crate::widgets::scroll::UiScroll>(e) {
            return Some(Arranger::Scroll(crate::widgets::scroll::Scroll::of(
                registry, e, s,
            )));
        }
        if let Some(l) = registry.get::<crate::widgets::item_list::UiItemList>(e) {
            let l = crate::widgets::item_list::ItemList::of(registry, e, l);
            return Some(Arranger::ItemList(l));
        }
        if let Some(g) = registry.get::<crate::widgets::graph::UiGraphEdit>(e) {
            let g = crate::widgets::graph::GraphEdit::of(registry, e, g);
            return Some(Arranger::GraphEdit(g));
        }
        if registry
            .get::<crate::widgets::graph_node::UiGraphNode>(e)
            .is_some()
        {
            let n = crate::widgets::graph_node::GraphNode::of(registry, e);
            return Some(Arranger::GraphNode(n));
        }
        if registry
            .get::<crate::widgets::graph_frame::UiGraphFrame>(e)
            .is_some()
        {
            let f = crate::widgets::graph_frame::GraphFrame::of(registry, e);
            return Some(Arranger::GraphFrame(f));
        }
        if registry
            .get::<crate::widgets::graph::UiGraphElement>(e)
            .is_some()
        {
            return Some(Arranger::GraphElement);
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
            Arranger::Split(_) => "split",
            Arranger::Foldable(_) => "foldable",
            Arranger::Dialog(_) => "dialog",
            Arranger::TabBar(_) => "tab_bar",
            Arranger::TabContainer(_) => "tab_container",
            Arranger::Menu(_) => "menu",
            Arranger::Scroll(_) => "scroll",
            Arranger::ItemList(_) => "item_list",
            Arranger::GraphEdit(_) => "graph_edit",
            Arranger::GraphElement => "graph_element",
            Arranger::GraphNode(_) => "graph_node",
            Arranger::GraphFrame(_) => "graph_frame",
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
            Arranger::Split(_) => {
                "split: child minimums and the node's length are truncated to whole pixels; \
                 expanding children share the free space by stretch ratio, truncated, with an \
                 error accumulator adding a pixel once it reaches 1, to give each bar its default \
                 position; the bar sits at default + offset clamped to whole-pixel ranges; the \
                 child is then fitted between its bars"
            }
            Arranger::Foldable(_) => {
                "foldable: every child gets the node's rect less the title bar and the panel \
                 style box's content margins, unrounded; the child is then fitted into that slot"
            }
            Arranger::Dialog(_) => {
                "dialog: every child gets the node's rect less the panel style box's margins, the \
                 button row's minimum height and buttons_separation, unrounded; the child is then \
                 fitted into that slot"
            }
            Arranger::TabBar(_) => {
                "tab_bar: tab widths are whole pixels from the tab styles, icons, buttons and \
                 title widths; each tab's label gets its title rect"
            }
            Arranger::TabContainer(_) => {
                "tab_container: every page gets the node's rect less the header and the panel \
                 style box's content margins, unrounded; the child is then fitted into that slot"
            }
            Arranger::Menu(_) => {
                "menu: each shown item gets a row as wide as the inside of the panel style box \
                 and as tall as its height plus the separation, unrounded; the minimum height \
                 is ceiled"
            }
            Arranger::Scroll(_) => {
                "scroll: every child gets its minimum size (the view's along an expanding axis) at \
                 the margins less the scroll position, floored; the room of the vertical bar is \
                 truncated to whole pixels; the child is then fitted into that slot"
            }
            Arranger::ItemList(_) => {
                "item_list: items keep their minimum (row heights and the content width \
                 truncated to whole pixels), placed at the panel offset less the scroll position \
                 (whole pixels); in one column an item reaches the list's end"
            }
            Arranger::GraphEdit(_) => {
                "graph_edit: each element gets its size (at least its minimum) at its offset times \
                 the zoom less the scroll offset, unrounded; other children are placed by their \
                 anchors"
            }
            Arranger::GraphElement => {
                "graph_element: the minimum is the largest child minimum in whole pixels; every \
                 child gets the element's whole rect"
            }
            Arranger::GraphNode(_) => {
                "graph_node: child minimums are truncated to whole pixels; children stack below the \
                 title bar with the separation, expanding ones sharing the free height by stretch \
                 ratio, truncated, the last one reaching the panel's bottom"
            }
            Arranger::GraphFrame(_) => {
                "graph_frame: child minimums are truncated to whole pixels; every child gets the \
                 panel below the title bar, unrounded"
            }
        }
    }

    /// Content minimum and desired size from the children, in a node of `size`.
    pub fn measure(&self, size: [f32; 2], kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        match self {
            Arranger::Box(b) => b.measure(kids),
            Arranger::Center(c) => c.measure(kids),
            Arranger::Panel(p) => p.measure(kids),
            Arranger::Margin(m) => m.measure(kids),
            Arranger::Aspect(a) => a.measure(kids),
            Arranger::Grid(g) => g.measure(kids),
            Arranger::Flow(f) => f.measure(size, kids),
            Arranger::Split(s) => s.measure(kids),
            Arranger::Foldable(f) => f.measure(kids),
            Arranger::Dialog(d) => d.measure(kids),
            Arranger::TabBar(b) => crate::widgets::tabs::measure(b, size),
            Arranger::TabContainer(t) => t.measure(kids),
            Arranger::Menu(m) => m.measure(),
            Arranger::Scroll(s) => s.measure(size, kids),
            Arranger::ItemList(l) => l.measure(size, kids),
            Arranger::GraphEdit(g) => g.measure(),
            Arranger::GraphElement => crate::widgets::graph::element_measure(kids),
            Arranger::GraphNode(n) => n.measure(kids),
            Arranger::GraphFrame(f) => f.measure(kids),
        }
    }

    /// The slot of each child in a node of `size`.
    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        match self {
            Arranger::Box(b) => b.slots(size, me, kids),
            Arranger::Center(c) => c.slots(size, me, kids),
            Arranger::Panel(p) => p.slots(size, me, kids),
            Arranger::Margin(m) => m.slots(size, me, kids),
            Arranger::Aspect(a) => a.slots(size, me, kids),
            Arranger::Grid(g) => g.slots(size, me, kids),
            Arranger::Flow(f) => f.slots(size, me, kids),
            Arranger::Split(s) => s.slots(size, me, kids),
            Arranger::Foldable(f) => f.slots(size, me, kids),
            Arranger::Dialog(d) => d.slots(size, me, kids),
            Arranger::TabBar(_) => vec![UiRect::default(); kids.len()],
            Arranger::TabContainer(t) => t.slots(size, kids),
            Arranger::Menu(m) => m.slots(size, me, kids),
            Arranger::Scroll(s) => s.slots(size, me, kids),
            Arranger::ItemList(l) => l.slots(size, me, kids),
            Arranger::GraphEdit(g) => g.slots(size, me, kids),
            Arranger::GraphElement => vec![
                UiRect {
                    position: [0.0; 2],
                    size
                };
                kids.len()
            ],
            Arranger::GraphNode(n) => n.slots(size, me, kids),
            Arranger::GraphFrame(f) => f.slots(size, kids),
        }
    }

    /// The axis along which the node's size changes its measure (a flow's lines).
    pub fn wraps_along(&self) -> Option<usize> {
        match self {
            Arranger::Flow(f) => Some(f.axis()),
            Arranger::ItemList(_) => Some(0),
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
            Arranger::Foldable(f) => f.inner_less(),
            Arranger::TabContainer(t) => t.inner_less(),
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

    /// Each child's slot and the maximum it gets. The slots are computed with each child's
    /// maximum taken from the inner maximum (before per-child shrinking), as Godot's sort does.
    pub fn sort(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<(UiRect, [f32; 2])> {
        let inner = self.inner_max(me);
        let kids: Vec<Kid> = kids
            .iter()
            .map(|k| Kid {
                measure: UiMeasure {
                    max: min_max(k.place.max_size, inner),
                    ..k.measure
                },
                place: k.place,
            })
            .collect();
        let slots = self.slots(size, me, &kids);
        let maxes = self.kid_maxes(me, &slots);
        slots.into_iter().zip(maxes).collect()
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
pub fn arranged(registry: &Registry, e: Entity) -> Vec<Entity> {
    let mut kids = tree::children(registry, e);
    kids.retain(|&k| {
        let flags = registry.get::<UiNode>(k).map_or(0, |n| n.flags);
        let visible = registry.get::<UiCanvas>(k).is_none_or(|c| c.visible);
        flags & (NODE_TOP_LEVEL | NODE_PART) == 0 && visible
    });
    kids
}

pub(crate) fn kid(registry: &Registry, e: Entity) -> Kid {
    Kid {
        measure: registry.get::<UiMeasure>(e).copied().unwrap_or_default(),
        place: registry.get::<UiPlace>(e).copied().unwrap_or_default(),
    }
}
