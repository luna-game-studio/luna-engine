//! Godot's `test_grid_container.cpp`: children fill a grid row by row, columns as wide as their
//! widest child, expanding columns and rows sharing the free space.

use luna_ecs::Entity;
use luna_ui::style::*;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A grid of `columns` with separations `sep` (horizontal, vertical) and children of `mins`.
fn grid(columns: i32, sep: [i32; 2], mins: &[[f32; 2]]) -> (UiTestApp, Entity, Vec<Entity>) {
    let mut ui = UiTestApp::new();
    let g = ui.spawn("grid", ui.root);
    ui.get_mut::<UiGrid>(g).columns = columns;
    set_override(
        ui.registry(),
        g,
        "h_separation",
        ThemeValue::Constant(sep[0]),
    )
    .unwrap();
    set_override(
        ui.registry(),
        g,
        "v_separation",
        ThemeValue::Constant(sep[1]),
    )
    .unwrap();
    let kids = mins
        .iter()
        .map(|&m| {
            let c = ui.spawn("control", g);
            ui.place(c).min_size = m;
            c
        })
        .collect();
    (ui, g, kids)
}

fn rects(ui: &UiTestApp, kids: &[Entity]) -> Vec<([f32; 2], [f32; 2])> {
    kids.iter().map(|&c| (ui.position(c), ui.size(c))).collect()
}

#[test]
fn default_properties() {
    let mut ui = UiTestApp::new();
    let g = ui.spawn("grid", ui.root);
    assert_eq!(ui.get::<UiGrid>(g).columns, 1);
    let (mut ui, g, kids) = grid(1, [0, 0], &[[20.0, 10.0]]);
    set_size(ui.registry(), g, [200.0, 200.0], false).unwrap();
    ui.step();
    assert_eq!(rects(&ui, &kids), [([0.0, 0.0], [20.0, 10.0])]);
}

#[test]
fn columns_and_placement_order() {
    let (mut ui, g, kids) = grid(2, [0, 0], &[[10.0, 10.0]; 4]);
    set_size(ui.registry(), g, [200.0, 200.0], false).unwrap();
    ui.step();
    let at: Vec<_> = kids.iter().map(|&c| ui.position(c)).collect();
    assert_eq!(at, [[0.0, 0.0], [10.0, 0.0], [0.0, 10.0], [10.0, 10.0]]);
}

#[test]
fn separation_and_minimum_size() {
    let mins = [[10.0, 20.0], [30.0, 10.0], [15.0, 40.0]];
    let (mut ui, g, kids) = grid(2, [5, 7], &mins);
    ui.step();
    let h = value(ui.registry(), g, DATA_CONSTANT, "h_separation");
    assert_eq!(h, ThemeValue::Constant(5));
    assert_eq!(ui.get::<UiMeasure>(g).min, [50.0, 67.0]);
    set_size(ui.registry(), g, [50.0, 67.0], false).unwrap();
    ui.step();
    assert_eq!(
        rects(&ui, &kids),
        [
            ([0.0, 0.0], [15.0, 20.0]),
            ([20.0, 0.0], [30.0, 20.0]),
            ([0.0, 27.0], [15.0, 40.0]),
        ]
    );
}

#[test]
fn expanding_rows_and_columns() {
    let (mut ui, g, kids) = grid(2, [0, 0], &[[20.0, 20.0]; 3]);
    ui.place(kids[0]).size_flags = [SIZE_FILL | SIZE_EXPAND; 2];
    set_size(ui.registry(), g, [100.0, 100.0], false).unwrap();
    ui.step();
    assert_eq!(
        rects(&ui, &kids),
        [
            ([0.0, 0.0], [80.0, 80.0]),
            ([80.0, 0.0], [20.0, 80.0]),
            ([0.0, 80.0], [80.0, 20.0]),
        ]
    );
}

#[test]
fn right_to_left_placement() {
    let (mut ui, g, kids) = grid(2, [0, 0], &[[20.0, 20.0]; 2]);
    set_size(ui.registry(), g, [40.0, 20.0], false).unwrap();
    ui.place(g).layout_dir = DIR_RTL;
    ui.step();
    let at: Vec<_> = kids.iter().map(|&c| ui.position(c)).collect();
    assert_eq!(at, [[20.0, 0.0], [0.0, 0.0]]);
}

#[test]
fn the_first_expanded_columns_take_the_leftover_pixels() {
    let (mut ui, g, kids) = grid(2, [0, 0], &[[0.0, 0.0]; 2]);
    for &c in &kids {
        ui.place(c).size_flags[0] = SIZE_FILL | SIZE_EXPAND;
    }
    set_size(ui.registry(), g, [101.0, 10.0], false).unwrap();
    ui.step();
    let x: Vec<_> = rects(&ui, &kids).iter().map(|r| (r.0[0], r.1[0])).collect();
    assert_eq!(x, [(0.0, 51.0), (51.0, 50.0)]);
}

#[test]
fn an_expanded_column_stops_at_its_children_s_maximum() {
    let (mut ui, g, kids) = grid(2, [0, 0], &[[0.0, 0.0]; 2]);
    for &c in &kids {
        ui.place(c).size_flags[0] = SIZE_FILL | SIZE_EXPAND;
    }
    ui.place(kids[0]).max_size = [30.0, -1.0];
    set_size(ui.registry(), g, [100.0, 10.0], false).unwrap();
    ui.step();
    let x: Vec<_> = rects(&ui, &kids).iter().map(|r| (r.0[0], r.1[0])).collect();
    assert_eq!(x, [(0.0, 30.0), (30.0, 70.0)]);
}

#[test]
fn an_expanded_column_below_its_minimum_stops_expanding() {
    let (mut ui, g, kids) = grid(2, [0, 0], &[[70.0, 0.0], [0.0, 0.0]]);
    for &c in &kids {
        ui.place(c).size_flags[0] = SIZE_FILL | SIZE_EXPAND;
    }
    set_size(ui.registry(), g, [100.0, 10.0], false).unwrap();
    ui.step();
    let x: Vec<_> = rects(&ui, &kids).iter().map(|r| (r.0[0], r.1[0])).collect();
    assert_eq!(x, [(0.0, 70.0), (70.0, 30.0)]);
}

#[test]
fn each_cell_gets_the_maximum_left_after_the_cells_before_it() {
    let (mut ui, g, kids) = grid(2, [4, 4], &[[10.0, 10.0]; 3]);
    ui.place(g).max_size = [50.0, 40.0];
    ui.step();
    let max: Vec<_> = kids.iter().map(|&c| ui.get::<UiMeasure>(c).max).collect();
    assert_eq!(max, [[50.0, 40.0], [36.0, 40.0], [50.0, 26.0]]);
}
