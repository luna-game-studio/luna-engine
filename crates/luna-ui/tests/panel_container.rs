//! Godot's `test_panel_container.cpp`: the panel style box's margins inset the children and
//! add to the minimum size.

use luna_ecs::Entity;
use luna_ui::style::*;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

fn panel_with_margins(ui: &mut UiTestApp, margins: [f32; 4]) -> Entity {
    let root = ui.root;
    let panel = ui.spawn("panel_container", root);
    let style = ui.registry().spawn((UiStyleBoxEmpty {
        content_margins: margins,
    },));
    set_override(
        ui.registry(),
        panel,
        "panel",
        ThemeValue::StyleBox(Some(style)),
    )
    .unwrap();
    panel
}

#[test]
fn default_properties() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let panel = ui.spawn("panel_container", root);
    ui.step();
    assert_eq!(ui.get::<UiMouse>(panel).filter, MOUSE_STOP);
}

#[test]
fn the_style_box_affects_layout_and_minimum_size() {
    let mut ui = UiTestApp::new();
    let panel = panel_with_margins(&mut ui, [5.0, 6.0, 7.0, 8.0]);
    let child = ui.spawn("control", panel);
    ui.place(child).min_size = [20.0, 10.0];
    set_size(ui.registry(), panel, [100.0, 80.0], false).unwrap();
    ui.step();
    assert_eq!(ui.position(child), [5.0, 6.0]);
    assert_eq!(ui.size(child), [88.0, 66.0]);
    assert_eq!(ui.get::<UiMeasure>(panel).min, [32.0, 24.0]);
}

#[test]
fn multiple_children_use_the_largest_minimum_size() {
    let mut ui = UiTestApp::new();
    let panel = panel_with_margins(&mut ui, [2.0, 3.0, 4.0, 5.0]);
    let a = ui.spawn("control", panel);
    let b = ui.spawn("control", panel);
    ui.place(a).min_size = [40.0, 10.0];
    ui.place(b).min_size = [20.0, 50.0];
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(panel).min, [46.0, 58.0]);
}

#[test]
fn the_maximum_passed_to_children_excludes_the_style_box() {
    let mut ui = UiTestApp::new();
    let panel = panel_with_margins(&mut ui, [5.0, 6.0, 7.0, 8.0]);
    let child = ui.spawn("control", panel);
    ui.place(panel).max_size = [100.0, -1.0];
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(child).max, [88.0, -1.0]);
}

#[test]
fn without_an_override_the_default_theme_s_panel_has_no_margins() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let panel = ui.spawn("panel_container", root);
    let child = ui.spawn("control", panel);
    ui.place(child).min_size = [20.0, 10.0];
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(panel).min, [20.0, 10.0]);
    let style = resolve(ui.registry(), panel, DATA_STYLEBOX, "panel", "").entity();
    let b = *ui.registry().get::<UiStyleBoxFlat>(style.unwrap()).unwrap();
    assert_eq!(b.bg_color, [0.1, 0.1, 0.1, 0.6]);
}
