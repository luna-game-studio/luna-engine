//! Graph edits, elements and nodes (Godot's GraphEdit, GraphElement, GraphNode and
//! `test_graph_node.cpp`): the canvas's zoom, scrolling and grid, element selection, dragging
//! and resizing, the toolbar, and graph nodes' slots, ports, layout and drawing.

use luna_app::App;
use luna_ecs::Entity;
use luna_platform::{InputEvent, Modifiers, MouseButton};
use luna_renderer::{Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A graph edit of 800 × 600 at the screen's origin.
fn graph(ui: &mut UiTestApp) -> Entity {
    let g = ui.spawn("graph_edit", ui.root);
    set_size(ui.registry(), g, [800.0, 600.0], false).unwrap();
    g
}

/// A graph node under `g` at `offset` with one child of minimum `min`.
fn node(ui: &mut UiTestApp, g: Entity, offset: [f32; 2], min: [f32; 2]) -> (Entity, Entity) {
    let n = ui.spawn("graph_node", g);
    ui.get_mut::<UiGraphElement>(n).position_offset = offset;
    let c = ui.spawn("control", n);
    ui.place(c).min_size = min;
    (n, c)
}

/// The events of `kinds` since the last call: kind, source, item, `i0`, `f0..f3`.
type Seen = (String, Entity, Option<Entity>, i64, [f64; 4]);

fn seen(ui: &mut UiTestApp, kinds: &[&str]) -> Vec<Seen> {
    let evs = ui.events();
    evs.into_iter()
        .map(|(ev, _)| {
            let k = ui.kind_name(ev.kind);
            (k, ev.source.unwrap(), ev.item, ev.i[0], ev.f)
        })
        .filter(|e| kinds.contains(&e.0.as_str()))
        .collect()
}

fn hold_ctrl(ui: &mut UiTestApp, ctrl: bool) {
    let m = Modifiers {
        ctrl,
        ..Modifiers::default()
    };
    ui.input(vec![InputEvent::Modifiers(m)]);
}

fn names(evs: &[Seen]) -> Vec<(&str, Entity)> {
    evs.iter().map(|e| (e.0.as_str(), e.1)).collect()
}

#[test]
fn removing_a_graph_nodes_only_child_leaves_it_without_children() {
    // Godot's "Graph Node only child on delete should not cause error."
    let mut ui = UiTestApp::new();
    let n = ui.spawn("graph_node", ui.root);
    let child = ui.spawn("control", n);
    set_graph_slot(
        ui.registry(),
        n,
        0,
        GraphSlot {
            enable_left: true,
            ..GraphSlot::default()
        },
    )
    .unwrap();
    ui.step();
    ui.registry().detach(child).unwrap();
    ui.step();
    let kids = tree::children(ui.registry(), n);
    let own: Vec<_> = kids
        .into_iter()
        .filter(|&k| ui.get::<UiNode>(k).flags & NODE_PART == 0)
        .collect();
    assert!(own.is_empty());
    assert!(graph_ports(ui.registry(), n, false).is_empty());
}

#[test]
fn a_graph_edit_starts_with_godots_defaults() {
    let mut ui = UiTestApp::new();
    let g = ui.spawn("graph_edit", ui.root);
    let n = ui.spawn("graph_node", g);
    ui.step();
    let s = ui.get::<UiGraphEdit>(g);
    assert_eq!(s.zoom, 1.0);
    assert_eq!(s.zoom_min, 0.232_567_95);
    assert_eq!(s.zoom_max, 2.073_600_3);
    assert_eq!(s.zoom_step, 1.2);
    assert_eq!(s.snapping_distance, 20);
    assert!(s.snapping_enabled && s.show_grid && s.minimap_enabled && s.show_menu);
    assert!(!s.show_zoom_label);
    assert_eq!(s.scroll_offset, [0.0; 2]);
    assert_eq!(ui.get::<UiFocus>(g).mode, FOCUS_ALL);
    assert!(ui.get::<UiCanvas>(g).clip_contents);
    assert_eq!(ui.get::<UiMouse>(g).filter, MOUSE_STOP);
    let el = ui.get::<UiGraphElement>(n);
    assert!(el.selectable && el.draggable && !el.selected && !el.resizable);
    assert_eq!(ui.get::<UiFocus>(n).mode, FOCUS_ACCESSIBILITY);
    assert_eq!(ui.get::<UiMouse>(n).filter, MOUSE_PASS);
}

#[test]
fn elements_sit_at_their_offset_times_the_zoom_less_the_scroll_and_scale_with_the_zoom() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let e = ui.spawn("graph_element", g);
    ui.get_mut::<UiGraphElement>(e).position_offset = [100.0, 50.0];
    let c = ui.spawn("control", e);
    ui.place(c).min_size = [40.5, 30.0];
    ui.step();
    assert_eq!(ui.position(e), [100.0, 50.0]);
    assert_eq!(ui.size(e), [40.0, 30.0], "a whole-pixel minimum");
    assert_eq!(
        ui.size(c),
        [40.5, 30.0],
        "the child fills it, at least at its minimum"
    );

    ui.get_mut::<UiGraphElement>(e).size = [120.0, 10.0];
    ui.get_mut::<UiGraphEdit>(g).zoom = 2.0;
    ui.get_mut::<UiGraphEdit>(g).scroll_offset = [30.0, 20.0];
    ui.step();
    assert_eq!(ui.position(e), [170.0, 80.0]);
    assert_eq!(ui.size(e), [120.0, 30.0], "its size, at least its minimum");
    assert_eq!(ui.get::<UiTransform>(e).scale, [2.0; 2]);
    assert_eq!(
        ui.get::<UiGlobal>(c).xform,
        [2.0, 0.0, 0.0, 2.0, 170.0, 80.0]
    );
}

#[test]
fn the_scroll_range_holds_the_elements_and_the_origin_grown_by_the_size() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    node(&mut ui, g, [100.0, 200.0], [50.0, 50.0]);
    ui.step();
    let (lo, hi) = graph_scroll_range(ui.registry(), g).unwrap();
    let n = graph_elements(ui.registry(), g)[0];
    let size = ui.size(n);
    assert_eq!(lo, [-800.0, -600.0]);
    assert_eq!(hi, [100.0 + size[0] + 800.0, 200.0 + size[1] + 600.0]);

    set_graph_scroll_offset(ui.registry(), g, [-5000.0, 5000.0]).unwrap();
    assert_eq!(
        ui.get::<UiGraphEdit>(g).scroll_offset,
        [-800.0, hi[1] - 600.0]
    );
    assert!(seen(&mut ui, &["scroll_offset_changed"]).is_empty());
}

#[test]
fn zooming_clamps_keeps_the_point_under_the_centre_and_reports_the_scroll() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    ui.step();
    ui.events();
    set_graph_zoom(ui.registry(), g, 2.0, events::CAUSE_API);
    let s = ui.get::<UiGraphEdit>(g);
    assert_eq!(s.zoom, 2.0);
    // The graph point (400, 300) under the centre stays there.
    assert_eq!(s.scroll_offset, [400.0, 300.0]);
    let evs = seen(&mut ui, &["scroll_offset_changed"]);
    assert_eq!(names(&evs), vec![("scroll_offset_changed", g)]);
    assert_eq!(evs[0].4[..2], [400.0, 300.0]);

    set_graph_zoom(ui.registry(), g, 50.0, events::CAUSE_API);
    assert_eq!(ui.get::<UiGraphEdit>(g).zoom, 2.073_600_3);
    set_graph_zoom_custom(ui.registry(), g, 2.073_600_3, [0.0; 2], events::CAUSE_API);
    assert_eq!(
        seen(&mut ui, &["scroll_offset_changed"]).len(),
        1,
        "no change, no event"
    );
    assert!(set_graph_zoom_limits(ui.registry(), g, 3.0, 1.0).is_err());
    set_graph_zoom_limits(ui.registry(), g, 0.5, 1.5).unwrap();
    assert_eq!(ui.get::<UiGraphEdit>(g).zoom, 1.5);
}

#[test]
fn the_wheel_zooms_about_the_pointer_and_the_middle_button_pans() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    // Room to scroll right and down.
    node(&mut ui, g, [2000.0, 2000.0], [10.0, 10.0]);
    ui.step();
    ui.events();
    ui.wheel([100.0, 100.0], [0.0, 1.0]);
    let s = ui.get::<UiGraphEdit>(g);
    assert_eq!(s.zoom, 1.1);
    assert!(
        (s.scroll_offset[0] - 10.0).abs() < 1e-4,
        "{:?}",
        s.scroll_offset
    );
    assert_eq!(seen(&mut ui, &["scroll_offset_changed", "zoomed"]).len(), 1);

    let before = ui.get::<UiGraphEdit>(g).scroll_offset;
    ui.mouse_button([300.0, 300.0], MouseButton::Middle, true);
    ui.mouse_motion([280.0, 290.0]);
    ui.mouse_button([280.0, 290.0], MouseButton::Middle, false);
    let after = ui.get::<UiGraphEdit>(g).scroll_offset;
    assert_eq!(after, [before[0] + 20.0, before[1] + 10.0]);
}

#[test]
fn clicking_selects_an_element_alone_and_ctrl_adds_to_the_selection() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (a, _) = node(&mut ui, g, [0.0, 100.0], [100.0, 40.0]);
    let (b, _) = node(&mut ui, g, [300.0, 100.0], [100.0, 40.0]);
    ui.step();
    ui.events();
    ui.click([20.0, 130.0]);
    let evs = seen(
        &mut ui,
        &["node_selected", "node_deselected", "raise_request"],
    );
    assert_eq!(
        names(&evs),
        vec![
            ("raise_request", a),
            ("node_selected", a),
            ("node_selected", g)
        ]
    );
    assert_eq!(evs[2].2, Some(a));
    ui.click([320.0, 130.0]);
    let evs = seen(&mut ui, &["node_selected", "node_deselected"]);
    assert_eq!(
        names(&evs),
        vec![
            ("node_deselected", a),
            ("node_deselected", g),
            ("node_selected", b),
            ("node_selected", g)
        ]
    );
    assert_eq!(
        graph_elements(ui.registry(), g)[1],
        b,
        "raised in front of a"
    );

    hold_ctrl(&mut ui, true);
    ui.click([20.0, 130.0]);
    assert!(ui.get::<UiGraphElement>(a).selected && ui.get::<UiGraphElement>(b).selected);
    ui.events();
    // Ctrl + click on a selected element without moving deselects it.
    ui.click([20.0, 130.0]);
    hold_ctrl(&mut ui, false);
    assert!(!ui.get::<UiGraphElement>(a).selected);
    assert!(ui.get::<UiGraphElement>(b).selected);
}

#[test]
fn dragging_moves_the_selection_snapped_to_the_grid_with_godots_events() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (a, _) = node(&mut ui, g, [0.0, 100.0], [100.0, 40.0]);
    let (b, _) = node(&mut ui, g, [300.0, 100.0], [100.0, 40.0]);
    ui.get_mut::<UiGraphElement>(b).selected = true;
    ui.get_mut::<UiGraphElement>(a).selected = true;
    ui.step();
    ui.events();
    ui.mouse_button([20.0, 130.0], MouseButton::Left, true);
    ui.mouse_motion([33.0, 137.0]);
    assert_eq!(ui.get::<UiGraphElement>(a).position_offset, [20.0, 100.0]);
    assert_eq!(ui.get::<UiGraphElement>(b).position_offset, [320.0, 100.0]);
    ui.mouse_button([33.0, 137.0], MouseButton::Left, false);
    let evs = seen(
        &mut ui,
        &[
            "begin_node_move",
            "position_offset_changed",
            "dragged",
            "end_node_move",
        ],
    );
    assert_eq!(
        names(&evs),
        vec![
            ("begin_node_move", g),
            ("position_offset_changed", a),
            ("position_offset_changed", b),
            ("dragged", a),
            ("dragged", b),
            ("end_node_move", g),
        ],
        "the pressed element was raised, last child first"
    );
    assert_eq!(evs[3].4, [0.0, 100.0, 20.0, 100.0]);

    // Without snapping the pointer's movement is taken as it is, divided by the zoom.
    ui.get_mut::<UiGraphEdit>(g).snapping_enabled = false;
    ui.get_mut::<UiGraphEdit>(g).zoom = 2.0;
    ui.step();
    let at = ui.position(a);
    ui.mouse_button([at[0] + 5.0, at[1] + 5.0], MouseButton::Left, true);
    ui.mouse_motion([at[0] + 12.0, at[1] + 5.0]);
    ui.mouse_button([at[0] + 12.0, at[1] + 5.0], MouseButton::Left, false);
    assert_eq!(ui.get::<UiGraphElement>(a).position_offset, [23.5, 100.0]);
}

#[test]
fn a_resizable_node_resizes_from_its_resizer_snapped() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (n, _) = node(&mut ui, g, [0.0, 0.0], [100.0, 40.0]);
    ui.get_mut::<UiGraphElement>(n).resizable = true;
    ui.step();
    ui.events();
    let size = ui.size(n);
    let at = [size[0] - 2.0, size[1] - 2.0];
    ui.mouse_button(at, MouseButton::Left, true);
    ui.mouse_motion([at[0] + 47.0, at[1] + 3.0]);
    ui.mouse_button([at[0] + 47.0, at[1] + 3.0], MouseButton::Left, false);
    let evs = seen(&mut ui, &["resize_request", "resize_end", "raise_request"]);
    assert_eq!(names(&evs), vec![("resize_request", n), ("resize_end", n)]);
    assert_eq!(
        evs[0].4[..2],
        [(size[0] + 47.0) as f64, (size[1] + 3.0) as f64]
    );
    let want = [
        ((size[0] + 47.0) / 20.0).round() * 20.0,
        ((size[1] + 3.0) / 20.0).round() * 20.0,
    ];
    assert_eq!(ui.get::<UiGraphElement>(n).size, want);
    assert_eq!(ui.size(n), [want[0], want[1].max(size[1])]);
    assert!(
        !ui.get::<UiGraphElement>(n).selected,
        "the resizer does not select"
    );
}

#[test]
fn a_graph_node_stacks_its_children_below_the_title_bar_inside_the_panel() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (n, a) = node(&mut ui, g, [0.0, 0.0], [100.0, 30.0]);
    let b = ui.spawn("control", n);
    ui.place(b).min_size = [60.0, 20.0];
    text::set_text(ui.registry(), n, "Node");
    ui.step();
    let row = graph_node_titlebar(ui.registry(), n).unwrap();
    let label = graph_node_title_label(ui.registry(), n).unwrap();
    assert_eq!(text::text(ui.registry(), label), "Node");
    let title = ui.get::<UiMeasure>(row).min;
    // The default theme: panel margins 18, 12, 18, 12; title bar margins 4; separation 2.
    let width = (title[0] + 8.0).max(136.0);
    assert_eq!(
        ui.get::<UiMeasure>(n).min,
        [width, title[1] + 8.0 + 30.0 + 2.0 + 20.0 + 24.0]
    );
    assert_eq!(ui.position(row), [4.0, 4.0]);
    assert_eq!(ui.size(row), [width - 8.0, title[1]]);
    let top = 12.0 + title[1].trunc() + 8.0;
    assert_eq!(ui.position(a), [18.0, top]);
    assert_eq!(ui.size(a), [width - 36.0, 30.0]);
    assert_eq!(ui.position(b), [18.0, top + 32.0]);

    // An expanding child takes the height left, reaching the panel's bottom.
    set_size_flags(ui.registry(), b, 1, SIZE_FILL | SIZE_EXPAND).unwrap();
    ui.get_mut::<UiGraphElement>(n).size = [0.0, 300.0];
    ui.step();
    assert_eq!(ui.position(b), [18.0, top + 32.0]);
    assert_eq!(ui.size(b)[1], 300.0 - 12.0 - (top + 32.0));
}

#[test]
fn slots_follow_godots_setters_and_give_ports_at_their_childrens_centres() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (n, a) = node(&mut ui, g, [0.0, 0.0], [100.0, 30.0]);
    let hidden = ui.spawn("control", n);
    ui.get_mut::<UiCanvas>(hidden).visible = false;
    let b = ui.spawn("control", n);
    ui.place(b).min_size = [60.0, 20.0];
    ui.step();
    ui.events();
    let red = [1.0, 0.0, 0.0, 1.0];
    let input = GraphSlot {
        enable_left: true,
        type_left: 3,
        color_left: red,
        ..GraphSlot::default()
    };
    set_graph_slot(ui.registry(), n, 0, input).unwrap();
    assert!(set_graph_slot(ui.registry(), n, -1, input).is_err());
    let w = ui.registry();
    assert!(set_graph_slot_field(w, n, 1, GraphSlotField::TypeRight(2)).is_err());
    set_graph_slot_field(w, n, 1, GraphSlotField::EnabledRight(true)).unwrap();
    set_graph_slot_field(w, n, 1, GraphSlotField::EnabledRight(true)).unwrap();
    set_graph_slot_field(w, n, 1, GraphSlotField::TypeRight(2)).unwrap();
    set_graph_slot_field(w, n, 1, GraphSlotField::DrawStylebox(true)).unwrap();
    let evs = seen(&mut ui, &["slot_updated"]);
    let indices: Vec<i64> = evs.iter().map(|e| e.3).collect();
    assert_eq!(
        indices,
        vec![0, 1, 1, 1],
        "a change, or the style box setter"
    );
    assert_eq!(graph_slot(ui.registry(), n, 1).unwrap().type_right, 2);

    ui.step();
    let width = ui.size(n)[0];
    let centre = |ui: &UiTestApp, c| {
        let r = ui.get::<UiRect>(c);
        (r.position[1] + r.size[1] * 0.5).trunc()
    };
    let ins = graph_ports(ui.registry(), n, false);
    assert_eq!(ins.len(), 1);
    assert_eq!(ins[0].position, [0.0, centre(&ui, a)]);
    assert_eq!((ins[0].slot, ins[0].kind, ins[0].color), (0, 3, red));
    // Slot 1 is the second visible child: the hidden one does not count.
    let outs = graph_ports(ui.registry(), n, true);
    assert_eq!(outs.len(), 1);
    assert_eq!(outs[0].position, [width.trunc(), centre(&ui, b)]);
    assert_eq!((outs[0].slot, outs[0].kind), (1, 2));

    // A blank slot is erased, silently.
    set_graph_slot(ui.registry(), n, 0, GraphSlot::default()).unwrap();
    assert_eq!(graph_slot(ui.registry(), n, 0), None);
    assert!(seen(&mut ui, &["slot_updated"]).is_empty());
    clear_graph_slots(ui.registry(), n);
    assert_eq!(graph_slot(ui.registry(), n, 1), None);
}

#[test]
fn the_toolbar_zooms_and_toggles_the_grid_and_follows_the_graph_edit() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    ui.step();
    let zoom_in = graph_part(ui.registry(), g, ZOOM_IN_PART).unwrap();
    let grid = graph_part(ui.registry(), g, GRID_TOGGLE_PART).unwrap();
    let label = graph_part(ui.registry(), g, ZOOM_LABEL_PART).unwrap();
    let menu = graph_part(ui.registry(), g, MENU_PART).unwrap();
    let row = graph_toolbar(ui.registry(), g).unwrap();
    assert!(tree::children(ui.registry(), row).contains(&zoom_in));
    assert_eq!(ui.position(menu), [10.0, 10.0]);
    assert!(widgets::button::is_pressed(ui.registry(), grid));
    assert!(!ui.get::<UiCanvas>(label).visible);

    widgets::button::press(ui.registry(), zoom_in).unwrap();
    assert_eq!(ui.get::<UiGraphEdit>(g).zoom, 1.2);
    widgets::button::press(ui.registry(), grid).unwrap();
    assert!(!ui.get::<UiGraphEdit>(g).show_grid);

    ui.get_mut::<UiGraphEdit>(g).show_zoom_label = true;
    ui.get_mut::<UiGraphEdit>(g).show_grid = true;
    ui.get_mut::<UiGraphEdit>(g).zoom = 2.073_600_3;
    ui.step();
    assert_eq!(text::shown(ui.registry(), label), "207%");
    assert!(ui.get::<UiCanvas>(label).visible);
    assert!(widgets::button::is_pressed(ui.registry(), grid));
    assert!(ui.get::<widgets::button::UiPressable>(zoom_in).disabled);

    ui.get_mut::<UiGraphEdit>(g).show_menu = false;
    ui.step();
    assert!(!ui.get::<UiCanvas>(menu).visible);
}

#[test]
fn the_snapping_box_sets_the_grid_spacing_and_the_setter_checks_it() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    ui.step();
    let spin = graph_part(ui.registry(), g, SNAPPING_DISTANCE_PART).unwrap();
    assert_eq!(ui.get::<widgets::range::UiRange>(spin).value, 20.0);
    widgets::range::set_value(ui.registry(), spin, 35.0).unwrap();
    assert_eq!(ui.get::<UiGraphEdit>(g).snapping_distance, 35);
    assert!(set_snapping_distance(ui.registry(), g, 1).is_err());
    set_snapping_distance(ui.registry(), g, 50).unwrap();
    ui.step();
    assert_eq!(ui.get::<widgets::range::UiRange>(spin).value, 50.0);
}

#[test]
fn scroll_bars_show_when_the_range_exceeds_the_view_and_scroll_the_graph() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    ui.step();
    let h = graph_part(ui.registry(), g, H_SCROLL_PART).unwrap();
    let v = graph_part(ui.registry(), g, V_SCROLL_PART).unwrap();
    // The range always spans twice the view, so both bars show.
    assert!(ui.get::<UiCanvas>(h).visible && ui.get::<UiCanvas>(v).visible);
    let r = ui.get::<widgets::range::UiRange>(h);
    assert_eq!((r.min, r.max, r.page), (-800.0, 800.0, 800.0));
    let hr = ui.get::<UiRect>(h);
    let vr = ui.get::<UiRect>(v);
    assert_eq!(hr.position[1] + hr.size[1], 600.0);
    assert_eq!(hr.size[0], 800.0 - vr.size[0], "the bars do not overlap");
    assert_eq!(vr.position[0] + vr.size[0], 800.0);

    ui.events();
    widgets::range::set_value(ui.registry(), h, -100.0).unwrap();
    assert_eq!(ui.get::<UiGraphEdit>(g).scroll_offset, [-100.0, 0.0]);
    let evs = seen(&mut ui, &["scroll_offset_changed"]);
    assert_eq!(names(&evs), vec![("scroll_offset_changed", g)]);
}

#[test]
fn an_unchanged_graph_edit_lays_nothing_out() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (n, _) = node(&mut ui, g, [0.0, 100.0], [100.0, 30.0]);
    text::set_text(ui.registry(), n, "Node");
    set_graph_slot(
        ui.registry(),
        n,
        0,
        GraphSlot {
            enable_left: true,
            ..GraphSlot::default()
        },
    )
    .unwrap();
    ui.get_mut::<UiGraphEdit>(g).show_zoom_label = true;
    ui.step();
    ui.step();
    ui.step();
    let stats = luna_ui::layout_stats(&ui.app.registry).unwrap();
    assert_eq!((stats.measured, stats.arranged), (0, 0));
}

#[test]
fn a_selected_element_that_hides_is_deselected() {
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (n, _) = node(&mut ui, g, [0.0, 0.0], [10.0, 10.0]);
    set_graph_element_selected(ui.registry(), n, true).unwrap();
    ui.get_mut::<UiCanvas>(n).visible = false;
    ui.step();
    assert!(!ui.get::<UiGraphElement>(n).selected);
    ui.get_mut::<UiGraphElement>(n).selectable = false;
    set_graph_element_selected(ui.registry(), n, true).unwrap();
    assert!(!ui.get::<UiGraphElement>(n).selected, "not selectable");
}

/// The renderer on the null backend and the UI module, 200² logical pixels.
fn drawing_app() -> App {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 200,
            height: 200,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [200.0; 2], 1.0);
    app
}

/// The drawn primitives of `kind`, back to front: their rects.
fn prims(app: &mut App, kind: PrimKind) -> Vec<[f32; 4]> {
    let root = screen_root(&mut app.registry).unwrap();
    let ui = UiDrawData::read(&app.registry, root);
    let all = ui.order.iter().map(|&i| ui.prims[i as usize]);
    let of = all.filter(|p| p.kind_flags & 0xff == kind as u32);
    of.map(|p| p.rect).collect()
}

#[test]
fn the_grid_draws_a_line_per_step_across_the_view() {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let g = spawn(&mut app.registry, "graph_edit", Some(root)).unwrap();
    set_size(&mut app.registry, g, [100.0, 60.0], false).unwrap();
    app.registry.get_mut::<UiGraphEdit>(g).unwrap().show_menu = false;
    app.update();
    // Steps of 20 from 0: 6 vertical and 4 horizontal lines; the scroll bars draw none.
    let lines = prims(&mut app, PrimKind::Line);
    let xs: Vec<f32> = lines
        .iter()
        .filter(|r| r[0] == r[2])
        .map(|r| r[0])
        .collect();
    assert_eq!(xs, vec![0.0, 20.0, 40.0, 60.0, 80.0, 100.0]);
    assert_eq!(lines.len(), 10);

    app.registry.get_mut::<UiGraphEdit>(g).unwrap().show_grid = false;
    app.update();
    assert!(prims(&mut app, PrimKind::Line).is_empty());
}

#[test]
fn a_graph_node_draws_its_panel_title_bar_and_ports() {
    let mut app = drawing_app();
    let root = screen_root(&mut app.registry).unwrap();
    let n = spawn(&mut app.registry, "graph_node", Some(root)).unwrap();
    let c = spawn(&mut app.registry, "control", Some(n)).unwrap();
    app.registry.get_mut::<UiPlace>(c).unwrap().min_size = [50.0, 20.0];
    let slot = GraphSlot {
        enable_left: true,
        enable_right: true,
        ..GraphSlot::default()
    };
    set_graph_slot(&mut app.registry, n, 0, slot).unwrap();
    app.update();
    let boxes = prims(&mut app, PrimKind::StyleBox);
    let size = app.registry.get::<UiRect>(n).unwrap().size;
    let row = graph_node_titlebar(&app.registry, n).unwrap();
    let title_h = app.registry.get::<UiRect>(row).unwrap().size[1] + 8.0;
    let body = [0.0, title_h, size[0], size[1] - title_h];
    assert_eq!(boxes[0], body, "the panel below the title");
    assert_eq!(boxes[1], [0.0, 0.0, size[0], title_h], "the title bar");
    assert_eq!(prims(&mut app, PrimKind::Image).len(), 2, "two ports");
}

#[test]
fn the_api_table_zooms_scrolls_selects_and_edits_slots() {
    use luna_abi::status::{INVALID, NOT_FOUND};
    use luna_ui::widgets::graph::*;
    use luna_ui::widgets::graph_node::*;
    let mut ui = UiTestApp::new();
    let g = graph(&mut ui);
    let (n, _) = node(&mut ui, g, [0.0, 0.0], [100.0, 30.0]);
    ui.step();
    let api = ui.app.api(graph_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let zoom = GraphZoom {
        node: Some(g),
        center: [0.0; 2],
        zoom: 2.0,
        custom: 1,
    };
    graph_api::set_zoom(&api, &mut *w, &zoom).unwrap();
    assert_eq!(w.get::<UiGraphEdit>(g).unwrap().zoom, 2.0);
    let at = GraphPoint {
        node: Some(n),
        at: [40.0, 60.0],
    };
    graph_api::set_position_offset(&api, &mut *w, &at).unwrap();
    assert_eq!(
        w.get::<UiGraphElement>(n).unwrap().position_offset,
        [40.0, 60.0]
    );
    let sel = GraphSelect {
        node: Some(n),
        selected: 1,
    };
    graph_api::set_selected(&api, &mut *w, &sel).unwrap();
    assert!(w.get::<UiGraphElement>(n).unwrap().selected);
    let only = GraphSelectOnly {
        node: Some(g),
        element: None,
    };
    graph_api::select_only(&api, &mut *w, &only).unwrap();
    assert!(!w.get::<UiGraphElement>(n).unwrap().selected);
    let slot = GraphSetSlot {
        node: Some(n),
        enable_left: 1,
        type_left: 7,
        color_left: [1.0; 4],
        color_right: [1.0; 4],
        draw_stylebox: 1,
        ..GraphSetSlot::default()
    };
    graph_api::set_slot(&api, &mut *w, &slot).unwrap();
    assert_eq!(graph_slot(w, n, 0).unwrap().type_left, 7);
    ui.step();
    let w = &mut ui.app.registry;
    let port = GraphPortOf {
        node: Some(n),
        index: 0,
        output: 0,
    };
    let p = graph_api::port(&api, &mut *w, &port).unwrap();
    assert_eq!((p.slot, p.kind), (0, 7));
    let none = GraphPortOf { output: 1, ..port };
    assert_eq!(graph_api::port(&api, &mut *w, &none).unwrap_err(), INVALID);
    let clear = GraphClearSlot {
        node: Some(n),
        index: -1,
    };
    graph_api::clear_slot(&api, &mut *w, &clear).unwrap();
    assert_eq!(graph_slot(w, n, 0), None);
    let missing = GraphPoint {
        node: Some(n),
        at: [0.0; 2],
    };
    assert_eq!(
        graph_api::set_scroll_offset(&api, &mut *w, &missing).unwrap_err(),
        NOT_FOUND
    );
}
