//! Static visuals: Godot's `test_nine_patch_rect.cpp`, `test_reference_rect.cpp` and
//! `test_texture_rect.cpp`, plus what panels, colour rects, separators and texture rects draw
//! (on the null backend).

use luna_ui::style::AXIS_STRETCH;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

#[test]
fn a_nine_patch_rect_starts_empty_stretched_and_ignoring_the_mouse() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let n = ui.spawn("nine_patch_rect", root);
    ui.step();
    let p = ui.get::<UiNinePatch>(n);
    assert_eq!(p.texture, None);
    assert_eq!(p.patch_margins, [0; 4]);
    assert_eq!(p.region, [0.0; 4]);
    assert!(p.draw_center);
    assert_eq!(p.axis_stretch, [AXIS_STRETCH; 2]);
    assert_eq!(ui.get::<UiMouse>(n).filter, MOUSE_IGNORE);
    assert_eq!(ui.get::<UiMeasure>(n).min, [0.0, 0.0]);
}

#[test]
fn patch_margins_drive_the_minimum_size() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let n = ui.spawn("nine_patch_rect", root);
    ui.get_mut::<UiNinePatch>(n).patch_margins = [10, 20, 30, 40];
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(n).min, [40.0, 60.0]);
    ui.get_mut::<UiNinePatch>(n).patch_margins[2] = 0;
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(n).min, [10.0, 60.0]);
}
