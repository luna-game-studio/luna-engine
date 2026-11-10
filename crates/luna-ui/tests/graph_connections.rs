//! Graph edit connections, port dragging, selection requests, keyboard connecting, frames, the
//! minimap and arrange (Godot's GraphEdit, GraphNode and GraphFrame): event order and state.

use luna_ecs::Entity;
use luna_platform::{InputEvent, Modifiers, MouseButton};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A graph edit of 800 × 600 at the screen's origin, without its toolbar.
fn graph(ui: &mut UiTestApp) -> Entity {
    let g = ui.spawn("graph_edit", ui.root);
    set_size(ui.registry(), g, [800.0, 600.0], false).unwrap();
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
    set_graph_slot(ui.registry(), n, 0, slot).unwrap();
    n
}

/// Where port `index` of node `n` is on the screen (the graph edit sits at the origin).
fn port_at(ui: &UiTestApp, n: Entity, output: bool) -> [f32; 2] {
    let p = graph_ports(&ui.app.registry, n, output)[0].position;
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
    let w = ui.registry();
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
    set_graph_slot_field(ui.registry(), b, 0, GraphSlotField::TypeLeft(b_kind)).unwrap();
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
        graph_connections(ui.registry(), g).is_empty(),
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
    connect_graph_nodes(ui.registry(), g, a, 0, b, 0, false).unwrap();
    set_graph_type_rule(ui.registry(), g, TYPE_RULE_LEFT_DISCONNECT, 0, 0, true).unwrap();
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
    set_graph_type_rule(ui.registry(), g, TYPE_RULE_LEFT_DISCONNECT, 0, 0, false).unwrap();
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
    set_graph_type_rule(ui.registry(), g, TYPE_RULE_VALID, 0, 1, true).unwrap();
    assert!(is_valid_graph_connection_type(ui.registry(), g, 0, 1));
    drag(&mut ui, from, to);
    assert_eq!(seen(&mut ui, &DRAG)[1].0, "connection_request");
    set_graph_type_rule(ui.registry(), g, TYPE_RULE_VALID, 0, 1, false).unwrap();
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
    connect_graph_nodes(ui.registry(), g, a, 0, b, 0, false).unwrap();
    ui.step();
    let (from, to) = (port_at(&ui, a, true), port_at(&ui, b, false));
    // Both ports are level: the curve is the straight line between them.
    let mid = [(from[0] + to[0]) / 2.0, from[1] + 3.0];
    ui.mouse_motion(mid);
    assert_eq!(ui.get::<UiGraphGesture>(g).hovered, 0);
    let c = closest_graph_connection(ui.registry(), g, mid, 4.0).unwrap();
    assert_eq!((c.from, c.to), (a, b));
    ui.mouse_motion([mid[0], mid[1] + 40.0]);
    assert_eq!(ui.get::<UiGraphGesture>(g).hovered, -1);
    let rect = [mid[0] - 5.0, mid[1] - 10.0, 10.0, 20.0];
    assert_eq!(graph_connections_in_rect(ui.registry(), g, rect).len(), 1);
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

fn selected(ui: &UiTestApp, e: Entity) -> bool {
    ui.get::<UiGraphElement>(e).selected
}

fn hold(ui: &mut UiTestApp, ctrl: bool, shift: bool) {
    let m = Modifiers {
        ctrl,
        shift,
        ..Modifiers::default()
    };
    ui.input(vec![InputEvent::Modifiers(m)]);
}

#[test]
fn a_box_dragged_on_the_empty_canvas_selects_the_elements_it_meets() {
    let mut ui = UiTestApp::new();
    let (g, a, b) = pair(&mut ui, 0);
    set_graph_element_selected(ui.registry(), b, true).unwrap();
    ui.step();
    ui.events();
    // From below the nodes up into a only: b is deselected at the press.
    ui.mouse_button([20.0, 400.0], MouseButton::Left, true);
    assert!(!selected(&ui, b));
    ui.mouse_motion([60.0, 120.0]);
    assert!(selected(&ui, a) && !selected(&ui, b));
    let st = ui.get::<UiGraphGesture>(g);
    assert!(st.box_selecting);
    assert_eq!((st.box_from, st.box_to), ([20.0, 400.0], [60.0, 120.0]));
    // Moving back out deselects it again.
    ui.mouse_motion([60.0, 380.0]);
    assert!(!selected(&ui, a));
    ui.mouse_motion([350.0, 120.0]);
    assert!(selected(&ui, a) && selected(&ui, b));
    ui.mouse_button([350.0, 120.0], MouseButton::Left, false);
    assert!(!ui.get::<UiGraphGesture>(g).box_selecting);
    assert!(selected(&ui, a) && selected(&ui, b), "the selection stays");
}

#[test]
fn ctrl_adds_to_the_selection_shift_removes_from_it_and_the_right_button_cancels() {
    let mut ui = UiTestApp::new();
    let (_, a, b) = pair(&mut ui, 0);
    set_graph_element_selected(ui.registry(), b, true).unwrap();
    hold(&mut ui, true, false);
    ui.mouse_button([20.0, 400.0], MouseButton::Left, true);
    ui.mouse_motion([60.0, 120.0]);
    assert!(selected(&ui, a) && selected(&ui, b));
    ui.mouse_button([60.0, 120.0], MouseButton::Left, false);

    hold(&mut ui, false, true);
    ui.mouse_button([350.0, 400.0], MouseButton::Left, true);
    ui.mouse_motion([350.0, 120.0]);
    assert!(selected(&ui, a) && !selected(&ui, b));
    // The right button puts the selection back as it was when the box began.
    ui.mouse_button([350.0, 120.0], MouseButton::Right, true);
    assert!(selected(&ui, a) && selected(&ui, b));
    hold(&mut ui, false, false);
}

#[test]
fn the_right_button_on_the_canvas_requests_a_popup_at_the_pointer() {
    let mut ui = UiTestApp::new();
    let (g, _, _) = pair(&mut ui, 0);
    ui.mouse_button([500.0, 450.0], MouseButton::Right, true);
    let evs = seen(&mut ui, &["popup_request"]);
    assert_eq!(evs.len(), 1);
    assert_eq!((evs[0].1, evs[0].5[..2].to_vec()), (g, vec![500.0, 450.0]));
}

/// The entity bits in an event's payload.
fn listed(payload: &[u8]) -> Vec<u64> {
    payload
        .chunks(8)
        .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

#[test]
fn keys_on_the_graph_edit_or_a_focused_node_emit_the_clipboard_and_delete_requests() {
    let mut ui = UiTestApp::new();
    let (g, a, b) = pair(&mut ui, 0);
    set_graph_element_selected(ui.registry(), b, true).unwrap();
    set_graph_element_selected(ui.registry(), a, true).unwrap();
    grab_focus(ui.registry(), g).unwrap();
    ui.step();
    ui.events();
    for action in [
        "ui_graph_duplicate",
        "ui_copy",
        "ui_cut",
        "ui_paste",
        "ui_graph_delete",
    ] {
        ui.action(action);
    }
    let evs = ui.events();
    let reqs: Vec<(String, Box<[u8]>)> = evs
        .into_iter()
        .map(|(ev, p)| (ui.kind_name(ev.kind), p))
        .filter(|(k, _)| k.ends_with("_nodes_request"))
        .collect();
    let kinds: Vec<&str> = reqs.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        kinds,
        vec![
            "duplicate_nodes_request",
            "copy_nodes_request",
            "cut_nodes_request",
            "paste_nodes_request",
            "delete_nodes_request"
        ]
    );
    assert_eq!(
        listed(&reqs[4].1),
        vec![a.to_bits(), b.to_bits()],
        "child order"
    );

    // A focused node passes the keys on to its graph edit.
    ui.get_mut::<UiFocus>(a).mode = FOCUS_ALL;
    grab_focus(ui.registry(), a).unwrap();
    ui.step();
    ui.events();
    ui.action("ui_graph_delete");
    assert_eq!(seen(&mut ui, &["delete_nodes_request"]).len(), 1);
}

/// `n` takes the focus and walks its slots with the keyboard.
fn slot_keys(ui: &mut UiTestApp, n: Entity) {
    ui.get_mut::<UiFocus>(n).mode = FOCUS_ALL;
    ui.get_mut::<UiGraphNode>(n).slots_focus_mode = FOCUS_ALL;
    grab_focus(ui.registry(), n).unwrap();
    ui.step();
}

#[test]
fn the_keyboard_walks_a_nodes_slots_and_connects_their_ports() {
    let mut ui = UiTestApp::new();
    let (g, a, b) = pair(&mut ui, 0);
    slot_keys(&mut ui, a);
    ui.action("ui_down");
    assert_eq!(ui.get::<UiGraphNode>(a).selected_slot, 0);
    // Past the last slot the selection ends and focus navigation goes on.
    ui.action("ui_down");
    assert_eq!(ui.get::<UiGraphNode>(a).selected_slot, -1);
    slot_keys(&mut ui, a);
    ui.action("ui_down");
    ui.events();
    ui.action("ui_right");
    let st = ui.get::<UiGraphGesture>(g);
    assert!(st.connecting && st.keyboard_connecting);
    assert_eq!(
        names(&seen(&mut ui, &DRAG)),
        vec!["connection_drag_started"]
    );
    // Ending on b's input requests the connection.
    slot_keys(&mut ui, b);
    ui.action("ui_down");
    ui.action("ui_left");
    let evs = seen(&mut ui, &DRAG);
    assert_eq!(
        names(&evs),
        vec!["connection_request", "connection_drag_ended"]
    );
    assert_eq!((evs[0].2, evs[0].3), (Some(a), Some(b)));
    assert!(!ui.get::<UiGraphGesture>(g).keyboard_connecting);

    // Cancel ends a keyboard connection; delete ends it nowhere, then requests the deletion.
    ui.action("ui_right");
    ui.action("ui_cancel");
    assert_eq!(
        names(&seen(&mut ui, &DRAG)),
        vec!["connection_drag_started", "connection_drag_ended"]
    );
    ui.action("ui_right");
    ui.action("ui_graph_delete");
    let evs = seen(&mut ui, &[&DRAG[..], &["delete_nodes_request"]].concat());
    assert_eq!(
        names(&evs),
        vec![
            "connection_drag_started",
            "connection_to_empty",
            "connection_drag_ended",
            "delete_nodes_request"
        ]
    );
}

#[test]
fn following_a_slots_connection_focuses_the_node_at_its_other_end() {
    let mut ui = UiTestApp::new();
    let (g, a, b) = pair(&mut ui, 0);
    connect_graph_nodes(ui.registry(), g, a, 0, b, 0, false).unwrap();
    slot_keys(&mut ui, b);
    ui.action("ui_down");
    ui.action("ui_graph_follow_left");
    assert!(ui.state(a) & STATE_FOCUSED != 0);
    assert_eq!(
        ui.get::<UiGraphNode>(b).selected_slot,
        -1,
        "lost with the focus"
    );
}

/// The `draw` blob of graph edit `g`'s part `name`.
fn part_drawing(ui: &mut UiTestApp, g: Entity, name: &str) -> Vec<u8> {
    let p = graph_part(ui.registry(), g, name).unwrap();
    let id = ui.registry().register_blob(draw::DRAW_BLOB);
    ui.registry().blob(p, id).unwrap_or_default().to_vec()
}

#[test]
fn connections_draw_on_their_layer_behind_the_nodes_and_above_the_frames() {
    let mut ui = UiTestApp::new();
    let (g, a, b) = pair(&mut ui, 0);
    let f = ui.spawn("graph_frame", g);
    assert!(part_drawing(&mut ui, g, CONNECTIONS_PART).is_empty());
    connect_graph_nodes(ui.registry(), g, a, 0, b, 0, false).unwrap();
    ui.step();
    assert!(!part_drawing(&mut ui, g, CONNECTIONS_PART).is_empty());
    let layer = graph_part(ui.registry(), g, CONNECTIONS_PART).unwrap();
    let kids = tree::children(ui.registry(), g);
    assert_eq!(&kids[..4], &[f, layer, a, b]);
    // A connection whose node is gone goes with it, unless kept alive.
    connect_graph_nodes(ui.registry(), g, b, 0, a, 0, true).unwrap();
    ui.registry().despawn(b);
    ui.step();
    let left = graph_connections(ui.registry(), g);
    assert_eq!(left.len(), 1);
    assert!(left[0].keep_alive);
}

/// A frame under `g` and a node attached to it at `offset`.
fn framed(ui: &mut UiTestApp, g: Entity, offset: [f32; 2]) -> (Entity, Entity) {
    let f = ui.spawn("graph_frame", g);
    let n = node(ui, g, offset, 0);
    ui.step();
    attach_graph_element_to_frame(ui.registry(), n, f).unwrap();
    (f, n)
}

fn title_height(ui: &UiTestApp, f: Entity) -> f32 {
    let row = graph_node_titlebar(&ui.app.registry, f).unwrap();
    // The default theme's frame title bar box has margins of 4.
    ui.get::<UiMeasure>(row).min[1].trunc() + 8.0
}

#[test]
fn a_frame_fits_around_its_elements_and_reports_its_rect() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    ui.step();
    ui.events();
    let (f, n) = framed(&mut ui, g, [100.0, 200.0]);
    assert_eq!(graph_frame_elements(ui.registry(), f), vec![n]);
    assert_eq!(graph_element_frame(ui.registry(), n), Some(f));
    let size = ui.size(n);
    let top = 40f32.max(title_height(&ui, f));
    let want = [60.0, 200.0 - top, size[0] + 80.0, size[1] + top + 40.0];
    let evs = seen(&mut ui, &["frame_rect_changed"]);
    assert_eq!(evs.len(), 1);
    assert_eq!((evs[0].1, evs[0].2), (g, Some(f)));
    assert_eq!(evs[0].5, want.map(|v| v as f64));
    let el = ui.get::<UiGraphElement>(f);
    assert_eq!(
        (el.position_offset, el.size),
        ([want[0], want[1]], [want[2], want[3]])
    );

    // It follows the element, and shrinks with it.
    ui.get_mut::<UiGraphElement>(n).position_offset = [40.0, 200.0];
    ui.step();
    assert_eq!(seen(&mut ui, &["frame_rect_changed"]).len(), 1);
    assert_eq!(ui.get::<UiGraphElement>(f).position_offset[0], 0.0);
    ui.step();
    assert!(
        seen(&mut ui, &["frame_rect_changed"]).is_empty(),
        "no change, no event"
    );

    // Without autoshrink it only grows.
    ui.get_mut::<UiGraphFrame>(f).autoshrink_enabled = false;
    ui.get_mut::<UiGraphElement>(n).position_offset = [140.0, 200.0];
    ui.step();
    assert_eq!(ui.get::<UiGraphElement>(f).position_offset[0], 0.0);

    detach_graph_element_from_frame(ui.registry(), n).unwrap();
    assert_eq!(graph_element_frame(ui.registry(), n), None);
    assert!(attach_graph_element_to_frame(ui.registry(), f, f).is_err());
    assert!(
        attach_graph_element_to_frame(ui.registry(), f, n).is_err(),
        "no frame"
    );
}

#[test]
fn dragging_a_frame_by_its_title_bar_moves_its_elements() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (f, n) = framed(&mut ui, g, [100.0, 200.0]);
    ui.get_mut::<UiGraphEdit>(g).snapping_enabled = false;
    ui.step();
    ui.events();
    let at = ui.position(f);
    let grab = [at[0] + 50.0, at[1] + 5.0];
    ui.mouse_button(grab, MouseButton::Left, true);
    assert!(selected(&ui, f) && !selected(&ui, n));
    ui.mouse_motion([grab[0] + 30.0, grab[1] + 10.0]);
    ui.mouse_button([grab[0] + 30.0, grab[1] + 10.0], MouseButton::Left, false);
    assert_eq!(ui.get::<UiGraphElement>(n).position_offset, [130.0, 210.0]);
    let evs = seen(&mut ui, &["dragged"]);
    let dragged: Vec<Entity> = evs.iter().map(|e| e.1).collect();
    assert_eq!(dragged, vec![f, n]);
    assert_eq!(evs[1].5, [100.0, 200.0, 130.0, 210.0]);
}

#[test]
fn the_inside_of_a_frame_belongs_to_the_canvas() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (f, _) = framed(&mut ui, g, [100.0, 200.0]);
    ui.step();
    let at = ui.position(f);
    let size = ui.size(f);
    // Inside the frame, off the node and the frame's grab band.
    let inside = [at[0] + 20.0, at[1] + size[1] - 20.0];
    ui.mouse_button(inside, MouseButton::Left, true);
    assert!(!selected(&ui, f));
    assert!(ui.get::<UiGraphGesture>(g).box_selecting);
    ui.mouse_button(inside, MouseButton::Left, false);
}

#[test]
fn elements_dropped_on_a_frame_request_to_be_linked_to_it() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (f, _) = framed(&mut ui, g, [100.0, 200.0]);
    let free = node(&mut ui, g, [500.0, 100.0], 0);
    ui.step();
    ui.events();
    let from = [ui.position(free)[0] + 20.0, ui.position(free)[1] + 10.0];
    let to = [ui.position(f)[0] + 30.0, ui.position(f)[1] + 30.0];
    drag(&mut ui, from, to);
    let evs = ui.events();
    let linked: Vec<_> = evs
        .into_iter()
        .filter(|(ev, _)| ui.kind_name(ev.kind) == "graph_elements_linked_to_frame_request")
        .collect();
    assert_eq!(linked.len(), 1);
    assert_eq!((linked[0].0.source, linked[0].0.item), (Some(g), Some(f)));
    assert_eq!(listed(&linked[0].1), vec![free.to_bits()]);
}

#[test]
fn the_minimap_sits_at_the_bottom_right_and_a_press_on_it_centres_the_view_there() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    ui.step();
    let m = graph_part(ui.registry(), g, MINIMAP_PART).unwrap();
    assert_eq!(ui.position(m), [548.0, 428.0]);
    assert_eq!(ui.size(m), [240.0, 160.0]);
    assert!(!part_drawing(&mut ui, g, MINIMAP_PART).is_empty());
    // The scroll range is (-800, -600)..(800, 600): the minimap's centre is the graph origin.
    ui.click([668.0, 508.0]);
    assert_eq!(ui.get::<UiGraphEdit>(g).scroll_offset, [-400.0, -300.0]);
    // Its resizer at the top-left grows it toward the top-left.
    ui.mouse_button([550.0, 430.0], MouseButton::Left, true);
    ui.mouse_motion([540.0, 420.0]);
    ui.mouse_button([540.0, 420.0], MouseButton::Left, false);
    assert_eq!(ui.get::<UiGraphEdit>(g).minimap_size, [250.0, 170.0]);
    ui.get_mut::<UiGraphEdit>(g).minimap_enabled = false;
    ui.step();
    assert!(!ui.get::<UiCanvas>(m).visible);
}

#[test]
fn arranging_lays_connected_nodes_out_in_layers_the_same_way_each_time() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    ui.get_mut::<UiGraphEdit>(g).snapping_enabled = false;
    let c = node(&mut ui, g, [37.0, 410.0], 0);
    let a = node(&mut ui, g, [10.0, 20.0], 0);
    let b = node(&mut ui, g, [500.0, 300.0], 0);
    let w = ui.registry();
    connect_graph_nodes(w, g, a, 0, b, 0, false).unwrap();
    connect_graph_nodes(w, g, a, 0, c, 0, false).unwrap();
    ui.step();
    ui.events();
    let arrange = graph_part(ui.registry(), g, ARRANGE_PART).unwrap();
    widgets::button::press(ui.registry(), arrange).unwrap();
    let evs = seen(&mut ui, &["begin_node_move", "dragged", "end_node_move"]);
    assert_eq!(
        names(&evs),
        vec![
            "begin_node_move",
            "dragged",
            "dragged",
            "dragged",
            "end_node_move"
        ]
    );
    let wa = ui.size(a)[0];
    let hc = ui.size(c)[1];
    let at = |ui: &UiTestApp, e| ui.get::<UiGraphElement>(e).position_offset;
    // a feeds the others: it is the first layer and keeps its place; b and c follow in child
    // order, level with a and stacked 100 apart.
    assert_eq!(at(&ui, a), [10.0, 20.0]);
    assert_eq!(at(&ui, c), [10.0 + wa + 100.0, 20.0]);
    assert_eq!(at(&ui, b), [10.0 + wa + 100.0, 20.0 + hc + 100.0]);
    let before = [at(&ui, a), at(&ui, b), at(&ui, c)];
    arrange_graph_nodes(ui.registry(), g).unwrap();
    assert_eq!([at(&ui, a), at(&ui, b), at(&ui, c)], before);
}

#[test]
fn the_api_table_connects_lists_rules_frames_and_arranges() {
    use luna_abi::status::{INVALID, NOT_FOUND};
    use luna_ui::widgets::graph::*;
    let mut ui = UiTestApp::new();
    let (g, a, b) = pair(&mut ui, 1);
    let f = ui.spawn("graph_frame", g);
    ui.step();
    let api = ui.app.api(graph_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let link = GraphLink {
        node: Some(g),
        from: Some(a),
        to: Some(b),
        keep_alive: 1,
        ..GraphLink::default()
    };
    graph_api::connect(&api, &mut *w, &link).unwrap();
    let activity = GraphLink {
        activity: 0.25,
        ..link
    };
    graph_api::set_connection_activity(&api, &mut *w, &activity).unwrap();
    let first = GraphIndex {
        node: Some(g),
        index: 0,
    };
    let got = graph_api::connection(&api, &mut *w, &first).unwrap();
    assert_eq!(
        (got.from, got.to, got.activity, got.keep_alive),
        (Some(a), Some(b), 0.25, 1)
    );
    let second = GraphIndex { index: 1, ..first };
    assert_eq!(
        graph_api::connection(&api, &mut *w, &second).unwrap_err(),
        INVALID
    );
    graph_api::disconnect(&api, &mut *w, &link).unwrap();
    assert!(graph_connections(w, g).is_empty());

    let rule = GraphTypeRule {
        node: Some(g),
        rule: 0,
        a: 0,
        b: 1,
        on: 1,
    };
    graph_api::set_type_rule(&api, &mut *w, &rule).unwrap();
    assert!(is_valid_graph_connection_type(w, g, 0, 1));
    let bad = GraphTypeRule { rule: 7, ..rule };
    assert_eq!(
        graph_api::set_type_rule(&api, &mut *w, &bad).unwrap_err(),
        INVALID
    );

    let attach = GraphAttach {
        node: Some(a),
        frame: Some(f),
    };
    graph_api::attach_to_frame(&api, &mut *w, &attach).unwrap();
    assert_eq!(graph_element_frame(w, a), Some(f));
    let detach = GraphAttach {
        frame: None,
        ..attach
    };
    graph_api::attach_to_frame(&api, &mut *w, &detach).unwrap();
    assert_eq!(graph_element_frame(w, a), None);

    let of = GraphOf { node: Some(g) };
    graph_api::arrange(&api, &mut *w, &of).unwrap();
    assert_eq!(
        graph_api::end_connection_drag(&api, &mut *w, &of).unwrap_err(),
        INVALID,
        "no drag"
    );
    let not = GraphOf { node: Some(a) };
    assert_eq!(
        graph_api::arrange(&api, &mut *w, &not).unwrap_err(),
        NOT_FOUND
    );
    let near = GraphNear {
        node: Some(g),
        at: [0.0; 2],
        max_distance: 4.0,
    };
    assert_eq!(
        graph_api::closest_connection(&api, &mut *w, &near).unwrap_err(),
        INVALID
    );
}
