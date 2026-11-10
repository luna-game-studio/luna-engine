//! Graph nodes (`graph_node`, Godot's GraphNode): graph elements stacking their children
//! ("slots") below a title bar, each slot with an optional input port on the left and output
//! port on the right.
//!
//! The title is the node's `luna-ui::text` blob, shown by a label `title` in the title-bar row
//! `titlebar` (an `hbox` part where controls may be added); `sync` keeps it. The slot table is
//! the blob `luna-ui::graph_slots`, one 64-byte record per slot index (the child's index among
//! the node's children that are no parts). Ports are numbered among the enabled ports of their
//! side over the visible children.

use luna_ecs::{Entity, Registry, component};

use crate::draw::DrawList;
use crate::layout::arrangers::split::texture_size;
use crate::layout::arrangers::{Kid, Me};
use crate::style::{DATA_COLOR, DATA_CONSTANT, DATA_ICON, DATA_STYLEBOX, StyleBox, value};
use crate::text::TEXT_BLOB;
use crate::widgets::graph::UiGraphElement;
use crate::*;

/// The blob holding a graph node's slot table.
pub const SLOTS_BLOB: &str = "luna-ui::graph_slots";
/// Part name of a graph node's title-bar row.
pub const TITLEBAR_PART: &str = "titlebar";
/// Part name of the label in it showing the title.
pub const GRAPH_TITLE_PART: &str = "title";

const RECORD: usize = 64;

component! {
    /// A graph element that is a graph node (its slots, ports, title bar and drawing). Its
    /// slots take the keyboard (`ui_up`, `ui_down` move `selected_slot`, -1 none; `ui_left`,
    /// `ui_right` connect its ports) while `slots_focus_mode` is `FOCUS_ALL`, or
    /// `FOCUS_ACCESSIBILITY` while a screen reader is attached; with
    /// `ignore_invalid_connection_type` a dragged connection of any type may end at it.
    pub struct UiGraphNode {
        pub selected_slot: i32,
        pub slots_focus_mode: u8,
        pub ignore_invalid_connection_type: bool,
    }
}

impl Default for UiGraphNode {
    fn default() -> Self {
        UiGraphNode {
            selected_slot: -1,
            slots_focus_mode: FOCUS_ACCESSIBILITY,
            ignore_invalid_connection_type: false,
        }
    }
}

/// One slot of a graph node: a port on the left (input) and on the right (output), each
/// `enable`d with a `type`, colour and icon (none: the theme's `port`), and whether the
/// `slot` style box is drawn behind the child.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphSlot {
    pub enable_left: bool,
    pub type_left: i32,
    pub color_left: [f32; 4],
    pub icon_left: Option<Entity>,
    pub enable_right: bool,
    pub type_right: i32,
    pub color_right: [f32; 4],
    pub icon_right: Option<Entity>,
    pub draw_stylebox: bool,
}

impl Default for GraphSlot {
    fn default() -> Self {
        GraphSlot {
            enable_left: false,
            type_left: 0,
            color_left: [1.0; 4],
            icon_left: None,
            enable_right: false,
            type_right: 0,
            color_right: [1.0; 4],
            icon_right: None,
            draw_stylebox: true,
        }
    }
}

impl GraphSlot {
    /// Both ports off with type 0, white and no icon (what `set_graph_slot` erases).
    fn is_blank(&self) -> bool {
        let d = GraphSlot::default();
        GraphSlot {
            draw_stylebox: true,
            ..*self
        } == d
    }

    fn encode(&self, out: &mut [u8]) {
        out[0] = 1;
        out[1] = self.enable_left as u8;
        out[2] = self.enable_right as u8;
        out[3] = self.draw_stylebox as u8;
        out[4..8].copy_from_slice(&self.type_left.to_le_bytes());
        out[8..12].copy_from_slice(&self.type_right.to_le_bytes());
        for i in 0..4 {
            let at = 16 + i * 4;
            out[at..at + 4].copy_from_slice(&self.color_left[i].to_le_bytes());
            out[at + 16..at + 20].copy_from_slice(&self.color_right[i].to_le_bytes());
        }
        let bits = |e: Option<Entity>| e.map_or(0, |e| e.to_bits());
        out[48..56].copy_from_slice(&bits(self.icon_left).to_le_bytes());
        out[56..64].copy_from_slice(&bits(self.icon_right).to_le_bytes());
    }

    fn decode(b: &[u8; RECORD]) -> Option<GraphSlot> {
        if b[0] == 0 {
            return None;
        }
        let i32_at = |at: usize| i32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let f32_at = |at: usize| f32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        let entity_at = |at: usize| {
            let bits = u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
            (bits != 0).then(|| Entity::from_bits(bits)).flatten()
        };
        Some(GraphSlot {
            enable_left: b[1] != 0,
            enable_right: b[2] != 0,
            draw_stylebox: b[3] != 0,
            type_left: i32_at(4),
            type_right: i32_at(8),
            color_left: std::array::from_fn(|i| f32_at(16 + i * 4)),
            color_right: std::array::from_fn(|i| f32_at(32 + i * 4)),
            icon_left: entity_at(48),
            icon_right: entity_at(56),
        })
    }
}

/// One field of a slot, for [`set_graph_slot_field`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GraphSlotField {
    EnabledLeft(bool),
    EnabledRight(bool),
    TypeLeft(i32),
    TypeRight(i32),
    ColorLeft([f32; 4]),
    ColorRight([f32; 4]),
    IconLeft(Option<Entity>),
    IconRight(Option<Entity>),
    DrawStylebox(bool),
}

component! {
    /// A port of a graph node (output of `luna.ui.graph.v1` `port`): `position` in the node's
    /// space (unscaled, whole pixels), the `slot` it belongs to, its `kind` (the slot's type)
    /// and `color`.
    #[derive(Default)]
    pub struct GraphPort {
        #[color(srgb)] pub color: [f32; 4],
        pub position: [f32; 2],
        pub slot: i32,
        pub kind: i32,
    }
}

component! {
    /// Input of `luna.ui.graph.v1` `set_slot`.
    #[derive(Default)]
    pub struct GraphSetSlot {
        pub node: Option<Entity>,
        pub icon_left: Option<Entity>,
        pub icon_right: Option<Entity>,
        #[color(srgb)] pub color_left: [f32; 4],
        #[color(srgb)] pub color_right: [f32; 4],
        pub index: i32,
        pub type_left: i32,
        pub type_right: i32,
        pub enable_left: u32,
        pub enable_right: u32,
        pub draw_stylebox: u32,
    }
}

impl GraphSetSlot {
    pub fn slot(&self) -> GraphSlot {
        GraphSlot {
            enable_left: self.enable_left != 0,
            type_left: self.type_left,
            color_left: self.color_left,
            icon_left: self.icon_left,
            enable_right: self.enable_right != 0,
            type_right: self.type_right,
            color_right: self.color_right,
            icon_right: self.icon_right,
            draw_stylebox: self.draw_stylebox != 0,
        }
    }
}

component! {
    /// Input of `luna.ui.graph.v1` `clear_slot`.
    #[derive(Default)]
    pub struct GraphClearSlot { pub node: Option<Entity>, pub index: i32 }
}

component! {
    /// Input of `luna.ui.graph.v1` `port`.
    #[derive(Default)]
    pub struct GraphPortOf { pub node: Option<Entity>, pub index: u32, pub output: u32 }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiGraphNode>();
    registry.register_blob(SLOTS_BLOB);
}

/// Defines the kind `graph_node` when it is missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "graph_node", "GraphNode") {
        let focus = UiFocus {
            mode: FOCUS_ACCESSIBILITY,
            ..UiFocus::default()
        };
        registry.insert(e, super::graph::element_defaults());
        registry.insert(e, (UiGraphNode::default(), focus));
    }
}

/// The theme items a graph node reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    registry
        .get::<UiGraphNode>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_STYLEBOX, "panel"),
                (DATA_STYLEBOX, "panel_selected"),
                (DATA_STYLEBOX, "titlebar"),
                (DATA_STYLEBOX, "titlebar_selected"),
                (DATA_STYLEBOX, "slot"),
                (DATA_STYLEBOX, "slot_selected"),
                (DATA_ICON, "port"),
                (DATA_ICON, "resizer"),
                (DATA_COLOR, "resizer_color"),
                (DATA_CONSTANT, "separation"),
                (DATA_CONSTANT, "port_h_offset"),
            ]
        })
}

fn node_of(registry: &Registry, n: Entity) -> Result<(), String> {
    (registry.get::<UiGraphNode>(n).is_some() && registry.get::<UiNode>(n).is_some())
        .then_some(())
        .ok_or_else(|| format!("entity {} is no graph node", n.to_bits()))
}

fn table(registry: &Registry, n: Entity) -> Vec<Option<GraphSlot>> {
    let bytes = registry
        .blob_id(SLOTS_BLOB)
        .and_then(|id| registry.blob(n, id))
        .unwrap_or_default();
    let (records, _) = bytes.as_chunks::<RECORD>();
    records.iter().map(GraphSlot::decode).collect()
}

fn write_table(registry: &mut Registry, n: Entity, mut t: Vec<Option<GraphSlot>>) {
    while t.last().is_some_and(|s| s.is_none()) {
        t.pop();
    }
    let mut bytes = vec![0u8; t.len() * RECORD];
    for (i, s) in t.iter().enumerate() {
        if let Some(s) = s {
            s.encode(&mut bytes[i * RECORD..(i + 1) * RECORD]);
        }
    }
    let id = registry.register_blob(SLOTS_BLOB);
    if registry.blob(n, id).unwrap_or_default() != &bytes[..] {
        registry.set_blob(n, id, bytes);
    }
}

/// Slot `i` of graph node `n`, when it has one.
pub fn graph_slot(registry: &Registry, n: Entity, i: i32) -> Option<GraphSlot> {
    usize::try_from(i)
        .ok()
        .and_then(|i| table(registry, n).get(i).copied().flatten())
}

fn store(registry: &mut Registry, n: Entity, i: usize, slot: Option<GraphSlot>) {
    let mut t = table(registry, n);
    if t.len() <= i {
        t.resize(i + 1, None);
    }
    t[i] = slot;
    write_table(registry, n, t);
}

fn slot_updated(registry: &mut Registry, n: Entity, i: i32) {
    let mut ev = events::event(registry, "slot_updated", events::CAUSE_API, n);
    ev.i[0] = i as i64;
    events::emit(registry, ev, &[]);
}

/// Sets slot `i` of graph node `n` and emits `slot_updated` (`i0` the index); a blank slot
/// (both ports off, types 0, white, no icons) is erased instead, without the event (Godot's
/// `set_slot`). An error for a negative index or a node that is no graph node.
pub fn set_graph_slot(
    registry: &mut Registry,
    n: Entity,
    i: i32,
    slot: GraphSlot,
) -> Result<(), String> {
    node_of(registry, n)?;
    let at = usize::try_from(i).map_err(|_| format!("slot index {i} is negative"))?;
    if slot.is_blank() {
        store(registry, n, at, None);
        return Ok(());
    }
    store(registry, n, at, Some(slot));
    slot_updated(registry, n, i);
    Ok(())
}

/// Erases slot `i` of graph node `n`, without events (Godot's `clear_slot`).
pub fn clear_graph_slot(registry: &mut Registry, n: Entity, i: i32) {
    if let Ok(at) = usize::try_from(i)
        && graph_slot(registry, n, i).is_some()
    {
        store(registry, n, at, None);
    }
}

/// Erases every slot of graph node `n`, without events (Godot's `clear_all_slots`).
pub fn clear_graph_slots(registry: &mut Registry, n: Entity) {
    write_table(registry, n, vec![]);
}

/// Sets one field of slot `i` of graph node `n` as Godot's per-field setters: enabling a port
/// or the style box creates the slot, the other fields need it (an error otherwise); a change
/// emits `slot_updated`, the style box setter always does.
pub fn set_graph_slot_field(
    registry: &mut Registry,
    n: Entity,
    i: i32,
    field: GraphSlotField,
) -> Result<(), String> {
    use GraphSlotField::*;
    node_of(registry, n)?;
    let at = usize::try_from(i).map_err(|_| format!("slot index {i} is negative"))?;
    let creates = matches!(field, EnabledLeft(_) | EnabledRight(_) | DrawStylebox(_));
    let old = match graph_slot(registry, n, i) {
        Some(s) => s,
        None if creates => GraphSlot::default(),
        None => return Err(format!("graph node slot {i} is not set")),
    };
    let mut s = old;
    match field {
        EnabledLeft(v) => s.enable_left = v,
        EnabledRight(v) => s.enable_right = v,
        TypeLeft(v) => s.type_left = v,
        TypeRight(v) => s.type_right = v,
        ColorLeft(v) => s.color_left = v,
        ColorRight(v) => s.color_right = v,
        IconLeft(v) => s.icon_left = v,
        IconRight(v) => s.icon_right = v,
        DrawStylebox(v) => s.draw_stylebox = v,
    }
    store(registry, n, at, Some(s));
    if s != old || matches!(field, DrawStylebox(_)) {
        slot_updated(registry, n, i);
    }
    Ok(())
}

/// The children of graph node `n` that are no parts: the slot children, by slot index.
pub(crate) fn slot_children(registry: &Registry, n: Entity) -> Vec<Entity> {
    let kids = tree::children(registry, n);
    kids.into_iter()
        .filter(|&k| {
            registry
                .get::<UiNode>(k)
                .is_some_and(|f| f.flags & NODE_PART == 0)
        })
        .collect()
}

fn shown(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiCanvas>(e).is_none_or(|c| c.visible)
}

/// The child of graph node `n` that slot `slot` of its ports belongs to: its visible slot
/// child of that index.
pub(crate) fn port_child(registry: &Registry, n: Entity, slot: i32) -> Option<Entity> {
    let kids = slot_children(registry, n);
    let mut shown_kids = kids.into_iter().filter(|&k| shown(registry, k));
    shown_kids.nth(usize::try_from(slot).ok()?)
}

/// Key input of graph node `o` of graph edit `g` (Godot's `GraphNode::gui_input`): with
/// `slots_focus_mode` `FOCUS_ALL` (or `FOCUS_ACCESSIBILITY` and a reader), `ui_up` and `ui_down` move the selected slot (leaving the
/// slots lets focus navigation go on); `ui_left` and `ui_right` start a keyboard connection
/// from the selected slot's input or output port, or end one there; `ui_accept` focuses the
/// slot's child; `ui_cancel` and `ui_graph_delete` end a keyboard connection without and
/// with its request; `ui_graph_follow_left` and `_right` focus the node at the other end of
/// the slot's connection. Returns whether it took the record.
pub(crate) fn key(
    registry: &mut Registry,
    g: Entity,
    o: Entity,
    cause: u32,
    is: &mut dyn FnMut(&mut Registry, &str) -> bool,
) -> bool {
    use super::graph_connect as gc;
    let Some(&node) = registry.get::<UiGraphNode>(o) else {
        return false;
    };
    let count = slot_children(registry, o)
        .into_iter()
        .filter(|&k| shown(registry, k))
        .count() as i32;
    if count == 0 {
        return false;
    }
    let mut took = false;
    let mut sel = node.selected_slot;
    let slots_take_keys = node.slots_focus_mode == FOCUS_ALL
        || (node.slots_focus_mode == FOCUS_ACCESSIBILITY && crate::a11y::reader_active(registry));
    if slots_take_keys {
        if is(registry, "ui_up") {
            sel -= 1;
            took = sel >= 0;
            sel = sel.max(-1);
        } else if is(registry, "ui_down") {
            sel += 1;
            took = sel < count;
            if sel >= count {
                sel = -1;
            }
        }
    }
    if sel != node.selected_slot {
        registry.get_mut::<UiGraphNode>(o).unwrap().selected_slot = sel;
    }
    let st = gc::gesture(registry, g);
    let slot = graph_slot(registry, o, sel);
    // The port of the selected slot on one side, by its index among that side's ports.
    let port = |registry: &Registry, output: bool| {
        let on = slot.is_some_and(|s| {
            if output {
                s.enable_right
            } else {
                s.enable_left
            }
        });
        let ports = graph_ports(registry, o, output);
        on.then(|| ports.iter().position(|p| p.slot == sel))
            .flatten()
            .map(|i| i as i32)
    };
    if is(registry, "ui_cancel") {
        if st.keyboard_connecting && st.connecting {
            gc::drag_end(registry, g, cause);
            took = true;
        }
    } else if is(registry, "ui_graph_delete") {
        if st.keyboard_connecting {
            gc::end_keyboard(registry, g, o, -1, -1, cause);
            took = true;
        }
    } else if is(registry, "ui_graph_follow_left") || is(registry, "ui_graph_follow_right") {
        let output = !is(registry, "ui_graph_follow_left");
        let target =
            port(registry, output).and_then(|i| gc::connection_target(registry, g, o, i, output));
        if let Some(t) = target {
            let _ = input::focus_grab(registry, t, false, cause);
            took = true;
        }
    } else if is(registry, "ui_left") || is(registry, "ui_right") {
        let output = !is(registry, "ui_left");
        if let Some(i) = port(registry, output) {
            let (input, out) = if output { (-1, i) } else { (i, -1) };
            if st.keyboard_connecting {
                gc::end_keyboard(registry, g, o, input, out, cause);
            } else {
                gc::start_keyboard(registry, g, o, input, out, cause);
            }
            took = true;
        }
    } else if is(registry, "ui_accept") && slot.is_some() {
        if let Some(&c) = slot_children(registry, o).get(sel as usize) {
            registry.get_mut::<UiGraphNode>(o).unwrap().selected_slot = -1;
            let _ = input::focus_grab(registry, c, false, cause);
        }
        took = true;
    }
    took
}

/// A screen reader's custom action `id` on graph node `n` (`a11y::roles::SLOT_ACTIONS`): the
/// key of the same effect on its selected slot (`ui_left`, `ui_right`, `ui_graph_follow_left`,
/// `ui_graph_follow_right`).
pub(crate) fn a11y_action(registry: &mut Registry, n: Entity, id: i32, cause: u32) {
    const KEYS: [&str; 4] = [
        "ui_left",
        "ui_right",
        "ui_graph_follow_left",
        "ui_graph_follow_right",
    ];
    let (Some(g), Some(&key_name)) = (tree::parent(registry, n), KEYS.get(id as usize)) else {
        return;
    };
    if registry.get::<super::graph::UiGraphEdit>(g).is_some() {
        key(registry, g, n, cause, &mut |_, a| a == key_name);
    }
}

/// The input (`output` false) or output ports of graph node `n` as last laid out (Godot's
/// port cache): over its visible slot children, each slot with that port enabled gives one at
/// the child's vertical centre, `port_h_offset` in from its side.
pub fn graph_ports(registry: &Registry, n: Entity, output: bool) -> Vec<GraphPort> {
    let t = table(registry, n);
    let edge = value(registry, n, DATA_CONSTANT, "port_h_offset").int();
    let width = registry.get::<UiRect>(n).map_or(0.0, |r| r.size[0]);
    let mut out = Vec::new();
    let kids = slot_children(registry, n)
        .into_iter()
        .filter(|&k| shown(registry, k));
    for (index, k) in kids.enumerate() {
        let Some(Some(s)) = t.get(index) else {
            continue;
        };
        let r = registry.get::<UiRect>(k).copied().unwrap_or_default();
        let y = (r.position[1] + r.size[1] * 0.5) as i32;
        let (on, x, kind, color) = if output {
            let x = (width - edge as f32) as i32;
            (s.enable_right, x, s.type_right, s.color_right)
        } else {
            (s.enable_left, edge, s.type_left, s.color_left)
        };
        if on {
            out.push(GraphPort {
                color,
                position: [x as f32, y as f32],
                slot: index as i32,
                kind,
            });
        }
    }
    out
}

fn named(registry: &Registry, n: Entity, e: Entity, name: &str) -> bool {
    let sym = registry.symbol(name).map(|s| s.0);
    registry
        .get::<UiPart>(e)
        .is_some_and(|p| p.owner == Some(n) && Some(p.part) == sym)
}

/// The title-bar row of graph node `n` (Godot's `get_titlebar_hbox`).
pub fn graph_node_titlebar(registry: &Registry, n: Entity) -> Option<Entity> {
    let kids = tree::children(registry, n);
    kids.into_iter()
        .find(|&k| named(registry, n, k, TITLEBAR_PART))
}

/// The label showing the title of graph node `n`.
pub fn graph_node_title_label(registry: &Registry, n: Entity) -> Option<Entity> {
    let row = graph_node_titlebar(registry, n)?;
    let kids = tree::children(registry, row);
    kids.into_iter()
        .find(|&k| named(registry, n, k, GRAPH_TITLE_PART))
}

/// Spawns the title bar of graph node `n`: a row first among its children holding the label.
fn spawn_titlebar(registry: &mut Registry, n: Entity) -> Entity {
    let row = spawn(registry, "hbox", Some(n)).expect("a graph node is a node");
    let first = tree::children(registry, n).into_iter().next();
    if first != Some(row) {
        registry
            .attach(row, n, first)
            .expect("the title bar attaches to its node");
    }
    registry.get_mut::<UiNode>(row).unwrap().flags |= NODE_PART;
    let part = registry.intern(TITLEBAR_PART).0;
    registry.insert(
        row,
        (UiPart {
            owner: Some(n),
            part,
        },),
    );
    let l = spawn(registry, "label", Some(row)).expect("the title bar is a node");
    let part = registry.intern(GRAPH_TITLE_PART).0;
    registry.insert(
        l,
        (UiPart {
            owner: Some(n),
            part,
        },),
    );
    let frame = registry
        .get::<super::graph_frame::UiGraphFrame>(n)
        .is_some();
    let variation = if frame {
        "GraphFrameTitleLabel"
    } else {
        "GraphNodeTitleLabel"
    };
    registry.get_mut::<UiStyle>(l).unwrap().variation = registry.intern(variation).0;
    registry.get_mut::<UiPlace>(l).unwrap().size_flags[0] = SIZE_FILL | SIZE_EXPAND;
    if frame {
        registry.get_mut::<text::UiLabel>(l).unwrap().h_align = text::ALIGN_H_CENTER;
    }
    row
}

/// Keeps every graph node's and graph frame's title bar and its label's text; a graph node
/// that loses the focus loses its selected slot.
pub(crate) fn sync(registry: &mut Registry) {
    let text = registry.register_blob(TEXT_BLOB);
    for (n, _) in all::<super::graph::UiGraphElement>(registry) {
        let titled = registry.get::<UiGraphNode>(n).is_some()
            || registry
                .get::<super::graph_frame::UiGraphFrame>(n)
                .is_some();
        if registry.get::<UiNode>(n).is_none() || !titled {
            continue;
        }
        let focused = registry
            .get::<UiState>(n)
            .is_some_and(|st| st.flags & STATE_FOCUSED != 0);
        if !focused
            && registry
                .get::<UiGraphNode>(n)
                .is_some_and(|g| g.selected_slot != -1)
        {
            registry.get_mut::<UiGraphNode>(n).unwrap().selected_slot = -1;
        }
        if graph_node_titlebar(registry, n).is_none() {
            spawn_titlebar(registry, n);
        }
        let Some(l) = graph_node_title_label(registry, n) else {
            continue;
        };
        let title = registry.blob(n, text).unwrap_or_default().to_vec();
        if registry.blob(l, text) != Some(&title[..]) {
            registry.set_blob(l, text, title);
        }
    }
}

fn margins(registry: &Registry, n: Entity, name: &str) -> [f32; 4] {
    let b = value(registry, n, DATA_STYLEBOX, name).entity();
    let sb = b.and_then(|b| StyleBox::get(registry, b));
    std::array::from_fn(|s| sb.map_or(0.0, |sb| sb.margin(s)))
}

fn min_of(m: [f32; 4]) -> [f32; 2] {
    [m[0] + m[2], m[1] + m[3]]
}

/// What a graph node's layout reads: its boxes' margins, the separation, the title bar's
/// minimum and each arranged child's slot index and whether its slot box shows.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphNode {
    /// The `panel`, `titlebar` and `slot` boxes' margins (left, top, right, bottom).
    pub panel: [f32; 4],
    pub titlebar: [f32; 4],
    pub slot: [f32; 4],
    pub sep: i32,
    /// The title-bar row's minimum and desired sizes.
    pub title: [f32; 2],
    pub title_desired: [f32; 2],
    /// Per arranged child: its slot index and whether the slot box goes around it (a child
    /// with no slot has one).
    pub kids: Vec<(usize, bool)>,
}

impl GraphNode {
    pub fn of(registry: &Registry, n: Entity) -> GraphNode {
        let t = table(registry, n);
        let all = slot_children(registry, n);
        let kids = layout::arrangers::arranged(registry, n)
            .into_iter()
            .map(|k| {
                let i = all.iter().position(|&c| c == k).unwrap_or(0);
                let boxed = t.get(i).copied().flatten().is_none_or(|s| s.draw_stylebox);
                (i, boxed)
            })
            .collect();
        let row = graph_node_titlebar(registry, n).and_then(|r| registry.get::<UiMeasure>(r));
        GraphNode {
            panel: margins(registry, n, "panel"),
            titlebar: margins(registry, n, "titlebar"),
            slot: margins(registry, n, "slot"),
            sep: value(registry, n, DATA_CONSTANT, "separation").int(),
            title: row.map_or([0.0; 2], |m| m.min),
            title_desired: row.map_or([0.0; 2], |m| m.desired),
            kids,
        }
    }

    fn size(&self, kids: &[Kid], desired: bool) -> [f32; 2] {
        let title = if desired {
            self.title_desired
        } else {
            self.title
        };
        let tb = min_of(self.titlebar);
        let (pm, sm) = (min_of(self.panel), min_of(self.slot));
        let mut min = [title[0] + tb[0], title[1] + tb[1]];
        for (k, &(i, boxed)) in kids.iter().zip(&self.kids) {
            let s = if desired {
                k.measure.desired
            } else {
                k.bound_min()
            };
            let mut s = s.map(|v| (v as i32) as f32);
            s[0] += pm[0];
            if boxed {
                s = [s[0] + sm[0], s[1] + sm[1]];
            }
            min[1] += s[1];
            min[0] = min[0].max(s[0]);
            // Godot counts the separation by child index, hidden children included.
            if i > 0 {
                min[1] += self.sep as f32;
            }
        }
        min[1] += pm[1];
        min
    }

    /// Godot's minimum: the title bar over the children stacked with the separation, each in
    /// its slot box, inside the panel.
    pub fn measure(&self, kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        (self.size(kids, false), self.size(kids, true))
    }

    /// Godot's `_resort`: the children stacked below the title bar at their minimum heights,
    /// expanding ones sharing what is left by stretch ratio (in whole pixels, refit when one
    /// would leave its minimum or maximum), the last expanding one reaching the panel's bottom.
    pub fn slots(&self, size: [f32; 2], _: &Me, kids: &[Kid]) -> Vec<UiRect> {
        let sm = min_of(self.slot);
        let (pm, tb) = (min_of(self.panel), min_of(self.titlebar));
        let title_h = self.title[1] as i32;
        struct Cache {
            min: i32,
            max: i32,
            stretch: bool,
            size: i32,
        }
        let mut caches: Vec<Cache> = Vec::with_capacity(kids.len());
        let (mut stretch_min, mut available, mut ratio_total) = (0i32, 0i32, 0f32);
        for (k, &(_, boxed)) in kids.iter().zip(&self.kids) {
            let extra = if boxed { sm } else { [0.0; 2] };
            let h = k.bound_min()[1] as i32 + extra[1] as i32;
            let max = k.measure.max[1];
            let max = if max >= 0.0 {
                max as i32 + extra[1] as i32
            } else {
                -1
            };
            let stretch = k.place.size_flags[1] & SIZE_EXPAND != 0;
            stretch_min += h;
            if stretch {
                available += h;
                ratio_total += k.place.stretch_ratio;
            }
            caches.push(Cache {
                min: h,
                max,
                stretch,
                size: h,
            });
        }
        let n = kids.len() as i32;
        let stretch_max = size[1] as i32 - (n - 1) * self.sep;
        let diff = (stretch_max - stretch_min).max(0);
        available = (available as f32 + diff as f32
            - self.panel[3]
            - self.panel[1]
            - title_h as f32
            - tb[1]) as i32;
        while ratio_total > 0.0 {
            let mut refit = true;
            for (c, k) in caches.iter_mut().zip(kids) {
                if !c.stretch {
                    continue;
                }
                let ratio = k.place.stretch_ratio;
                let px = (available as f32 * ratio / ratio_total) as i32;
                if px < c.min {
                    c.stretch = false;
                    ratio_total -= ratio;
                    refit = false;
                    available -= c.min;
                    c.size = c.min;
                    break;
                } else if c.max >= 0 && px > c.max {
                    c.stretch = false;
                    ratio_total -= ratio;
                    refit = false;
                    available -= c.max;
                    c.size = c.max;
                    break;
                }
                c.size = px;
            }
            if refit {
                break;
            }
        }
        let mut y = (self.panel[1] + title_h as f32 + tb[1]) as i32;
        let width = (size[0] - pm[0]) as i32;
        let mut out = Vec::with_capacity(kids.len());
        for (i, (c, &(_, boxed))) in caches.iter().zip(&self.kids).enumerate() {
            if i > 0 {
                y += self.sep;
            }
            let from = y;
            let mut to = y + c.size;
            if c.stretch && i == kids.len() - 1 {
                to = (size[1] - self.panel[3]) as i32;
            }
            let h = (to - from) as f32;
            let (sl, st) = if boxed {
                (self.slot[0], self.slot[1])
            } else {
                (0.0, 0.0)
            };
            let extra = if boxed { sm } else { [0.0; 2] };
            out.push(UiRect {
                position: [self.panel[0] + sl, from as f32 + st],
                size: [width as f32 - extra[0], h - extra[1]],
            });
            y = to;
        }
        out
    }
}

/// The rect of graph node `n`'s title-bar row in a node of `size`, for layout: at the
/// `titlebar` box's offset, as wide as the node less the box, at its minimum height.
pub(crate) fn place_parts(
    registry: &Registry,
    n: Entity,
    g: &GraphNode,
    size: [f32; 2],
) -> Vec<(Entity, UiRect)> {
    let Some(row) = graph_node_titlebar(registry, n) else {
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

/// The graph node whose slot children include `e`, to paint again when `e` moves.
pub(crate) fn slot_owner(registry: &Registry, e: Entity) -> Option<Entity> {
    tree::parent(registry, e).filter(|&p| {
        registry.get::<UiGraphNode>(p).is_some()
            && registry
                .get::<UiNode>(e)
                .is_some_and(|f| f.flags & NODE_PART == 0)
    })
}

/// Whether node `e` draws as a graph node.
pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiGraphNode>(e).is_some()
}

/// What a graph node draws under its children (Godot's `NOTIFICATION_DRAW`): the panel box
/// below the title bar and the title-bar box (their `_selected` variants while selected), per
/// slot its ports (the slot's icon or the theme's `port`, centred and tinted with its colour)
/// and its `slot` box across the panel, and the resizer while resizable.
pub(crate) fn drawing(registry: &Registry, n: Entity) -> Vec<u8> {
    let (Some(_), Some(_)) = (registry.get::<UiGraphNode>(n), registry.get::<UiNode>(n)) else {
        return vec![];
    };
    let el = registry
        .get::<UiGraphElement>(n)
        .copied()
        .unwrap_or_default();
    let size = registry.get::<UiRect>(n).map_or([0.0; 2], |r| r.size);
    let g = GraphNode::of(registry, n);
    let mut l = DrawList::new();
    let row_h = graph_node_titlebar(registry, n)
        .and_then(|r| registry.get::<UiRect>(r))
        .map_or(0.0, |r| r.size[1]);
    let title_h = row_h + min_of(g.titlebar)[1];
    let pick = |plain: &str, selected: &str| {
        let name = if el.selected { selected } else { plain };
        value(registry, n, DATA_STYLEBOX, name).entity()
    };
    if let Some(b) = pick("panel", "panel_selected") {
        l.style_box(b, [0.0, title_h, size[0], size[1] - title_h]);
    }
    if let Some(b) = pick("titlebar", "titlebar_selected") {
        l.style_box(b, [0.0, 0.0, size[0], title_h]);
    }
    let all = slot_children(registry, n);
    let ys: Vec<i32> = all
        .iter()
        .filter(|&&k| shown(registry, k))
        .map(|&k| {
            let r = registry.get::<UiRect>(k).copied().unwrap_or_default();
            (r.position[1] + r.size[1] * 0.5) as i32
        })
        .collect();
    let edge = value(registry, n, DATA_CONSTANT, "port_h_offset").int();
    let theme_port = value(registry, n, DATA_ICON, "port").entity();
    let slot_box = value(registry, n, DATA_STYLEBOX, "slot").entity();
    let slot_selected = value(registry, n, DATA_STYLEBOX, "slot_selected").entity();
    let selected_slot = registry
        .get::<UiGraphNode>(n)
        .map_or(-1, |g| g.selected_slot);
    let width = size[0] - min_of(g.panel)[0];
    let port = |l: &mut DrawList, icon: Option<Entity>, x: i32, y: i32, color| {
        let Some(icon) = icon.or(theme_port) else {
            return;
        };
        let s = texture_size(registry, Some(icon)).map(|v| v as f32);
        l.texture(icon, [x as f32 - s[0] * 0.5, y as f32 - s[1] * 0.5], color);
    };
    if !all.is_empty() {
        for (i, s) in table(registry, n).into_iter().enumerate() {
            let (Some(s), Some(&y)) = (s, ys.get(i)) else {
                continue;
            };
            if s.enable_left {
                port(&mut l, s.icon_left, edge, y, s.color_left);
            }
            if s.enable_right {
                let x = (size[0] - edge as f32) as i32;
                port(&mut l, s.icon_right, x, y, s.color_right);
            }
            if i as i32 == selected_slot
                && let Some(b) = slot_selected
            {
                let m = min_of(margins(registry, n, "slot_selected"));
                for (icon, x) in [
                    (s.icon_left, edge as f32),
                    (s.icon_right, size[0] - edge as f32),
                ] {
                    let t = texture_size(registry, icon.or(theme_port)).map(|v| v as f32);
                    let sz = [(t[0] + m[0]).trunc(), (t[1] + m[1]).trunc()];
                    let at = [(x - sz[0] * 0.5).trunc(), (y as f32 - sz[1] * 0.5).trunc()];
                    l.style_box(b, [at[0], at[1], sz[0], sz[1]]);
                }
            }
            let child = all.get(i).copied();
            if let (true, Some(c), Some(b)) = (s.draw_stylebox, child, slot_box)
                && shown(registry, c)
            {
                let r = registry.get::<UiRect>(c).copied().unwrap_or_default();
                l.style_box(
                    b,
                    [
                        g.panel[0],
                        r.position[1] - g.slot[1],
                        width,
                        r.size[1] + g.slot[1] + g.slot[3],
                    ],
                );
            }
        }
    }
    if el.resizable
        && let Some(icon) = value(registry, n, DATA_ICON, "resizer").entity()
    {
        let s = texture_size(registry, Some(icon)).map(|v| v as f32);
        let color = value(registry, n, DATA_COLOR, "resizer_color").color();
        l.texture(icon, [size[0] - s[0], size[1] - s[1]], color);
    }
    l.to_bytes()
}
