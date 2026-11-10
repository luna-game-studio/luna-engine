//! Godot's `test_aspect_ratio_container.cpp`: children keep the container's ratio, by stretch
//! mode, aligned inside the container and then by their own size flags.

use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// An aspect ratio container of `size` with one child.
fn aspect(size: [f32; 2]) -> (UiTestApp, Entity, Entity) {
    let mut ui = UiTestApp::new();
    let a = ui.spawn("aspect", ui.root);
    let child = ui.spawn("control", a);
    set_size(ui.registry(), a, size, false).unwrap();
    ui.step();
    (ui, a, child)
}

#[test]
fn default_properties() {
    let (ui, a, child) = aspect([0.0, 0.0]);
    let k = ui.get::<UiAspect>(a);
    assert_eq!(k.stretch, STRETCH_FIT);
    assert_eq!(k.ratio, 1.0);
    assert_eq!((k.align_h, k.align_v), (ALIGN_CENTER, ALIGN_CENTER));
    assert_eq!(ui.position(child), [0.0, 0.0]);
    assert_eq!(ui.get::<UiPlace>(child).size_flags, [SIZE_FILL, SIZE_FILL]);
}

#[test]
fn aspect_ratio() {
    let (mut ui, a, child) = aspect([200.0, 100.0]);
    assert_eq!(ui.size(child), [100.0, 100.0]);
    set_size(ui.registry(), a, [100.0, 200.0], false).unwrap();
    ui.step();
    assert_eq!(ui.size(child), [100.0, 100.0]);
    ui.get_mut::<UiAspect>(a).ratio = 2.0;
    ui.step();
    assert_eq!(ui.size(child), [100.0, 50.0]);
    ui.get_mut::<UiAspect>(a).ratio = 0.5;
    ui.step();
    assert_eq!(ui.size(child), [100.0, 200.0]);
    set_size(ui.registry(), a, [200.0, 100.0], false).unwrap();
    ui.step();
    assert_eq!(ui.size(child), [50.0, 100.0]);
}

#[test]
fn stretch_modes() {
    let (mut ui, a, child) = aspect([200.0, 100.0]);
    let sizes = |ui: &mut UiTestApp| {
        let mut out = vec![];
        for mode in [
            STRETCH_FIT,
            STRETCH_WIDTH_CONTROLS_HEIGHT,
            STRETCH_HEIGHT_CONTROLS_WIDTH,
            STRETCH_COVER,
        ] {
            ui.get_mut::<UiAspect>(a).stretch = mode;
            ui.step();
            out.push(ui.size(child));
        }
        out
    };
    let wide = sizes(&mut ui);
    assert_eq!(wide, [[100.0; 2], [200.0; 2], [100.0; 2], [200.0; 2]]);
    set_size(ui.registry(), a, [100.0, 200.0], false).unwrap();
    let tall = sizes(&mut ui);
    assert_eq!(tall, [[100.0; 2], [100.0; 2], [200.0; 2], [200.0; 2]]);
}

/// The child's position for each alignment on `axis`: centre (the default), begin, end.
fn alignments(size: [f32; 2], axis: usize) -> Vec<[f32; 2]> {
    let (mut ui, a, child) = aspect(size);
    let mut out = vec![ui.position(child)];
    for align in [ALIGN_BEGIN, ALIGN_END] {
        let k = ui.get_mut::<UiAspect>(a);
        if axis == 0 {
            k.align_h = align;
        } else {
            k.align_v = align;
        }
        ui.step();
        out.push(ui.position(child));
    }
    out
}

#[test]
fn alignment_modes() {
    let h = alignments([200.0, 100.0], 0);
    assert_eq!(h, [[50.0, 0.0], [0.0, 0.0], [100.0, 0.0]]);
    let v = alignments([100.0, 200.0], 1);
    assert_eq!(v, [[0.0, 50.0], [0.0, 0.0], [0.0, 100.0]]);
}

/// The child's position for size flags fill, shrink begin, shrink centre, shrink end on `axis`.
fn flag_positions(size: [f32; 2], axis: usize, rtl: bool) -> Vec<[f32; 2]> {
    let (mut ui, a, child) = aspect(size);
    if rtl {
        ui.place(a).layout_dir = DIR_RTL;
        ui.step();
    }
    let mut out = vec![ui.position(child)];
    for f in [0, SIZE_SHRINK_CENTER, SIZE_SHRINK_END] {
        ui.place(child).size_flags[axis] = f;
        ui.step();
        out.push(ui.position(child));
    }
    out
}

#[test]
fn container_sizing_flags() {
    let x = |v: f32| [v, 0.0];
    let h = flag_positions([200.0, 100.0], 0, false);
    assert_eq!(h, [x(50.0), x(50.0), x(100.0), x(150.0)]);
    let rtl = flag_positions([200.0, 100.0], 0, true);
    assert_eq!(rtl, [x(50.0), x(150.0), x(100.0), x(50.0)]);
    let y = |v: f32| [0.0, v];
    let v = flag_positions([100.0, 200.0], 1, false);
    assert_eq!(v, [y(50.0), y(50.0), y(100.0), y(150.0)]);
}

#[test]
fn the_minimum_is_the_largest_child_minimum_and_bounds_the_child() {
    let (mut ui, a, child) = aspect([200.0, 100.0]);
    ui.place(child).min_size = [150.0, 20.0];
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(a).min, [150.0, 20.0]);
    assert_eq!(ui.size(child), [150.0, 100.0]);
    assert_eq!(ui.position(child), [25.0, 0.0]);
}
