//! Graph edit connections, port dragging, selection requests, keyboard connecting, frames, the
//! minimap and arrange (Godot's GraphEdit, GraphNode and GraphFrame): event order and state.

use luna_ecs::Entity;
use luna_platform::MouseButton;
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

/// Two nodes of port type 0 (and `b`'s input of `b_kind`), laid out, events drained.
fn pair(ui: &mut UiTestApp, b_kind: i32) -> (Entity, Entity, Entity) {
    let g = graph(ui);
    let a = node(ui, g, [0.0, 100.0], 0);
    let b = node(ui, g, [300.0, 100.0], 0);
    set_graph_slot_field(ui.world(), b, 0, GraphSlotField::TypeLeft(b_kind)).unwrap();
    ui.step();
    ui.events();
    (g, a, b)
}

fn drag(ui: &mut UiTestApp, from: [f32; 2], to: [f32; 2]) {
    ui.mouse_button(from, MouseButton::Left, true);
    ui.mouse_motion([(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0]);
    ui.mouse_motion(to);
    ui.mouse_button(to, MouseButton::Left, false);
}

#[test]
fn dragging_an_output_to_an_input_requests_the_connection_then_ends_the_drag() {
    let mut ui = UiTestApp::new();
    let (g, a, b) = pair(&mut ui, 0);
    let from = port_at(&ui, a, true);
    let to = port_at(&ui, b, false);
    ui.mouse_button(from, MouseButton::Left, true);
    ui.mouse_motion([to[0] + 3.0, to[1] + 2.0]);
    let st = ui.get::<UiGraphGesture>(g);
    assert!(st.connecting && st.target_valid);
    assert_eq!(st.connecting_to, to, "the line snaps to the target port");
    ui.mouse_button(to, MouseButton::Left, false);
    let evs = seen(&mut ui, &[&DRAG[..], &["raise_request"]].concat());
    assert_eq!(
        names(&evs),
        vec![
            "connection_drag_started",
            "connection_request",
            "connection_drag_ended"
        ]
    );
    assert_eq!((evs[0].2, evs[0].4), (Some(a), [0, 1]));
    assert_eq!((evs[1].1, evs[1].2, evs[1].3), (g, Some(a), Some(b)));
    assert_eq!(evs[1].4, [0, 0]);
    assert!(!ui.get::<UiGraphGesture>(g).connecting);
    assert!(
        graph_connections(ui.world(), g).is_empty(),
        "the game connects"
    );
}

#[test]
fn dragging_an_input_requests_the_connection_from_output_to_input() {
    let mut ui = UiTestApp::new();
    let (_, a, b) = pair(&mut ui, 0);
    let (from, to) = (port_at(&ui, b, false), port_at(&ui, a, true));
    drag(&mut ui, from, to);
    let evs = seen(&mut ui, &DRAG);
    assert_eq!(evs[0].4, [0, 0], "started from an input");
    assert_eq!(evs[1].0, "connection_request");
    assert_eq!((evs[1].2, evs[1].3), (Some(a), Some(b)));
}

#[test]
fn a_drag_released_off_any_port_requests_a_connection_to_or_from_empty() {
    let mut ui = UiTestApp::new();
    let (g, a, b) = pair(&mut ui, 0);
    let from = port_at(&ui, a, true);
    drag(&mut ui, from, [from[0] + 100.0, 400.0]);
    let evs = seen(&mut ui, &DRAG);
    assert_eq!(
        names(&evs),
        vec![
            "connection_drag_started",
            "connection_to_empty",
            "connection_drag_ended"
        ]
    );
    assert_eq!((evs[1].1, evs[1].2), (g, Some(a)));
    assert_eq!(evs[1].5[..2], [(from[0] + 100.0) as f64, 400.0]);
    let from = port_at(&ui, b, false);
    drag(&mut ui, from, [250.0, 450.0]);
    let evs = seen(&mut ui, &DRAG);
    assert_eq!(evs[1].0, "connection_from_empty");
    assert_eq!(evs[1].2, Some(b));
}

#[test]
fn a_short_drag_from_a_port_selects_its_node_instead() {
    let mut ui = UiTestApp::new();
    let (g, a, _) = pair(&mut ui, 0);
    let from = port_at(&ui, a, true);
    drag(&mut ui, from, [from[0] + 10.0, from[1] + 5.0]);
    let evs = seen(&mut ui, &DRAG);
    assert_eq!(
        names(&evs),
        vec![
            "connection_drag_started",
            "node_selected",
            "node_selected",
            "connection_drag_ended"
        ]
    );
    assert_eq!((evs[1].1, evs[2].1, evs[2].2), (a, g, Some(a)));
}

#[test]
fn a_connected_detachable_port_requests_the_disconnection_before_the_drag_starts() {
    let mut ui = UiTestApp::new();
    let (g, a, b) = pair(&mut ui, 0);
    connect_graph_nodes(ui.world(), g, a, 0, b, 0, false).unwrap();
    set_graph_type_rule(ui.world(), g, TYPE_RULE_LEFT_DISCONNECT, 0, 0, true).unwrap();
    ui.step();
    // Pressing the output detaches: the drag goes on from b's input, and released nowhere
    // it only ends.
    let from = port_at(&ui, a, true);
    drag(&mut ui, from, [150.0, 450.0]);
    let evs = seen(&mut ui, &DRAG);
    assert_eq!(
        names(&evs),
        vec![
            "disconnection_request",
            "connection_drag_started",
            "connection_drag_ended"
        ]
    );
    assert_eq!((evs[0].2, evs[0].3, evs[0].4), (Some(a), Some(b), [0, 0]));
    assert_eq!((evs[1].2, evs[1].4), (Some(b), [0, 0]));

    // Inputs detach with right_disconnects; the drag continues from the output.
    set_graph_type_rule(ui.world(), g, TYPE_RULE_LEFT_DISCONNECT, 0, 0, false).unwrap();
    ui.get_mut::<UiGraphEdit>(g).right_disconnects = true;
    ui.step();
    let from = port_at(&ui, b, false);
    ui.mouse_button(from, MouseButton::Left, true);
    let evs = seen(&mut ui, &DRAG);
    assert_eq!(
        names(&evs),
        vec!["disconnection_request", "connection_drag_started"]
    );
    assert_eq!((evs[1].2, evs[1].4), (Some(a), [0, 1]));
    // The right button ends the drag without a request.
    ui.mouse_button([200.0, 450.0], MouseButton::Right, true);
    assert_eq!(names(&seen(&mut ui, &DRAG)), vec!["connection_drag_ended"]);
    assert!(!ui.get::<UiGraphGesture>(g).connecting);
}

#[test]
fn only_ports_of_a_fitting_type_take_a_dragged_connection() {
    let mut ui = UiTestApp::new();
    let (g, a, b) = pair(&mut ui, 1);
    let (from, to) = (port_at(&ui, a, true), port_at(&ui, b, false));
    drag(&mut ui, from, to);
    assert_eq!(seen(&mut ui, &DRAG)[1].0, "connection_to_empty");
    set_graph_type_rule(ui.world(), g, TYPE_RULE_VALID, 0, 1, true).unwrap();
    assert!(is_valid_graph_connection_type(ui.world(), g, 0, 1));
    drag(&mut ui, from, to);
    assert_eq!(seen(&mut ui, &DRAG)[1].0, "connection_request");
    set_graph_type_rule(ui.world(), g, TYPE_RULE_VALID, 0, 1, false).unwrap();
    ui.get_mut::<UiGraphNode>(b).ignore_invalid_connection_type = true;
    drag(&mut ui, from, to);
    assert_eq!(seen(&mut ui, &DRAG)[1].0, "connection_request");
}

#[test]
fn a_port_behind_another_node_takes_no_press() {
    let mut ui = UiTestApp::new();
    let (g, a, _) = pair(&mut ui, 0);
    // A node over a's output port.
    let cover = node(&mut ui, g, [60.0, 90.0], 0);
    ui.step();
    ui.events();
    let from = port_at(&ui, a, true);
    assert!(ui.position(cover)[0] < from[0]);
    ui.mouse_button(from, MouseButton::Left, true);
    let evs = seen(&mut ui, &[&DRAG[..], &["raise_request"]].concat());
    assert_eq!(
        names(&evs)[0],
        "raise_request",
        "the press is the covering node's"
    );
    assert!(!ui.get::<UiGraphGesture>(g).connecting);
}

#[test]
fn the_pointer_hovers_the_connection_under_it() {
    let mut ui = UiTestApp::new();
    let (g, a, b) = pair(&mut ui, 0);
    connect_graph_nodes(ui.world(), g, a, 0, b, 0, false).unwrap();
    ui.step();
    let (from, to) = (port_at(&ui, a, true), port_at(&ui, b, false));
    // Both ports are level: the curve is the straight line between them.
    let mid = [(from[0] + to[0]) / 2.0, from[1] + 3.0];
    ui.mouse_motion(mid);
    assert_eq!(ui.get::<UiGraphGesture>(g).hovered, 0);
    let c = closest_graph_connection(ui.world(), g, mid, 4.0).unwrap();
    assert_eq!((c.from, c.to), (a, b));
    ui.mouse_motion([mid[0], mid[1] + 40.0]);
    assert_eq!(ui.get::<UiGraphGesture>(g).hovered, -1);
    let rect = [mid[0] - 5.0, mid[1] - 10.0, 10.0, 20.0];
    assert_eq!(graph_connections_in_rect(ui.world(), g, rect).len(), 1);
}

#[test]
fn a_connection_line_is_a_tessellated_curve_or_a_straight_line() {
    let curve = graph_connection_line(0.5, [0.0, 0.0], [100.0, 100.0]);
    assert_eq!(curve[0], [0.0, 0.0]);
    assert_eq!(*curve.last().unwrap(), [100.0, 100.0]);
    assert!(curve.len() > 8, "{}", curve.len());
    // Horizontal handles: it leaves going right, under the straight line, and moves on.
    assert!(curve.windows(2).all(|w| w[1][0] >= w[0][0]));
    assert!(curve[1][1] < curve[1][0], "{:?}", curve[1]);
    assert_eq!(
        graph_connection_line(0.0, [0.0, 0.0], [100.0, 100.0]),
        vec![[0.0, 0.0], [100.0, 100.0]]
    );
}
