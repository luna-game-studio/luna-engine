//! Box containers lay children out in a row or a column, with Godot's expected rects.

use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A 100 × 100 box of `kind` on the screen.
fn boxed(kind: &str) -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    let b = ui.spawn(kind, ui.root);
    set_size(ui.world(), b, [100.0, 100.0], false).unwrap();
    ui.step();
    (ui, b)
}

#[test]
fn an_hbox_child_takes_its_minimum_width_and_the_full_height() {
    let (mut ui, b) = boxed("hbox");
    let c = ui.spawn("control", b);
    ui.step();
    let k = ui.get::<UiBox>(b);
    assert_eq!((k.alignment, k.vertical), (ALIGN_BEGIN, false));
    assert_eq!(ui.get::<UiPlace>(c).size_flags, [SIZE_FILL, SIZE_FILL]);
    assert_eq!(ui.position(c), [0.0, 0.0]);
    assert_eq!(ui.size(c), [0.0, 100.0]);
}
