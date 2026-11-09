//! Graph edit connections, port dragging, selection requests, keyboard connecting, frames, the
//! minimap and arrange (Godot's GraphEdit, GraphNode and GraphFrame): event order and state.

use luna_ecs::Entity;
use luna_platform::{InputEvent, Modifiers, MouseButton};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A graph edit of 800 × 600 at the screen's origin, without its toolbar.
fn graph(ui: &mut UiTestApp) -> Entity {
    let g = ui.spawn("graph_edit", ui.root);
    set_size(ui.world(), g, [800.0, 600.0], false).unwrap();
    ui.get_mut::<UiGraphEdit>(g).show_menu = false;
    g
}

/// A graph node under `g` at `offset` with one 100 × 30 child whose slot has an input and an
/// output port of `kind`.
fn node(ui: &mut UiTestApp, g: Entity, offset: [f32; 2], kind: i32) -> Entity {
    let n = ui.spawn("graph_node", g);
    ui.get_mut::<UiGraphElement>(n).position_offset = offset;
    let c = ui.spawn("label", n);
    ui.place(c).min_size = [100.0, 30.0];
    let slot = GraphSlot {
        enable_left: true,
        type_left: kind,
        enable_right: true,
        type_right: kind,
        ..GraphSlot::default()
    };
    set_graph_slot(ui.world(), n, 0, slot).unwrap();
    n
}

/// Where port `index` of node `n` is on the screen (the graph edit sits at the origin).
fn port_at(ui: &UiTestApp, n: Entity, output: bool) -> [f32; 2] {
    let p = graph_ports(&ui.app.world, n, output)[0].position;
    let at = ui.position(n);
    [at[0] + p[0], at[1] + p[1]]
}

/// The events of `kinds` since the last call: kind, source, item, other, `i`, `f`.
type Seen = (
    String,
    Entity,
    Option<Entity>,
    Option<Entity>,
    [i64; 2],
    [f64; 4],
);

fn seen(ui: &mut UiTestApp, kinds: &[&str]) -> Vec<Seen> {
    let evs = ui.events();
    evs.into_iter()
        .map(|(ev, _)| {
            let k = ui.kind_name(ev.kind);
            (k, ev.source.unwrap(), ev.item, ev.other, ev.i, ev.f)
        })
        .filter(|e| kinds.contains(&e.0.as_str()))
        .collect()
}

fn names(evs: &[Seen]) -> Vec<&str> {
    evs.iter().map(|e| e.0.as_str()).collect()
}

const DRAG: [&str; 7] = [
    "connection_request",
    "disconnection_request",
    "connection_drag_started",
    "connection_drag_ended",
    "connection_to_empty",
    "connection_from_empty",
    "node_selected",
];

#[test]
fn connections_are_kept_once_in_insertion_order_and_counted_at_both_ends() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let a = node(&mut ui, g, [0.0, 0.0], 0);
    let b = node(&mut ui, g, [300.0, 0.0], 0);
    let w = ui.world();
    connect_graph_nodes(w, g, a, 0, b, 0, false).unwrap();
    connect_graph_nodes(w, g, b, 0, a, 0, false).unwrap();
    connect_graph_nodes(w, g, a, 0, b, 0, true).unwrap();
    let all = graph_connections(w, g);
    assert_eq!(all.len(), 2, "no duplicates");
    assert_eq!((all[0].from, all[0].to), (a, b));
    assert!(!all[0].keep_alive, "the first connection is kept as it was");
    assert!(is_graph_node_connected(w, g, b, 0, a, 0));
    // Input and output ports are not told apart.
    assert_eq!(graph_connection_count(w, g, a, 0), 2);
    set_graph_connection_activity(w, g, a, 0, b, 0, 0.5);
    assert_eq!(graph_connections(w, g)[0].activity, 0.5);
    disconnect_graph_nodes(w, g, a, 0, b, 0);
    disconnect_graph_nodes(w, g, a, 0, b, 0);
    assert_eq!(graph_connections(w, g).len(), 1);
    clear_graph_connections(w, g);
    assert!(graph_connections(w, g).is_empty());
    assert!(
        connect_graph_nodes(w, a, a, 0, b, 0, false).is_err(),
        "no graph edit"
    );
    assert!(
        seen(&mut ui, &DRAG).is_empty(),
        "programmatic changes emit nothing"
    );
}
