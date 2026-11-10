//! Graph frames (`graph_frame`, Godot's GraphFrame): titled background elements of a graph
//! edit that group the elements attached to them.
//!
//! An element's frame is `UiGraphElement::frame` (frames nest). A frame with attached elements
//! fits around them before each layout: their graph rect grown by `autoshrink_margin` (on top
//! by at least the title bar), exactly with `autoshrink_enabled`, else only growing; a change
//! emits `frame_rect_changed` from the graph edit. Dragging a frame moves its elements. Only
//! the title bar, a `drag_margin` band along the edges and the resizer take the pointer; the
//! inside is the canvas's.

use luna_ecs::{Entity, Registry, component};

use crate::draw::DrawList;
use crate::layout::arrangers::Kid;
use crate::layout::arrangers::split::texture_size;
use crate::style::{DATA_COLOR, DATA_ICON, DATA_STYLEBOX, StyleBox, UiStyleBoxFlat, value};
use crate::widgets::graph::{
    UiGraphElement, element_of, graph_elements, graph_of, put, resizer_size,
    set_position_offset_by, size_of,
};
use crate::widgets::graph_node::graph_node_titlebar;
use crate::*;

component! {
    /// A graph frame: fits around its attached elements with `autoshrink_margin` around them
    /// (with `autoshrink_enabled` exactly, else only growing); the pointer takes it by its
    /// title bar, its resizer or a `drag_margin` band along its edges. With
    /// `tint_color_enabled` its body is `tint_color`.
    pub struct UiGraphFrame {
        #[color(srgb)] pub tint_color: [f32; 4],
        pub autoshrink_margin: i32,
        pub drag_margin: i32,
        pub autoshrink_enabled: bool,
        pub tint_color_enabled: bool,
    }
}

impl Default for UiGraphFrame {
    fn default() -> Self {
        UiGraphFrame {
            tint_color: [0.3, 0.3, 0.3, 0.75],
            autoshrink_margin: 40,
            drag_margin: 16,
            autoshrink_enabled: true,
            tint_color_enabled: false,
        }
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiGraphFrame>();
}

/// Defines the kind `graph_frame` when it is missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "graph_frame", "GraphFrame") {
        registry.insert(e, super::graph::element_defaults());
        registry.insert(e, (UiGraphFrame::default(),));
    }
}

/// The theme items a graph frame reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    registry
        .get::<UiGraphFrame>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_STYLEBOX, "panel"),
                (DATA_STYLEBOX, "panel_selected"),
                (DATA_STYLEBOX, "titlebar"),
                (DATA_STYLEBOX, "titlebar_selected"),
                (DATA_ICON, "resizer"),
                (DATA_COLOR, "resizer_color"),
            ]
        })
}

fn margins(registry: &Registry, e: Entity, name: &str) -> [f32; 4] {
    let b = value(registry, e, DATA_STYLEBOX, name).entity();
    let sb = b.and_then(|b| StyleBox::get(registry, b));
    std::array::from_fn(|s| sb.map_or(0.0, |sb| sb.margin(s)))
}

fn min_of(m: [f32; 4]) -> [f32; 2] {
    [m[0] + m[2], m[1] + m[3]]
}

fn whole(s: [f32; 2]) -> [f32; 2] {
    s.map(|v| (v as i32) as f32)
}

/// What a graph frame's layout reads: its boxes' margins and its title bar's sizes.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphFrame {
    /// The `panel` and `titlebar` boxes' margins (left, top, right, bottom).
    pub panel: [f32; 4],
    pub titlebar: [f32; 4],
    /// The title-bar row's minimum and desired sizes, in whole pixels.
    pub title: [f32; 2],
    pub title_desired: [f32; 2],
}

impl GraphFrame {
    pub fn of(registry: &Registry, f: Entity) -> GraphFrame {
        let row = graph_node_titlebar(registry, f).and_then(|r| registry.get::<UiMeasure>(r));
        GraphFrame {
            panel: margins(registry, f, "panel"),
            titlebar: margins(registry, f, "titlebar"),
            title: whole(row.map_or([0.0; 2], |m| m.min)),
            title_desired: whole(row.map_or([0.0; 2], |m| m.desired)),
        }
    }

    fn size(&self, kids: &[Kid], desired: bool) -> [f32; 2] {
        let title = if desired {
            self.title_desired
        } else {
            self.title
        };
        let (tb, pm) = (min_of(self.titlebar), min_of(self.panel));
        let mut min = [title[0] + tb[0], title[1] + tb[1]];
        for k in kids {
            let s = whole(if desired {
                k.measure.desired
            } else {
                k.bound_min()
            });
            min[0] = min[0].max(s[0] + pm[0]);
            min[1] += s[1];
        }
        min[1] += pm[1];
        min
    }

    /// Godot's minimum: the title bar over the children's heights inside the panel.
    pub fn measure(&self, kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        (self.size(kids, false), self.size(kids, true))
    }

    /// Godot's `_resort`: every child fills the panel below the title bar.
    pub fn slots(&self, size: [f32; 2], kids: &[Kid]) -> Vec<UiRect> {
        let (tb, pm) = (min_of(self.titlebar), min_of(self.panel));
        let top = self.title[1] + tb[1];
        let rect = UiRect {
            position: [self.panel[0], self.panel[1] + top],
            size: [size[0] - pm[0], size[1] - pm[1] - top],
        };
        vec![rect; kids.len()]
    }
}

/// The rect of graph frame `f`'s title-bar row in a frame of `size`, for layout.
pub(crate) fn place_parts(
    registry: &Registry,
    f: Entity,
    g: &GraphFrame,
    size: [f32; 2],
) -> Vec<(Entity, UiRect)> {
    let Some(row) = graph_node_titlebar(registry, f) else {
        return vec![];
    };
    let tb = min_of(g.titlebar);
    vec![(
        row,
        UiRect {
            position: [g.titlebar[0], g.titlebar[1]],
            size: [size[0] - tb[0], g.title[1]],
        },
    )]
}

/// The height of graph frame `f`'s title bar with its box.
fn title_height(registry: &Registry, f: Entity) -> f32 {
    let g = GraphFrame::of(registry, f);
    g.title[1] + min_of(g.titlebar)[1]
}

/// Godot's `GraphFrame::has_point` for `p` in frame `e`'s space: its resizer, title bar and
/// a `drag_margin` band along its edges; `None` for a node that is no frame.
pub(crate) fn has_point(registry: &Registry, e: Entity, p: [f32; 2]) -> Option<bool> {
    let f = registry.get::<UiGraphFrame>(e)?;
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let rs = resizer_size(registry, e);
    let inside = |r: [f32; 4]| super::graph_connect::contains(r, p);
    let m = f.drag_margin as f32;
    Some(
        inside([size[0] - rs[0], size[1] - rs[1], rs[0], rs[1]])
            || inside([0.0, 0.0, size[0], title_height(registry, e)])
            || (inside([0.0, 0.0, size[0], size[1]])
                && !inside([m, m, size[0] - 2.0 * m, size[1] - 2.0 * m])),
    )
}

fn frame_of(registry: &Registry, f: Entity) -> Result<(), String> {
    (registry.get::<UiGraphFrame>(f).is_some() && registry.get::<UiNode>(f).is_some())
        .then_some(())
        .ok_or_else(|| format!("entity {} is no graph frame", f.to_bits()))
}

/// The frame graph element `e` is attached to (Godot's `get_element_frame`).
pub fn graph_element_frame(registry: &Registry, e: Entity) -> Option<Entity> {
    registry.get::<UiGraphElement>(e).and_then(|el| el.frame)
}

/// The elements attached to graph frame `f`, in child order (Godot's
/// `get_attached_nodes_of_frame`).
pub fn graph_frame_elements(registry: &Registry, f: Entity) -> Vec<Entity> {
    let Some(g) = graph_of(registry, f) else {
        return vec![];
    };
    graph_elements(registry, g)
        .into_iter()
        .filter(|&e| e != f && graph_element_frame(registry, e) == Some(f))
        .collect()
}

/// The elements attached to frame `f` of graph edit `g`, and to frames attached to it.
pub(crate) fn attached_deep(registry: &Registry, g: Entity, f: Entity) -> Vec<Entity> {
    if registry.get::<UiGraphFrame>(f).is_none() {
        return vec![];
    }
    let mut out = Vec::new();
    let mut todo = vec![f];
    while let Some(x) = todo.pop() {
        for e in graph_elements(registry, g) {
            if graph_element_frame(registry, e) == Some(x) && e != f && !out.contains(&e) {
                out.push(e);
                todo.push(e);
            }
        }
    }
    out
}

/// Attaches graph element `e` to graph frame `f` of the same graph edit, which fits around
/// it (Godot's `attach_graph_element_to_frame`). An error when either is missing, they are
/// the same, they are in different graph edits or `f` is attached to `e`.
pub fn attach_graph_element_to_frame(
    registry: &mut Registry,
    e: Entity,
    f: Entity,
) -> Result<(), String> {
    let el = element_of(registry, e)?;
    frame_of(registry, f)?;
    let g = graph_of(registry, e).ok_or("the element is in no graph edit")?;
    if e == f {
        return Err("a frame cannot hold itself".into());
    }
    if graph_of(registry, f) != Some(g) {
        return Err("the frame is in another graph edit".into());
    }
    if attached_deep(registry, g, e).contains(&f) {
        return Err("the frame is attached to the element".into());
    }
    put(
        registry,
        e,
        UiGraphElement {
            frame: Some(f),
            ..el
        },
    );
    fit_up(registry, g, f, events::CAUSE_API);
    Ok(())
}

/// Detaches graph element `e` from its frame, which fits again (Godot's
/// `detach_graph_element_from_frame`); nothing when it has none.
pub fn detach_graph_element_from_frame(registry: &mut Registry, e: Entity) -> Result<(), String> {
    let el = element_of(registry, e)?;
    let Some(f) = el.frame else { return Ok(()) };
    put(registry, e, UiGraphElement { frame: None, ..el });
    if let Some(g) = graph_of(registry, f).filter(|_| registry.get::<UiGraphFrame>(f).is_some()) {
        fit_up(registry, g, f, events::CAUSE_API);
    }
    Ok(())
}

/// An element's size in graph units: its size, at least as last laid out.
fn element_size(registry: &Registry, e: Entity) -> [f32; 2] {
    let own = registry
        .get::<UiGraphElement>(e)
        .map_or([0.0; 2], |el| el.size);
    let laid = size_of(registry, e);
    [own[0].max(laid[0]), own[1].max(laid[1])]
}

/// Godot's `_compute_shrinked_frame_rect`: the attached elements' graph rect grown by the
/// margin (on top by at least the title bar); `None` without attached elements.
fn shrinked(registry: &Registry, f: Entity) -> Option<([f32; 2], [f32; 2])> {
    let attached = graph_frame_elements(registry, f);
    if attached.is_empty() {
        return None;
    }
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for e in attached {
        let o = registry.get::<UiGraphElement>(e).unwrap().position_offset;
        let s = element_size(registry, e);
        for a in 0..2 {
            lo[a] = lo[a].min(o[a]);
            hi[a] = hi[a].max(o[a] + s[a]);
        }
    }
    let m = registry
        .get::<UiGraphFrame>(f)
        .map_or(0, |f| f.autoshrink_margin) as f32;
    let top = m.max(title_height(registry, f));
    Some(([lo[0] - m, lo[1] - top], [hi[0] + m, hi[1] + m]))
}

/// The smallest size frame `e` may be resized to: when it does not shrink to its elements,
/// as far as they reach from its offset.
pub(crate) fn content_min(registry: &Registry, e: Entity) -> Option<[f32; 2]> {
    let f = registry.get::<UiGraphFrame>(e)?;
    if f.autoshrink_enabled {
        return None;
    }
    let (_, hi) = shrinked(registry, e)?;
    let o = registry.get::<UiGraphElement>(e)?.position_offset;
    Some([hi[0] - o[0], hi[1] - o[1]])
}

/// Godot's `_update_graph_frame` without the walk up: frame `f` of graph edit `g` fits its
/// attached elements; a change emits `frame_rect_changed` (`item` the frame, `f0..f3` its
/// offset and size).
fn fit(registry: &mut Registry, g: Entity, f: Entity, cause: u32) {
    let Some((mut lo, mut hi)) = shrinked(registry, f) else {
        return;
    };
    let el = *registry.get::<UiGraphElement>(f).unwrap();
    let autoshrink = registry
        .get::<UiGraphFrame>(f)
        .is_some_and(|f| f.autoshrink_enabled);
    if !autoshrink {
        let size = element_size(registry, f);
        for a in 0..2 {
            lo[a] = lo[a].min(el.position_offset[a]);
            hi[a] = hi[a].max(el.position_offset[a] + size[a]);
        }
    }
    let size = [hi[0] - lo[0], hi[1] - lo[1]];
    if lo == el.position_offset && size == el.size {
        return;
    }
    set_position_offset_by(registry, f, lo, cause);
    let el = *registry.get::<UiGraphElement>(f).unwrap();
    put(registry, f, UiGraphElement { size, ..el });
    let mut ev = events::event(registry, "frame_rect_changed", cause, g);
    ev.item = Some(f);
    ev.f = [lo[0], lo[1], size[0], size[1]].map(|v| v as f64);
    events::emit(registry, ev, &[]);
}

/// Frame `f` and the frames holding it fit their elements, innermost first.
fn fit_up(registry: &mut Registry, g: Entity, f: Entity, cause: u32) {
    let mut x = Some(f);
    let mut guard = 0;
    while let Some(fr) = x.filter(|&fr| registry.get::<UiGraphFrame>(fr).is_some()) {
        fit(registry, g, fr, cause);
        x = graph_element_frame(registry, fr);
        guard += 1;
        if guard > 64 {
            break;
        }
    }
}

/// Every frame of graph edit `g` fits its elements, the innermost first.
pub(crate) fn fit_all(registry: &mut Registry, g: Entity) {
    let mut frames: Vec<Entity> = graph_elements(registry, g)
        .into_iter()
        .filter(|&e| registry.get::<UiGraphFrame>(e).is_some())
        .collect();
    frames.sort_by_key(|&f| std::cmp::Reverse(super::graph::frame_depth(registry, f)));
    for f in frames {
        fit(registry, g, f, events::CAUSE_API);
    }
}

/// Whether node `e` draws as a graph frame.
pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiGraphFrame>(e).is_some()
}

/// Godot's `lightened`: each channel `amount` of the way to white.
fn lightened(c: [f32; 4], amount: f32) -> [f32; 4] {
    [
        c[0] + (1.0 - c[0]) * amount,
        c[1] + (1.0 - c[1]) * amount,
        c[2] + (1.0 - c[2]) * amount,
        c[3],
    ]
}

/// What a graph frame draws under its children: its body box below the title bar (tinted
/// while `tint_color_enabled`, its border then the tint lightened unless selected), the title
/// bar box (the `_selected` boxes while selected) and the resizer while it can be resized.
pub(crate) fn drawing(registry: &Registry, f: Entity) -> Vec<u8> {
    let (Some(fr), Some(_)) = (registry.get::<UiGraphFrame>(f), registry.get::<UiNode>(f)) else {
        return vec![];
    };
    let el = registry
        .get::<UiGraphElement>(f)
        .copied()
        .unwrap_or_default();
    let size = registry.get::<UiRect>(f).map_or([0.0; 2], |r| r.size);
    let th = title_height(registry, f);
    let pick = |plain: &str, selected: &str| {
        let name = if el.selected { selected } else { plain };
        value(registry, f, DATA_STYLEBOX, name).entity()
    };
    let mut l = DrawList::new();
    let body = [0.0, th, size[0], size[1] - th];
    if let Some(b) = pick("panel", "panel_selected") {
        match registry
            .get::<UiStyleBoxFlat>(b)
            .filter(|_| fr.tint_color_enabled)
        {
            Some(sb) => {
                let em = sb.expand_margins;
                let rect = [
                    body[0] - em[0],
                    body[1] - em[1],
                    body[2] + em[0] + em[2],
                    body[3] + em[1] + em[3],
                ];
                let border = if el.selected {
                    sb.border_color
                } else {
                    lightened(fr.tint_color, 0.3)
                };
                l.rounded_box(
                    rect,
                    sb.corner_radii.map(|v| v as f32),
                    sb.border_widths.map(|v| v as f32),
                    fr.tint_color,
                    border,
                    sb.draw_center,
                    sb.anti_aliasing,
                );
            }
            None => {
                l.style_box(b, body);
            }
        }
    }
    if let Some(b) = pick("titlebar", "titlebar_selected") {
        l.style_box(b, [0.0, 0.0, size[0], th]);
    }
    if el.resizable
        && !fr.autoshrink_enabled
        && let Some(icon) = value(registry, f, DATA_ICON, "resizer").entity()
    {
        let s = texture_size(registry, Some(icon)).map(|v| v as f32);
        let color = value(registry, f, DATA_COLOR, "resizer_color").color();
        l.texture(icon, [size[0] - s[0], size[1] - s[1]], color);
    }
    l.to_bytes()
}
