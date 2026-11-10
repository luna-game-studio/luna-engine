//! Godot's `test_flow_container.cpp`: children in lines that wrap at the container's edge,
//! aligned, expanded and filled in reverse.

use luna_ecs::Entity;
use luna_ui::style::*;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A flow container of `kind` (`hflow` or `vflow`) with separations 0, sized `size`, and
/// children of minimum `min`.
fn flow(kind: &str, size: [f32; 2], min: [f32; 2], n: usize) -> (UiTestApp, Entity, Vec<Entity>) {
    let mut ui = UiTestApp::new();
    let f = ui.spawn(kind, ui.root);
    for sep in ["h_separation", "v_separation"] {
        set_override(ui.registry(), f, sep, ThemeValue::Constant(0)).unwrap();
    }
    set_size(ui.registry(), f, [100.0, 100.0], false).unwrap();
    ui.step();
    set_size(ui.registry(), f, size, false).unwrap();
    let kids = (0..n)
        .map(|_| {
            let c = ui.spawn("control", f);
            ui.place(c).min_size = min;
            c
        })
        .collect();
    ui.step();
    (ui, f, kids)
}

fn at(ui: &UiTestApp, kids: &[Entity]) -> Vec<[f32; 2]> {
    kids.iter().map(|&c| ui.position(c)).collect()
}

fn lines(ui: &mut UiTestApp, f: Entity) -> (usize, usize) {
    flow_lines(ui.registry(), f).unwrap()
}

#[test]
fn hflow_default_behavior() {
    let (mut ui, f, kids) = flow("hflow", [100.0, 100.0], [20.0, 10.0], 3);
    let k = ui.get::<UiFlow>(f);
    assert_eq!(
        (k.alignment, k.last_wrap_alignment),
        (ALIGN_BEGIN, LAST_WRAP_INHERIT)
    );
    assert!(!k.vertical && !k.reverse_fill);
    assert_eq!(lines(&mut ui, f), (1, 3));
    assert_eq!(at(&ui, &kids), [[0.0, 0.0], [20.0, 0.0], [40.0, 0.0]]);
}

#[test]
fn hflow_wrapping_and_last_wrap_alignment() {
    let (mut ui, f, kids) = flow("hflow", [50.0, 100.0], [20.0, 10.0], 3);
    assert_eq!(lines(&mut ui, f), (2, 2));
    assert_eq!(at(&ui, &kids), [[0.0, 0.0], [20.0, 0.0], [0.0, 10.0]]);
    ui.get_mut::<UiFlow>(f).last_wrap_alignment = LAST_WRAP_CENTER;
    ui.step();
    assert_eq!(ui.position(kids[2]), [10.0, 10.0]);
    ui.get_mut::<UiFlow>(f).last_wrap_alignment = LAST_WRAP_END;
    ui.step();
    assert_eq!(ui.position(kids[2]), [20.0, 10.0]);
}

/// Positions of two children for alignment centre, end, then begin right to left.
fn alignments(kind: &str, min: [f32; 2]) -> Vec<Vec<[f32; 2]>> {
    let (mut ui, f, kids) = flow(kind, [100.0, 100.0], min, 2);
    let mut out = vec![];
    for align in [ALIGN_CENTER, ALIGN_END] {
        ui.get_mut::<UiFlow>(f).alignment = align;
        ui.step();
        out.push(at(&ui, &kids));
    }
    ui.get_mut::<UiFlow>(f).alignment = ALIGN_BEGIN;
    ui.place(f).layout_dir = DIR_RTL;
    ui.step();
    out.push(at(&ui, &kids));
    out
}

#[test]
fn hflow_alignment_and_right_to_left() {
    let x = |a: f32, b: f32| vec![[a, 0.0], [b, 0.0]];
    let want = [x(30.0, 50.0), x(60.0, 80.0), x(80.0, 60.0)];
    assert_eq!(alignments("hflow", [20.0, 10.0]), want);
}

/// Main-axis (position, size) of two expanding children, at ratios 1:1 and 1:3.
fn expanding(kind: &str, min: [f32; 2], axis: usize) -> Vec<Vec<(f32, f32)>> {
    let (mut ui, _, kids) = flow(kind, [100.0, 100.0], min, 2);
    let main = |ui: &mut UiTestApp| -> Vec<(f32, f32)> {
        let r = kids
            .iter()
            .map(|&c| (ui.position(c)[axis], ui.size(c)[axis]));
        r.collect()
    };
    for &c in &kids {
        ui.place(c).size_flags[axis] = SIZE_FILL | SIZE_EXPAND;
    }
    ui.step();
    let even = main(&mut ui);
    ui.place(kids[1]).stretch_ratio = 3.0;
    ui.step();
    vec![even, main(&mut ui)]
}

#[test]
fn hflow_expanding_children_and_stretch_ratio() {
    let want = [
        vec![(0.0, 50.0), (50.0, 50.0)],
        vec![(0.0, 35.0), (35.0, 65.0)],
    ];
    assert_eq!(expanding("hflow", [20.0, 10.0], 0), want);
}

#[test]
fn hflow_expanding_children_keep_the_line_height() {
    let (mut ui, _, kids) = flow("hflow", [100.0, 100.0], [20.0, 10.0], 2);
    ui.place(kids[0]).size_flags[0] = SIZE_FILL | SIZE_EXPAND;
    ui.step();
    assert_eq!(ui.size(kids[0]), [80.0, 10.0]);
}

#[test]
fn hflow_reverse_fill() {
    let (mut ui, f, kids) = flow("hflow", [50.0, 100.0], [20.0, 10.0], 3);
    assert_eq!(at(&ui, &kids), [[0.0, 0.0], [20.0, 0.0], [0.0, 10.0]]);
    ui.get_mut::<UiFlow>(f).reverse_fill = true;
    ui.step();
    assert_eq!(at(&ui, &kids), [[0.0, 90.0], [20.0, 90.0], [0.0, 80.0]]);
    ui.place(f).layout_dir = DIR_RTL;
    ui.step();
    assert_eq!(at(&ui, &kids), [[30.0, 90.0], [10.0, 90.0], [30.0, 80.0]]);
}

#[test]
fn vflow_default_behavior() {
    let (mut ui, f, kids) = flow("vflow", [100.0, 100.0], [20.0, 10.0], 3);
    let k = ui.get::<UiFlow>(f);
    assert_eq!(
        (k.alignment, k.last_wrap_alignment),
        (ALIGN_BEGIN, LAST_WRAP_INHERIT)
    );
    assert!(k.vertical && !k.reverse_fill);
    assert_eq!(lines(&mut ui, f), (1, 3));
    assert_eq!(at(&ui, &kids), [[0.0, 0.0], [0.0, 10.0], [0.0, 20.0]]);
}

#[test]
fn vflow_wrapping_and_last_wrap_alignment() {
    let (mut ui, f, kids) = flow("vflow", [100.0, 50.0], [20.0, 20.0], 3);
    assert_eq!(lines(&mut ui, f), (2, 2));
    assert_eq!(at(&ui, &kids), [[0.0, 0.0], [0.0, 20.0], [20.0, 0.0]]);
    ui.get_mut::<UiFlow>(f).last_wrap_alignment = LAST_WRAP_CENTER;
    ui.step();
    assert_eq!(ui.position(kids[2]), [20.0, 10.0]);
    ui.get_mut::<UiFlow>(f).last_wrap_alignment = LAST_WRAP_END;
    ui.step();
    assert_eq!(ui.position(kids[2]), [20.0, 20.0]);
}

#[test]
fn vflow_alignment_and_right_to_left() {
    let y = |a: f32, b: f32| vec![[0.0, a], [0.0, b]];
    let want = [
        y(30.0, 50.0),
        y(60.0, 80.0),
        vec![[80.0, 0.0], [80.0, 20.0]],
    ];
    assert_eq!(alignments("vflow", [20.0, 20.0]), want);
}

#[test]
fn vflow_expanding_children_and_stretch_ratio() {
    let want = [
        vec![(0.0, 50.0), (50.0, 50.0)],
        vec![(0.0, 35.0), (35.0, 65.0)],
    ];
    assert_eq!(expanding("vflow", [20.0, 20.0], 1), want);
}

#[test]
fn vflow_reverse_fill() {
    let (mut ui, f, kids) = flow("vflow", [100.0, 30.0], [20.0, 20.0], 3);
    assert_eq!(at(&ui, &kids), [[0.0, 0.0], [20.0, 0.0], [40.0, 0.0]]);
    ui.get_mut::<UiFlow>(f).reverse_fill = true;
    ui.step();
    assert_eq!(at(&ui, &kids), [[80.0, 0.0], [60.0, 0.0], [40.0, 0.0]]);
    ui.place(f).layout_dir = DIR_RTL;
    ui.step();
    assert_eq!(at(&ui, &kids), [[0.0, 0.0], [20.0, 0.0], [40.0, 0.0]]);
}

#[test]
fn the_minimum_height_is_the_wrapped_lines_at_the_given_width() {
    let mut ui = UiTestApp::new();
    let v = ui.spawn("vbox", ui.root);
    set_size(ui.registry(), v, [50.0, 0.0], false).unwrap();
    let f = ui.spawn("hflow", v);
    let kids: Vec<_> = (0..3).map(|_| ui.spawn("control", f)).collect();
    for &c in &kids {
        ui.place(c).min_size = [20.0, 10.0];
    }
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(f).min, [20.0, 24.0]);
    assert_eq!(ui.size(f), [50.0, 24.0]);
    assert_eq!(ui.position(kids[2]), [0.0, 14.0]);
    let stats = |ui: &UiTestApp| luna_ui::layout_stats(&ui.app.registry).unwrap();
    assert_eq!(stats(&ui).rounds_overflow, 0);
    ui.step();
    assert_eq!((stats(&ui).measured, stats(&ui).arranged), (0, 0));
    set_size(ui.registry(), v, [100.0, 0.0], false).unwrap();
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(f).min, [20.0, 10.0]);
    assert_eq!(ui.size(f), [100.0, 10.0]);
}

#[test]
fn a_first_child_wider_than_the_container_starts_a_line_down() {
    let mut ui = UiTestApp::new();
    let f = ui.spawn("hflow", ui.root);
    set_size(ui.registry(), f, [10.0, 100.0], false).unwrap();
    // Only a maximum the child does not inherit keeps the container narrower than the child.
    ui.place(f).max_size = [10.0, -1.0];
    ui.place(f).propagate_max = false;
    let c = ui.spawn("control", f);
    ui.place(c).min_size = [20.0, 10.0];
    ui.step();
    assert_eq!(ui.position(c), [0.0, 4.0]);
    assert_eq!(flow_lines(ui.registry(), f), Some((2, 0)));
}
