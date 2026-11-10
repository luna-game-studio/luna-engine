//! Center containers centre each child at its minimum size, with Godot's expected rects.

use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

fn center() -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    let c = ui.spawn("center", ui.root);
    (ui, c)
}

fn min(ui: &mut UiTestApp, e: Entity, size: [f32; 2]) {
    ui.place(e).min_size = size;
    ui.step();
}

#[test]
fn a_child_stays_centred_and_a_larger_child_grows_the_container() {
    let (mut ui, cc) = center();
    let child = ui.spawn("control", cc);
    set_size(ui.registry(), cc, [100.0, 100.0], false).unwrap();
    ui.step();
    assert_eq!(ui.position(child), [50.0, 50.0]);

    min(&mut ui, child, [20.0, 20.0]);
    assert_eq!(ui.position(child), [40.0, 40.0]);

    min(&mut ui, child, [200.0, 200.0]);
    assert_eq!(ui.size(cc), [200.0, 200.0]);
    assert_eq!(ui.position(child), [0.0, 0.0]);

    min(&mut ui, child, [0.0, 0.0]);
    assert_eq!(ui.position(child), [50.0, 50.0]);
    assert_eq!(ui.size(cc), [100.0, 100.0]);

    ui.get_mut::<UiCenter>(cc).use_top_left = true;
    ui.step();
    assert_eq!(ui.position(child), [0.0, 0.0]);

    ui.place(cc).layout_dir = DIR_RTL;
    ui.step();
    assert_eq!(ui.position(child), [100.0, 0.0]);
}

#[test]
fn children_are_centred_independently_and_overlap() {
    let (mut ui, cc) = center();
    set_size(ui.registry(), cc, [100.0, 100.0], false).unwrap();
    let c1 = ui.spawn("control", cc);
    let c2 = ui.spawn("control", cc);
    ui.step();
    assert_eq!(ui.position(c1), [50.0, 50.0]);
    assert_eq!(ui.position(c2), [50.0, 50.0]);

    min(&mut ui, c1, [20.0, 20.0]);
    assert_eq!(ui.position(c1), [40.0, 40.0]);
    assert_eq!(ui.position(c2), [50.0, 50.0]);

    min(&mut ui, c1, [200.0, 0.0]);
    assert_eq!(ui.size(cc), [200.0, 100.0]);
    assert_eq!(ui.position(c1), [0.0, 50.0]);
    assert_eq!(ui.position(c2), [100.0, 50.0]);

    min(&mut ui, c2, [0.0, 200.0]);
    assert_eq!(ui.size(cc), [200.0, 200.0]);
    assert_eq!(ui.position(c1), [0.0, 100.0]);
    assert_eq!(ui.position(c2), [100.0, 0.0]);
}
