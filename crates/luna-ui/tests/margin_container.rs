//! Godot's `test_margin_container.cpp`: the theme's `margin_*` constants inset the children and
//! add to the minimum size.

use luna_ecs::Entity;
use luna_ui::style::*;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

const SIDES: [&str; 4] = ["margin_left", "margin_top", "margin_right", "margin_bottom"];

fn margin_with(ui: &mut UiTestApp, margins: [i32; 4]) -> Entity {
    let root = ui.root;
    let m = ui.spawn("margin", root);
    for (side, v) in SIDES.into_iter().zip(margins) {
        set_override(ui.registry(), m, side, ThemeValue::Constant(v)).unwrap();
    }
    m
}

#[test]
fn default_margins_and_layout() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let m = ui.spawn("margin", root);
    let child = ui.spawn("control", m);
    ui.place(child).min_size = [20.0, 10.0];
    set_size(ui.registry(), m, [100.0, 80.0], false).unwrap();
    ui.step();
    for side in SIDES {
        let v = resolve(ui.registry(), m, DATA_CONSTANT, side, "");
        assert_eq!(v, ThemeValue::Constant(0), "{side}");
    }
    assert_eq!(ui.position(child), [0.0, 0.0]);
    assert_eq!(ui.size(child), [100.0, 80.0]);
    assert_eq!(ui.get::<UiMeasure>(m).min, [20.0, 10.0]);
}

#[test]
fn custom_margins_affect_layout_and_minimum_size() {
    let mut ui = UiTestApp::new();
    let m = margin_with(&mut ui, [10, 20, 30, 40]);
    let child = ui.spawn("control", m);
    ui.place(child).min_size = [20.0, 10.0];
    set_size(ui.registry(), m, [200.0, 150.0], false).unwrap();
    ui.step();
    assert_eq!(ui.position(child), [10.0, 20.0]);
    assert_eq!(ui.size(child), [160.0, 90.0]);
    assert_eq!(ui.get::<UiMeasure>(m).min, [60.0, 70.0]);
}

#[test]
fn multiple_children_use_the_largest_minimum_size() {
    let mut ui = UiTestApp::new();
    let m = margin_with(&mut ui, [1, 2, 3, 4]);
    let a = ui.spawn("control", m);
    let b = ui.spawn("control", m);
    ui.place(a).min_size = [40.0, 10.0];
    ui.place(b).min_size = [20.0, 50.0];
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(m).min, [44.0, 56.0]);
}

#[test]
fn margins_are_not_mirrored_right_to_left() {
    let mut ui = UiTestApp::new();
    let m = margin_with(&mut ui, [10, 0, 30, 0]);
    ui.place(m).layout_dir = DIR_RTL;
    let child = ui.spawn("control", m);
    set_size(ui.registry(), m, [100.0, 50.0], false).unwrap();
    ui.step();
    assert_eq!(ui.position(child), [10.0, 0.0]);
    assert_eq!(ui.size(child), [60.0, 50.0]);
}

#[test]
fn the_slot_size_is_truncated_to_whole_pixels() {
    let mut ui = UiTestApp::new();
    let m = margin_with(&mut ui, [1, 1, 1, 1]);
    let child = ui.spawn("control", m);
    set_size(ui.registry(), m, [10.7, 10.2], false).unwrap();
    ui.step();
    assert_eq!(ui.size(child), [8.0, 8.0]);
}

#[test]
fn the_maximum_passed_to_children_excludes_the_margins() {
    let mut ui = UiTestApp::new();
    let m = margin_with(&mut ui, [10, 20, 30, 40]);
    let child = ui.spawn("control", m);
    ui.place(m).max_size = [100.0, -1.0];
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(child).max, [60.0, -1.0]);
}
