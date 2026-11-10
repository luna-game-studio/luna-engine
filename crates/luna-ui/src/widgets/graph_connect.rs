//! Graph edit connections (Godot's GraphEdit connection list, port hotzones and connection
//! dragging): the connection table, the curves, hovering, dragging from a port to connect
//! with Godot's event order, and keyboard connecting.
//!
//! The table is the graph edit's blob `luna-ui::graph_connections`: one 32-byte record per
//! connection in insertion order, `from: u64, to: u64` (entity bits of graph nodes),
//! `from_port: i32, to_port: i32` (indices among the enabled output and input ports),
//! `activity: f32, keep_alive: u8` (3 bytes padding). The valid connection types and the
//! detachable port types are the blob `luna-ui::graph_types`: 12-byte records `rule: u32`
//! (`TYPE_RULE_*`), `a: i32, b: i32`. Users never change the table by dragging: a drag emits
//! requests (`connection_request`, `disconnection_request`, ...) that the game answers with
//! [`connect_graph_nodes`] and [`disconnect_graph_nodes`].

use luna_ecs::{Entity, Registry, component};
use luna_platform_module::{INPUT_POINTER_MOVED, InputEvent};

use crate::draw::DrawList;
use crate::layout::arrangers::split::texture_size;
use crate::style::{DATA_COLOR, DATA_CONSTANT, DATA_ICON, value};
use crate::widgets::graph::{
    UiGraphEdit, UiGraphElement, edit_of, graph_of, left, put, select_only_by,
};
use crate::widgets::graph_node::{GraphPort, UiGraphNode, graph_ports, port_child};
use crate::*;

/// The blob holding a graph edit's connections.
pub const CONNECTIONS_BLOB: &str = "luna-ui::graph_connections";
/// The blob holding a graph edit's valid connection types and detachable port types.
pub const TYPES_BLOB: &str = "luna-ui::graph_types";
/// The blob naming a graph edit's port types for a screen reader (Godot's `type_names`): one
/// `type name` line per type.
pub const TYPE_NAMES_BLOB: &str = "luna-ui::graph_type_names";

/// `luna-ui::graph_types` rules: an output type `a` may connect to an input type `b`; a
/// connected output (`LEFT_DISCONNECT`) or input (`RIGHT_DISCONNECT`) port of type `a` is
/// detached by a press.
pub const TYPE_RULE_VALID: u32 = 0;
pub const TYPE_RULE_LEFT_DISCONNECT: u32 = 1;
pub const TYPE_RULE_RIGHT_DISCONNECT: u32 = 2;

const RECORD: usize = 32;
const TYPE_RECORD: usize = 12;
/// How far (graph units) the pointer moves from a port before a drag can connect.
const MIN_DRAG_DISTANCE_FOR_VALID_CONNECTION: f32 = 20.0;
const MAX_CONNECTION_LINE_CURVE_TESSELATION_STAGES: u32 = 5;

/// One connection: output port `from_port` of graph node `from` to input port `to_port` of
/// `to`; `activity` (0..1) blends its colours toward the theme's `activity`; a `keep_alive`
/// connection outlives its nodes (it is not drawn while one is missing).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphConnection {
    pub from: Entity,
    pub from_port: i32,
    pub to: Entity,
    pub to_port: i32,
    pub activity: f32,
    pub keep_alive: bool,
}

impl GraphConnection {
    fn encode(&self, out: &mut [u8]) {
        out[0..8].copy_from_slice(&self.from.to_bits().to_le_bytes());
        out[8..16].copy_from_slice(&self.to.to_bits().to_le_bytes());
        out[16..20].copy_from_slice(&self.from_port.to_le_bytes());
        out[20..24].copy_from_slice(&self.to_port.to_le_bytes());
        out[24..28].copy_from_slice(&self.activity.to_le_bytes());
        out[28] = self.keep_alive as u8;
    }

    fn decode(b: &[u8; RECORD]) -> Option<GraphConnection> {
        let u64_at = |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
        let i32_at = |at: usize| i32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        Some(GraphConnection {
            from: Entity::from_bits(u64_at(0))?,
            to: Entity::from_bits(u64_at(8))?,
            from_port: i32_at(16),
            to_port: i32_at(20),
            activity: f32::from_le_bytes(b[24..28].try_into().unwrap()),
            keep_alive: b[28] != 0,
        })
    }

    fn same(&self, from: Entity, from_port: i32, to: Entity, to_port: i32) -> bool {
        (self.from, self.from_port, self.to, self.to_port) == (from, from_port, to, to_port)
    }
}

component! {
    /// What `luna.ui` keeps of a graph edit's gestures. A connection drag (`connecting`, from
    /// the keyboard while `keyboard_connecting`) starts at port `connecting_port` of
    /// `connecting_from` (an output port when `from_output`) of type `connecting_type` and
    /// colour `connecting_color`; its line ends at `connecting_to` (the graph edit's rect
    /// space), at the port of `connecting_target` and `target_port` while `target_valid`.
    /// `connecting_valid` once the pointer left the port by 20 graph units from `click_pos` (or
    /// the drag detached a connection, `just_disconnected`); `port_pressed` while the left
    /// button held since a press on a port. Box selection (`box_selecting`) spans `box_from` to
    /// `box_to`, selecting (`box_additive`) or deselecting. `hovered` is the index of the
    /// connection under the pointer (-1 none). The minimap is `minimap_pressing` (moving the
    /// view) or `minimap_resizing` from `minimap_last`.
    pub struct UiGraphGesture {
        pub connecting_from: Option<Entity>,
        pub connecting_target: Option<Entity>,
        #[color(srgb)] pub connecting_color: [f32; 4],
        pub connecting_to: [f32; 2],
        pub click_pos: [f32; 2],
        pub box_from: [f32; 2],
        pub box_to: [f32; 2],
        pub minimap_last: [f32; 2],
        pub connecting_port: i32,
        pub connecting_type: i32,
        pub target_port: i32,
        pub hovered: i32,
        pub connecting: bool,
        pub keyboard_connecting: bool,
        pub connecting_valid: bool,
        pub target_valid: bool,
        pub just_disconnected: bool,
        pub from_output: bool,
        pub port_pressed: bool,
        pub box_selecting: bool,
        pub box_additive: bool,
        pub minimap_pressing: bool,
        pub minimap_resizing: bool,
    }
}

impl Default for UiGraphGesture {
    fn default() -> Self {
        UiGraphGesture {
            connecting_from: None,
            connecting_target: None,
            connecting_color: [1.0; 4],
            connecting_to: [0.0; 2],
            click_pos: [0.0; 2],
            box_from: [0.0; 2],
            box_to: [0.0; 2],
            minimap_last: [0.0; 2],
            connecting_port: 0,
            connecting_type: 0,
            target_port: 0,
            hovered: -1,
            connecting: false,
            keyboard_connecting: false,
            connecting_valid: false,
            target_valid: false,
            just_disconnected: false,
            from_output: false,
            port_pressed: false,
            box_selecting: false,
            box_additive: false,
            minimap_pressing: false,
            minimap_resizing: false,
        }
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiGraphGesture>();
    registry.register_blob(CONNECTIONS_BLOB);
    registry.register_blob(TYPES_BLOB);
    registry.register_blob(TYPE_NAMES_BLOB);
}

pub(crate) fn gesture(registry: &Registry, g: Entity) -> UiGraphGesture {
    registry
        .get::<UiGraphGesture>(g)
        .copied()
        .unwrap_or_default()
}

pub(crate) fn gesture_put(registry: &mut Registry, g: Entity, f: impl FnOnce(&mut UiGraphGesture)) {
    let mut s = gesture(registry, g);
    f(&mut s);
    put(registry, g, s);
}

fn table(registry: &Registry, g: Entity) -> Vec<GraphConnection> {
    let bytes = registry
        .blob_id(CONNECTIONS_BLOB)
        .and_then(|id| registry.blob(g, id))
        .unwrap_or_default();
    let (records, _) = bytes.as_chunks::<RECORD>();
    records.iter().filter_map(GraphConnection::decode).collect()
}

fn write_table(registry: &mut Registry, g: Entity, t: &[GraphConnection]) {
    let mut bytes = vec![0u8; t.len() * RECORD];
    for (i, c) in t.iter().enumerate() {
        c.encode(&mut bytes[i * RECORD..(i + 1) * RECORD]);
    }
    let id = registry.register_blob(CONNECTIONS_BLOB);
    if registry.blob(g, id).unwrap_or_default() != &bytes[..] {
        registry.set_blob(g, id, bytes);
    }
}

/// The connections of graph edit `g`, in the order they were made (Godot's `connections`).
pub fn graph_connections(registry: &Registry, g: Entity) -> Vec<GraphConnection> {
    table(registry, g)
}

/// Connects output port `from_port` of graph node `from` to input port `to_port` of `to` in
/// graph edit `g`, unless they are connected already (Godot's `connect_node`); emits nothing
/// and checks neither the nodes, the ports nor their types. An error when `g` is no graph edit.
pub fn connect_graph_nodes(
    registry: &mut Registry,
    g: Entity,
    from: Entity,
    from_port: i32,
    to: Entity,
    to_port: i32,
    keep_alive: bool,
) -> Result<(), String> {
    edit_of(registry, g)?;
    let mut t = table(registry, g);
    if !t.iter().any(|c| c.same(from, from_port, to, to_port)) {
        t.push(GraphConnection {
            from,
            from_port,
            to,
            to_port,
            activity: 0.0,
            keep_alive,
        });
        write_table(registry, g, &t);
    }
    Ok(())
}

/// Removes the connection from port `from_port` of `from` to port `to_port` of `to` from graph
/// edit `g`, if there is one (Godot's `disconnect_node`); emits nothing.
pub fn disconnect_graph_nodes(
    registry: &mut Registry,
    g: Entity,
    from: Entity,
    from_port: i32,
    to: Entity,
    to_port: i32,
) {
    let mut t = table(registry, g);
    if let Some(i) = t.iter().position(|c| c.same(from, from_port, to, to_port)) {
        t.remove(i);
        write_table(registry, g, &t);
    }
}

/// Whether graph edit `g` connects port `from_port` of `from` to port `to_port` of `to`.
pub fn is_graph_node_connected(
    registry: &Registry,
    g: Entity,
    from: Entity,
    from_port: i32,
    to: Entity,
    to_port: i32,
) -> bool {
    table(registry, g)
        .iter()
        .any(|c| c.same(from, from_port, to, to_port))
}

/// How many connections of graph edit `g` start or end at port `port` of `node`, input and
/// output ports alike (Godot's `get_connection_count`).
pub fn graph_connection_count(registry: &Registry, g: Entity, node: Entity, port: i32) -> usize {
    let t = table(registry, g);
    t.iter()
        .filter(|c| (c.from == node && c.from_port == port) || (c.to == node && c.to_port == port))
        .count()
}

/// Removes every connection of graph edit `g` (Godot's `clear_connections`); emits nothing.
pub fn clear_graph_connections(registry: &mut Registry, g: Entity) {
    if !table(registry, g).is_empty() {
        write_table(registry, g, &[]);
    }
}

/// Sets the activity (0..1, how far its colours go toward the theme's `activity`) of a
/// connection of graph edit `g` (Godot's `set_connection_activity`).
pub fn set_graph_connection_activity(
    registry: &mut Registry,
    g: Entity,
    from: Entity,
    from_port: i32,
    to: Entity,
    to_port: i32,
    amount: f32,
) {
    let mut t = table(registry, g);
    for c in &mut t {
        if c.same(from, from_port, to, to_port) {
            c.activity = amount;
        }
    }
    write_table(registry, g, &t);
}

fn types(registry: &Registry, g: Entity) -> Vec<(u32, i32, i32)> {
    let bytes = registry
        .blob_id(TYPES_BLOB)
        .and_then(|id| registry.blob(g, id))
        .unwrap_or_default();
    let (records, _) = bytes.as_chunks::<TYPE_RECORD>();
    let at = |r: &[u8; TYPE_RECORD], i: usize| r[i..i + 4].try_into().unwrap();
    records
        .iter()
        .map(|r| {
            (
                u32::from_le_bytes(at(r, 0)),
                i32::from_le_bytes(at(r, 4)),
                i32::from_le_bytes(at(r, 8)),
            )
        })
        .collect()
}

/// Adds (`on`) or removes a type rule of graph edit `g`: with `TYPE_RULE_VALID` output type
/// `a` may connect to input type `b` (Godot's `add_valid_connection_type`); with
/// `TYPE_RULE_LEFT_DISCONNECT` or `TYPE_RULE_RIGHT_DISCONNECT` a press on a connected output
/// or input port of type `a` detaches its connection (`add_valid_left_disconnect_type`, ...;
/// `b` unused). An error when `g` is no graph edit or the rule is unknown.
pub fn set_graph_type_rule(
    registry: &mut Registry,
    g: Entity,
    rule: u32,
    a: i32,
    b: i32,
    on: bool,
) -> Result<(), String> {
    edit_of(registry, g)?;
    if rule > TYPE_RULE_RIGHT_DISCONNECT {
        return Err(format!("{rule} is no graph type rule"));
    }
    let b = if rule == TYPE_RULE_VALID { b } else { 0 };
    let mut t = types(registry, g);
    t.retain(|&r| r != (rule, a, b));
    if on {
        t.push((rule, a, b));
    }
    let bytes: Vec<u8> = t
        .iter()
        .flat_map(|(r, a, b)| [r.to_le_bytes(), a.to_le_bytes(), b.to_le_bytes()].concat())
        .collect();
    let id = registry.register_blob(TYPES_BLOB);
    registry.set_blob(g, id, bytes);
    Ok(())
}

/// Names port type `kind` of graph edit `g` for a screen reader (an empty `name` removes it).
/// An error when `g` is no graph edit.
pub fn set_graph_type_name(
    registry: &mut Registry,
    g: Entity,
    kind: i32,
    name: &str,
) -> Result<(), String> {
    edit_of(registry, g)?;
    let id = registry.register_blob(TYPE_NAMES_BLOB);
    let old = String::from_utf8_lossy(registry.blob(g, id).unwrap_or_default()).into_owned();
    let key = kind.to_string();
    let mut lines: Vec<&str> = old
        .lines()
        .filter(|l| l.split_once(' ').map(|(k, _)| k) != Some(key.as_str()))
        .collect();
    let line = format!("{kind} {}", name.replace('\n', " "));
    if !name.is_empty() {
        lines.push(&line);
    }
    registry.set_blob(g, id, lines.join("\n").into_bytes());
    Ok(())
}

/// The name of port type `kind` of graph edit `g`, if it has one.
pub fn graph_type_name(registry: &Registry, g: Entity, kind: i32) -> Option<String> {
    let bytes = registry.blob(g, registry.blob_id(TYPE_NAMES_BLOB)?)?;
    let text = String::from_utf8_lossy(bytes);
    let kind = kind.to_string();
    text.lines()
        .filter_map(|l| l.split_once(' '))
        .find(|(k, _)| *k == kind)
        .map(|(_, n)| n.to_string())
}

fn has_rule(registry: &Registry, g: Entity, rule: u32, a: i32, b: i32) -> bool {
    types(registry, g).contains(&(rule, a, b))
}

/// Whether graph edit `g` lets output type `from` connect to input type `to` besides equal
/// types (Godot's `is_valid_connection_type`).
pub fn is_valid_graph_connection_type(registry: &Registry, g: Entity, from: i32, to: i32) -> bool {
    has_rule(registry, g, TYPE_RULE_VALID, from, to)
}

// Geometry.

type V2 = [f32; 2];

fn sub(a: V2, b: V2) -> V2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn dist(a: V2, b: V2) -> f32 {
    let d = sub(a, b);
    (d[0] * d[0] + d[1] * d[1]).sqrt()
}

fn normalized(a: V2) -> V2 {
    let l = (a[0] * a[0] + a[1] * a[1]).sqrt();
    if l == 0.0 {
        [0.0; 2]
    } else {
        [a[0] / l, a[1] / l]
    }
}

fn bezier(a: V2, c1: V2, c2: V2, b: V2, t: f32) -> V2 {
    let omt = 1.0 - t;
    let (omt2, t2) = (omt * omt, t * t);
    std::array::from_fn(|i| {
        a[i] * omt2 * omt + c1[i] * omt2 * t * 3.0 + c2[i] * omt * t2 * 3.0 + b[i] * t2 * t
    })
}

/// Godot's `Curve2D::_bake_segment2d`: the midpoints where the curve bends by more than `tol`
/// degrees, `depth` halvings at most.
#[allow(clippy::too_many_arguments)]
fn bake(
    out: &mut Vec<(f32, V2)>,
    begin: f32,
    end: f32,
    c: [V2; 4],
    depth: u32,
    max: u32,
    tol: f32,
) {
    let mp = begin + (end - begin) * 0.5;
    let [a, c1, c2, b] = c;
    let beg = bezier(a, c1, c2, b, begin);
    let mid = bezier(a, c1, c2, b, mp);
    let fin = bezier(a, c1, c2, b, end);
    let (na, nb) = (normalized(sub(mid, beg)), normalized(sub(fin, mid)));
    if na[0] * nb[0] + na[1] * nb[1] < tol.to_radians().cos() {
        out.push((mp, mid));
    }
    if depth < max {
        bake(out, begin, mp, c, depth + 1, max, tol);
        bake(out, mp, end, c, depth + 1, max, tol);
    }
}

/// The polyline of a connection from `from` to `to` (Godot's `get_connection_line`): a cubic
/// Bézier curve with horizontal handles `|dx| × curvature` long, tessellated as Godot's
/// `Curve2D::tessellate` (5 stages, 2°); a straight line when `curvature` ≤ 0.
pub fn graph_connection_line(curvature: f32, from: V2, to: V2) -> Vec<V2> {
    let cp = ((to[0] - from[0]) * curvature).abs();
    let c = [from, [from[0] + cp, from[1]], [to[0] - cp, to[1]], to];
    let mut mids = Vec::new();
    if curvature > 0.0 {
        bake(
            &mut mids,
            0.0,
            1.0,
            c,
            0,
            MAX_CONNECTION_LINE_CURVE_TESSELATION_STAGES,
            2.0,
        );
    } else {
        bake(&mut mids, 0.0, 1.0, c, 0, 1, 4.0);
    }
    mids.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = vec![from];
    out.extend(mids.into_iter().map(|m| m.1));
    out.push(to);
    out
}

fn segment_distance(p: V2, a: V2, b: V2) -> f32 {
    let ab = sub(b, a);
    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
    if l2 == 0.0 {
        return dist(p, a);
    }
    let ap = sub(p, a);
    let t = ((ap[0] * ab[0] + ap[1] * ab[1]) / l2).clamp(0.0, 1.0);
    dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
}

/// Whether segment `a`..`b` meets `rect` (x, y, width, height), Liang–Barsky.
fn segment_meets_rect(a: V2, b: V2, rect: [f32; 4]) -> bool {
    let d = sub(b, a);
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [
        (-d[0], a[0] - rect[0]),
        (d[0], rect[0] + rect[2] - a[0]),
        (-d[1], a[1] - rect[1]),
        (d[1], rect[1] + rect[3] - a[1]),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
        }
    }
    t0 <= t1
}

pub(crate) fn contains(rect: [f32; 4], p: V2) -> bool {
    p[0] >= rect[0] && p[1] >= rect[1] && p[0] < rect[0] + rect[2] && p[1] < rect[1] + rect[3]
}

fn shown(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiCanvas>(e).is_none_or(|c| c.visible)
}

/// The rect of element `e` in its graph edit's rect space, scaled by the zoom.
pub(crate) fn screen_rect(registry: &Registry, e: Entity, zoom: f32) -> [f32; 4] {
    let r = registry.get::<UiRect>(e).copied().unwrap_or_default();
    [
        r.position[0],
        r.position[1],
        r.size[0] * zoom,
        r.size[1] * zoom,
    ]
}

/// A connection's ends in graph space and their port colours, when both nodes are graph
/// nodes of `g` with those ports.
fn ends(
    registry: &Registry,
    g: Entity,
    c: &GraphConnection,
) -> Option<(V2, V2, [f32; 4], [f32; 4])> {
    let port = |n: Entity, i: i32, out: bool| -> Option<(V2, [f32; 4])> {
        if registry.get::<UiGraphNode>(n).is_none() || graph_of(registry, n) != Some(g) {
            return None;
        }
        let p = *graph_ports(registry, n, out).get(usize::try_from(i).ok()?)?;
        let o = registry.get::<UiGraphElement>(n)?.position_offset;
        Some(([o[0] + p.position[0], o[1] + p.position[1]], p.color))
    };
    let (from, fc) = port(c.from, c.from_port, true)?;
    let (to, tc) = port(c.to, c.to_port, false)?;
    Some((from, to, fc, tc))
}

/// The line of connection `c` in the graph edit's rect space.
fn line_of(
    registry: &Registry,
    g: Entity,
    s: &UiGraphEdit,
    c: &GraphConnection,
) -> Option<Vec<V2>> {
    let (from, to, _, _) = ends(registry, g, c)?;
    let z = |p: V2| [p[0] * s.zoom, p[1] * s.zoom];
    let line = graph_connection_line(s.connection_lines_curvature, z(from), z(to));
    Some(line.into_iter().map(|p| sub(p, s.scroll_offset)).collect())
}

fn closest_index(registry: &Registry, g: Entity, at: V2, max_distance: f32) -> Option<usize> {
    let s = registry.get::<UiGraphEdit>(g)?;
    let mut closest = (None, max_distance);
    for (i, c) in table(registry, g).iter().enumerate() {
        let Some(line) = line_of(registry, g, s, c) else {
            continue;
        };
        for w in line.windows(2) {
            let d = segment_distance(at, w[0], w[1]);
            if d <= s.connection_lines_thickness * 0.5 + max_distance && d < closest.1 {
                closest = (Some(i), d);
            }
        }
    }
    closest.0
}

/// The connection of graph edit `g` closest to `at` (its rect space) within `max_distance`
/// (Godot's `get_closest_connection_at_point`, default 4).
pub fn closest_graph_connection(
    registry: &Registry,
    g: Entity,
    at: V2,
    max_distance: f32,
) -> Option<GraphConnection> {
    closest_index(registry, g, at, max_distance).map(|i| table(registry, g)[i])
}

/// The connections of graph edit `g` whose lines meet `rect` (x, y, width, height in its rect
/// space; Godot's `get_connections_intersecting_with_rect`).
pub fn graph_connections_in_rect(
    registry: &Registry,
    g: Entity,
    rect: [f32; 4],
) -> Vec<GraphConnection> {
    let Some(s) = registry.get::<UiGraphEdit>(g) else {
        return vec![];
    };
    let t = table(registry, g);
    t.into_iter()
        .filter(|c| {
            line_of(registry, g, s, c)
                .is_some_and(|l| l.windows(2).any(|w| segment_meets_rect(w[0], w[1], rect)))
        })
        .collect()
}

// Ports and hotzones.

/// The graph nodes of `g` that show, topmost first.
fn nodes_top_down(registry: &Registry, g: Entity) -> Vec<Entity> {
    let mut out: Vec<Entity> = tree::children(registry, g)
        .into_iter()
        .filter(|&k| registry.get::<UiGraphNode>(k).is_some() && shown(registry, k))
        .collect();
    out.reverse();
    out
}

/// Godot's `_check_clickable_control`: whether `c` or a descendant that receives the mouse
/// lies under `at` (the graph edit's rect space), `offset` its parent's position there.
fn clickable(registry: &Registry, c: Entity, at: V2, offset: V2, zoom: f32) -> bool {
    let top = registry
        .get::<UiNode>(c)
        .is_some_and(|n| n.flags & NODE_TOP_LEVEL != 0);
    if top || !shown(registry, c) {
        return false;
    }
    let r = registry.get::<UiRect>(c).copied().unwrap_or_default();
    let pos = [
        r.position[0] * zoom + offset[0],
        r.position[1] * zoom + offset[1],
    ];
    let rect = [pos[0], pos[1], r.size[0] * zoom, r.size[1] * zoom];
    let ignores = registry
        .get::<UiMouse>(c)
        .is_none_or(|m| m.filter == MOUSE_IGNORE);
    if contains(rect, at) && !ignores {
        return true;
    }
    tree::children(registry, c)
        .into_iter()
        .any(|k| clickable(registry, k, at, pos, zoom))
}

/// A port's position in the graph edit's rect space.
fn port_pos(registry: &Registry, n: Entity, p: &GraphPort, zoom: f32) -> V2 {
    let at = registry.get::<UiRect>(n).map_or([0.0; 2], |r| r.position);
    [p.position[0] * zoom + at[0], p.position[1] * zoom + at[1]]
}

/// Godot's `is_in_input_hotzone` and `is_in_output_hotzone`: whether `at` (the graph edit's
/// rect space) is in the hotzone of port `p` of node `n`: `port_hotzone_outer_extent` out of
/// the node and `port_hotzone_inner_extent` into it, as tall as the port icon or the slot's
/// child, unless a control in a graph node that takes the mouse is there or, for an output,
/// a resizable node's resizer.
fn in_hotzone(
    registry: &Registry,
    g: Entity,
    s: &UiGraphEdit,
    n: Entity,
    p: &GraphPort,
    output: bool,
    at: V2,
) -> bool {
    let zoom = s.zoom;
    let mouse = [at[0] / zoom, at[1] / zoom];
    let node = registry.get::<UiRect>(n).copied().unwrap_or_default();
    if output
        && registry
            .get::<UiGraphElement>(n)
            .is_some_and(|el| el.resizable)
    {
        let icon = value(registry, n, DATA_ICON, "resizer").entity();
        let rs = texture_size(registry, icon).map(|v| v as f32);
        let rect = [
            node.position[0] / zoom + node.size[0] - rs[0],
            node.position[1] / zoom + node.size[1] - rs[1],
            rs[0],
            rs[1],
        ];
        if contains(rect, mouse) {
            return false;
        }
    }
    let icon = value(registry, n, DATA_ICON, "port").entity();
    let child_h = port_child(registry, n, p.slot)
        .and_then(|c| registry.get::<UiRect>(c))
        .map_or(0.0, |r| r.size[1]);
    let h = (texture_size(registry, icon)[1] as f32).max(child_h);
    let inner = value(registry, g, DATA_CONSTANT, "port_hotzone_inner_extent").int() as f32;
    let outer = value(registry, g, DATA_CONSTANT, "port_hotzone_outer_extent").int() as f32;
    let pos = port_pos(registry, n, p, zoom);
    let pos = [pos[0] / zoom, pos[1] / zoom];
    let back = if output { inner } else { outer };
    let zone = [pos[0] - back, pos[1] - h / 2.0, inner + outer, h];
    if !contains(zone, mouse) {
        return false;
    }
    // Controls inside graph nodes take the pointer before ports do.
    for k in tree::children(registry, g) {
        if registry.get::<UiGraphNode>(k).is_none() {
            continue;
        }
        let r = screen_rect(registry, k, zoom);
        if contains(r, at) {
            let offset = [r[0], r[1]];
            if tree::children(registry, k)
                .into_iter()
                .any(|c| clickable(registry, c, at, offset, zoom))
            {
                return false;
            }
        }
    }
    true
}

/// The port whose hotzone holds `at` (the graph edit's rect space): graph nodes topmost first,
/// outputs before inputs, a node hiding the hotzones of those behind it (Godot's
/// `_filter_input`). Returns the node, the port index and whether it is an output.
pub(crate) fn port_at(registry: &Registry, g: Entity, at: V2) -> Option<(Entity, i32, bool)> {
    let s = registry.get::<UiGraphEdit>(g)?;
    for n in nodes_top_down(registry, g) {
        for output in [true, false] {
            for (j, p) in graph_ports(registry, n, output).iter().enumerate() {
                if in_hotzone(registry, g, s, n, p, output, at) {
                    return Some((n, j as i32, output));
                }
            }
        }
        if contains(screen_rect(registry, n, s.zoom), at) {
            break;
        }
    }
    None
}

fn port_of(registry: &Registry, n: Entity, i: i32, output: bool) -> Option<GraphPort> {
    graph_ports(registry, n, output)
        .get(usize::try_from(i).ok()?)
        .copied()
}

fn type_fits(registry: &Registry, g: Entity, target: Entity, out_type: i32, in_type: i32) -> bool {
    out_type == in_type
        || registry
            .get::<UiGraphNode>(target)
            .is_some_and(|n| n.ignore_invalid_connection_type)
        || is_valid_graph_connection_type(registry, g, out_type, in_type)
}

// Events.

#[allow(clippy::too_many_arguments)]
fn emit(
    registry: &mut Registry,
    kind: &str,
    cause: u32,
    g: Entity,
    item: Option<Entity>,
    other: Option<Entity>,
    i: [i64; 2],
    f: [f32; 2],
) {
    let mut ev = events::event(registry, kind, cause, g);
    ev.item = item;
    ev.other = other;
    ev.i = i;
    ev.f = [f[0] as f64, f[1] as f64, 0.0, 0.0];
    events::emit(registry, ev, &[]);
}

/// Starts a drag from port `port` of node `n` (`output` or input) as Godot's port press: a
/// connected port of a detachable type detaches its connection (`disconnection_request`) and
/// the drag continues from the connection's other end; a negative type starts nothing.
fn start(registry: &mut Registry, g: Entity, n: Entity, port: i32, output: bool, cause: u32) {
    let s = *registry.get::<UiGraphEdit>(g).unwrap();
    let Some(p) = port_of(registry, n, port, output) else {
        return;
    };
    let pos = port_pos(registry, n, &p, s.zoom);
    let detaches = if output {
        has_rule(registry, g, TYPE_RULE_LEFT_DISCONNECT, p.kind, 0)
    } else {
        s.right_disconnects || has_rule(registry, g, TYPE_RULE_RIGHT_DISCONNECT, p.kind, 0)
    };
    if detaches {
        let found = table(registry, g).into_iter().find(|c| {
            let at_port = if output {
                c.from == n && c.from_port == port
            } else {
                c.to == n && c.to_port == port
            };
            let (other, other_port) = if output {
                (c.to, c.to_port)
            } else {
                (c.from, c.from_port)
            };
            at_port
                && registry.get::<UiGraphNode>(other).is_some()
                && port_of(registry, other, other_port, !output).is_some()
        });
        if let Some(c) = found {
            let (other, other_port) = if output {
                (c.to, c.to_port)
            } else {
                (c.from, c.from_port)
            };
            let op = port_of(registry, other, other_port, !output).unwrap();
            gesture_put(registry, g, |st| {
                st.connecting_from = Some(other);
                st.connecting_port = other_port;
                st.from_output = !output;
                st.connecting_type = op.kind;
                st.connecting_color = op.color;
                st.target_valid = false;
                st.connecting_to = pos;
                st.just_disconnected = !output || op.kind >= 0;
            });
            if op.kind >= 0 {
                let ids = [c.from_port as i64, c.to_port as i64];
                emit(
                    registry,
                    "disconnection_request",
                    cause,
                    g,
                    Some(c.from),
                    Some(c.to),
                    ids,
                    [0.0; 2],
                );
                gesture_put(registry, g, |st| st.connecting = true);
                let ids = [other_port as i64, !output as i64];
                emit(
                    registry,
                    "connection_drag_started",
                    cause,
                    g,
                    Some(other),
                    None,
                    ids,
                    [0.0; 2],
                );
            }
            return;
        }
    }
    gesture_put(registry, g, |st| {
        st.connecting_from = Some(n);
        st.connecting_port = port;
        st.from_output = output;
        st.connecting_type = p.kind;
        st.connecting_color = p.color;
        st.target_valid = false;
        st.connecting_to = pos;
        if p.kind >= 0 {
            st.connecting = true;
            st.just_disconnected = false;
        }
    });
    if p.kind >= 0 {
        let ids = [port as i64, output as i64];
        emit(
            registry,
            "connection_drag_started",
            cause,
            g,
            Some(n),
            None,
            ids,
            [0.0; 2],
        );
    }
}

/// Ends the connection drag of graph edit `g` without connecting and emits
/// `connection_drag_ended` (Godot's `force_connection_drag_end`); an error when no drag is on.
pub fn force_graph_connection_drag_end(registry: &mut Registry, g: Entity) -> Result<(), String> {
    edit_of(registry, g)?;
    if !gesture(registry, g).connecting {
        return Err("no connection is being dragged".into());
    }
    drag_end(registry, g, events::CAUSE_API);
    Ok(())
}

pub(crate) fn drag_end(registry: &mut Registry, g: Entity, cause: u32) {
    gesture_put(registry, g, |st| {
        st.connecting = false;
        st.connecting_valid = false;
        st.keyboard_connecting = false;
    });
    emit(
        registry,
        "connection_drag_ended",
        cause,
        g,
        None,
        None,
        [0; 2],
        [0.0; 2],
    );
}

/// The request a finished drag makes: `connection_request` (output to input) over a valid
/// target, else `connection_to_empty` or `connection_from_empty` at `at` unless the drag
/// detached a connection.
fn finish(registry: &mut Registry, g: Entity, at: V2, cause: u32) {
    let st = gesture(registry, g);
    if st.connecting && st.target_valid {
        let (from, to) = (
            (st.connecting_from, st.connecting_port),
            (st.connecting_target, st.target_port),
        );
        let (out, inp) = if st.from_output {
            (from, to)
        } else {
            (to, from)
        };
        let ids = [out.1 as i64, inp.1 as i64];
        emit(
            registry,
            "connection_request",
            cause,
            g,
            out.0,
            inp.0,
            ids,
            [0.0; 2],
        );
    } else if !st.just_disconnected {
        let kind = if st.from_output {
            "connection_to_empty"
        } else {
            "connection_from_empty"
        };
        let ids = [st.connecting_port as i64, 0];
        emit(registry, kind, cause, g, st.connecting_from, None, ids, at);
    }
}

/// Pointer input of graph edit `g` for connections (Godot's port layer): a left press on a
/// port starts a drag; motion moves its end and finds a target port (an opposite port whose
/// type fits, under the pointer once it left the port by 20 graph units); the release
/// requests the connection, or with little movement selects the node it started from.
/// Returns whether it took the event.
pub(crate) fn pointer(
    registry: &mut Registry,
    g: Entity,
    r: &InputEvent,
    at: V2,
    cause: u32,
) -> bool {
    let s = *registry.get::<UiGraphEdit>(g).unwrap();
    let st = gesture(registry, g);
    match left(registry, r) {
        Some(true) => {
            let Some((n, port, output)) = port_at(registry, g, at) else {
                return false;
            };
            if st.keyboard_connecting {
                if st.connecting {
                    drag_end(registry, g, cause);
                }
                gesture_put(registry, g, |st| st.keyboard_connecting = false);
            }
            gesture_put(registry, g, |st| {
                st.connecting_valid = false;
                st.port_pressed = true;
                st.click_pos = [at[0] / s.zoom, at[1] / s.zoom];
            });
            start(registry, g, n, port, output, cause);
            true
        }
        Some(false) if st.port_pressed => {
            gesture_put(registry, g, |st| st.port_pressed = false);
            if st.connecting_valid {
                finish(registry, g, at, cause);
            } else {
                let from = st.connecting_from.filter(|&n| registry.contains(n));
                select_only_by(registry, g, from, cause);
            }
            if gesture(registry, g).connecting {
                drag_end(registry, g, cause);
            }
            true
        }
        _ if r.kind == INPUT_POINTER_MOVED && st.connecting && !st.keyboard_connecting => {
            drag_motion(registry, g, &s, at);
            true
        }
        _ => false,
    }
}

fn drag_motion(registry: &mut Registry, g: Entity, s: &UiGraphEdit, at: V2) {
    let st = gesture(registry, g);
    let mouse = [at[0] / s.zoom, at[1] / s.zoom];
    let valid =
        st.just_disconnected || dist(st.click_pos, mouse) > MIN_DRAG_DISTANCE_FOR_VALID_CONNECTION;
    let mut target = None;
    let mut to = at;
    if valid {
        'nodes: for n in nodes_top_down(registry, g) {
            for (j, p) in graph_ports(registry, n, !st.from_output).iter().enumerate() {
                let (out_t, in_t) = if st.from_output {
                    (st.connecting_type, p.kind)
                } else {
                    (p.kind, st.connecting_type)
                };
                if type_fits(registry, g, n, out_t, in_t)
                    && in_hotzone(registry, g, s, n, p, !st.from_output, at)
                {
                    target = Some((n, j as i32));
                    to = port_pos(registry, n, p, s.zoom);
                    break 'nodes;
                }
            }
            if contains(screen_rect(registry, n, s.zoom), at) {
                break;
            }
        }
    }
    gesture_put(registry, g, |st| {
        st.connecting_to = to;
        st.connecting_valid = valid;
        st.target_valid = target.is_some();
        if let Some((n, j)) = target {
            st.connecting_target = Some(n);
            st.target_port = j;
        }
    });
}

/// Graph node `n` starts a keyboard connection from its input port `input` or output port
/// `output` (the other -1) as Godot's `start_keyboard_connecting`.
pub(crate) fn start_keyboard(
    registry: &mut Registry,
    g: Entity,
    n: Entity,
    input: i32,
    output: i32,
    cause: u32,
) {
    if input == output || (input != -1 && output != -1) {
        return;
    }
    gesture_put(registry, g, |st| {
        st.connecting_valid = false;
        st.keyboard_connecting = true;
    });
    if input != -1 {
        start(registry, g, n, input, false, cause);
    } else {
        start(registry, g, n, output, true, cause);
    }
}

/// Graph node `n` ends the keyboard connection at its input port `input` or output port
/// `output` (both -1: nowhere) as Godot's `end_keyboard_connecting`.
pub(crate) fn end_keyboard(
    registry: &mut Registry,
    g: Entity,
    n: Entity,
    input: i32,
    output: i32,
    cause: u32,
) {
    let s = *registry.get::<UiGraphEdit>(g).unwrap();
    let st = gesture(registry, g);
    let mut target = None;
    for (i, out) in [(input, false), (output, true)] {
        let Some(p) = (i != -1).then(|| port_of(registry, n, i, out)).flatten() else {
            continue;
        };
        let (out_t, in_t) = if out {
            (p.kind, st.connecting_type)
        } else {
            (st.connecting_type, p.kind)
        };
        if type_fits(registry, g, n, out_t, in_t) {
            target = Some((i, port_pos(registry, n, &p, s.zoom)));
        }
    }
    gesture_put(registry, g, |st| {
        st.connecting_valid = true;
        st.target_valid = target.is_some();
        if let Some((i, pos)) = target {
            st.connecting_to = pos;
            st.connecting_target = Some(n);
            st.target_port = i;
        }
    });
    finish(registry, g, [0.0; 2], cause);
    gesture_put(registry, g, |st| st.keyboard_connecting = false);
    if gesture(registry, g).connecting {
        drag_end(registry, g, cause);
    }
}

/// The graph node connected to input port `port` of `n` (`output` false) or fed by its output
/// port (Godot's `get_input_connection_target` and `get_output_connection_target`).
pub(crate) fn connection_target(
    registry: &Registry,
    g: Entity,
    n: Entity,
    port: i32,
    output: bool,
) -> Option<Entity> {
    table(registry, g).into_iter().find_map(|c| {
        let (at, at_port, other) = if output {
            (c.from, c.from_port, c.to)
        } else {
            (c.to, c.to_port, c.from)
        };
        (at == n && at_port == port && registry.get::<UiGraphNode>(other).is_some())
            .then_some(other)
    })
}

/// Marks the connection under `at` (the graph edit's rect space) hovered.
pub(crate) fn hover(registry: &mut Registry, g: Entity, at: V2) {
    let i = closest_index(registry, g, at, 4.0).map_or(-1, |i| i as i32);
    if gesture(registry, g).hovered != i {
        gesture_put(registry, g, |st| st.hovered = i);
    }
}

/// Removes the connections of `g` whose nodes are gone, unless kept alive (Godot's dead
/// connections).
pub(crate) fn sync(registry: &mut Registry, g: Entity) {
    let t = table(registry, g);
    let alive =
        |n: Entity| registry.get::<UiGraphNode>(n).is_some() && graph_of(registry, n) == Some(g);
    let kept: Vec<_> = t
        .iter()
        .copied()
        .filter(|c| c.keep_alive || (alive(c.from) && alive(c.to)))
        .collect();
    if kept.len() != t.len() {
        write_table(registry, g, &kept);
    }
}

// Drawing.

fn lerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Godot's `Color::blend`: `over` composited over `c`.
fn blend(c: [f32; 4], over: [f32; 4]) -> [f32; 4] {
    let sa = 1.0 - over[3];
    let a = c[3] * sa + over[3];
    if a == 0.0 {
        return [0.0; 4];
    }
    let rgb: [f32; 3] = std::array::from_fn(|i| (c[i] * c[3] * sa + over[i] * over[3]) / a);
    [rgb[0], rgb[1], rgb[2], a]
}

/// One colour per point, from `from` to `to` by the length along the line (a gradient).
fn gradient(points: &[V2], from: [f32; 4], to: [f32; 4]) -> Vec<[f32; 4]> {
    let mut at = vec![0.0f32];
    for w in points.windows(2) {
        at.push(at.last().unwrap() + dist(w[0], w[1]));
    }
    let total = at.last().copied().unwrap_or(0.0);
    at.iter()
        .map(|&d| lerp(from, to, if total > 0.0 { d / total } else { 0.0 }))
        .collect()
}

fn base_scale(registry: &mut Registry) -> f32 {
    all::<UiSettings>(registry)
        .first()
        .map_or(1.0, |(_, s)| s.theme_scale)
}

/// A connection line: a `connection_rim_color` strip `width` wide with the gradient inside it.
fn stroke(
    l: &mut DrawList,
    points: &[V2],
    from: [f32; 4],
    to: [f32; 4],
    rim: [f32; 4],
    width: f32,
) {
    l.polyline(points, &[rim], width, true);
    let colors = gradient(points, from, to);
    l.polyline(points, &colors, (width - 3.0).max(1.0), true);
}

/// The connections layer's drawing: each connection whose nodes show, its colours moved toward
/// `activity` by its activity, tinted with `connection_hover_tint_color` and thickened by
/// `connection_hover_thickness` percent while hovered.
pub(crate) fn draw_connections(registry: &mut Registry, g: Entity) -> DrawList {
    let mut l = DrawList::new();
    let s = *registry.get::<UiGraphEdit>(g).unwrap();
    let st = gesture(registry, g);
    let width = s.connection_lines_thickness * base_scale(registry) + 4.0;
    let activity = value(registry, g, DATA_COLOR, "activity").color();
    let tint = value(registry, g, DATA_COLOR, "connection_hover_tint_color").color();
    let thicker = value(registry, g, DATA_CONSTANT, "connection_hover_thickness").int() as f32;
    let rim = value(registry, g, DATA_COLOR, "connection_rim_color").color();
    for (i, c) in table(registry, g).iter().enumerate() {
        let Some((_, _, mut fc, mut tc)) = ends(registry, g, c) else {
            continue;
        };
        let Some(line) = line_of(registry, g, &s, c) else {
            continue;
        };
        if c.activity > 0.0 {
            fc = lerp(fc, activity, c.activity);
            tc = lerp(tc, activity, c.activity);
        }
        let mut w = width;
        if st.hovered == i as i32 {
            fc = blend(fc, tint);
            tc = blend(tc, tint);
            w *= 1.0 + thicker / 100.0;
        }
        stroke(&mut l, &line, fc, tc, rim, w);
    }
    l
}

/// The top layer's drawing: the box selection (`selection_fill`, `selection_stroke`) and the
/// connection being dragged, run output to input, tinted with
/// `connection_valid_target_tint_color` over a valid target.
pub(crate) fn draw_top(registry: &mut Registry, g: Entity) -> DrawList {
    let mut l = DrawList::new();
    let s = *registry.get::<UiGraphEdit>(g).unwrap();
    let st = gesture(registry, g);
    if st.box_selecting {
        let a = st.box_from;
        let b = st.box_to;
        let rect = [
            a[0].min(b[0]),
            a[1].min(b[1]),
            (a[0] - b[0]).abs(),
            (a[1] - b[1]).abs(),
        ];
        let fill = value(registry, g, DATA_COLOR, "selection_fill").color();
        let stroke_c = value(registry, g, DATA_COLOR, "selection_stroke").color();
        l.rect(rect, fill, true, -1.0, false);
        l.rect(rect, stroke_c, false, -1.0, false);
    }
    let from = st.connecting_from.filter(|&n| registry.contains(n));
    if let (true, Some(n)) = (st.connecting, from) {
        let Some(p) = port_of(registry, n, st.connecting_port, st.from_output) else {
            return l;
        };
        let mut a = port_pos(registry, n, &p, s.zoom);
        let mut b = st.connecting_to;
        let mut ac = p.color;
        let mut bc = st.connecting_color;
        if st.target_valid
            && let Some(t) = st.connecting_target.filter(|&t| registry.contains(t))
            && let Some(tp) = port_of(registry, t, st.target_port, !st.from_output)
        {
            let tint = value(
                registry,
                g,
                DATA_COLOR,
                "connection_valid_target_tint_color",
            )
            .color();
            bc = blend(tp.color, tint);
            ac = blend(ac, tint);
        }
        if !st.from_output {
            std::mem::swap(&mut a, &mut b);
            std::mem::swap(&mut ac, &mut bc);
        }
        let line = graph_connection_line(s.connection_lines_curvature, a, b);
        let width = s.connection_lines_thickness * base_scale(registry) + 4.0;
        let rim = value(registry, g, DATA_COLOR, "connection_rim_color").color();
        stroke(&mut l, &line, ac, bc, rim, width);
    }
    l
}
