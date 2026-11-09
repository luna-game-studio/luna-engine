//! Overlays: window roots, the overlay manager (stacking, window focus, move / resize / close),
//! modality, popups and their close rules, popup placement, content scale and tooltips, with
//! Godot's expected results.

use luna_ecs::Entity;
use luna_platform::MouseButton::Left;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

fn add(ui: &mut UiTestApp, parent: Entity, at: [f32; 2], size: [f32; 2]) -> Entity {
    let e = ui.spawn("control", parent);
    set_position(ui.world(), e, at, false).unwrap();
    set_size(ui.world(), e, size, false).unwrap();
    e
}

/// A window root of `kind` at `at`, `size` big.
fn window(ui: &mut UiTestApp, kind: &str, at: [f32; 2], size: [f32; 2]) -> Entity {
    let w = spawn(ui.world(), kind, None).unwrap();
    let win = ui.get_mut::<UiWindow>(w);
    win.position = at;
    win.size = size;
    w
}

#[test]
fn the_black_bars_of_a_letterboxed_window_hide_its_controls() {
    let mut ui = UiTestApp::new();
    ui.step();
    let w = window(&mut ui, "window", [0.0, 0.0], [400.0, 200.0]);
    ui.world().insert(
        w,
        (UiContentScale {
            size: [200.0, 200.0],
            mode: CONTENT_SCALE_CANVAS_ITEMS,
            aspect: CONTENT_SCALE_ASPECT_KEEP,
            ..UiContentScale::default()
        },),
    );
    let c = add(&mut ui, w, [-50.0, -50.0], [100.0, 100.0]);
    ui.step();
    assert!(!ui.hovered(c).0);
    ui.mouse_motion([110.0, 10.0]);
    assert!(ui.hovered(c).0, "the content starts after the 100 px bar");
    ui.mouse_motion([90.0, 10.0]);
    assert!(!ui.hovered(c).0, "inside the control, but in the bar");
}
