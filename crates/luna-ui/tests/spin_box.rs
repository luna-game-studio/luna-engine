//! Spin boxes: the text shown for the value, commits of typed expressions, the arrow buttons,
//! the wheel and dragging (Godot's `test_spin_box.cpp` and SpinBox behaviour).

use std::time::Duration;

use luna_app::App;
use luna_ecs::Entity;
use luna_platform::MouseButton;
use luna_renderer::{Backend, PrimKind, RendererConfig, RendererModule, Target, UiDrawData};
use luna_ui::testing::UiTestApp;
use luna_ui::widgets::line_edit::{self, UiTextEdit};
use luna_ui::widgets::range::{UiRange, set_value};
use luna_ui::widgets::spin_box::*;
use luna_ui::*;

/// A 120 × 30 spin box at (10, 10) on a stepped harness with no unread events, and its line
/// edit.
fn spin() -> (UiTestApp, Entity, Entity) {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let e = ui.spawn("spin_box", root);
    set_position(ui.registry(), e, [10.0, 10.0], false).unwrap();
    set_size(ui.registry(), e, [120.0, 30.0], false).unwrap();
    ui.step();
    ui.events();
    let field = spin_box_line_edit(ui.registry(), e).unwrap();
    (ui, e, field)
}

/// Points over the up and down buttons (16 wide at the right end, halves of the height).
const UP: [f32; 2] = [122.0, 14.0];
const DOWN: [f32; 2] = [122.0, 36.0];
/// A point over the line edit.
const FIELD: [f32; 2] = [40.0, 25.0];

fn shown(ui: &mut UiTestApp, field: Entity) -> String {
    text::text(ui.registry(), field)
}

fn value(ui: &UiTestApp, e: Entity) -> f64 {
    ui.get::<UiRange>(e).value
}

fn set_blob(ui: &mut UiTestApp, e: Entity, name: &str, text: &str) {
    let id = ui.registry().register_blob(name);
    ui.registry().set_blob(e, id, text.as_bytes().to_vec());
}

#[test]
fn a_spin_box_starts_as_godots_with_its_value_in_a_line_edit() {
    let (mut ui, e, field) = spin();
    let r = ui.get::<UiRange>(e);
    assert_eq!((r.value, r.min, r.max, r.step), (0.0, 0.0, 100.0, 1.0));
    let s = ui.get::<UiSpinBox>(e);
    assert!(s.editable && !s.update_on_text_changed && !s.select_all_on_focus);
    assert_eq!(s.custom_arrow_step, 0.0);
    assert_eq!(shown(&mut ui, field), "0");
    assert_eq!(ui.get::<UiPart>(field).owner, Some(e));
    assert_eq!(ui.get::<UiMouse>(field).filter, MOUSE_PASS);
}

#[test]
fn the_text_follows_the_value_with_the_steps_decimals() {
    let (mut ui, e, field) = spin();
    set_value(ui.registry(), e, 42.0).unwrap();
    ui.step();
    assert_eq!(shown(&mut ui, field), "42");
    ui.get_mut::<UiRange>(e).step = 0.25;
    set_value(ui.registry(), e, 2.5).unwrap();
    ui.step();
    assert_eq!(shown(&mut ui, field), "2.5");
    set_value(ui.registry(), e, 2.0).unwrap();
    ui.step();
    assert_eq!(shown(&mut ui, field), "2.0");
}

#[test]
fn prefix_and_suffix_surround_the_value_while_not_editing() {
    let (mut ui, e, field) = spin();
    set_value(ui.registry(), e, 42.0).unwrap();
    set_blob(&mut ui, e, PREFIX_BLOB, "px");
    set_blob(&mut ui, e, SUFFIX_BLOB, "deg");
    ui.step();
    assert_eq!(shown(&mut ui, field), "px 42 deg");
    ui.click(FIELD);
    assert!(ui.get::<UiTextEdit>(field).editing);
    assert_eq!(shown(&mut ui, field), "42", "editing shows the bare number");
    ui.action("ui_cancel");
    assert_eq!(shown(&mut ui, field), "px 42 deg");
}

#[test]
fn values_clamp_unless_greater_or_lesser_values_are_allowed() {
    let (mut ui, e, field) = spin();
    set_value(ui.registry(), e, 150.0).unwrap();
    ui.step();
    assert_eq!(shown(&mut ui, field), "100");
    ui.get_mut::<UiRange>(e).allow_greater = true;
    set_value(ui.registry(), e, 150.0).unwrap();
    ui.step();
    assert_eq!(shown(&mut ui, field), "150");
}

#[test]
fn the_spin_box_hands_its_settings_to_the_line_edit() {
    let (mut ui, e, field) = spin();
    {
        let s = ui.get_mut::<UiSpinBox>(e);
        s.editable = false;
        s.select_all_on_focus = true;
        s.alignment = text::ALIGN_RIGHT;
    }
    ui.step();
    let t = ui.get::<UiTextEdit>(field);
    assert!(!t.editable && t.select_all_on_focus);
    assert_eq!(
        ui.get::<line_edit::UiLineEdit>(field).alignment,
        text::ALIGN_RIGHT
    );
}

#[test]
fn constant_expressions_evaluate_as_godots_expression() {
    assert_eq!(evaluate("10+5"), Some(15.0));
    assert_eq!(evaluate(" 2 * (3 - 1) "), Some(4.0));
    assert_eq!(evaluate("7/2"), Some(3.0), "integers divide as integers");
    assert_eq!(evaluate("7.0/2"), Some(3.5));
    assert_eq!(evaluate("-3+1"), Some(-2.0));
    assert_eq!(evaluate("2**10"), Some(1024.0));
    assert_eq!(evaluate("7%4"), Some(3.0));
    assert_eq!(evaluate("1e3"), Some(1000.0));
    assert_eq!(evaluate("2.5e-1"), Some(0.25));
    assert_eq!(evaluate("PI"), Some(std::f64::consts::PI));
    assert_eq!(evaluate("1/0"), None);
    assert_eq!(evaluate("1.5%1"), None);
    assert_eq!(evaluate("abc"), None);
    assert_eq!(evaluate("2+"), None);
    assert_eq!(evaluate("(1"), None);
}

#[test]
fn apply_sets_the_value_from_the_text_and_puts_back_text_that_does_not_parse() {
    let (mut ui, e, field) = spin();
    text::set_text(ui.registry(), field, "10+5");
    apply(ui.registry(), e).unwrap();
    assert_eq!(value(&ui, e), 15.0);
    assert_eq!(shown(&mut ui, field), "15");
    text::set_text(ui.registry(), field, "garbage");
    apply(ui.registry(), e).unwrap();
    assert_eq!(value(&ui, e), 15.0);
    assert_eq!(shown(&mut ui, field), "15");
}

#[test]
fn apply_leaves_out_the_prefix_and_suffix() {
    let (mut ui, e, field) = spin();
    set_blob(&mut ui, e, PREFIX_BLOB, "px");
    set_blob(&mut ui, e, SUFFIX_BLOB, "deg");
    text::set_text(ui.registry(), field, "px 7 deg");
    apply(ui.registry(), e).unwrap();
    assert_eq!(value(&ui, e), 7.0);
}

#[test]
fn typing_an_expression_and_submitting_commits_it() {
    let (mut ui, e, field) = spin();
    ui.click(FIELD);
    line_edit::select_all(ui.registry(), field);
    ui.text("3*7");
    assert_eq!(value(&ui, e), 0.0, "nothing commits before submit");
    ui.action("ui_text_submit");
    assert_eq!(value(&ui, e), 21.0);
    assert_eq!(shown(&mut ui, field), "21");
}

#[test]
fn leaving_edit_mode_commits_and_cancel_puts_the_value_back() {
    let (mut ui, e, field) = spin();
    ui.click(FIELD);
    line_edit::select_all(ui.registry(), field);
    ui.text("9");
    ui.action("ui_cancel");
    assert_eq!(value(&ui, e), 0.0);
    assert_eq!(shown(&mut ui, field), "0");
    ui.action("ui_text_submit");
    line_edit::select_all(ui.registry(), field);
    ui.text("12");
    let root = ui.root;
    let other = ui.spawn("button", root);
    grab_focus(ui.registry(), other).unwrap();
    ui.step();
    assert_eq!(value(&ui, e), 12.0, "focus loss commits");
}

#[test]
fn update_on_text_changed_commits_every_edit() {
    let (mut ui, e, field) = spin();
    ui.get_mut::<UiSpinBox>(e).update_on_text_changed = true;
    ui.step();
    ui.click(FIELD);
    line_edit::select_all(ui.registry(), field);
    ui.text("12");
    assert_eq!(value(&ui, e), 12.0);
}

#[test]
fn the_arrows_step_the_value_and_a_right_press_jumps_to_the_end() {
    let (mut ui, e, field) = spin();
    ui.click(UP);
    assert_eq!(value(&ui, e), 1.0);
    assert_eq!(shown(&mut ui, field), "1");
    ui.click(UP);
    ui.click(DOWN);
    assert_eq!(value(&ui, e), 1.0);
    ui.get_mut::<UiSpinBox>(e).custom_arrow_step = 5.0;
    ui.click(UP);
    assert_eq!(value(&ui, e), 6.0);
    ui.mouse_button(UP, MouseButton::Right, true);
    ui.mouse_button(UP, MouseButton::Right, false);
    assert_eq!(value(&ui, e), 100.0);
    ui.mouse_button(DOWN, MouseButton::Right, true);
    ui.mouse_button(DOWN, MouseButton::Right, false);
    assert_eq!(value(&ui, e), 0.0);
}

#[test]
fn custom_arrow_round_snaps_onto_the_arrow_step() {
    let (mut ui, e, _) = spin();
    set_value(ui.registry(), e, 3.0).unwrap();
    {
        let s = ui.get_mut::<UiSpinBox>(e);
        s.custom_arrow_step = 5.0;
        s.custom_arrow_round = true;
    }
    ui.click(UP);
    assert_eq!(value(&ui, e), 5.0);
    ui.click(UP);
    assert_eq!(value(&ui, e), 10.0);
    ui.click(DOWN);
    assert_eq!(value(&ui, e), 5.0);
}

#[test]
fn a_held_arrow_repeats_after_a_delay() {
    let (mut ui, e, _) = spin();
    ui.mouse_button(UP, MouseButton::Left, true);
    assert_eq!(value(&ui, e), 1.0);
    ui.input(vec![]);
    assert_eq!(value(&ui, e), 1.0, "no repeat before the delay");
    std::thread::sleep(Duration::from_millis(650));
    ui.input(vec![]);
    assert_eq!(value(&ui, e), 2.0);
    std::thread::sleep(Duration::from_millis(100));
    ui.input(vec![]);
    assert_eq!(value(&ui, e), 3.0);
    ui.mouse_button(UP, MouseButton::Left, false);
    std::thread::sleep(Duration::from_millis(100));
    ui.input(vec![]);
    assert_eq!(value(&ui, e), 3.0, "releasing stops the repeat");
}

#[test]
fn the_wheel_steps_the_value_only_while_editing() {
    let (mut ui, e, _) = spin();
    set_value(ui.registry(), e, 50.0).unwrap();
    ui.wheel(FIELD, [0.0, 1.0]);
    assert_eq!(value(&ui, e), 50.0);
    ui.click(FIELD);
    ui.wheel(FIELD, [0.0, 1.0]);
    assert_eq!(value(&ui, e), 51.0);
    ui.wheel(FIELD, [0.0, -2.0]);
    assert_eq!(value(&ui, e), 49.0);
}

#[test]
fn a_vertical_drag_from_a_press_adjusts_the_value() {
    let (mut ui, e, _) = spin();
    set_value(ui.registry(), e, 50.0).unwrap();
    ui.mouse_button(UP, MouseButton::Left, true);
    assert_eq!(value(&ui, e), 51.0);
    // Past 2 units the drag starts from the value then.
    ui.mouse_motion([UP[0], UP[1] + 4.0]);
    assert!(ui.get::<UiSpinBox>(e).drag_enabled);
    // 30 units down: -0.01 * 30^1.8 = -4.57 steps.
    ui.mouse_motion([UP[0], UP[1] + 34.0]);
    assert_eq!(value(&ui, e), 46.0);
    ui.mouse_motion([UP[0], UP[1] + 4.0]);
    assert_eq!(value(&ui, e), 51.0);
    ui.mouse_button([UP[0], UP[1] + 4.0], MouseButton::Left, false);
    assert!(!ui.get::<UiSpinBox>(e).drag_enabled);
}

#[test]
fn the_minimum_is_the_line_edits_with_the_buttons_beside_it() {
    let (ui, e, field) = spin();
    let field_min = ui.get::<UiMeasure>(field).min;
    let min = ui.get::<UiMeasure>(e).min;
    assert!(min[0] >= field_min[0] + 18.0, "{min:?} {field_min:?}");
    assert_eq!(min[1], field_min[1]);
    // The line edit leaves the buttons clear.
    let size = ui.size(field);
    assert!(size[0] <= 120.0 - 18.0);
}

#[test]
fn the_api_table_applies_a_spin_box() {
    use luna_abi::status::NOT_FOUND;
    let (mut ui, e, field) = spin();
    let api = ui.app.api(line_edit::line_edit_api::NAME).unwrap();
    text::set_text(ui.registry(), field, "2*4");
    let w = &mut ui.app.registry;
    let call = SpinBoxApply { node: Some(e) };
    line_edit::line_edit_api::spin_box_apply(&api, &mut *w, &call).unwrap();
    assert_eq!(w.get::<UiRange>(e).unwrap().value, 8.0);
    let wrong = SpinBoxApply { node: Some(field) };
    let missing = line_edit::line_edit_api::spin_box_apply(&api, &mut *w, &wrong);
    assert_eq!(missing.err(), Some(NOT_FOUND));
}

#[test]
fn the_arrows_are_drawn_beside_the_line_edit() {
    let mut app = App::new();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 200,
            height: 100,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(UiModule::default()).unwrap();
    set_screen_size(&mut app.registry, [200.0, 100.0], 1.0);
    let root = screen_root(&mut app.registry).unwrap();
    let e = spawn(&mut app.registry, "spin_box", Some(root)).unwrap();
    set_size(&mut app.registry, e, [120.0, 40.0], false).unwrap();
    app.update();
    let ui = UiDrawData::read(&app.registry, root);
    let images: Vec<[f32; 4]> = ui
        .order
        .iter()
        .map(|&i| ui.prims[i as usize])
        .filter(|p| p.kind_flags & 0xff == PrimKind::Image as u32)
        .map(|p| p.rect)
        .collect();
    let arrows: Vec<_> = images.iter().filter(|r| r[0] >= 100.0).collect();
    assert_eq!(arrows.len(), 2, "{images:?}");
    assert!(arrows[0][1] < arrows[1][1], "up above down");
}
