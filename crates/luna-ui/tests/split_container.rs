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
    set_size(ui.registry(), s, [500.0, 500.0], false).unwrap();
    let kids = (0..n).map(|_| ui.spawn("control", s)).collect();
    ui.step();
    (ui, s, kids)
}

/// Godot's `get_child_rects`: the rects of the visible children that are not drag areas.
fn rects(ui: &mut UiTestApp, s: Entity) -> Vec<[i32; 4]> {
    let kids = tree::children(ui.registry(), s);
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
    split_offsets(ui.registry(), s)[0]
}

fn set_offset(ui: &mut UiTestApp, s: Entity, v: i32) {
    set_split_offset(ui.registry(), s, 0, v).unwrap();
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
    ui.registry().detach(a).unwrap();
    ui.step();
    assert_eq!(offset(&mut ui, s), 100);
    ui.registry().attach(a, s, None).unwrap();
    ui.step();
    assert_eq!(offset(&mut ui, s), 100);
}

fn dragger(ui: &mut UiTestApp, s: Entity) -> Entity {
    split_draggers(ui.registry(), s)[0]
}

fn dragger_shown(ui: &mut UiTestApp, s: Entity) -> bool {
    let d = dragger(ui, s);
    ui.get::<UiCanvas>(d).visible
}

#[test]
fn the_dragger_shows_with_two_children() {
    let (mut ui, s, kids) = split("split", 2);
    set_override(ui.registry(), s, "autohide", ThemeValue::Constant(0)).unwrap();
    ui.step();
    let (a, b) = (kids[0], kids[1]);
    ui.registry().detach(a).unwrap();
    ui.registry().detach(b).unwrap();
    ui.step();
    assert!(!dragger_shown(&mut ui, s), "no children");
    ui.registry().attach(a, s, None).unwrap();
    ui.step();
    assert!(!dragger_shown(&mut ui, s), "one child");
    ui.registry().attach(b, s, None).unwrap();
    ui.step();
    assert!(dragger_shown(&mut ui, s), "two children");
    ui.registry().detach(b).unwrap();
    ui.step();
    assert!(!dragger_shown(&mut ui, s), "a child removed");
}

#[test]
fn dragger_visibility_keeps_or_drops_the_gap() {
    let (mut ui, s, _) = split("split", 2);
    ui.get_mut::<UiSplit>(s).dragger_visibility = DRAGGER_HIDDEN;
    ui.step();
    check(&mut ui, s, &[0], SEP);
    ui.get_mut::<UiSplit>(s).dragger_visibility = DRAGGER_HIDDEN_COLLAPSED;
    ui.step();
    check(&mut ui, s, &[0], 0);
    ui.get_mut::<UiSplit>(s).dragger_visibility = DRAGGER_VISIBLE;
    ui.step();
    check(&mut ui, s, &[0], SEP);
}

#[test]
fn a_collapsed_split_hides_its_dragger() {
    let (mut ui, s, _) = split("split", 2);
    ui.get_mut::<UiSplit>(s).collapsed = true;
    ui.step();
    assert!(!dragger_shown(&mut ui, s));
    ui.get_mut::<UiSplit>(s).collapsed = false;
    ui.step();
    assert!(dragger_shown(&mut ui, s));
}

fn cursor(ui: &mut UiTestApp) -> u32 {
    let platform = ui.registry().find_singleton(PLATFORM).unwrap();
    ui.get::<PointerCursor>(platform).shape
}

const ARROW: u32 = 0;
const VSPLIT: u32 = 14;
const HSPLIT: u32 = 15;

#[test]
fn a_collapsed_split_shows_no_split_cursor_and_does_not_drag() {
    let (mut ui, s, _) = split("split", 2);
    ui.get_mut::<UiSplit>(s).collapsed = true;
    ui.step();
    ui.mouse_motion([1.0, 1.0]);
    assert_eq!(cursor(&mut ui), ARROW);
    ui.mouse_button([1.0, 1.0], Left, true);
    ui.step();
    check(&mut ui, s, &[0], SEP);
    assert_eq!(offset(&mut ui, s), 0);
    ui.mouse_motion([10.0, 1.0]);
    ui.step();
    check(&mut ui, s, &[0], SEP);
    assert_eq!(offset(&mut ui, s), 0);
}

fn expand(ui: &mut UiTestApp, kids: &[Entity], ratios: &[f32], axis: usize) {
    for (&k, &r) in kids.iter().zip(ratios) {
        let p = ui.place(k);
        p.size_flags[axis] = if r > 0.0 {
            SIZE_EXPAND | SIZE_FILL
        } else {
            SIZE_FILL
        };
        if r > 0.0 {
            p.stretch_ratio = r;
        }
    }
}

/// Godot's collapsed cases: the offset moves the bar from `def` until the split collapses,
/// then the bar sits at `def` and the offset is kept.
fn collapsed_keeps_the_offset(ratios: [f32; 2], def: i32, ofs: i32) {
    let (mut ui, s, kids) = split("split", 2);
    expand(&mut ui, &kids, &ratios, 0);
    set_offset(&mut ui, s, ofs);
    ui.step();
    check(&mut ui, s, &[def + ofs], SEP);
    ui.get_mut::<UiSplit>(s).collapsed = true;
    ui.step();
    check(&mut ui, s, &[def], SEP);
    assert_eq!(offset(&mut ui, s), ofs);
}

#[test]
fn collapsed_puts_the_bar_at_its_default() {
    collapsed_keeps_the_offset([0.0, 0.0], 0, 10);
    collapsed_keeps_the_offset([1.0, 0.0], 500 - SEP, -10);
    collapsed_keeps_the_offset([0.0, 1.0], 0, 10);
    collapsed_keeps_the_offset([1.0, 1.0], (500 - SEP) / 2, 10);
}

#[test]
fn the_cursor_splits_over_the_dragger() {
    let (mut ui, s, _) = split("split", 2);
    ui.mouse_motion([50.0, 50.0]);
    assert_eq!(cursor(&mut ui), ARROW);
    ui.mouse_motion([1.0, 1.0]);
    assert_eq!(cursor(&mut ui), HSPLIT);
    ui.get_mut::<UiSplit>(s).vertical = true;
    ui.step();
    ui.mouse_motion([1.0, 1.0]);
    assert_eq!(cursor(&mut ui), VSPLIT);
    ui.mouse_motion([50.0, 50.0]);
    assert_eq!(cursor(&mut ui), ARROW);
}

#[test]
fn the_minimum_size_adds_the_children_and_the_gap() {
    let (mut ui, s, kids) = split("split", 2);
    for k in &kids {
        ui.place(*k).min_size = [100.0, 200.0];
    }
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(s).min, [200.0 + SEP as f32, 200.0]);
    ui.get_mut::<UiSplit>(s).vertical = true;
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(s).min, [100.0, 400.0 + SEP as f32]);
}

fn clamp(ui: &mut UiTestApp, s: Entity) {
    clamp_split_offset(ui.registry(), s, 0).unwrap();
    ui.step();
}

/// Godot's ratio cases for two children: none, first, second and both expanded, then both
/// with the first at ratio 2, and each one's default bar position in a 500 split.
const TWO: [([f32; 2], i32); 5] = [
    ([0.0, 0.0], 0),
    ([1.0, 0.0], 500 - SEP),
    ([0.0, 1.0], 0),
    ([1.0, 1.0], (500 - SEP) / 2),
    ([2.0, 1.0], 500 * 2 / 3 - SEP / 2),
];

#[test]
fn default_positions_vertical_and_right_to_left() {
    let (mut ui, s, kids) = split("split", 2);
    ui.get_mut::<UiSplit>(s).vertical = true;
    for (ratios, def) in TWO {
        expand(&mut ui, &kids, &ratios, 1);
        ui.step();
        assert_eq!(rects(&mut ui, s), multi(&ui, s, &[def], SEP, false));
        clamp(&mut ui, s);
        assert_eq!(offset(&mut ui, s), 0);
        assert_eq!(rects(&mut ui, s), multi(&ui, s, &[def], SEP, false));
    }
    let (mut ui, s, kids) = split("split", 2);
    ui.place(s).layout_dir = DIR_RTL;
    for (ratios, def) in TWO {
        expand(&mut ui, &kids, &ratios, 0);
        ui.step();
        assert_eq!(rects(&mut ui, s), multi_rtl(&ui, s, &[def], SEP));
        clamp(&mut ui, s);
        assert_eq!(offset(&mut ui, s), 0);
        assert_eq!(rects(&mut ui, s), multi_rtl(&ui, s, &[def], SEP));
    }
}

#[test]
fn minimum_sizes_move_the_default_position_and_clamping_stores_it() {
    for (ratios, def) in TWO {
        let (mut ui, s, kids) = split("split", 2);
        expand(&mut ui, &kids, &ratios, 0);
        ui.step();
        check(&mut ui, s, &[def], SEP);
        clamp(&mut ui, s);
        assert_eq!(offset(&mut ui, s), 0);
        check(&mut ui, s, &[def], SEP);
        // The bar is clamped from where the last clamp left it.
        let steps = [
            ([400.0, 0.0], def.max(400)),
            ([0.0, 400.0], 500 - 400 - SEP),
            ([200.0, 288.0], 200),
        ];
        for (mins, pos) in steps {
            ui.place(kids[0]).min_size = [mins[0], 0.0];
            ui.place(kids[1]).min_size = [mins[1], 0.0];
            ui.step();
            check(&mut ui, s, &[pos], SEP);
            clamp(&mut ui, s);
            assert_eq!(
                offset(&mut ui, s),
                pos - def,
                "ratios {ratios:?}, mins {mins:?}"
            );
            check(&mut ui, s, &[pos], SEP);
        }
    }
}

#[test]
fn a_set_offset_is_kept_while_the_bar_clamps() {
    let (mut ui, s, _) = split("split", 2);
    ui.place(s).layout_dir = DIR_RTL;
    for (ofs, pos) in [(10, 10), (-10, 0)] {
        set_offset(&mut ui, s, ofs);
        ui.step();
        assert_eq!(offset(&mut ui, s), ofs);
        assert_eq!(rects(&mut ui, s), multi_rtl(&ui, s, &[pos], SEP));
    }
    let end = 500 - SEP;
    for (ratios, def) in TWO {
        let (mut ui, s, kids) = split("split", 2);
        expand(&mut ui, &kids, &ratios, 0);
        ui.step();
        for ofs in [10, -10, 1000, -1000] {
            set_offset(&mut ui, s, ofs);
            ui.step();
            assert_eq!(offset(&mut ui, s), ofs);
            check(&mut ui, s, &[(def + ofs).clamp(0, end)], SEP);
        }
    }
}

#[test]
fn the_offset_survives_minimum_size_changes_that_fit() {
    for (ratios, def, ofs, pane) in [
        ([0.0, 0.0], 0, 100, 0),
        ([1.0, 0.0], 500 - SEP, -100, 1),
        ([0.0, 1.0], 0, 100, 0),
        ([1.0, 1.0], (500 - SEP) / 2, 20, 2),
    ] {
        let (mut ui, s, kids) = split("split", 2);
        expand(&mut ui, &kids, &ratios, 0);
        ui.step();
        set_offset(&mut ui, s, ofs);
        for min in [10.0, 50.0] {
            for (i, &k) in kids.iter().enumerate() {
                if pane == 2 || pane == i {
                    ui.place(k).min_size = [min, 0.0];
                }
            }
            ui.step();
            assert_eq!(offset(&mut ui, s), ofs);
            check(&mut ui, s, &[def + ofs], SEP);
        }
    }
}

/// The two-children cases of keeping the offset: (ratios, default position, offset).
const KEEP: [([f32; 2], i32, i32); 4] = [
    ([0.0, 0.0], 0, 100),
    ([1.0, 0.0], 500 - SEP, -100),
    ([0.0, 1.0], 0, 100),
    ([1.0, 1.0], (500 - SEP) / 2, 20),
];

#[test]
fn the_offset_survives_hiding_and_removing_children() {
    for remove in [false, true] {
        for (ratios, def, ofs) in KEEP {
            let (mut ui, s, kids) = split("split", 2);
            expand(&mut ui, &kids, &ratios, 0);
            ui.step();
            set_offset(&mut ui, s, ofs);
            let (a, b) = (kids[0], kids[1]);
            let toggle = |ui: &mut UiTestApp, e: Entity, on: bool| {
                if !remove {
                    show(ui, e, on);
                } else if on {
                    ui.registry().attach(e, s, None).unwrap();
                } else {
                    ui.registry().detach(e).unwrap();
                }
                ui.step();
                assert_eq!(offset(ui, s), ofs);
            };
            toggle(&mut ui, a, false);
            check(&mut ui, s, &[], SEP);
            toggle(&mut ui, b, false);
            toggle(&mut ui, a, true);
            check(&mut ui, s, &[], SEP);
            toggle(&mut ui, b, true);
            check(&mut ui, s, &[def + ofs], SEP);
        }
    }
}

#[test]
fn the_offset_survives_expand_flag_changes_and_moves() {
    let (mut ui, s, kids) = split("split", 2);
    set_offset(&mut ui, s, 20);
    ui.step();
    check(&mut ui, s, &[20], SEP);
    for (ratios, pos) in [
        ([1.0, 0.0], 500 - SEP),
        ([0.0, 1.0], 20),
        ([1.0, 1.0], (500 - SEP) / 2 + 20),
        ([0.0, 0.0], 20),
    ] {
        expand(&mut ui, &kids, &ratios, 0);
        ui.step();
        assert_eq!(offset(&mut ui, s), 20);
        check(&mut ui, s, &[pos], SEP);
    }

    let (mut ui, s, kids) = split("split", 2);
    set_offset(&mut ui, s, 100);
    ui.registry().move_before(kids[1], kids[0]).unwrap();
    ui.step();
    assert_eq!(offset(&mut ui, s), 100);
    check(&mut ui, s, &[100], SEP);
}

#[test]
fn resizing_keeps_the_offset_and_clamps_the_bar() {
    // Width, offset to set, the bar's position and the offset afterwards, per ratio case.
    type Step = (f32, Option<i32>, i32);
    let unequal = |w: i32| w * 2 / 3 - SEP / 2;
    let cases: [([f32; 2], Vec<Step>); 5] = [
        (
            [0.0, 0.0],
            vec![
                (600.0, None, 0),
                (400.0, None, 0),
                (400.0, Some(100), 100),
                (500.0, None, 100),
                (80.0, None, 80 - SEP),
                (500.0, None, 100),
            ],
        ),
        (
            [1.0, 0.0],
            vec![
                (600.0, None, 588),
                (400.0, None, 388),
                (400.0, Some(-100), 288),
                (500.0, None, 388),
                (80.0, None, 0),
                (500.0, None, 388),
            ],
        ),
        (
            [0.0, 1.0],
            vec![
                (600.0, None, 0),
                (400.0, None, 0),
                (400.0, Some(100), 100),
                (500.0, None, 100),
                (80.0, None, 80 - SEP),
                (500.0, None, 100),
            ],
        ),
        (
            [1.0, 1.0],
            vec![
                (600.0, None, 294),
                (400.0, None, 194),
                (400.0, Some(100), 294),
                (500.0, None, 344),
                (80.0, None, 80 - SEP),
                (500.0, None, 344),
            ],
        ),
        (
            [2.0, 1.0],
            vec![
                (600.0, None, unequal(600)),
                (400.0, None, unequal(400)),
                (400.0, Some(100), unequal(400) + 100),
                (500.0, None, unequal(500) + 100),
                (80.0, None, 80 - SEP),
                (500.0, None, unequal(500) + 100),
            ],
        ),
    ];
    for (ratios, steps) in cases {
        let (mut ui, s, kids) = split("split", 2);
        expand(&mut ui, &kids, &ratios, 0);
        ui.step();
        let mut set = 0;
        for (w, ofs, pos) in steps {
            set_size(ui.registry(), s, [w, 500.0], false).unwrap();
            if let Some(o) = ofs {
                set_offset(&mut ui, s, o);
                set = o;
            }
            ui.step();
            check(&mut ui, s, &[pos], SEP);
            assert_eq!(offset(&mut ui, s), set, "ratios {ratios:?}, width {w}");
        }
    }
}

/// The `i0` of each `dragged` event not yet read; other events are dropped.
fn dragged(ui: &mut UiTestApp) -> Vec<i64> {
    let evs = ui.events();
    evs.into_iter()
        .filter(|e| ui.kind_name(e.0.kind) == "dragged")
        .map(|e| e.0.i[0])
        .collect()
}

#[test]
fn dragging_a_vertical_bar_reports_each_move() {
    let (mut ui, s, _) = split("split", 2);
    ui.get_mut::<UiSplit>(s).vertical = true;
    ui.step();
    let at = |y: i32| [1.0, 1.0 + y as f32];
    let check_v = |ui: &mut UiTestApp, pos: i32| {
        assert_eq!(rects(ui, s), multi(ui, s, &[pos], SEP, false));
        assert_eq!(offset(ui, s), pos);
    };
    ui.events();
    ui.mouse_button(at(0), Left, true);
    check_v(&mut ui, 0);
    assert_events!(ui, "drag_started", [s]);
    assert_eq!(dragged(&mut ui), Vec::<i64>::new());
    ui.mouse_motion(at(10));
    check_v(&mut ui, 10);
    clamp_split_offset(ui.registry(), s, 0).unwrap();
    assert_eq!(offset(&mut ui, s), 10);
    assert_eq!(dragged(&mut ui), [10]);
    ui.mouse_motion(at(400));
    check_v(&mut ui, 400);
    assert_eq!(dragged(&mut ui), [400]);
    // The bar follows the pointer outside the split.
    ui.mouse_motion(at(1000));
    check_v(&mut ui, 500 - SEP);
    assert_eq!(dragged(&mut ui), [500 - SEP as i64]);
    ui.mouse_motion(at(100));
    check_v(&mut ui, 100);
    assert_eq!(dragged(&mut ui), [100]);
    ui.mouse_button(at(100), Left, false);
    check_v(&mut ui, 100);
    assert_events!(ui, "drag_ended", [s]);
    assert_eq!(dragged(&mut ui), Vec::<i64>::new());
    ui.mouse_motion(at(200));
    check_v(&mut ui, 100);
    assert_eq!(dragged(&mut ui), Vec::<i64>::new());
}

#[test]
fn dragging_a_bar_moves_it_by_the_pointer() {
    for (ratios, start, first) in [
        ([0.0, 0.0], 0, 10),
        ([1.0, 0.0], 500 - SEP, 500 - SEP - 10),
        ([0.0, 1.0], 0, 10),
        ([1.0, 1.0], (500 - SEP) / 2, (500 - SEP) / 2 + 10),
    ] {
        let (mut ui, s, kids) = split("split", 2);
        expand(&mut ui, &kids, &ratios, 0);
        ui.step();
        let ofs = if ratios[0] > 0.0 { -start } else { 0 };
        let at = |x: i32| [1.0 + x as f32, 1.0];
        let moved = |ui: &mut UiTestApp, pos: i32| {
            check(ui, s, &[pos], SEP);
            assert_eq!(offset(ui, s), pos + ofs, "ratios {ratios:?}");
        };
        ui.mouse_button(at(start), Left, true);
        moved(&mut ui, start);
        ui.mouse_motion(at(first));
        moved(&mut ui, first);
        clamp_split_offset(ui.registry(), s, 0).unwrap();
        assert_eq!(offset(&mut ui, s), first + ofs);
        ui.mouse_motion(at(400));
        moved(&mut ui, 400);
        ui.mouse_motion(at(1000));
        moved(&mut ui, 500 - SEP);
        ui.mouse_motion(at(100));
        moved(&mut ui, 100);
        ui.mouse_button(at(100), Left, false);
        moved(&mut ui, 100);
        ui.mouse_motion(at(200));
        moved(&mut ui, 100);
    }
}

/// Godot's "More children": three panes of minimum 10 × 10 in a 500 split.
fn three() -> (UiTestApp, Entity, Vec<Entity>) {
    let (mut ui, s, kids) = split("split", 3);
    for &k in &kids {
        ui.place(k).min_size = [10.0, 10.0];
    }
    ui.step();
    (ui, s, kids)
}

fn offsets(ui: &mut UiTestApp, s: Entity) -> Vec<i32> {
    split_offsets(ui.registry(), s)
}

fn set_offsets(ui: &mut UiTestApp, s: Entity, v: &[i32]) {
    set_split_offsets(ui.registry(), s, v).unwrap();
}

/// Each pane's width when two expand next to a 10 wide one, and when all three expand.
const C2: i32 = (500 - 10) / 2 - SEP;
const C3: i32 = (500 - SEP * 2) / 3;

#[test]
fn three_panes_default_positions_and_clamped_offsets() {
    let (mut ui, s, kids) = three();
    assert_eq!(offsets(&mut ui, s), [0, 0]);
    let c6 = (500 - SEP * 2) / 6;
    // Ratios, bar positions, offsets once clamped.
    let cases: [([f32; 3], [i32; 2], [i32; 2]); 9] = [
        ([0.0, 0.0, 0.0], [10, 32], [10, 32]),
        ([1.0, 0.0, 0.0], [500 - 24 - 20, 500 - SEP - 10], [-32, -10]),
        ([0.0, 1.0, 0.0], [10, 500 - 10 - SEP], [10, -10]),
        ([0.0, 0.0, 1.0], [10, 32], [10, 32]),
        ([1.0, 1.0, 0.0], [C2, 500 - 10 - SEP], [0, -10]),
        ([1.0, 0.0, 1.0], [C2, C2 + 10 + SEP], [0, 0]),
        ([0.0, 1.0, 1.0], [10, 10 + C2 + SEP], [10, 0]),
        // One pixel more for the error carried over.
        ([1.0, 1.0, 1.0], [C3, C3 * 2 + SEP + 1], [0, 0]),
        ([1.0, 2.0, 3.0], [c6, c6 * 3 + SEP + 1], [0, 0]),
    ];
    for (ratios, pos, clamped) in cases {
        expand(&mut ui, &kids, &ratios, 0);
        ui.step();
        check(&mut ui, s, &pos, SEP);
        clamp(&mut ui, s);
        assert_eq!(offsets(&mut ui, s), clamped, "ratios {ratios:?}");
        check(&mut ui, s, &pos, SEP);
        set_offsets(&mut ui, s, &[0, 0]);
    }
}

#[test]
fn three_panes_the_earlier_bar_wins() {
    let single = 500 - 10 * 2 - SEP * 2;
    let end = 500 - 10 - SEP;
    type Steps = Vec<([i32; 2], [i32; 2])>;
    let cases: [([f32; 3], Steps); 3] = [
        (
            [0.0, 0.0, 0.0],
            vec![
                ([50, 0], [50, 72]),
                ([0, 50], [10, 50]),
                ([50, 50], [50, 72]),
                ([-50, -50], [10, 32]),
                ([50, -50], [50, 72]),
                ([1000, 0], [single, end]),
                ([0, 1000], [10, end]),
                ([1000, 1000], [single, end]),
            ],
        ),
        (
            [1.0, 0.0, 0.0],
            vec![
                ([50, 0], [single, end]),
                ([0, 50], [single, end]),
                ([-50, 0], [500 - 50 - SEP, end]),
                ([0, -50], [single, end]),
                ([-50, -50], [500 - 50 - SEP, 500 - 50 + 10]),
                ([-100, -50], [500 - 100 - SEP, 500 - 50 - SEP]),
                ([-1000, 0], [10, end]),
                ([0, -1000], [single, end]),
                ([-1000, -1000], [10, 32]),
            ],
        ),
        (
            [1.0, 1.0, 1.0],
            vec![
                ([50, 0], [C3 + 50, C3 * 2 + SEP + 1]),
                ([-50, 0], [C3 - 50, C3 * 2 + SEP + 1]),
                ([0, 50], [C3, C3 * 2 + 50 + SEP + 1]),
                ([0, -50], [C3, C3 * 2 - 50 + SEP + 1]),
                ([200, 0], [C3 + 200, C3 + 200 + SEP + 10]),
                ([0, -200], [C3, C3 + 10 + SEP]),
            ],
        ),
    ];
    for (ratios, steps) in cases {
        let (mut ui, s, kids) = three();
        expand(&mut ui, &kids, &ratios, 0);
        for (set, pos) in steps {
            set_offsets(&mut ui, s, &set);
            ui.step();
            assert_eq!(offsets(&mut ui, s), set);
            check(&mut ui, s, &pos, SEP);
        }
    }
}

#[test]
fn three_panes_keep_their_offsets_through_resizes() {
    type Step = (f32, Option<[i32; 2]>, [i32; 2]);
    let c3 = |w: i32| (w - SEP * 2) / 3;
    let cases: [([f32; 3], Vec<Step>); 3] = [
        (
            [0.0, 0.0, 0.0],
            vec![
                (600.0, None, [10, 32]),
                (400.0, None, [10, 32]),
                (500.0, Some([50, 100]), [50, 100]),
                (100.0, None, [50, 100 - SEP - 10]),
                (60.0, None, [60 - 20 - 24, 60 - SEP - 10]),
                (500.0, None, [50, 100]),
            ],
        ),
        (
            [1.0, 0.0, 0.0],
            vec![
                (600.0, None, [600 - 24 - 20, 600 - SEP - 10]),
                (400.0, None, [400 - 24 - 20, 400 - SEP - 10]),
                (500.0, Some([-100, -50]), [500 - 100 - SEP, 500 - 50 - SEP]),
                (100.0, None, [10, 100 - 50 - SEP]),
                (50.0, None, [10, 32]),
                (500.0, None, [500 - 100 - SEP, 500 - 50 - SEP]),
            ],
        ),
        (
            [1.0, 1.0, 1.0],
            vec![
                (600.0, None, [c3(600), c3(600) * 2 + SEP]),
                (400.0, None, [c3(400), c3(400) * 2 + SEP]),
                (500.0, Some([-50, 50]), [C3 - 50, C3 * 2 + SEP + 1 + 50]),
                (100.0, None, [10, 100 - SEP - 10]),
                (500.0, None, [C3 - 50, C3 * 2 + SEP + 1 + 50]),
            ],
        ),
    ];
    for (ratios, steps) in cases {
        let (mut ui, s, kids) = three();
        expand(&mut ui, &kids, &ratios, 0);
        let mut set = [0, 0];
        for (w, ofs, pos) in steps {
            if let Some(o) = ofs {
                set_offsets(&mut ui, s, &o);
                set = o;
            }
            set_size(ui.registry(), s, [w, 500.0], false).unwrap();
            ui.step();
            check(&mut ui, s, &pos, SEP);
            assert_eq!(offsets(&mut ui, s), set, "ratios {ratios:?}, width {w}");
        }
    }
}

#[test]
fn hiding_and_showing_a_pane_keeps_the_others_sizes() {
    let (mut ui, s, kids) = three();
    let (a, b, c) = (kids[0], kids[1], kids[2]);
    set_offsets(&mut ui, s, &[50, 122]);
    ui.step();
    check(&mut ui, s, &[50, 122], SEP);
    for (e, alone) in [(a, 60), (b, 50), (c, 50)] {
        show(&mut ui, e, false);
        ui.step();
        assert_eq!(offsets(&mut ui, s), [alone]);
        check(&mut ui, s, &[alone], SEP);
        show(&mut ui, e, true);
        ui.step();
        assert_eq!(offsets(&mut ui, s), [50, 122]);
        check(&mut ui, s, &[50, 122], SEP);
    }

    expand(&mut ui, &kids, &[1.0, 1.0, 1.0], 0);
    set_offsets(&mut ui, s, &[50, 60]);
    ui.step();
    let def = [C3 + 50, C3 * 2 + SEP + 1 + 60];
    check(&mut ui, s, &def, SEP);
    let c2 = (500 - SEP) / 2;

    show(&mut ui, a, false);
    ui.step();
    // 11 is 60 - 50 + 1: the second pane's size above its share.
    let so = C3 + 11 - ((500 - def[0]) / 2 - SEP);
    check(&mut ui, s, &[c2 + so], SEP);
    assert_eq!(offsets(&mut ui, s), [so]);
    show(&mut ui, a, true);
    ui.step();
    check(&mut ui, s, &def, SEP);
    assert_eq!(offsets(&mut ui, s), [50, 60]);

    show(&mut ui, b, false);
    ui.step();
    let so = def[0] - ((500 - (def[1] - def[0] - SEP)) / 2 - SEP + 1);
    check(&mut ui, s, &[c2 + so], SEP);
    assert_eq!(offsets(&mut ui, s), [so]);
    show(&mut ui, b, true);
    ui.step();
    // Whole pixels lose one on the way back.
    check(&mut ui, s, &[def[0] - 1, def[1] - 1], SEP);
    assert_eq!(offsets(&mut ui, s), [49, 59]);

    set_offsets(&mut ui, s, &[50, 60]);
    show(&mut ui, c, false);
    ui.step();
    let so = def[0] - ((def[1] - SEP) / 2 + 1);
    check(&mut ui, s, &[c2 + so], SEP);
    assert_eq!(offsets(&mut ui, s), [so]);
    show(&mut ui, c, true);
    ui.step();
    check(&mut ui, s, &[def[0] - 1, def[1] - 1], SEP);
    assert_eq!(offsets(&mut ui, s), [49, 59]);
}

#[test]
fn a_moved_pane_takes_its_size_along() {
    let (mut ui, s, kids) = three();
    let (a, b, c) = (kids[0], kids[1], kids[2]);
    set_offsets(&mut ui, s, &[50, 80]);
    ui.registry().move_before(a, c).unwrap();
    ui.step();
    assert_eq!(offsets(&mut ui, s), [30 - SEP, 80]);
    check(&mut ui, s, &[30 - SEP, 80], SEP);

    set_offsets(&mut ui, s, &[50, 80]);
    ui.registry().move_before(c, b).unwrap();
    ui.step();
    let pos = [500 - 80 - SEP, 500 - 30];
    assert_eq!(offsets(&mut ui, s), pos);
    check(&mut ui, s, &pos, SEP);

    ui.registry().attach(c, s, None).unwrap();
    ui.step();
    assert_eq!(offsets(&mut ui, s), [50, 80]);
    check(&mut ui, s, &[50, 80], SEP);
}

#[test]
fn a_shown_pane_without_room_shrinks_the_largest_first() {
    let (mut ui, s, kids) = three();
    let (a, b, c) = (kids[0], kids[1], kids[2]);
    let half = 500 / 2 - SEP / 2;
    for (alone, shown) in [
        (360, [100, 360]),
        (60, [100, 160 + SEP]),
        (half, [100, 500 / 2 + 50]),
        (half + 20, [100, 500 / 2 + 50]),
    ] {
        show(&mut ui, a, false);
        set_offsets(&mut ui, s, &[alone]);
        ui.step();
        assert_eq!(offsets(&mut ui, s), [alone]);
        check(&mut ui, s, &[alone], SEP);
        // Godot's `set_size` on a hidden pane: luna's arranger keeps a hidden pane's rect.
        ui.get_mut::<UiRect>(a).size = [100.0, 100.0];
        ui.step();
        assert_eq!(offsets(&mut ui, s), [alone]);
        show(&mut ui, a, true);
        ui.step();
        assert_eq!(offsets(&mut ui, s), shown, "alone at {alone}");
        check(&mut ui, s, &shown, SEP);
        if alone != 360 && alone != 60 {
            assert_eq!(ui.size(b)[0], ui.size(c)[0]);
        }
    }
}

#[test]
fn one_drag_area_per_bar_last_among_the_children() {
    let (mut ui, s, mut kids) = three();
    let ds = split_draggers(ui.registry(), s);
    assert_eq!(ds.len(), 2);
    let parts: Vec<_> = ds.iter().map(|&d| ui.get::<UiPart>(d)).collect();
    let names: Vec<_> = parts
        .iter()
        .map(|p| {
            ui.registry()
                .symbol_name(luna_ecs::Symbol(p.part))
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(names, ["dragger_0", "dragger_1"]);
    assert!(parts.iter().all(|p| p.owner == Some(s)));
    kids.push(ui.spawn("control", s));
    ui.step();
    let ds = split_draggers(ui.registry(), s);
    assert_eq!(ds.len(), 3);
    assert!(tree::children(ui.registry(), s).ends_with(&ds));
    let d = ds[2];
    ui.registry().despawn(kids.pop().unwrap());
    ui.step();
    assert_eq!(split_draggers(ui.registry(), s).len(), 2);
    assert!(!ui.registry().contains(d));
}

#[test]
fn drag_areas_follow_the_margins_offset_and_grab_thickness() {
    let (mut ui, s, _) = split("split", 2);
    set_offset(&mut ui, s, 100);
    set_override(
        ui.registry(),
        s,
        "minimum_grab_thickness",
        ThemeValue::Constant(20),
    )
    .unwrap();
    {
        let sp = ui.get_mut::<UiSplit>(s);
        sp.drag_area_margin_begin = 10;
        sp.drag_area_margin_end = 20;
        sp.drag_area_offset = 5;
    }
    ui.step();
    let d = dragger(&mut ui, s);
    // 20 thick, reaching (20 - 12) / 2 before the bar, shifted by the offset.
    let want = UiRect {
        position: [100.0 - 4.0 + 5.0, 10.0],
        size: [20.0, 470.0],
    };
    assert_eq!(ui.get::<UiRect>(d), want);
    ui.place(s).layout_dir = DIR_RTL;
    ui.step();
    assert_eq!(ui.position(d), [500.0 - 100.0 - 12.0 - 4.0 - 5.0, 10.0]);
    ui.get_mut::<UiSplit>(s).vertical = true;
    ui.step();
    // Across a column the margins swap under RTL.
    let want = UiRect {
        position: [20.0, 100.0 - 4.0 + 5.0],
        size: [470.0, 20.0],
    };
    assert_eq!(ui.get::<UiRect>(d), want);
}

#[test]
fn a_split_that_cannot_drag_ignores_the_pointer_and_ends_a_drag() {
    let (mut ui, s, _) = split("split", 2);
    ui.mouse_button([1.0, 1.0], Left, true);
    ui.mouse_motion([51.0, 1.0]);
    assert_eq!(offset(&mut ui, s), 50);
    ui.events();
    ui.get_mut::<UiSplit>(s).dragging_enabled = false;
    ui.step();
    assert_events!(ui, "drag_ended", [s]);
    let d = dragger(&mut ui, s);
    assert_eq!(ui.get::<UiMouse>(d).filter, MOUSE_IGNORE);
    ui.mouse_motion([101.0, 1.0]);
    assert_eq!(offset(&mut ui, s), 50);
    ui.mouse_button([101.0, 1.0], Left, false);
    ui.mouse_motion([51.0, 1.0]);
    assert_eq!(cursor(&mut ui), ARROW);
}

#[test]
fn ui_actions_step_the_bar_a_tenth_of_the_split() {
    let (mut ui, s, kids) = split("split", 2);
    expand(&mut ui, &kids, &[1.0, 1.0], 0);
    ui.step();
    let d = dragger(&mut ui, s);
    assert!(split_action(ui.registry(), d, "ui_right"));
    assert_eq!(offset(&mut ui, s), 50);
    assert!(split_action(ui.registry(), d, "ui_left"));
    assert!(split_action(ui.registry(), d, "ui_left"));
    assert_eq!(offset(&mut ui, s), -50);
    assert!(!split_action(ui.registry(), d, "ui_up"), "a row ignores up");
    // The step is clamped: 244 - 250 would leave the first pane below 0.
    for _ in 0..5 {
        split_action(ui.registry(), d, "ui_left");
    }
    assert_eq!(offset(&mut ui, s), -(500 - SEP) / 2);
    ui.place(s).layout_dir = DIR_RTL;
    ui.step();
    assert!(split_action(ui.registry(), d, "ui_left"));
    assert_eq!(offset(&mut ui, s), -(500 - SEP) / 2 + 50);
    ui.get_mut::<UiSplit>(s).collapsed = true;
    ui.step();
    assert!(!split_action(ui.registry(), d, "ui_left"), "collapsed");
}

/// The bar a drag area draws: its background box, then the grabber when shown.
fn bar_drawing(ui: &mut UiTestApp, s: Entity, grabber: bool) -> Vec<u8> {
    let w = ui.registry();
    let bg = resolve(w, s, DATA_STYLEBOX, "split_bar_background", "")
        .entity()
        .unwrap();
    let icon = resolve(w, s, DATA_ICON, "h_grabber", "").entity().unwrap();
    let mut l = draw::DrawList::new();
    l.style_box(bg, [0.0, 0.0, 12.0, 500.0]);
    if grabber {
        // The 8 × 48 grabber centred on the 12 × 500 bar.
        l.texture(icon, [2.0, 226.0], [1.0; 4]);
    }
    l.to_bytes()
}

fn drawn(ui: &mut UiTestApp, d: Entity) -> Vec<u8> {
    let w = ui.registry();
    let id = w.blob_id(draw::DRAW_BLOB).unwrap();
    w.blob(d, id).unwrap_or(&[]).to_vec()
}

#[test]
fn the_grabber_shows_while_hovered_or_dragged() {
    let (mut ui, s, _) = split("split", 2);
    let d = dragger(&mut ui, s);
    assert_eq!(drawn(&mut ui, d), bar_drawing(&mut ui, s, false));
    ui.mouse_motion([1.0, 1.0]);
    assert_eq!(drawn(&mut ui, d), bar_drawing(&mut ui, s, true));
    ui.mouse_motion([50.0, 50.0]);
    assert_eq!(drawn(&mut ui, d), bar_drawing(&mut ui, s, false));
    set_override(ui.registry(), s, "autohide", ThemeValue::Constant(0)).unwrap();
    ui.step();
    assert_eq!(drawn(&mut ui, d), bar_drawing(&mut ui, s, true));
    ui.get_mut::<UiSplit>(s).dragger_visibility = DRAGGER_HIDDEN;
    ui.step();
    assert_eq!(drawn(&mut ui, d), bar_drawing(&mut ui, s, false));
}

#[test]
fn fixed_splits_draw_their_own_grabber() {
    let (mut ui, s, _) = split("vsplit", 2);
    assert!(ui.get::<UiSplit>(s).vertical);
    set_override(ui.registry(), s, "autohide", ThemeValue::Constant(0)).unwrap();
    ui.step();
    let d = dragger(&mut ui, s);
    let w = ui.registry();
    let bg = resolve(w, s, DATA_STYLEBOX, "split_bar_background", "")
        .entity()
        .unwrap();
    let icon = resolve(w, s, DATA_ICON, "grabber", "").entity().unwrap();
    let mut l = draw::DrawList::new();
    l.style_box(bg, [0.0, 0.0, 500.0, 12.0]);
    // The 48 × 8 grabber centred on the 500 × 12 bar.
    l.texture(icon, [226.0, 2.0], [1.0; 4]);
    assert_eq!(drawn(&mut ui, d), l.to_bytes());
}
