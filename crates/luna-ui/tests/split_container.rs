//! Godot's `test_split_container.cpp`: panes between draggable bars, their default positions,
//! offsets, clamping, collapse, drags and the sizes panes keep when others come and go.

use luna_ecs::Entity;
use luna_platform::MouseButton::Left;
use luna_platform_module::{PLATFORM, PointerCursor};
use luna_ui::style::*;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// The default theme's separation: `max(separation 12, grabber 8)`.
const SEP: i32 = 12;

/// A split of `kind` at (0, 0) sized 500 × 500 with `n` controls.
fn split(kind: &str, n: usize) -> (UiTestApp, Entity, Vec<Entity>) {
    let mut ui = UiTestApp::new();
    let s = ui.spawn(kind, ui.root);
    set_size(ui.world(), s, [500.0, 500.0], false).unwrap();
    let kids = (0..n).map(|_| ui.spawn("control", s)).collect();
    ui.step();
    (ui, s, kids)
}

/// Godot's `get_child_rects`: the rects of the visible children that are not drag areas.
fn rects(ui: &mut UiTestApp, s: Entity) -> Vec<[i32; 4]> {
    let kids = tree::children(ui.world(), s);
    kids.into_iter()
        .filter(|&k| ui.get::<UiNode>(k).flags & NODE_PART == 0 && ui.get::<UiCanvas>(k).visible)
        .map(|k| {
            let r = ui.get::<UiRect>(k);
            [r.position[0], r.position[1], r.size[0], r.size[1]].map(|v| v as i32)
        })
        .collect()
}

/// Godot's `get_rects_multi`: panes before bars at `pos`, `sep` wide.
fn multi(ui: &UiTestApp, s: Entity, pos: &[i32], sep: i32, horizontal: bool) -> Vec<[i32; 4]> {
    let size = ui.size(s).map(|v| v as i32);
    let mut last = 0;
    (0..=pos.len())
        .map(|i| {
            let p = pos.get(i).copied().unwrap_or(size[!horizontal as usize]);
            let r = if horizontal {
                [last, 0, p - last, size[1]]
            } else {
                [0, last, size[0], p - last]
            };
            last = p + sep;
            r
        })
        .collect()
}

/// Godot's `get_rects_multi_rtl`.
fn multi_rtl(ui: &UiTestApp, s: Entity, pos: &[i32], sep: i32) -> Vec<[i32; 4]> {
    let size = ui.size(s).map(|v| v as i32);
    let mut last = size[0];
    (0..=pos.len())
        .map(|i| {
            let p = pos.get(i).map_or(0, |p| size[0] - p);
            let r = [p, 0, last - p, size[1]];
            last = p - sep;
            r
        })
        .collect()
}

fn check(ui: &mut UiTestApp, s: Entity, pos: &[i32], sep: i32) {
    let want = multi(ui, s, pos, sep, true);
    assert_eq!(rects(ui, s), want);
}

fn offset(ui: &mut UiTestApp, s: Entity) -> i32 {
    split_offsets(ui.world(), s)[0]
}

fn set_offset(ui: &mut UiTestApp, s: Entity, v: i32) {
    set_split_offset(ui.world(), s, 0, v).unwrap();
}

fn show(ui: &mut UiTestApp, e: Entity, visible: bool) {
    ui.get_mut::<UiCanvas>(e).visible = visible;
}

#[test]
fn one_child_fills_the_split() {
    let (mut ui, s, kids) = split("split", 1);
    assert_eq!(ui.get::<UiRect>(kids[0]), ui.get::<UiRect>(s));
    ui.get_mut::<UiSplit>(s).vertical = true;
    ui.step();
    assert_eq!(ui.get::<UiRect>(kids[0]), ui.get::<UiRect>(s));
}

#[test]
fn the_split_offset_survives_adding_hiding_and_removing_children() {
    let (mut ui, s, _) = split("split", 0);
    set_offset(&mut ui, s, 100);
    assert_eq!(offset(&mut ui, s), 100);
    let a = ui.spawn("control", s);
    ui.step();
    assert_eq!(offset(&mut ui, s), 100);
    let b = ui.spawn("control", s);
    ui.step();
    assert_eq!(offset(&mut ui, s), 100);
    for (e, visible) in [(a, false), (b, false), (b, true), (a, true)] {
        show(&mut ui, e, visible);
        ui.step();
        assert_eq!(offset(&mut ui, s), 100);
    }
    ui.world().detach(a).unwrap();
    ui.step();
    assert_eq!(offset(&mut ui, s), 100);
    ui.world().attach(a, s, None).unwrap();
    ui.step();
    assert_eq!(offset(&mut ui, s), 100);
}
