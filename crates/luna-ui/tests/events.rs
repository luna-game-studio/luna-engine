//! UI events: tiers, their order in the log, the programmatic-change rule and the routing
//! command buffer.

use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A 100 × 100 vbox with one child, laid out, with the log read.
fn vbox() -> (UiTestApp, Entity, Entity) {
    let mut ui = UiTestApp::new();
    let b = ui.spawn("vbox", ui.root);
    let c = ui.spawn("control", b);
    set_size(ui.world(), b, [100.0, 100.0], false).unwrap();
    ui.step();
    ui.events();
    (ui, b, c)
}

#[test]
fn a_minimum_size_change_is_reported_once_per_node_up_the_tree_parents_first() {
    let (mut ui, b, c) = vbox();
    ui.place(c).min_size = [10.0, 10.0];
    ui.place(c).min_size = [20.0, 20.0];
    ui.step();
    assert_events!(ui, "minimum_size_changed", [b, c]);
    assert_eq!(ui.get::<UiMeasure>(b).min, [20.0, 20.0]);
}

#[test]
fn layout_events_come_in_tree_order_before_coalesced_events() {
    let (mut ui, b, c) = vbox();
    ui.place(c).min_size = [0.0, 30.0];
    set_size(ui.world(), b, [120.0, 100.0], false).unwrap();
    ui.step();
    let evs = ui.events();
    let log: Vec<(String, Entity)> = evs
        .iter()
        .map(|(ev, _)| (ui.kind_name(ev.kind), ev.source.unwrap()))
        .collect();
    let k = |s: &str, e| (s.to_string(), e);
    assert_eq!(
        log,
        [
            k("rect_changed", b),
            k("resized", b),
            k("pre_sort_children", b),
            k("sort_children", b),
            k("rect_changed", c),
            k("resized", c),
            k("minimum_size_changed", b),
            k("minimum_size_changed", c),
        ]
    );
    // The child's resized event carries its new size.
    assert_eq!(evs[5].0.f, [120.0, 30.0, 0.0, 0.0]);
    assert_eq!(evs[5].0.cause, events::CAUSE_API);
    assert!(evs.windows(2).all(|w| w[1].0.seq == w[0].0.seq + 1));
}

#[test]
fn moving_without_resizing_reports_rect_changed_only() {
    let (mut ui, b, _) = vbox();
    set_position(ui.world(), b, [5.0, 0.0], false).unwrap();
    ui.step();
    assert_events!(ui, [("rect_changed", b)]);
    assert_events!(ui, "resized", []);
}

#[test]
fn an_unchanged_frame_emits_nothing() {
    let (mut ui, _, _) = vbox();
    ui.step();
    assert!(ui.events().is_empty());
}

#[test]
fn setters_report_size_flag_changes_and_raw_writes_only_relayout() {
    let (mut ui, b, c) = vbox();
    set_size_flags(ui.world(), c, 1, SIZE_FILL | SIZE_EXPAND).unwrap();
    assert_events!(ui, "size_flags_changed", [c]);
    set_size_flags(ui.world(), c, 1, SIZE_FILL | SIZE_EXPAND).unwrap();
    set_stretch_ratio(ui.world(), c, 1.0).unwrap();
    assert_events!(ui, "size_flags_changed", []);
    set_stretch_ratio(ui.world(), c, 2.0).unwrap();
    assert_events!(ui, "size_flags_changed", [c]);
    ui.step();
    assert_eq!(ui.size(c), [100.0, 100.0]);
    ui.events();

    ui.place(c).size_flags[1] = SIZE_FILL;
    ui.step();
    assert_events!(ui, "size_flags_changed", []);
    assert_eq!(ui.size(c), [100.0, 0.0]);
    assert_events!(ui, [("sort_children", b)]);
}

#[test]
fn structural_changes_made_while_handling_an_input_apply_before_the_next_input() {
    let (mut ui, b, c) = vbox();
    let mut seen = Vec::new();
    events::dispatch(ui.world(), [1, 2], |world, cmds, input| {
        seen.push((input, tree::children(world, b).len()));
        if input == 1 {
            cmds.push(move |w| {
                w.despawn(c);
            });
            seen.push((input, tree::children(world, b).len()));
        }
    });
    assert_eq!(seen, [(1, 1), (1, 1), (2, 0)]);
}
