//! Box containers lay children out in a row or a column, with Godot's expected rects.

use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A 100 × 100 box of `kind` on the screen.
fn boxed(kind: &str) -> (UiTestApp, Entity) {
    let mut ui = UiTestApp::new();
    let b = ui.spawn(kind, ui.root);
    set_size(ui.registry(), b, [100.0, 100.0], false).unwrap();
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

fn flags(ui: &mut UiTestApp, e: Entity, axis: usize, f: u8) {
    ui.place(e).size_flags[axis] = f;
    ui.step();
}

/// Positions of a 20 × 20 child as its main-axis size flags change; `axis` 0 is an hbox.
fn main_axis_flags(kind: &str, axis: usize) -> Vec<[f32; 2]> {
    let (mut ui, b) = boxed(kind);
    let c = ui.spawn("control", b);
    ui.place(c).min_size = [20.0, 20.0];
    ui.step();
    let mut out = vec![ui.position(c)];
    for f in [
        0,
        SIZE_SHRINK_CENTER,
        SIZE_SHRINK_END,
        SIZE_EXPAND,
        SIZE_EXPAND | SIZE_SHRINK_CENTER,
        SIZE_EXPAND | SIZE_SHRINK_END,
    ] {
        flags(&mut ui, c, axis, f);
        out.push(ui.position(c));
    }
    out
}

#[test]
fn a_child_moves_along_the_box_only_when_it_expands() {
    let at = |v: f32| [v, 0.0];
    let want = [
        at(0.0),
        at(0.0),
        at(0.0),
        at(0.0),
        at(0.0),
        at(40.0),
        at(80.0),
    ];
    assert_eq!(main_axis_flags("hbox", 0), want);
    let want = want.map(|[x, y]| [y, x]);
    assert_eq!(main_axis_flags("vbox", 1), want);
}

/// Positions of an unsized child as its cross-axis size flags change.
fn cross_axis_flags(kind: &str, axis: usize) -> Vec<[f32; 2]> {
    let (mut ui, b) = boxed(kind);
    let c = ui.spawn("control", b);
    ui.step();
    let mut out = vec![ui.position(c)];
    for f in [0, SIZE_SHRINK_CENTER, SIZE_SHRINK_END] {
        flags(&mut ui, c, axis, f);
        out.push(ui.position(c));
    }
    out
}

#[test]
fn a_child_shrunk_across_the_box_sits_at_the_begin_center_or_end() {
    let at = |v: f32| [0.0, v];
    let want = [at(0.0), at(0.0), at(50.0), at(100.0)];
    assert_eq!(cross_axis_flags("hbox", 1), want);
    assert_eq!(cross_axis_flags("vbox", 0), want.map(|[x, y]| [y, x]));
}

fn alignments(kind: &str, rtl: bool) -> Vec<[f32; 2]> {
    let (mut ui, b) = boxed(kind);
    let c = ui.spawn("control", b);
    if rtl {
        ui.place(b).layout_dir = DIR_RTL;
    }
    ui.step();
    let mut out = vec![ui.position(c)];
    for a in [ALIGN_CENTER, ALIGN_END] {
        ui.get_mut::<UiBox>(b).alignment = a;
        ui.step();
        out.push(ui.position(c));
    }
    out
}

#[test]
fn alignment_places_children_that_do_not_expand_and_mirrors_under_rtl() {
    assert_eq!(
        alignments("hbox", false),
        [[0.0, 0.0], [50.0, 0.0], [100.0, 0.0]]
    );
    assert_eq!(
        alignments("hbox", true),
        [[100.0, 0.0], [50.0, 0.0], [0.0, 0.0]]
    );
    assert_eq!(
        alignments("vbox", false),
        [[0.0, 0.0], [0.0, 50.0], [0.0, 100.0]]
    );
}

#[test]
fn separation_spaces_the_children() {
    for (kind, want) in [("hbox", [10.0, 0.0]), ("vbox", [0.0, 10.0])] {
        let (mut ui, b) = boxed(kind);
        let _ = ui.spawn("control", b);
        let c2 = ui.spawn("control", b);
        ui.get_mut::<UiBox>(b).separation = 10;
        ui.step();
        assert_eq!(ui.position(c2), want);
    }
}

#[test]
fn a_spacer_pushes_the_children_apart() {
    for (kind, want) in [("hbox", [100.0, 0.0]), ("vbox", [0.0, 100.0])] {
        let (mut ui, b) = boxed(kind);
        let _ = ui.spawn("control", b);
        add_spacer(ui.registry(), b, false).unwrap();
        let c2 = ui.spawn("control", b);
        ui.get_mut::<UiBox>(b).separation = 0;
        ui.step();
        assert_eq!(ui.position(c2), want);
    }
}

#[test]
fn the_last_expanding_child_takes_the_rounding_remainder() {
    // Under RTL the remainder pixel is free space that begin alignment puts on the left.
    for (rtl, want) in [
        (false, [(0.0, 33.0), (33.0, 33.0), (66.0, 34.0)]),
        (true, [(67.0, 33.0), (34.0, 33.0), (1.0, 33.0)]),
    ] {
        let (mut ui, b) = boxed("hbox");
        ui.get_mut::<UiBox>(b).separation = 0;
        if rtl {
            ui.place(b).layout_dir = DIR_RTL;
        }
        let kids = [(); 3].map(|_| ui.spawn("control", b));
        for k in kids {
            ui.place(k).size_flags[0] = SIZE_FILL | SIZE_EXPAND;
        }
        ui.step();
        assert_eq!(kids.map(|k| (ui.position(k)[0], ui.size(k)[0])), want);
    }
}

#[test]
fn expanding_children_share_the_free_space_by_stretch_ratio() {
    for (kind, axis) in [("hbox", 0), ("vbox", 1)] {
        let (mut ui, b) = boxed(kind);
        let c1 = ui.spawn("control", b);
        let c2 = ui.spawn("control", b);
        ui.get_mut::<UiBox>(b).separation = 0;
        // (main-axis position, main-axis size) of both children after a frame.
        let main = |ui: &mut UiTestApp| {
            ui.step();
            [c1, c2].map(|c| (ui.position(c)[axis], ui.size(c)[axis]))
        };
        ui.place(c1).size_flags[axis] = SIZE_FILL | SIZE_EXPAND;
        assert_eq!(main(&mut ui), [(0.0, 100.0), (100.0, 0.0)]);
        assert_eq!(ui.size(c1)[1 - axis], 100.0);
        ui.place(c2).min_size[axis] = 20.0;
        assert_eq!(main(&mut ui), [(0.0, 80.0), (80.0, 20.0)]);
        ui.place(c2).size_flags[axis] = SIZE_FILL | SIZE_EXPAND;
        assert_eq!(main(&mut ui), [(0.0, 50.0), (50.0, 50.0)]);
        ui.place(c2).stretch_ratio = 3.0;
        assert_eq!(main(&mut ui), [(0.0, 25.0), (25.0, 75.0)]);
    }
}

/// An hbox with a maximum width of 100 and three children 40 wide.
fn capped_row(rtl: bool) -> (UiTestApp, Entity, Vec<Entity>) {
    let mut ui = UiTestApp::new();
    let b = ui.spawn("hbox", ui.root);
    ui.place(b).max_size = [100.0, -1.0];
    if rtl {
        ui.place(b).layout_dir = DIR_RTL;
    }
    let kids: Vec<_> = (0..3)
        .map(|_| {
            let c = ui.spawn("control", b);
            ui.place(c).min_size = [40.0, 10.0];
            c
        })
        .collect();
    ui.step();
    (ui, b, kids)
}

fn widths(ui: &UiTestApp, kids: &[Entity], f: impl Fn(&UiTestApp, Entity) -> f32) -> Vec<f32> {
    kids.iter().map(|&c| f(ui, c)).collect()
}

#[test]
fn each_child_gets_the_maximum_left_after_the_children_before_it() {
    let (mut ui, b, kids) = capped_row(false);
    let max = |ui: &UiTestApp, c| ui.get::<UiMeasure>(c).max[0];
    assert_eq!(widths(&ui, &kids, max), [100.0, 56.0, 12.0]);
    assert_eq!(
        widths(&ui, &kids, |ui, c| ui.size(c)[0]),
        [40.0, 40.0, 12.0]
    );
    assert_eq!(ui.get::<UiMeasure>(b).min, [100.0, 10.0]);
    let stats = |ui: &UiTestApp| luna_ui::layout_stats(&ui.app.registry).unwrap();
    assert_eq!(stats(&ui).rounds_overflow, 0);
    ui.step();
    assert_eq!((stats(&ui).measured, stats(&ui).arranged), (0, 0));
    ui.place(b).max_size = [-1.0, -1.0];
    ui.step();
    assert_eq!(widths(&ui, &kids, max), [-1.0; 3]);
    assert_eq!(ui.size(kids[2]), [40.0, 10.0]);
}

#[test]
fn right_to_left_the_last_child_comes_first_for_the_maximum() {
    let (ui, _, kids) = capped_row(true);
    let max = |ui: &UiTestApp, c| ui.get::<UiMeasure>(c).max[0];
    assert_eq!(widths(&ui, &kids, max), [12.0, 56.0, 100.0]);
}
