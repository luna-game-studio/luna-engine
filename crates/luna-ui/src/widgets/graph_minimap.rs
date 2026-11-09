//! A graph edit's minimap (Godot's GraphEditMinimap): the part `minimap` at the bottom-right,
//! `minimap_size` big at `minimap_opacity`, showing the scroll range with its frames, nodes,
//! connections and the visible view. A press or drag on it moves the view there; its resizer
//! at the top-left resizes it.

use luna_ecs::{Entity, World};
use luna_platform_module::{INPUT_POINTER_MOVED, InputEvent};

use crate::draw::DrawList;
use crate::layout::arrangers::split::texture_size;
use crate::style::{DATA_COLOR, DATA_ICON, DATA_STYLEBOX, UiStyleBoxFlat, resolve, value};
use crate::widgets::graph::{
    MINIMAP_PART, UiGraphEdit, UiGraphElement, graph_elements, graph_scroll_range, left, put,
    set_graph_scroll_offset, size_of,
};
use crate::widgets::graph_connect::{
    gesture, gesture_put, graph_connection_line, graph_connections,
};
use crate::widgets::graph_node::{UiGraphNode, graph_ports};
use crate::*;

/// The minimap's distance from the graph edit's bottom-right corner.
const MINIMAP_OFFSET: f32 = 12.0;
/// The room inside the minimap around the map.
const MINIMAP_PADDING: f32 = 5.0;
const THEME: &str = "GraphEditMinimap";

type V2 = [f32; 2];

/// Spawns the minimap of graph edit `g`.
pub(crate) fn spawn(world: &mut World, g: Entity) -> Entity {
    let m = super::graph::spawn_part(world, g, "control", MINIMAP_PART);
    let place = world.get_mut::<UiPlace>(m).unwrap();
    place.anchors = [1.0; 4];
    place.min_size = [50.0, 50.0];
    m
}

/// Keeps minimap `m` at the bottom-right at its size and opacity, shown while enabled.
pub(crate) fn sync(world: &mut World, m: Entity, s: &UiGraphEdit) {
    let [w, h] = s.minimap_size;
    let p = *world.get::<UiPlace>(m).unwrap();
    let offsets = [
        -w - MINIMAP_OFFSET,
        -h - MINIMAP_OFFSET,
        -MINIMAP_OFFSET,
        -MINIMAP_OFFSET,
    ];
    put(world, m, UiPlace { offsets, ..p });
    let c = *world.get::<UiCanvas>(m).unwrap();
    put(
        world,
        m,
        UiCanvas {
            visible: s.minimap_enabled,
            ..c
        },
    );
    let color = [1.0, 1.0, 1.0, s.minimap_opacity];
    let md = world.get::<UiModulate>(m).copied().unwrap_or(UiModulate {
        color,
        self_color: [1.0; 4],
    });
    put(world, m, UiModulate { color, ..md });
}

/// Godot's `update_minimap`: how graph points map into the minimap.
struct Map {
    /// The scroll range's start, and the graph point of the minimap's origin.
    graph_offset: V2,
    proportions: V2,
    padding: V2,
    render: V2,
    /// Where the map starts in the minimap.
    offset: V2,
    camera_pos: V2,
    camera_size: V2,
}

impl Map {
    fn of(world: &World, g: Entity, m: Entity) -> Option<Map> {
        let s = world.get::<UiGraphEdit>(g)?;
        let (lo, hi) = graph_scroll_range(world, g).ok()?;
        let size = size_of(world, m);
        let render = [
            size[0] - 2.0 * MINIMAP_PADDING,
            size[1] - 2.0 * MINIMAP_PADDING,
        ];
        if render[0] <= 0.0 || render[1] <= 0.0 {
            return None;
        }
        let gs = [(hi[0] - lo[0]).max(1.0), (hi[1] - lo[1]).max(1.0)];
        let (target, ratio) = (render[0] / render[1], gs[0] / gs[1]);
        let (proportions, padding) = if ratio > target {
            let p = [gs[0], gs[0] / target];
            (p, [0.0, (gs[1] - p[1]).abs() / 2.0])
        } else {
            let p = [gs[1] * target, gs[1]];
            (p, [(gs[0] - p[0]).abs() / 2.0, 0.0])
        };
        let mut map = Map {
            graph_offset: lo,
            proportions,
            padding,
            render,
            offset: [0.0; 2],
            camera_pos: [s.scroll_offset[0] - lo[0], s.scroll_offset[1] - lo[1]],
            camera_size: size_of(world, g),
        };
        let p = map.from_graph(padding);
        map.offset = [MINIMAP_PADDING + p[0], MINIMAP_PADDING + p[1]];
        Some(map)
    }

    fn from_graph(&self, p: V2) -> V2 {
        std::array::from_fn(|a| p[a] * self.render[a] / self.proportions[a])
    }

    fn to_graph(&self, p: V2) -> V2 {
        std::array::from_fn(|a| p[a] * self.proportions[a] / self.render[a])
    }

    /// Graph point `p` (scaled by the zoom) in the minimap.
    fn at(&self, p: V2) -> V2 {
        let q = self.from_graph([p[0] - self.graph_offset[0], p[1] - self.graph_offset[1]]);
        [q[0] + self.offset[0], q[1] + self.offset[1]]
    }
}

/// `box`'s flat look recoloured with `bg` over `rect`, or `box` as it is.
fn recoloured(world: &World, l: &mut DrawList, b: Entity, bg: Option<[f32; 4]>, rect: [f32; 4]) {
    match (world.get::<UiStyleBoxFlat>(b), bg) {
        (Some(sb), Some(bg)) => {
            l.rounded_box(
                rect,
                sb.corner_radii.map(|v| v as f32),
                sb.border_widths.map(|v| v as f32),
                bg,
                sb.border_color,
                sb.draw_center,
                sb.anti_aliasing,
            );
        }
        _ => {
            l.style_box(b, rect);
        }
    }
}

/// Godot's `_minimap_draw`: the `panel` box, the frames and then the graph nodes as the
/// `node` box in their panels' colours, the connections as thin gradients, the view as the
/// `camera` box and the `resizer` at the top-left.
pub(crate) fn draw(world: &mut World, g: Entity) -> DrawList {
    let mut l = DrawList::new();
    let Some(m) = super::graph::graph_part(world, g, MINIMAP_PART) else {
        return l;
    };
    let s = *world.get::<UiGraphEdit>(g).unwrap();
    let Some(map) = Map::of(world, g, m).filter(|_| s.minimap_enabled) else {
        return l;
    };
    let size = size_of(world, m);
    let theme = |world: &World, dt, name| resolve(world, g, dt, name, THEME);
    if let Some(b) = theme(world, DATA_STYLEBOX, "panel").entity() {
        l.style_box(b, [0.0, 0.0, size[0], size[1]]);
    }
    let node_box = theme(world, DATA_STYLEBOX, "node").entity();
    let elements = graph_elements(world, g);
    for frames in [true, false] {
        for &e in elements.iter().rev() {
            let frame = world.get::<super::graph_frame::UiGraphFrame>(e).copied();
            let shown = world.get::<UiCanvas>(e).is_none_or(|c| c.visible);
            let kind_fits = if frames {
                frame.is_some()
            } else {
                world.get::<UiGraphNode>(e).is_some()
            };
            let (true, true, Some(b)) = (kind_fits, shown, node_box) else {
                continue;
            };
            let el = world.get::<UiGraphElement>(e).unwrap();
            let name = if el.selected {
                "panel_selected"
            } else {
                "panel"
            };
            let panel = value(world, e, DATA_STYLEBOX, name).entity();
            let mut bg = panel
                .and_then(|p| world.get::<UiStyleBoxFlat>(p))
                .map(|sb| sb.bg_color);
            if let Some(f) = frame.filter(|f| f.tint_color_enabled) {
                bg = Some(f.tint_color);
            }
            let at = map.at(el.position_offset.map(|v| v * s.zoom));
            let sz = map.from_graph(size_of(world, e).map(|v| v * s.zoom));
            recoloured(world, &mut l, b, bg, [at[0], at[1], sz[0], sz[1]]);
        }
    }
    let activity = value(world, g, DATA_COLOR, "activity").color();
    for c in graph_connections(world, g) {
        let port = |n: Entity, i: i32, out: bool| {
            let p = *graph_ports(world, n, out).get(usize::try_from(i).ok()?)?;
            let o = world.get::<UiGraphElement>(n)?.position_offset;
            Some((
                [
                    (o[0] + p.position[0]) * s.zoom,
                    (o[1] + p.position[1]) * s.zoom,
                ],
                p.color,
            ))
        };
        let (Some((a, mut ac)), Some((b, mut bc))) = (
            port(c.from, c.from_port, true),
            port(c.to, c.to_port, false),
        ) else {
            continue;
        };
        if c.activity > 0.0 {
            ac = std::array::from_fn(|i| ac[i] + (activity[i] - ac[i]) * c.activity);
            bc = std::array::from_fn(|i| bc[i] + (activity[i] - bc[i]) * c.activity);
        }
        let points: Vec<V2> = graph_connection_line(s.connection_lines_curvature, a, b)
            .into_iter()
            .map(|p| map.at(p))
            .collect();
        let (first, last) = (points[0], points[points.len() - 1]);
        let len = ((last[0] - first[0]).powi(2) + (last[1] - first[1]).powi(2)).sqrt();
        let colors: Vec<[f32; 4]> = points
            .iter()
            .map(|p| {
                let d = ((p[0] - first[0]).powi(2) + (p[1] - first[1]).powi(2)).sqrt();
                let t = if len > 0.0 { d / len } else { 0.0 };
                std::array::from_fn(|i| ac[i] + (bc[i] - ac[i]) * t)
            })
            .collect();
        l.polyline(&points, &colors, 0.5, s.connection_lines_antialiased);
    }
    if let Some(b) = theme(world, DATA_STYLEBOX, "camera").entity() {
        let centre = map.from_graph([
            map.camera_pos[0] + map.camera_size[0] / 2.0,
            map.camera_pos[1] + map.camera_size[1] / 2.0,
        ]);
        let view = map.from_graph(map.camera_size);
        let at = [
            centre[0] + map.offset[0] - view[0] / 2.0,
            centre[1] + map.offset[1] - view[1] / 2.0,
        ];
        l.style_box(b, [at[0], at[1], view[0], view[1]]);
    }
    if let Some(icon) = theme(world, DATA_ICON, "resizer").entity() {
        let color = theme(world, DATA_COLOR, "resizer_color").color();
        l.texture(icon, [0.0; 2], color);
    }
    l
}

/// The graph edit whose minimap `n` is.
fn owner(world: &World, n: Entity) -> Option<Entity> {
    let p = world.get::<UiPart>(n)?;
    let g = p.owner.filter(|&g| world.get::<UiGraphEdit>(g).is_some())?;
    (world.symbol_name(luna_ecs::Symbol(p.part)) == Some(MINIMAP_PART)).then_some(g)
}

/// Godot's `_adjust_graph_scroll`: centres the view on the graph point under minimap point
/// `p`.
fn adjust(world: &mut World, g: Entity, m: Entity, p: V2) {
    let Some(map) = Map::of(world, g, m) else {
        return;
    };
    let q = map.to_graph([p[0] - MINIMAP_PADDING, p[1] - MINIMAP_PADDING]);
    let to = std::array::from_fn(|a| {
        q[a] - map.padding[a] + map.graph_offset[a] - map.camera_size[a] / 2.0
    });
    let _ = set_graph_scroll_offset(world, g, to);
}

/// Godot's `GraphEditMinimap::gui_input` on minimap `n`: a left press on the resizer starts
/// resizing (motion grows the minimap toward the top-left, at most the graph edit less the
/// padding), elsewhere it and the motion after it centre the view there. Returns whether it
/// took the event.
pub(crate) fn pointer(world: &mut World, n: Entity, r: &InputEvent, at: V2) -> bool {
    let Some(g) = owner(world, n) else {
        return false;
    };
    let s = *world.get::<UiGraphEdit>(g).unwrap();
    let Some(p) = input::local_point(world, n, at).filter(|_| s.minimap_enabled) else {
        return false;
    };
    let st = gesture(world, g);
    match left(world, r) {
        Some(true) => {
            let icon = resolve(world, g, DATA_ICON, "resizer", THEME).entity();
            let rs = texture_size(world, icon).map(|v| v as f32);
            let on_resizer = super::graph_connect::contains([0.0, 0.0, rs[0], rs[1]], p);
            gesture_put(world, g, |st| {
                st.minimap_pressing = true;
                st.minimap_resizing = on_resizer;
                st.minimap_last = at;
            });
            if !on_resizer {
                adjust(world, g, n, p);
            }
            true
        }
        Some(false) => {
            gesture_put(world, g, |st| {
                st.minimap_pressing = false;
                st.minimap_resizing = false;
            });
            true
        }
        _ if r.kind == INPUT_POINTER_MOVED && st.minimap_pressing => {
            if st.minimap_resizing {
                let size = size_of(world, n);
                let room = size_of(world, g);
                let want: V2 = std::array::from_fn(|a| {
                    (size[a] - (at[a] - st.minimap_last[a])).min(room[a] - 2.0 * MINIMAP_PADDING)
                });
                let s = *world.get::<UiGraphEdit>(g).unwrap();
                put(
                    world,
                    g,
                    UiGraphEdit {
                        minimap_size: want,
                        ..s
                    },
                );
            } else {
                adjust(world, g, n, p);
            }
            gesture_put(world, g, |st| st.minimap_last = at);
            true
        }
        _ => false,
    }
}
