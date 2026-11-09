//! Graph edits (`graph_edit`, Godot's GraphEdit) and graph elements (`graph_element`, Godot's
//! GraphElement; graph nodes are in `graph_node.rs`): a pannable, zoomable canvas whose element
//! children sit at their `position_offset` in graph space.
//!
//! An element's rect is `position_offset × zoom − scroll_offset` at its size (`size`, at least
//! its minimum), and `luna.ui` scales it by the zoom (`UiTransform::scale`), so elements are
//! scaled, not laid out again, by the zoom. The scroll range is the elements' screen rects
//! (and the origin) grown by the graph edit's size on every side. The view panner of the graph
//! edit (`UiViewPanner`) pans and zooms it. Parts: the scroll bars `h_scroll`, `v_scroll` and
//! the toolbar `menu` (a panel at (10, 10) holding a row of the zoom label, zoom buttons, grid
//! and snapping toggles, the snapping distance and the minimap and arrange buttons), kept last.

use luna_ecs::{Entity, World, component};
use luna_platform_module::{
    INPUT_CAUSE_AGENT, INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_PRESSED, InputEvent,
    KeyboardState, MOD_CTRL, MOD_SHIFT, PLATFORM,
};

use crate::draw::DrawList;
use crate::layout::arrangers::{Kid, Me};
use crate::style::{DATA_COLOR, DATA_ICON, DATA_STYLEBOX, value};
use crate::widgets::button::{UiButton, UiPressable};
use crate::widgets::panner::PanOut;
use crate::widgets::range::{self, UiRange};
use crate::widgets::scroll::{H_SCROLL_PART, V_SCROLL_PART};
use crate::*;

/// `UiGraphEdit::grid_pattern` values.
pub const GRID_PATTERN_LINES: u8 = 0;
pub const GRID_PATTERN_DOTS: u8 = 1;

/// Part name of a graph edit's toolbar panel.
pub const MENU_PART: &str = "menu";
/// Part names of the toolbar's row and its controls, in order.
pub const MENU_HBOX_PART: &str = "menu_hbox";
pub const ZOOM_LABEL_PART: &str = "zoom_label";
pub const ZOOM_OUT_PART: &str = "zoom_out";
pub const ZOOM_RESET_PART: &str = "zoom_reset";
pub const ZOOM_IN_PART: &str = "zoom_in";
pub const GRID_TOGGLE_PART: &str = "grid_toggle";
pub const SNAPPING_TOGGLE_PART: &str = "snapping_toggle";
pub const SNAPPING_DISTANCE_PART: &str = "snapping_distance";
pub const MINIMAP_TOGGLE_PART: &str = "minimap_toggle";
pub const ARRANGE_PART: &str = "arrange";

const GRID_MINOR_STEPS_PER_MAJOR_LINE: i32 = 10;
const GRID_MINOR_STEPS_PER_MAJOR_DOT: i32 = 5;
/// The snapping distance's range.
pub const SNAPPING_DISTANCE_MIN: i32 = 2;
pub const SNAPPING_DISTANCE_MAX: i32 = 100;

/// The toolbar controls: part name, kind, toggle mode, the graph edit's icon, tooltip.
const TOOLBAR: [(&str, &str, bool, &str, &str); 9] = [
    (ZOOM_LABEL_PART, "label", false, "", ""),
    (ZOOM_OUT_PART, "button", false, "zoom_out", "Zoom Out"),
    (ZOOM_RESET_PART, "button", false, "zoom_reset", "Zoom Reset"),
    (ZOOM_IN_PART, "button", false, "zoom_in", "Zoom In"),
    (
        GRID_TOGGLE_PART,
        "button",
        true,
        "grid_toggle",
        "Toggle the visual grid.",
    ),
    (
        SNAPPING_TOGGLE_PART,
        "button",
        true,
        "snapping_toggle",
        "Toggle snapping to the grid.",
    ),
    (
        SNAPPING_DISTANCE_PART,
        "spin_box",
        false,
        "",
        "Change the snapping distance.",
    ),
    (
        MINIMAP_TOGGLE_PART,
        "button",
        true,
        "minimap_toggle",
        "Toggle the graph minimap.",
    ),
    (
        ARRANGE_PART,
        "button",
        false,
        "layout",
        "Automatically arrange selected nodes.",
    ),
];

component! {
    /// A graph edit: elements are placed at `position_offset × zoom − scroll_offset` and scaled
    /// by `zoom` (within `zoom_min`..`zoom_max`; the toolbar steps by `zoom_step`). The grid
    /// (`show_grid`, `grid_pattern` `GRID_PATTERN_*`) has `snapping_distance` spacing (2..100),
    /// to which dragged elements snap while `snapping_enabled` (Ctrl inverts it).
    /// `minimap_enabled` is the minimap toggle's state; `show_menu` shows the toolbar and the
    /// other `show_*` its controls. Written by `luna.ui` while elements are dragged:
    /// `drag_accum` (the pointer's movement since the press), `drag_last` (the pointer as last
    /// seen), `dragging`, `moving` (`begin_node_move` was sent) and `just_selected`.
    /// Connections are curves (`connection_lines_curvature`, 0 straight) `thickness` wide;
    /// `right_disconnects` lets a press on any connected input port detach its connection.
    /// The minimap is `minimap_size` big at `minimap_opacity`.
    pub struct UiGraphEdit {
        pub scroll_offset: [f32; 2],
        pub drag_accum: [f32; 2],
        pub drag_last: [f32; 2],
        pub minimap_size: [f32; 2],
        pub connection_lines_curvature: f32,
        pub connection_lines_thickness: f32,
        pub minimap_opacity: f32,
        pub zoom: f32,
        pub zoom_min: f32,
        pub zoom_max: f32,
        pub zoom_step: f32,
        pub snapping_distance: i32,
        pub snapping_enabled: bool,
        pub show_grid: bool,
        pub grid_pattern: u8,
        pub minimap_enabled: bool,
        pub show_menu: bool,
        pub show_zoom_label: bool,
        pub show_zoom_buttons: bool,
        pub show_grid_buttons: bool,
        pub show_minimap_button: bool,
        pub show_arrange_button: bool,
        pub dragging: bool,
        pub moving: bool,
        pub just_selected: bool,
        pub connection_lines_antialiased: bool,
        pub right_disconnects: bool,
    }
}

impl Default for UiGraphEdit {
    fn default() -> Self {
        UiGraphEdit {
            scroll_offset: [0.0; 2],
            drag_accum: [0.0; 2],
            drag_last: [0.0; 2],
            minimap_size: [240.0, 160.0],
            connection_lines_curvature: 0.5,
            connection_lines_thickness: 4.0,
            minimap_opacity: 0.65,
            zoom: 1.0,
            // Eight steps of 1.2 out, four in.
            zoom_min: 0.232_567_95,
            zoom_max: 2.073_600_3,
            zoom_step: 1.2,
            snapping_distance: 20,
            snapping_enabled: true,
            show_grid: true,
            grid_pattern: GRID_PATTERN_LINES,
            minimap_enabled: true,
            show_menu: true,
            show_zoom_label: false,
            show_zoom_buttons: true,
            show_grid_buttons: true,
            show_minimap_button: true,
            show_arrange_button: true,
            dragging: false,
            moving: false,
            just_selected: false,
            connection_lines_antialiased: true,
            right_disconnects: false,
        }
    }
}

component! {
    /// A graph element, a child of a graph edit: at `position_offset` in graph space, `size`
    /// big (at least its minimum; 0 is the minimum). Only `selectable` elements are
    /// `selected`; selected `draggable` ones move with the pointer; a `resizable` one resizes
    /// from its `resizer` icon at the bottom-right. Written by `luna.ui`: `drag_from` (the
    /// offset when a drag began), `resizing`, `resize_from` (the pointer at the resize's start,
    /// in the element's space) and `resize_size` (its size then), `box_was` (selected when a
    /// box selection began). `frame` is the graph frame it is attached to.
    pub struct UiGraphElement {
        pub frame: Option<Entity>,
        pub position_offset: [f32; 2],
        pub size: [f32; 2],
        pub drag_from: [f32; 2],
        pub resize_from: [f32; 2],
        pub resize_size: [f32; 2],
        pub selected: bool,
        pub selectable: bool,
        pub draggable: bool,
        pub resizable: bool,
        pub resizing: bool,
        pub box_was: bool,
    }
}

impl Default for UiGraphElement {
    fn default() -> Self {
        UiGraphElement {
            frame: None,
            position_offset: [0.0; 2],
            size: [0.0; 2],
            drag_from: [0.0; 2],
            resize_from: [0.0; 2],
            resize_size: [0.0; 2],
            selected: false,
            selectable: true,
            draggable: true,
            resizable: false,
            resizing: false,
            box_was: false,
        }
    }
}

component! {
    /// Input of `luna.ui.graph.v1` `set_zoom`.
    #[derive(Default)]
    pub struct GraphZoom {
        pub node: Option<Entity>,
        pub center: [f32; 2],
        pub zoom: f32,
        pub custom: u32,
    }
}

component! {
    /// Input of `luna.ui.graph.v1` `set_scroll_offset` and `set_position_offset`.
    #[derive(Default)]
    pub struct GraphPoint { pub node: Option<Entity>, pub at: [f32; 2] }
}

component! {
    /// Input of `luna.ui.graph.v1` `set_selected`.
    #[derive(Default)]
    pub struct GraphSelect { pub node: Option<Entity>, pub selected: u32 }
}

component! {
    /// Input of `luna.ui.graph.v1` `select_only`.
    #[derive(Default)]
    pub struct GraphSelectOnly { pub node: Option<Entity>, pub element: Option<Entity> }
}

component! {
    /// Output of the `luna.ui.graph.v1` entries that return nothing.
    #[derive(Default)]
    pub struct GraphDone {}
}

component! {
    /// A connection of graph edit `node` in `luna.ui.graph.v1`: output port `from_port` of
    /// `from` to input port `to_port` of `to`, its `activity` and `keep_alive` (1 kept).
    #[derive(Default)]
    pub struct GraphLink {
        pub node: Option<Entity>,
        pub from: Option<Entity>,
        pub to: Option<Entity>,
        pub from_port: i32,
        pub to_port: i32,
        pub activity: f32,
        pub keep_alive: u32,
    }
}

impl GraphLink {
    fn of(g: Entity, c: &super::graph_connect::GraphConnection) -> GraphLink {
        GraphLink {
            node: Some(g),
            from: Some(c.from),
            to: Some(c.to),
            from_port: c.from_port,
            to_port: c.to_port,
            activity: c.activity,
            keep_alive: c.keep_alive as u32,
        }
    }
}

component! {
    /// Input of `luna.ui.graph.v1` `set_type_rule`.
    #[derive(Default)]
    pub struct GraphTypeRule { pub node: Option<Entity>, pub rule: u32, pub a: i32, pub b: i32, pub on: u32 }
}

component! {
    /// Input of `luna.ui.graph.v1` `attach_to_frame`.
    #[derive(Default)]
    pub struct GraphAttach { pub node: Option<Entity>, pub frame: Option<Entity> }
}

component! {
    /// Input of the `luna.ui.graph.v1` entries that act on one graph edit.
    #[derive(Default)]
    pub struct GraphOf { pub node: Option<Entity> }
}

component! {
    /// Input of `luna.ui.graph.v1` `connection`.
    #[derive(Default)]
    pub struct GraphIndex { pub node: Option<Entity>, pub index: u32 }
}

component! {
    /// Input of `luna.ui.graph.v1` `closest_connection`.
    #[derive(Default)]
    pub struct GraphNear { pub node: Option<Entity>, pub at: [f32; 2], pub max_distance: f32 }
}

luna_app::api_facade! {
    /// Typed calls into `luna.ui.graph.v1`: zoom, scrolling, element placement and selection,
    /// slots and ports, connections, type rules, frames and arranging of graph edits from any
    /// module.
    pub mod graph_api = "luna.ui.graph.v1" {
        0 => fn set_zoom(GraphZoom) -> GraphDone;
        1 => fn set_scroll_offset(GraphPoint) -> GraphDone;
        2 => fn set_position_offset(GraphPoint) -> GraphDone;
        3 => fn set_selected(GraphSelect) -> GraphDone;
        4 => fn select_only(GraphSelectOnly) -> GraphDone;
        5 => fn set_slot(crate::widgets::graph_node::GraphSetSlot) -> GraphDone;
        6 => fn clear_slot(crate::widgets::graph_node::GraphClearSlot) -> GraphDone;
        7 => fn port(crate::widgets::graph_node::GraphPortOf) -> crate::widgets::graph_node::GraphPort;
        8 => fn connect(GraphLink) -> GraphDone;
        9 => fn disconnect(GraphLink) -> GraphDone;
        10 => fn set_connection_activity(GraphLink) -> GraphDone;
        11 => fn connection(GraphIndex) -> GraphLink;
        12 => fn closest_connection(GraphNear) -> GraphLink;
        13 => fn set_type_rule(GraphTypeRule) -> GraphDone;
        14 => fn attach_to_frame(GraphAttach) -> GraphDone;
        15 => fn arrange(GraphOf) -> GraphDone;
        16 => fn end_connection_drag(GraphOf) -> GraphDone;
    }
}

/// Provides `luna.ui.graph.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide_api(include_str!("../../api/luna.ui.graph.v1.json"), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use super::graph_connect as gc;
    use super::graph_node as gn;
    use luna_abi::status::{INVALID, NOT_FOUND, WRONG_PHASE};
    let cause = events::CAUSE_API;
    let edit = |w: &World, e: Option<Entity>| {
        e.filter(|&e| w.contains(e) && w.get::<UiGraphEdit>(e).is_some())
    };
    let element = |w: &World, e: Option<Entity>| {
        e.filter(|&e| w.contains(e) && w.get::<UiGraphElement>(e).is_some())
    };
    let node = |w: &World, e: Option<Entity>| {
        e.filter(|&e| w.contains(e) && w.get::<gn::UiGraphNode>(e).is_some())
    };
    macro_rules! input {
        ($t:ty) => {{
            let Ok(i) = call.input::<$t>() else {
                return INVALID;
            };
            let Some(w) = call.world.write() else {
                return WRONG_PHASE;
            };
            (i, w)
        }};
    }
    match call.entry {
        0 => {
            let (i, w) = input!(GraphZoom);
            let Some(g) = edit(w, i.node) else {
                return NOT_FOUND;
            };
            if i.custom != 0 {
                set_graph_zoom_custom(w, g, i.zoom, i.center, cause);
            } else {
                set_graph_zoom(w, g, i.zoom, cause);
            }
        }
        1 => {
            let (i, w) = input!(GraphPoint);
            let Some(g) = edit(w, i.node) else {
                return NOT_FOUND;
            };
            let _ = set_graph_scroll_offset(w, g, i.at);
        }
        2 => {
            let (i, w) = input!(GraphPoint);
            let Some(e) = element(w, i.node) else {
                return NOT_FOUND;
            };
            set_position_offset_by(w, e, i.at, cause);
        }
        3 => {
            let (i, w) = input!(GraphSelect);
            let Some(e) = element(w, i.node) else {
                return NOT_FOUND;
            };
            select_by(w, e, i.selected != 0, cause);
        }
        4 => {
            let (i, w) = input!(GraphSelectOnly);
            let Some(g) = edit(w, i.node) else {
                return NOT_FOUND;
            };
            if i.element.is_some() && element(w, i.element).is_none() {
                return INVALID;
            }
            select_only_by(w, g, i.element, cause);
        }
        5 => {
            let (i, w) = input!(gn::GraphSetSlot);
            let Some(n) = node(w, i.node) else {
                return NOT_FOUND;
            };
            if gn::set_graph_slot(w, n, i.index, i.slot()).is_err() {
                return INVALID;
            }
        }
        6 => {
            let (i, w) = input!(gn::GraphClearSlot);
            let Some(n) = node(w, i.node) else {
                return NOT_FOUND;
            };
            if i.index < 0 {
                gn::clear_graph_slots(w, n);
            } else {
                gn::clear_graph_slot(w, n, i.index);
            }
        }
        7 => {
            let (i, w) = input!(gn::GraphPortOf);
            let Some(n) = node(w, i.node) else {
                return NOT_FOUND;
            };
            let ports = gn::graph_ports(w, n, i.output != 0);
            return match ports.get(i.index as usize) {
                Some(p) => call.output(p),
                None => INVALID,
            };
        }
        8..=10 => {
            let (i, w) = input!(GraphLink);
            let Some(g) = edit(w, i.node) else {
                return NOT_FOUND;
            };
            let (Some(from), Some(to)) = (i.from, i.to) else {
                return INVALID;
            };
            let (fp, tp) = (i.from_port, i.to_port);
            match call.entry {
                8 => {
                    let _ = gc::connect_graph_nodes(w, g, from, fp, to, tp, i.keep_alive != 0);
                }
                9 => gc::disconnect_graph_nodes(w, g, from, fp, to, tp),
                _ => gc::set_graph_connection_activity(w, g, from, fp, to, tp, i.activity),
            }
        }
        11 => {
            let (i, w) = input!(GraphIndex);
            let Some(g) = edit(w, i.node) else {
                return NOT_FOUND;
            };
            let all = gc::graph_connections(w, g);
            return match all.get(i.index as usize) {
                Some(c) => call.output(&GraphLink::of(g, c)),
                None => INVALID,
            };
        }
        12 => {
            let (i, w) = input!(GraphNear);
            let Some(g) = edit(w, i.node) else {
                return NOT_FOUND;
            };
            return match gc::closest_graph_connection(w, g, i.at, i.max_distance) {
                Some(c) => call.output(&GraphLink::of(g, &c)),
                None => INVALID,
            };
        }
        13 => {
            let (i, w) = input!(GraphTypeRule);
            let Some(g) = edit(w, i.node) else {
                return NOT_FOUND;
            };
            if gc::set_graph_type_rule(w, g, i.rule, i.a, i.b, i.on != 0).is_err() {
                return INVALID;
            }
        }
        14 => {
            let (i, w) = input!(GraphAttach);
            let Some(e) = element(w, i.node) else {
                return NOT_FOUND;
            };
            let r = match i.frame {
                Some(f) => super::graph_frame::attach_graph_element_to_frame(w, e, f),
                None => super::graph_frame::detach_graph_element_from_frame(w, e),
            };
            if r.is_err() {
                return INVALID;
            }
        }
        _ => {
            let (i, w) = input!(GraphOf);
            let Some(g) = edit(w, i.node) else {
                return NOT_FOUND;
            };
            if call.entry == 15 {
                super::graph_arrange::arrange(w, g, cause);
            } else if gc::force_graph_connection_drag_end(w, g).is_err() {
                return INVALID;
            }
        }
    }
    call.output(&GraphDone {})
}

pub(crate) fn register(world: &mut World) {
    world.register::<UiGraphEdit>();
    world.register::<UiGraphElement>();
    super::graph_node::register(world);
    super::graph_connect::register(world);
    super::graph_frame::register(world);
}

/// Defines the kinds `graph_edit` and `graph_element` (and `graph_node`) when they are missing.
pub(crate) fn define_kinds(world: &mut World) {
    if let Some(e) = kinds::define(world, "graph_edit", "GraphEdit") {
        let canvas = UiCanvas {
            clip_contents: true,
            ..UiCanvas::default()
        };
        let focus = UiFocus {
            mode: FOCUS_ALL,
            ..UiFocus::default()
        };
        let panner = widgets::panner::UiViewPanner::default();
        let gesture = super::graph_connect::UiGraphGesture::default();
        world.insert(e, (UiGraphEdit::default(), panner, canvas, focus, gesture));
    }
    if let Some(e) = kinds::define(world, "graph_element", "GraphElement") {
        world.insert(e, element_defaults());
    }
    super::graph_node::define_kinds(world);
    super::graph_frame::define_kinds(world);
}

/// What every element kind starts with: Container's maximum propagation and the mouse
/// passing to the graph edit (Godot forces it on elements a graph edit gets).
pub(crate) fn element_defaults() -> (UiGraphElement, UiPlace, UiMouse) {
    let place = UiPlace {
        propagate_max: true,
        ..UiPlace::default()
    };
    let mouse = UiMouse {
        filter: MOUSE_PASS,
        ..UiMouse::default()
    };
    (UiGraphElement::default(), place, mouse)
}

/// The theme items a graph edit or graph element reads.
pub(crate) fn theme_items(world: &World, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    if world.get::<UiGraphEdit>(e).is_some() {
        return Some(&[
            (DATA_STYLEBOX, "panel"),
            (DATA_STYLEBOX, "panel_focus"),
            (DATA_STYLEBOX, "menu_panel"),
            (DATA_COLOR, "grid_minor"),
            (DATA_COLOR, "grid_major"),
            (DATA_ICON, "zoom_out"),
            (DATA_ICON, "zoom_in"),
            (DATA_ICON, "zoom_reset"),
            (DATA_ICON, "grid_toggle"),
            (DATA_ICON, "minimap_toggle"),
            (DATA_ICON, "snapping_toggle"),
            (DATA_ICON, "layout"),
        ]);
    }
    if let Some(items) = super::graph_node::theme_items(world, e) {
        return Some(items);
    }
    if let Some(items) = super::graph_frame::theme_items(world, e) {
        return Some(items);
    }
    world
        .get::<UiGraphElement>(e)
        .map(|_| -> &'static [(u8, &'static str)] { &[(DATA_ICON, "resizer")] })
}

pub(crate) fn edit_of(world: &World, g: Entity) -> Result<UiGraphEdit, String> {
    world
        .get::<UiGraphEdit>(g)
        .copied()
        .filter(|_| world.get::<UiNode>(g).is_some())
        .ok_or_else(|| format!("entity {} is no graph edit", g.to_bits()))
}

pub(crate) fn element_of(world: &World, e: Entity) -> Result<UiGraphElement, String> {
    world
        .get::<UiGraphElement>(e)
        .copied()
        .filter(|_| world.get::<UiNode>(e).is_some())
        .ok_or_else(|| format!("entity {} is no graph element", e.to_bits()))
}

/// Writes `v` unless `e` holds it already; returns whether it wrote.
pub(crate) fn put<T: luna_ecs::Component + PartialEq>(world: &mut World, e: Entity, v: T) -> bool {
    let differs = world.get::<T>(e) != Some(&v);
    if differs {
        world.insert(e, (v,));
    }
    differs
}

pub(crate) fn emit_f(world: &mut World, kind: &str, cause: u32, e: Entity, f: &[f32]) {
    let mut ev = events::event(world, kind, cause, e);
    for (i, v) in f.iter().enumerate() {
        ev.f[i] = *v as f64;
    }
    events::emit(world, ev, &[]);
}

pub(crate) fn is_part(world: &World, e: Entity) -> bool {
    world
        .get::<UiNode>(e)
        .is_some_and(|n| n.flags & NODE_PART != 0)
}

/// The graph elements of graph edit `g`, in child order.
pub fn graph_elements(world: &World, g: Entity) -> Vec<Entity> {
    let kids = tree::children(world, g);
    kids.into_iter()
        .filter(|&k| world.get::<UiGraphElement>(k).is_some() && !is_part(world, k))
        .collect()
}

/// The graph edit holding element `e`.
pub(crate) fn graph_of(world: &World, e: Entity) -> Option<Entity> {
    tree::parent(world, e).filter(|&g| world.get::<UiGraphEdit>(g).is_some())
}

pub(crate) fn size_of(world: &World, e: Entity) -> [f32; 2] {
    world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size)
}

/// The scroll range of graph edit `g` as last laid out (Godot's `min_scroll_offset`,
/// `max_scroll_offset`): every element's rect in screen space and the origin, grown by the
/// graph edit's size on every side.
pub fn graph_scroll_range(world: &World, g: Entity) -> Result<([f32; 2], [f32; 2]), String> {
    let s = edit_of(world, g)?;
    let (mut lo, mut hi) = ([0.0f32; 2], [0.0f32; 2]);
    for e in graph_elements(world, g) {
        let el = world.get::<UiGraphElement>(e).unwrap();
        let size = size_of(world, e);
        for a in 0..2 {
            lo[a] = lo[a].min(el.position_offset[a] * s.zoom);
            hi[a] = hi[a].max((el.position_offset[a] + size[a]) * s.zoom);
        }
    }
    let size = size_of(world, g);
    Ok((
        std::array::from_fn(|a| lo[a] - size[a]),
        std::array::from_fn(|a| hi[a] + size[a]),
    ))
}

/// `v` clamped to the scroll range of `g` less its size, per axis.
fn clamp_scroll(world: &World, g: Entity, v: [f32; 2]) -> [f32; 2] {
    let (lo, hi) = graph_scroll_range(world, g).unwrap_or(([0.0; 2], [0.0; 2]));
    let size = size_of(world, g);
    std::array::from_fn(|a| v[a].max(lo[a]).min(hi[a] - size[a]))
}

/// Scrolls graph edit `g` to `offset`, clamped to its scroll range (Godot's
/// `set_scroll_offset`); emits nothing.
pub fn set_graph_scroll_offset(
    world: &mut World,
    g: Entity,
    offset: [f32; 2],
) -> Result<(), String> {
    let s = edit_of(world, g)?;
    let scroll_offset = clamp_scroll(world, g, offset);
    put(world, g, UiGraphEdit { scroll_offset, ..s });
    Ok(())
}

fn scrolled(world: &mut World, g: Entity, cause: u32) {
    let s = *world.get::<UiGraphEdit>(g).unwrap();
    emit_f(world, "scroll_offset_changed", cause, g, &s.scroll_offset);
}

/// Zooms graph edit `g` to `zoom` about its centre (Godot's `set_zoom`).
pub fn set_graph_zoom(world: &mut World, g: Entity, zoom: f32, cause: u32) {
    let size = size_of(world, g);
    set_graph_zoom_custom(world, g, zoom, [size[0] / 2.0, size[1] / 2.0], cause);
}

/// Zooms graph edit `g` to `zoom` (clamped to its limits) keeping the graph point under
/// `center` (in its rect space) where it is while it shows; a change emits
/// `scroll_offset_changed` (Godot's `set_zoom_custom`).
pub fn set_graph_zoom_custom(
    world: &mut World,
    g: Entity,
    zoom: f32,
    center: [f32; 2],
    cause: u32,
) {
    let Ok(s) = edit_of(world, g) else { return };
    let zoom = zoom.max(s.zoom_min).min(s.zoom_max);
    if zoom == s.zoom {
        return;
    }
    let anchor: [f32; 2] = std::array::from_fn(|a| (s.scroll_offset[a] + center[a]) / s.zoom);
    let scroll_offset = if input::shown_in(world, g).is_some() {
        std::array::from_fn(|a| anchor[a] * zoom - center[a])
    } else {
        s.scroll_offset
    };
    put(
        world,
        g,
        UiGraphEdit {
            zoom,
            scroll_offset,
            ..s
        },
    );
    scrolled(world, g, cause);
}

/// Sets the zoom limits of graph edit `g` and zooms into them (Godot's `set_zoom_min` and
/// `set_zoom_max`); an error when `min` exceeds `max`.
pub fn set_graph_zoom_limits(
    world: &mut World,
    g: Entity,
    min: f32,
    max: f32,
) -> Result<(), String> {
    let s = edit_of(world, g)?;
    if min > max {
        return Err(format!("the minimum zoom {min} exceeds the maximum {max}"));
    }
    put(
        world,
        g,
        UiGraphEdit {
            zoom_min: min,
            zoom_max: max,
            ..s
        },
    );
    set_graph_zoom(world, g, s.zoom, events::CAUSE_API);
    Ok(())
}

/// Sets the toolbar's zoom step of graph edit `g` (its absolute value) and its panner's wheel
/// zoom factor (Godot's `set_zoom_step`); an error when it is not finite.
pub fn set_graph_zoom_step(world: &mut World, g: Entity, step: f32) -> Result<(), String> {
    let s = edit_of(world, g)?;
    let step = step.abs();
    if !step.is_finite() {
        return Err(format!("the zoom step {step} is not finite"));
    }
    if step == s.zoom_step {
        return Ok(());
    }
    put(
        world,
        g,
        UiGraphEdit {
            zoom_step: step,
            ..s
        },
    );
    if let Some(&p) = world.get::<widgets::panner::UiViewPanner>(g) {
        let p = widgets::panner::UiViewPanner {
            scroll_zoom_factor: step,
            ..p
        };
        put(world, g, p);
    }
    Ok(())
}

/// Sets the grid spacing of graph edit `g`; an error outside 2..100 (Godot's
/// `set_snapping_distance`).
pub fn set_snapping_distance(world: &mut World, g: Entity, distance: i32) -> Result<(), String> {
    let s = edit_of(world, g)?;
    if !(SNAPPING_DISTANCE_MIN..=SNAPPING_DISTANCE_MAX).contains(&distance) {
        return Err(format!(
            "the snapping distance {distance} is not within {SNAPPING_DISTANCE_MIN}..{SNAPPING_DISTANCE_MAX}"
        ));
    }
    put(
        world,
        g,
        UiGraphEdit {
            snapping_distance: distance,
            ..s
        },
    );
    Ok(())
}

pub(crate) fn snapping(s: &UiGraphEdit) -> f32 {
    s.snapping_distance
        .clamp(SNAPPING_DISTANCE_MIN, SNAPPING_DISTANCE_MAX) as f32
}

/// `v` on the grid of `step` (Godot's `snappedf`).
pub(crate) fn snapped(v: [f32; 2], step: f32) -> [f32; 2] {
    v.map(|x| (x / step + 0.5).floor() * step)
}

/// Moves graph element `e` to `offset` in graph space; a change emits `position_offset_changed`
/// (Godot's `set_position_offset`).
pub fn set_graph_position_offset(
    world: &mut World,
    e: Entity,
    offset: [f32; 2],
) -> Result<(), String> {
    element_of(world, e)?;
    set_position_offset_by(world, e, offset, events::CAUSE_API);
    Ok(())
}

pub(crate) fn set_position_offset_by(world: &mut World, e: Entity, offset: [f32; 2], cause: u32) {
    let Ok(el) = element_of(world, e) else { return };
    if el.position_offset == offset {
        return;
    }
    put(
        world,
        e,
        UiGraphElement {
            position_offset: offset,
            ..el
        },
    );
    let ev = events::event(world, "position_offset_changed", cause, e);
    events::emit(world, ev, &[]);
}

/// Selects (`selected`) or deselects graph element `e` when it is selectable: a change emits
/// `node_selected` or `node_deselected` from it, then the same from its graph edit with `item`
/// the element (Godot's `set_selected`).
pub fn set_graph_element_selected(
    world: &mut World,
    e: Entity,
    selected: bool,
) -> Result<(), String> {
    element_of(world, e)?;
    select_by(world, e, selected, events::CAUSE_API);
    Ok(())
}

pub(crate) fn select_by(world: &mut World, e: Entity, selected: bool, cause: u32) {
    let Ok(el) = element_of(world, e) else { return };
    if !el.selectable || el.selected == selected {
        return;
    }
    put(world, e, UiGraphElement { selected, ..el });
    let kind = if selected {
        "node_selected"
    } else {
        "node_deselected"
    };
    let ev = events::event(world, kind, cause, e);
    events::emit(world, ev, &[]);
    if let Some(g) = graph_of(world, e) {
        let mut ev = events::event(world, kind, cause, g);
        ev.item = Some(e);
        events::emit(world, ev, &[]);
    }
}

/// Selects exactly `element` among the elements of graph edit `g`, or none (Godot's
/// `GraphEdit.set_selected`), last element first.
pub fn select_only_graph_element(
    world: &mut World,
    g: Entity,
    element: Option<Entity>,
) -> Result<(), String> {
    edit_of(world, g)?;
    select_only_by(world, g, element, events::CAUSE_API);
    Ok(())
}

pub(crate) fn select_only_by(world: &mut World, g: Entity, element: Option<Entity>, cause: u32) {
    for e in graph_elements(world, g).into_iter().rev() {
        select_by(world, e, Some(e) == element, cause);
    }
}

/// The child of graph edit `g` that is its part `name`, or the descendant of its toolbar
/// that is.
pub fn graph_part(world: &World, g: Entity, name: &str) -> Option<Entity> {
    let sym = world.symbol(name)?.0;
    let mut stack = tree::children(world, g);
    while let Some(k) = stack.pop() {
        let p = world.get::<UiPart>(k);
        if p.is_some_and(|p| p.owner == Some(g) && p.part == sym) {
            return Some(k);
        }
        if p.is_some_and(|p| p.owner == Some(g)) {
            stack.extend(tree::children(world, k));
        }
    }
    None
}

/// The toolbar row of graph edit `g`, where controls may be added (Godot's `get_menu_hbox`);
/// spawned with the other parts when missing.
pub fn graph_toolbar(world: &mut World, g: Entity) -> Result<Entity, String> {
    edit_of(world, g)?;
    ensure_parts(world, g);
    Ok(graph_part(world, g, MENU_HBOX_PART).expect("the parts were made"))
}

fn tag(world: &mut World, e: Entity, g: Entity, name: &str) {
    let part = world.intern(name).0;
    world.insert(
        e,
        (UiPart {
            owner: Some(g),
            part,
        },),
    );
}

pub(crate) fn spawn_part(world: &mut World, g: Entity, kind: &str, name: &str) -> Entity {
    let p = spawn(world, kind, Some(g)).expect("a graph edit is a node");
    world.get_mut::<UiNode>(p).unwrap().flags |= NODE_PART;
    tag(world, p, g, name);
    p
}

/// Spawns the toolbar: a panel at (10, 10) holding a row of controls.
fn spawn_menu(world: &mut World, g: Entity) -> Entity {
    let menu = spawn_part(world, g, "panel_container", MENU_PART);
    let place = world.get_mut::<UiPlace>(menu).unwrap();
    place.offsets = [10.0, 10.0, 10.0, 10.0];
    let hbox = spawn(world, "hbox", Some(menu)).expect("the toolbar is a node");
    tag(world, hbox, g, MENU_HBOX_PART);
    let scale = all::<UiSettings>(world)
        .first()
        .map_or(1.0, |(_, s)| s.theme_scale);
    let tooltip = world.register_blob(input::TOOLTIP_BLOB);
    let flat = world.intern("FlatButton").0;
    for (name, kind, toggle, _, tip) in TOOLBAR {
        let c = spawn(world, kind, Some(hbox)).expect("the toolbar row is a node");
        tag(world, c, g, name);
        if !tip.is_empty() {
            world.set_blob(c, tooltip, tip.as_bytes().to_vec());
        }
        if let Some(p) = world.get_mut::<UiPressable>(c) {
            p.toggle_mode = toggle;
        }
        if kind == "button" {
            world.get_mut::<UiStyle>(c).unwrap().variation = flat;
            world.get_mut::<UiFocus>(c).unwrap().mode = FOCUS_ACCESSIBILITY;
        }
        if kind == "label" {
            let l = world.get_mut::<text::UiLabel>(c).unwrap();
            l.h_align = text::ALIGN_H_CENTER;
            let place = world.get_mut::<UiPlace>(c).unwrap();
            place.size_flags[1] = SIZE_SHRINK_CENTER;
            place.min_size = [48.0 * scale, 0.0];
        }
        if kind == "spin_box" {
            let r = world.get_mut::<UiRange>(c).unwrap();
            (r.min, r.max, r.step) = (
                SNAPPING_DISTANCE_MIN as f64,
                SNAPPING_DISTANCE_MAX as f64,
                1.0,
            );
        }
    }
    menu
}

/// Spawns the scroll bars along the bottom and the end edge.
fn spawn_bar(world: &mut World, g: Entity, name: &str) -> Entity {
    let h = name == H_SCROLL_PART;
    let kind = if h { "hscroll_bar" } else { "vscroll_bar" };
    let bar = spawn_part(world, g, kind, name);
    let place = world.get_mut::<UiPlace>(bar).unwrap();
    if h {
        place.anchors = [0.0, 1.0, 1.0, 1.0];
        place.grow[1] = GROW_BEGIN;
    } else {
        place.anchors = [1.0, 0.0, 1.0, 1.0];
        place.grow[0] = GROW_BEGIN;
    }
    // Room to scroll before the first layout.
    let r = world.get_mut::<UiRange>(bar).unwrap();
    (r.min, r.max) = (-10000.0, 10000.0);
    bar
}

/// Part name of the layer drawing a graph edit's connections, after its frames.
pub const CONNECTIONS_PART: &str = "connections";
/// Part name of the layer drawing the box selection and the connection being dragged.
pub const TOP_LAYER_PART: &str = "top_layer";
/// Part name of the minimap.
pub const MINIMAP_PART: &str = "minimap";

const PARTS: [&str; 5] = [
    TOP_LAYER_PART,
    H_SCROLL_PART,
    V_SCROLL_PART,
    MENU_PART,
    MINIMAP_PART,
];

/// Spawns a layer filling the graph edit that ignores the mouse.
fn spawn_layer(world: &mut World, g: Entity, name: &str) -> Entity {
    let l = spawn_part(world, g, "control", name);
    world.get_mut::<UiPlace>(l).unwrap().anchors = [0.0, 0.0, 1.0, 1.0];
    world.get_mut::<UiMouse>(l).unwrap().filter = MOUSE_IGNORE;
    l
}

fn find_part(world: &World, g: Entity, sym: u32) -> Option<Entity> {
    tree::children(world, g).into_iter().find(|&k| {
        world
            .get::<UiPart>(k)
            .is_some_and(|p| p.owner == Some(g) && p.part == sym)
    })
}

/// The parts of graph edit `g`, spawned when missing; the connections layer (returned last)
/// is kept after the frames, the others after the elements.
fn ensure_parts(world: &mut World, g: Entity) -> ([Entity; 5], Entity) {
    let mut out = [g; 5];
    for (i, name) in PARTS.iter().enumerate() {
        let sym = world.intern(name).0;
        out[i] = match find_part(world, g, sym) {
            Some(p) => p,
            None if *name == MENU_PART => spawn_menu(world, g),
            None if *name == TOP_LAYER_PART => spawn_layer(world, g, name),
            None if *name == MINIMAP_PART => super::graph_minimap::spawn(world, g),
            None => spawn_bar(world, g, name),
        };
    }
    let sym = world.intern(CONNECTIONS_PART).0;
    let layer = match find_part(world, g, sym) {
        Some(p) => p,
        None => spawn_layer(world, g, CONNECTIONS_PART),
    };
    order(world, g, layer, &out);
    (out, layer)
}

/// How many frames hold element `e`, one in another.
pub(crate) fn frame_depth(world: &World, e: Entity) -> usize {
    let mut depth = 0;
    let mut x = e;
    while let Some(f) = world.get::<UiGraphElement>(x).and_then(|el| el.frame) {
        depth += 1;
        x = f;
        if depth > 64 {
            break;
        }
    }
    depth
}

/// Keeps the children of `g` in Godot's drawing order: frames (outer ones first), the
/// connections layer, the other children, the parts.
fn order(world: &mut World, g: Entity, layer: Entity, parts: &[Entity; 5]) {
    let kids = tree::children(world, g);
    let is_frame = |k: &Entity| world.get::<super::graph_frame::UiGraphFrame>(*k).is_some();
    let rest = |k: &Entity| *k != layer && !parts.contains(k);
    let mut frames: Vec<Entity> = kids
        .iter()
        .copied()
        .filter(|k| rest(k) && is_frame(k))
        .collect();
    frames.sort_by_key(|&f| frame_depth(world, f));
    let others = kids.iter().copied().filter(|k| rest(k) && !is_frame(k));
    let want: Vec<Entity> = frames
        .into_iter()
        .chain([layer])
        .chain(others)
        .chain(parts.iter().copied())
        .collect();
    if kids == want {
        return;
    }
    for k in want {
        world
            .attach(k, g, None)
            .expect("a graph edit's child attaches to it again");
    }
}

/// Moves element `e` in front of the other children, behind the parts (Godot's
/// `move_to_front` of a raised node).
fn raise(world: &mut World, e: Entity) {
    let Some(g) = graph_of(world, e) else { return };
    let kids = tree::children(world, g);
    let last = kids.iter().rposition(|&k| !is_part(world, k));
    if last.map(|i| kids[i]) == Some(e) {
        return;
    }
    let r = match kids.get(last.map_or(0, |i| i + 1)) {
        Some(&p) => world.move_before(e, p),
        None => world.attach(e, g, None),
    };
    r.expect("an element moves among its graph edit's children");
}

fn set_visible(world: &mut World, e: Entity, visible: bool) {
    if let Some(&c) = world.get::<UiCanvas>(e) {
        put(world, e, UiCanvas { visible, ..c });
    }
}

/// Keeps every graph edit's parts and toolbar, its elements' scale and selection, and every
/// graph node's title, before layout.
pub(crate) fn sync(world: &mut World) {
    // shortcut: every graph edit is visited each frame; follow change logs when graph edits
    // are many.
    for (g, s) in all::<UiGraphEdit>(world) {
        if world.get::<UiNode>(g).is_none() {
            continue;
        }
        let ([_, _, _, menu, minimap], _) = ensure_parts(world, g);
        super::graph_connect::sync(world, g);
        super::graph_minimap::sync(world, minimap, &s);
        for e in graph_elements(world, g) {
            let t = world.get::<UiTransform>(e).copied().unwrap_or_default();
            put(
                world,
                e,
                UiTransform {
                    scale: [s.zoom; 2],
                    ..t
                },
            );
            // A selected element that is hidden is deselected.
            let shown = world.get::<UiCanvas>(e).is_none_or(|c| c.visible);
            if !shown && world.get::<UiGraphElement>(e).is_some_and(|el| el.selected) {
                select_by(world, e, false, events::CAUSE_API);
            }
        }
        set_visible(world, menu, s.show_menu);
        sync_toolbar(world, g, &s);
        super::graph_frame::fit_all(world, g);
    }
    super::graph_node::sync(world);
}

fn sync_toolbar(world: &mut World, g: Entity, s: &UiGraphEdit) {
    let part = |world: &World, name| graph_part(world, g, name);
    if let Some(l) = part(world, ZOOM_LABEL_PART) {
        let percent = format!("{}%", (s.zoom * 100.0).round() as i32);
        if text::text(world, l) != percent {
            text::set_text(world, l, &percent);
        }
        set_visible(world, l, s.show_zoom_label);
    }
    for (name, _, _, icon, _) in TOOLBAR {
        let Some(c) = part(world, name) else { continue };
        let shown = match name {
            ZOOM_OUT_PART | ZOOM_RESET_PART | ZOOM_IN_PART => s.show_zoom_buttons,
            GRID_TOGGLE_PART | SNAPPING_TOGGLE_PART | SNAPPING_DISTANCE_PART => s.show_grid_buttons,
            MINIMAP_TOGGLE_PART => s.show_minimap_button,
            ARRANGE_PART => s.show_arrange_button,
            _ => continue,
        };
        set_visible(world, c, shown);
        if let Some(&b) = world.get::<UiButton>(c) {
            let icon = value(world, g, DATA_ICON, icon).entity();
            put(world, c, UiButton { icon, ..b });
        }
        if let Some(&p) = world.get::<UiPressable>(c) {
            let (pressed, disabled) = match name {
                GRID_TOGGLE_PART => (s.show_grid, false),
                SNAPPING_TOGGLE_PART => (s.snapping_enabled, false),
                MINIMAP_TOGGLE_PART => (s.minimap_enabled, false),
                ZOOM_OUT_PART => (false, s.zoom == s.zoom_min),
                ZOOM_IN_PART => (false, s.zoom == s.zoom_max),
                _ => (false, false),
            };
            put(
                world,
                c,
                UiPressable {
                    pressed,
                    disabled,
                    ..p
                },
            );
        }
        if name == SNAPPING_DISTANCE_PART {
            let _ = range::set(world, c, s.snapping_distance as f64, None);
        }
    }
}

/// Godot's `_update_scrollbars` after layout: the bars' ranges, page and value follow the
/// scroll range and offset, a bar shows when its range exceeds its page, and neither covers
/// the other. Returns whether a bar's visibility or placement changed.
pub(crate) fn after_layout(world: &mut World) -> bool {
    let mut changed = false;
    for (g, s) in all::<UiGraphEdit>(world) {
        if world.get::<UiNode>(g).is_none() {
            continue;
        }
        let Some(h) = graph_part(world, g, H_SCROLL_PART) else {
            continue;
        };
        let Some(v) = graph_part(world, g, V_SCROLL_PART) else {
            continue;
        };
        let (lo, hi) = graph_scroll_range(world, g).expect("a graph edit");
        let size = size_of(world, g);
        let mut shows = [false; 2];
        for (a, bar) in [h, v].into_iter().enumerate() {
            let r = *world.get::<UiRange>(bar).unwrap();
            let (min, max, page) = (lo[a] as f64, hi[a] as f64, size[a] as f64);
            put(
                world,
                bar,
                UiRange {
                    min,
                    max,
                    page,
                    ..r
                },
            );
            let _ = range::set(world, bar, s.scroll_offset[a] as f64, None);
            shows[a] = max - min > page;
            let c = *world.get::<UiCanvas>(bar).unwrap();
            changed |= put(
                world,
                bar,
                UiCanvas {
                    visible: shows[a],
                    ..c
                },
            );
        }
        let min = |e: Entity| world.get::<UiMeasure>(e).map_or([0.0; 2], |m| m.min);
        let (hmin, vmin) = (min(h), min(v));
        let p = *world.get::<UiPlace>(h).unwrap();
        let mut offsets = p.offsets;
        offsets[2] = if shows[1] { -vmin[0] } else { 0.0 };
        changed |= put(world, h, UiPlace { offsets, ..p });
        let p = *world.get::<UiPlace>(v).unwrap();
        let mut offsets = p.offsets;
        offsets[3] = if shows[0] { -hmin[1] } else { 0.0 };
        changed |= put(world, v, UiPlace { offsets, ..p });
    }
    paint(world);
    changed
}

/// Sets the drawing of every graph edit's connections layer, top layer and minimap.
fn paint(world: &mut World) {
    // shortcut: every graph edit's layers are drawn again each frame and kept when unchanged;
    // follow change logs when graphs grow large.
    let id = world.register_blob(crate::draw::DRAW_BLOB);
    for (g, _) in all::<UiGraphEdit>(world) {
        if world.get::<UiNode>(g).is_none() {
            continue;
        }
        let layers = [
            (
                CONNECTIONS_PART,
                super::graph_connect::draw_connections as fn(&mut World, Entity) -> DrawList,
            ),
            (TOP_LAYER_PART, super::graph_connect::draw_top),
            (MINIMAP_PART, super::graph_minimap::draw),
        ];
        for (name, draw) in layers {
            let Some(part) = graph_part(world, g, name) else {
                continue;
            };
            let bytes = draw(world, g).to_bytes();
            if world.blob(part, id) != Some(&bytes[..]) {
                world.set_blob(part, id, bytes);
            }
        }
    }
}

/// Panner output `out` for node `e`: a graph edit scrolls by a pan (clamped, Godot's
/// `_pan_callback`) and zooms by a zoom about its origin. Returns whether `e` took it.
pub(crate) fn pan(world: &mut World, e: Entity, out: PanOut, cause: u32) -> bool {
    let Ok(s) = edit_of(world, e) else {
        return false;
    };
    match out {
        PanOut::Pan(v) => {
            let to = [s.scroll_offset[0] - v[0], s.scroll_offset[1] - v[1]];
            let scroll_offset = clamp_scroll(world, e, to);
            put(world, e, UiGraphEdit { scroll_offset, ..s });
            scrolled(world, e, cause);
        }
        PanOut::Zoom { factor, origin } => {
            set_graph_zoom_custom(world, e, s.zoom * factor, origin, cause);
        }
    }
    true
}

/// Button `b` emitted `pressed`: a toolbar control acts for its graph edit (zoom out, reset or
/// in by the zoom step; the toggles set the grid, snapping and minimap; `arrange` arranges
/// its nodes).
pub(crate) fn pressed(world: &mut World, b: Entity, cause: u32) {
    let Some(p) = world.get::<UiPart>(b).copied() else {
        return;
    };
    let Some(g) = p.owner.filter(|&g| world.get::<UiGraphEdit>(g).is_some()) else {
        return;
    };
    let s = *world.get::<UiGraphEdit>(g).unwrap();
    let on = world.get::<UiPressable>(b).is_some_and(|p| p.pressed);
    let name = world.symbol_name(luna_ecs::Symbol(p.part)).unwrap_or("");
    match name {
        ZOOM_OUT_PART => set_graph_zoom(world, g, s.zoom / s.zoom_step, cause),
        ZOOM_RESET_PART => set_graph_zoom(world, g, 1.0, cause),
        ZOOM_IN_PART => set_graph_zoom(world, g, s.zoom * s.zoom_step, cause),
        GRID_TOGGLE_PART => {
            put(world, g, UiGraphEdit { show_grid: on, ..s });
        }
        SNAPPING_TOGGLE_PART => {
            put(
                world,
                g,
                UiGraphEdit {
                    snapping_enabled: on,
                    ..s
                },
            );
        }
        MINIMAP_TOGGLE_PART => {
            put(
                world,
                g,
                UiGraphEdit {
                    minimap_enabled: on,
                    ..s
                },
            );
        }
        ARRANGE_PART => super::graph_arrange::arrange(world, g, cause),
        _ => {}
    }
}

/// Range `r` emitted `value_changed`: a graph edit's scroll bar scrolls it (with
/// `scroll_offset_changed`), its snapping distance box sets the grid spacing.
pub(crate) fn value_changed(world: &mut World, r: Entity, cause: u32) {
    let Some(p) = world.get::<UiPart>(r).copied() else {
        return;
    };
    let Some(g) = p.owner.filter(|&g| world.get::<UiGraphEdit>(g).is_some()) else {
        return;
    };
    let s = *world.get::<UiGraphEdit>(g).unwrap();
    let v = world.get::<UiRange>(r).map_or(0.0, |r| r.value);
    let name = world.symbol_name(luna_ecs::Symbol(p.part)).unwrap_or("");
    match name {
        H_SCROLL_PART | V_SCROLL_PART => {
            let mut scroll_offset = s.scroll_offset;
            scroll_offset[(name == V_SCROLL_PART) as usize] = v as f32;
            put(world, g, UiGraphEdit { scroll_offset, ..s });
            scrolled(world, g, cause);
        }
        SNAPPING_DISTANCE_PART => {
            put(
                world,
                g,
                UiGraphEdit {
                    snapping_distance: v as i32,
                    ..s
                },
            );
        }
        _ => {}
    }
}

pub(crate) fn cause_of(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    }
}

pub(crate) fn ctrl_held(world: &World) -> bool {
    // shortcut: the modifiers at the end of the frame's input, as the view panner reads them.
    world
        .find_singleton(PLATFORM)
        .and_then(|p| world.get::<KeyboardState>(p))
        .is_some_and(|k| k.modifiers & MOD_CTRL != 0)
}

pub(crate) fn left(world: &World, r: &InputEvent) -> Option<bool> {
    (r.kind == INPUT_MOUSE_BUTTON && world.symbol_name(luna_ecs::Symbol(r.code)) == Some("Left"))
        .then_some(r.flags & INPUT_PRESSED != 0)
}

/// The size of element `e`'s resizer icon.
pub(crate) fn resizer_size(world: &World, e: Entity) -> [f32; 2] {
    let icon = value(world, e, DATA_ICON, "resizer").entity();
    crate::layout::arrangers::split::texture_size(world, icon).map(|v| v as f32)
}

/// Pointer input on node `n`: a graph element's resizer and raising, a graph edit's ports,
/// element selection and dragging, box selection and context requests, or its minimap.
/// Returns whether it took the event.
pub(crate) fn pointer(world: &mut World, n: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    if world.get::<UiGraphElement>(n).is_some() {
        element_pointer(world, n, r, at)
    } else if world.get::<UiGraphEdit>(n).is_some() {
        edit_pointer(world, n, r, at)
    } else {
        super::graph_minimap::pointer(world, n, r, at)
    }
}

/// Godot's `GraphElement::gui_input`: a left press on the resizer of a resizable element
/// starts resizing (motion then emits `resize_request` with the size asked for, which the graph
/// edit snaps and applies; the release emits `resize_end`); any other left press emits
/// `raise_request` and the element moves in front of the others. A press on a port's hotzone
/// is the graph edit's.
fn element_pointer(world: &mut World, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    let el = *world.get::<UiGraphElement>(e).unwrap();
    let Some(p) = input::local_point(world, e, at) else {
        return false;
    };
    let cause = cause_of(r);
    let size = size_of(world, e);
    let autoshrink = world
        .get::<super::graph_frame::UiGraphFrame>(e)
        .is_some_and(|f| f.autoshrink_enabled);
    match left(world, r) {
        Some(true) => {
            let g = graph_of(world, e);
            let gp = g.and_then(|g| input::local_point(world, g, at));
            if let (Some(g), Some(gp)) = (g, gp)
                && super::graph_connect::port_at(world, g, gp).is_some()
            {
                return false;
            }
            let rs = resizer_size(world, e);
            if el.resizable && p[0] > size[0] - rs[0] && p[1] > size[1] - rs[1] {
                let el = UiGraphElement {
                    resizing: true,
                    resize_from: p,
                    resize_size: size,
                    ..el
                };
                put(world, e, el);
                return true;
            }
            let ev = events::event(world, "raise_request", cause, e);
            events::emit(world, ev, &[]);
            raise(world, e);
            false
        }
        Some(false) if el.resizing => {
            put(
                world,
                e,
                UiGraphElement {
                    resizing: false,
                    ..el
                },
            );
            emit_f(world, "resize_end", cause, e, &size);
            true
        }
        _ if r.kind == INPUT_POINTER_MOVED && el.resizing => {
            if !autoshrink {
                let want = std::array::from_fn(|a| el.resize_size[a] + p[a] - el.resize_from[a]);
                emit_f(world, "resize_request", cause, e, &want);
                resize(world, e, want);
            }
            true
        }
        _ => false,
    }
}

/// The graph edit's answer to `resize_request`: the size, snapped while snapping is on (Ctrl
/// inverts it); a frame that does not shrink to its elements still holds them.
fn resize(world: &mut World, e: Entity, want: [f32; 2]) {
    let snap = graph_of(world, e).and_then(|g| world.get::<UiGraphEdit>(g).copied());
    let mut size = match snap {
        Some(s) if s.snapping_enabled ^ ctrl_held(world) => snapped(want, snapping(&s)),
        _ => want,
    };
    if let Some(min) = super::graph_frame::content_min(world, e) {
        size = std::array::from_fn(|a| size[a].max(min[a]));
    }
    let el = *world.get::<UiGraphElement>(e).unwrap();
    put(world, e, UiGraphElement { size, ..el });
}

fn edit_put(world: &mut World, g: Entity, f: impl FnOnce(&mut UiGraphEdit)) {
    let mut s = *world.get::<UiGraphEdit>(g).unwrap();
    f(&mut s);
    put(world, g, s);
}

fn button(world: &World, r: &InputEvent, name: &str) -> Option<bool> {
    (r.kind == INPUT_MOUSE_BUTTON && world.symbol_name(luna_ecs::Symbol(r.code)) == Some(name))
        .then_some(r.flags & INPUT_PRESSED != 0)
}

fn shift_held(world: &World) -> bool {
    world
        .find_singleton(PLATFORM)
        .and_then(|p| world.get::<KeyboardState>(p))
        .is_some_and(|k| k.modifiers & MOD_SHIFT != 0)
}

/// Emits `kind` from graph edit `g` with `item` and a payload of entity bits.
fn emit_list(
    world: &mut World,
    kind: &str,
    cause: u32,
    g: Entity,
    item: Option<Entity>,
    list: &[Entity],
) {
    let mut ev = events::event(world, kind, cause, g);
    ev.item = item;
    let payload: Vec<u8> = list
        .iter()
        .flat_map(|e| e.to_bits().to_le_bytes())
        .collect();
    events::emit(world, ev, &payload);
}

/// `e` and, for a frame, the elements attached to it, one in another.
fn with_attached(world: &World, g: Entity, e: Entity) -> Vec<Entity> {
    let mut out = vec![e];
    out.extend(super::graph_frame::attached_deep(world, g, e));
    out
}

fn shown(world: &World, e: Entity) -> bool {
    world.get::<UiCanvas>(e).is_none_or(|c| c.visible)
}

/// Godot's `GraphEdit::gui_input`: the connection under the pointer is hovered; ports take
/// their presses first (see `graph_connect`). A left press on an element selects it (alone
/// unless Ctrl is held or it was selected) and starts a drag; motion moves every selected
/// draggable element and the elements of a dragged frame by the pointer's movement
/// (`begin_node_move` first), snapped while snapping is on (Ctrl inverts it); the release
/// emits `dragged` per moved element and `end_node_move`, then
/// `graph_elements_linked_to_frame_request` over a frame, or with Ctrl and no movement
/// deselects the elements under the pointer. A left press on the empty canvas starts a box
/// selection (Ctrl adds to the selection, Shift removes from it); the right button cancels it,
/// ends a connection drag or emits `popup_request`.
fn edit_pointer(world: &mut World, g: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    let Some(p) = input::local_point(world, g, at) else {
        return false;
    };
    let cause = cause_of(r);
    if r.kind == INPUT_POINTER_MOVED {
        super::graph_connect::hover(world, g, p);
    }
    if super::graph_connect::pointer(world, g, r, p, cause) {
        return true;
    }
    let s = *world.get::<UiGraphEdit>(g).unwrap();
    let st = super::graph_connect::gesture(world, g);
    if r.kind == INPUT_POINTER_MOVED && s.dragging {
        if !s.moving {
            let ev = events::event(world, "begin_node_move", cause, g);
            events::emit(world, ev, &[]);
        }
        let accum = [
            s.drag_accum[0] + p[0] - s.drag_last[0],
            s.drag_accum[1] + p[1] - s.drag_last[1],
        ];
        edit_put(world, g, |s| {
            s.moving = true;
            s.just_selected = true;
            s.drag_accum = accum;
            s.drag_last = p;
        });
        let snap = s.snapping_enabled ^ ctrl_held(world);
        let to = |el: &UiGraphElement| {
            let pos = std::array::from_fn(|a| (el.drag_from[a] * s.zoom + accum[a]) / s.zoom);
            if snap {
                snapped(pos, snapping(&s))
            } else {
                pos
            }
        };
        for e in graph_elements(world, g).into_iter().rev() {
            let el = *world.get::<UiGraphElement>(e).unwrap();
            if !el.selected || !el.draggable {
                continue;
            }
            for m in with_attached(world, g, e) {
                let el = *world.get::<UiGraphElement>(m).unwrap();
                set_position_offset_by(world, m, to(&el), cause);
            }
        }
        return true;
    }
    if r.kind == INPUT_POINTER_MOVED && st.box_selecting {
        box_select(world, g, st.box_from, p, st.box_additive, cause);
        return true;
    }
    if button(world, r, "Right") == Some(true) {
        if st.box_selecting {
            super::graph_connect::gesture_put(world, g, |st| st.box_selecting = false);
            for e in graph_elements(world, g).into_iter().rev() {
                let was = world.get::<UiGraphElement>(e).unwrap().box_was;
                select_by(world, e, was, cause);
            }
        } else if st.connecting {
            super::graph_connect::drag_end(world, g, cause);
        } else {
            emit_f(world, "popup_request", cause, g, &p);
        }
        return true;
    }
    match left(world, r) {
        Some(false) if s.dragging => {
            let elements = graph_elements(world, g);
            if !s.just_selected && s.drag_accum == [0.0; 2] && ctrl_held(world) {
                for &e in elements.iter().rev() {
                    let rect = world.get::<UiRect>(e).copied().unwrap_or_default();
                    let inside = (0..2).all(|a| {
                        p[a] >= rect.position[a] && p[a] < rect.position[a] + rect.size[a]
                    });
                    if inside {
                        select_by(world, e, false, cause);
                    }
                }
            }
            if s.drag_accum != [0.0; 2] {
                for &e in elements.iter().rev() {
                    if !world.get::<UiGraphElement>(e).unwrap().selected {
                        continue;
                    }
                    for m in with_attached(world, g, e) {
                        let el = *world.get::<UiGraphElement>(m).unwrap();
                        let [a, b] = el.drag_from;
                        let [c, d] = el.position_offset;
                        emit_f(world, "dragged", cause, m, &[a, b, c, d]);
                    }
                }
            }
            if s.moving {
                let ev = events::event(world, "end_node_move", cause, g);
                events::emit(world, ev, &[]);
                drop_on_frame(world, g, p, cause);
            }
            edit_put(world, g, |s| {
                s.moving = false;
                s.dragging = false;
            });
            true
        }
        Some(true) => {
            let elements = graph_elements(world, g);
            let hit = elements.iter().rev().copied().find(|&e| {
                let el = world.get::<UiGraphElement>(e).unwrap();
                shown(world, e) && !el.resizing && input::has_point(world, e, at)
            });
            let Some(hit) = hit else {
                let panning = world
                    .get::<widgets::panner::UiViewPanner>(g)
                    .is_some_and(|v| v.drag != widgets::panner::PAN_DRAG_NONE);
                if panning {
                    return false;
                }
                box_start(world, g, p, cause);
                return true;
            };
            let was = world.get::<UiGraphElement>(hit).unwrap().selected;
            edit_put(world, g, |s| {
                s.dragging = true;
                s.drag_accum = [0.0; 2];
                s.drag_last = p;
                s.just_selected = !was;
            });
            if !was && !ctrl_held(world) {
                for &e in &elements {
                    select_by(world, e, e == hit, cause);
                }
            }
            select_by(world, hit, true, cause);
            for e in graph_elements(world, g) {
                if !world.get::<UiGraphElement>(e).unwrap().selected {
                    continue;
                }
                for m in with_attached(world, g, e) {
                    let el = *world.get::<UiGraphElement>(m).unwrap();
                    put(
                        world,
                        m,
                        UiGraphElement {
                            drag_from: el.position_offset,
                            ..el
                        },
                    );
                }
            }
            true
        }
        Some(false) if st.box_selecting => {
            super::graph_connect::gesture_put(world, g, |st| st.box_selecting = false);
            true
        }
        _ => false,
    }
}

/// Starts a box selection at `p`: with Ctrl adding to the selection, with Shift removing from
/// it, else after deselecting every element.
fn box_start(world: &mut World, g: Entity, p: [f32; 2], cause: u32) {
    let (ctrl, shift) = (ctrl_held(world), shift_held(world));
    for e in graph_elements(world, g).into_iter().rev() {
        let el = *world.get::<UiGraphElement>(e).unwrap();
        let keep = (ctrl || shift) && el.selected;
        put(
            world,
            e,
            UiGraphElement {
                box_was: keep,
                ..el
            },
        );
        if !ctrl && !shift {
            select_by(world, e, false, cause);
        }
    }
    super::graph_connect::gesture_put(world, g, |st| {
        st.box_selecting = true;
        st.box_from = p;
        st.box_to = p;
        st.box_additive = ctrl || !shift;
    });
}

/// Godot's box selection step: an element the box meets (a frame: encloses) is selected
/// (`additive`) or deselected, the others go back to their selection when the box began.
fn box_select(
    world: &mut World,
    g: Entity,
    from: [f32; 2],
    to: [f32; 2],
    additive: bool,
    cause: u32,
) {
    super::graph_connect::gesture_put(world, g, |st| st.box_to = to);
    let zoom = world.get::<UiGraphEdit>(g).map_or(1.0, |s| s.zoom);
    let b = [
        from[0].min(to[0]),
        from[1].min(to[1]),
        (from[0] - to[0]).abs(),
        (from[1] - to[1]).abs(),
    ];
    for e in graph_elements(world, g).into_iter().rev() {
        if !shown(world, e) {
            continue;
        }
        let r = super::graph_connect::screen_rect(world, e, zoom);
        let hit = if world.get::<super::graph_frame::UiGraphFrame>(e).is_some() {
            r[0] >= b[0] && r[1] >= b[1] && r[0] + r[2] <= b[0] + b[2] && r[1] + r[3] <= b[1] + b[3]
        } else {
            r[0] < b[0] + b[2] && r[0] + r[2] > b[0] && r[1] < b[1] + b[3] && r[1] + r[3] > b[1]
        };
        let was = world.get::<UiGraphElement>(e).unwrap().box_was;
        select_by(world, e, if hit { additive } else { was }, cause);
    }
}

/// After a move released at `p`: the topmost frame there that was not dragged gets
/// `graph_elements_linked_to_frame_request` (`item` the frame, payload the entity bits of the
/// dragged elements attached to no frame).
fn drop_on_frame(world: &mut World, g: Entity, p: [f32; 2], cause: u32) {
    let zoom = world.get::<UiGraphEdit>(g).map_or(1.0, |s| s.zoom);
    let elements = graph_elements(world, g);
    let dragged: Vec<Entity> = elements
        .iter()
        .rev()
        .copied()
        .filter(|&e| {
            let el = world.get::<UiGraphElement>(e).unwrap();
            el.selected && el.draggable
        })
        .collect();
    let frame = elements.iter().rev().copied().find(|&f| {
        let is_frame = world.get::<super::graph_frame::UiGraphFrame>(f).is_some();
        let resizing = world.get::<UiGraphElement>(f).is_some_and(|el| el.resizing);
        is_frame
            && !resizing
            && !dragged.contains(&f)
            && super::graph_connect::contains(super::graph_connect::screen_rect(world, f, zoom), p)
    });
    let Some(frame) = frame else { return };
    let free: Vec<Entity> = dragged
        .into_iter()
        .filter(|&e| {
            world
                .get::<UiGraphElement>(e)
                .is_some_and(|el| el.frame.is_none())
        })
        .collect();
    if !free.is_empty() {
        emit_list(
            world,
            "graph_elements_linked_to_frame_request",
            cause,
            g,
            Some(frame),
            &free,
        );
    }
}

/// Key input of focus owner `o` (Godot's `GraphNode::gui_input` slot navigation and
/// `GraphEdit::key_input`, reached from the graph edit or a focused element): `ui_graph_duplicate`,
/// `ui_copy`, `ui_cut`, `ui_paste` and `ui_graph_delete` emit their requests from the graph edit
/// (`delete_nodes_request` with the entity bits of the selected elements in child order as its
/// payload). `is` matches an action exactly. Returns whether it took the record.
pub(crate) fn key(
    world: &mut World,
    o: Entity,
    r: &InputEvent,
    is: &mut dyn FnMut(&mut World, &str) -> bool,
) -> bool {
    let g = if world.get::<UiGraphEdit>(o).is_some() {
        o
    } else if world.get::<UiGraphElement>(o).is_some()
        && let Some(g) = graph_of(world, o)
    {
        g
    } else {
        return false;
    };
    if r.flags & INPUT_PRESSED == 0 {
        return false;
    }
    let cause = input::key_cause(r);
    let mut took = super::graph_node::key(world, g, o, cause, is);
    for (action, kind) in [
        ("ui_graph_duplicate", "duplicate_nodes_request"),
        ("ui_copy", "copy_nodes_request"),
        ("ui_cut", "cut_nodes_request"),
        ("ui_paste", "paste_nodes_request"),
        ("ui_graph_delete", "delete_nodes_request"),
    ] {
        if !is(world, action) {
            continue;
        }
        let selected: Vec<Entity> = if kind == "delete_nodes_request" {
            graph_elements(world, g)
                .into_iter()
                .filter(|&e| world.get::<UiGraphElement>(e).unwrap().selected)
                .collect()
        } else {
            vec![]
        };
        emit_list(world, kind, cause, g, None, &selected);
        took = true;
        break;
    }
    took
}

/// What a graph edit's arranger reads: the zoom, the scroll offset and each arranged child's
/// graph placement (none for children that are no elements).
#[derive(Clone, Debug, PartialEq)]
pub struct GraphEdit {
    pub zoom: f32,
    pub scroll: [f32; 2],
    /// Per arranged child: its `position_offset` and `size`.
    pub elements: Vec<Option<([f32; 2], [f32; 2])>>,
}

impl GraphEdit {
    pub fn of(world: &World, e: Entity, s: &UiGraphEdit) -> GraphEdit {
        let elements = layout::arrangers::arranged(world, e)
            .into_iter()
            .map(|k| {
                world
                    .get::<UiGraphElement>(k)
                    .map(|el| (el.position_offset, el.size))
            })
            .collect();
        GraphEdit {
            zoom: s.zoom,
            scroll: s.scroll_offset,
            elements,
        }
    }

    /// A graph edit's content needs no room.
    pub fn measure(&self) -> ([f32; 2], [f32; 2]) {
        ([0.0; 2], [0.0; 2])
    }

    /// An element at its offset scaled by the zoom less the scroll, at its size or minimum;
    /// other children by their anchors.
    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        kids.iter()
            .zip(&self.elements)
            .map(|(k, el)| match el {
                Some((offset, own)) => {
                    let min = k.bound_min();
                    UiRect {
                        position: std::array::from_fn(|a| offset[a] * self.zoom - self.scroll[a]),
                        size: std::array::from_fn(|a| own[a].max(min[a])),
                    }
                }
                None => layout::place::place(&k.place, k.bound_min(), k.measure.max, size, me.rtl),
            })
            .collect()
    }
}

/// A plain graph element's minimum: its largest child's, in whole pixels.
pub(crate) fn element_measure(kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
    let whole = |s: [f32; 2]| s.map(|v| (v as i32) as f32);
    let min = layout::arrangers::largest(kids, |k| whole(k.bound_min()));
    let desired = layout::arrangers::largest(kids, |k| whole(k.measure.desired));
    (min, desired)
}

/// Whether node `e` draws as a graph edit or graph node.
pub(crate) fn draws(world: &World, e: Entity) -> bool {
    world.get::<UiGraphEdit>(e).is_some()
        || super::graph_node::draws(world, e)
        || super::graph_frame::draws(world, e)
}

/// What a graph edit draws under its children: the `panel` box, `panel_focus` while focused
/// and the grid while shown; a graph node's drawing.
pub(crate) fn drawing(world: &World, e: Entity) -> Vec<u8> {
    if super::graph_frame::draws(world, e) {
        return super::graph_frame::drawing(world, e);
    }
    let Some(s) = world.get::<UiGraphEdit>(e) else {
        return super::graph_node::drawing(world, e);
    };
    if world.get::<UiNode>(e).is_none() {
        return vec![];
    }
    let size = size_of(world, e);
    let mut l = DrawList::new();
    let full = [0.0, 0.0, size[0], size[1]];
    if let Some(b) = value(world, e, DATA_STYLEBOX, "panel").entity() {
        l.style_box(b, full);
    }
    let focused = world
        .get::<UiState>(e)
        .is_some_and(|st| st.flags & STATE_FOCUSED != 0);
    if focused && let Some(b) = value(world, e, DATA_STYLEBOX, "panel_focus").entity() {
        l.style_box(b, full);
    }
    if s.show_grid {
        let minor = value(world, e, DATA_COLOR, "grid_minor").color();
        let major = value(world, e, DATA_COLOR, "grid_major").color();
        grid(&mut l, s, size, minor, major);
    }
    l.to_bytes()
}

/// Godot's `_draw_grid`.
fn grid(l: &mut DrawList, s: &UiGraphEdit, size: [f32; 2], minor: [f32; 4], major: [f32; 4]) {
    let (zoom, snap) = (s.zoom, snapping(s));
    let offset = s.scroll_offset.map(|v| v / zoom);
    let from: [i32; 2] = std::array::from_fn(|a| (offset[a] / snap).floor() as i32);
    let len: [i32; 2] = std::array::from_fn(|a| (size[a] / zoom / snap).floor() as i32 + 1);
    let at = |i: i32, a: usize| i as f32 * snap * zoom - offset[a] * zoom;
    if s.grid_pattern == GRID_PATTERN_DOTS {
        let mut faint = minor;
        faint[3] *= (zoom - 0.4).clamp(0.0, 1.0);
        let dot = |l: &mut DrawList, i, j, c| {
            l.rect(
                [at(i, 0) - 1.0, at(j, 1) - 1.0, 3.0, 3.0],
                c,
                true,
                -1.0,
                false,
            );
        };
        let per = GRID_MINOR_STEPS_PER_MAJOR_DOT;
        if faint[3] != 0.0 {
            for i in from[0]..from[0] + len[0] {
                for j in from[1]..from[1] + len[1] {
                    if i.abs() % per == 0 && j.abs() % per == 0 {
                        continue;
                    }
                    dot(l, i, j, faint);
                }
            }
        }
        if major[3] != 0.0 {
            let mut i = from[0] - from[0] % per;
            while i < from[0] + len[0] {
                let mut j = from[1] - from[1] % per;
                while j < from[1] + len[1] {
                    dot(l, i, j, major);
                    j += per;
                }
                i += per;
            }
        }
        return;
    }
    let per = GRID_MINOR_STEPS_PER_MAJOR_LINE;
    let colour = |i: i32| if i.abs() % per == 0 { major } else { minor };
    for i in from[0]..from[0] + len[0] {
        let x = at(i, 0);
        l.line([x, 0.0], [x, size[1]], colour(i), -1.0, false);
    }
    for i in from[1]..from[1] + len[1] {
        let y = at(i, 1);
        l.line([0.0, y], [size[0], y], colour(i), -1.0, false);
    }
}
