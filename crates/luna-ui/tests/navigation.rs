//! Focus navigation with the `ui_focus_next` / `ui_focus_prev` actions and the arrows, with
//! Godot's expected results.
//!
//! Godot's scene hangs `ctrl` under a plain node, which makes it a root control outside the
//! window's cycle, and puts some controls under a `Node2D`, which the search skips. A UI tree
//! has no plain nodes: here the plain node is a control taking no focus with `ctrl` top level
//! under it, and the `Node2D`'s controls are top level under a control taking no focus.

use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

fn owner(ui: &mut UiTestApp) -> Option<Entity> {
    let root = ui.root;
    focus_owner(ui.registry(), root)
}

fn control(ui: &mut UiTestApp, parent: Entity, mode: u8) -> Entity {
    let e = ui.spawn("control", parent);
    ui.get_mut::<UiFocus>(e).mode = mode;
    e
}

fn top_level(ui: &mut UiTestApp, parent: Entity, mode: u8) -> Entity {
    let e = control(ui, parent, mode);
    ui.get_mut::<UiNode>(e).flags |= NODE_TOP_LEVEL;
    e
}

/// Sends each action and checks the focus owner after it.
fn walk(ui: &mut UiTestApp, steps: &[(&str, Entity)]) {
    for (i, &(action, want)) in steps.iter().enumerate() {
        ui.action(action);
        assert_eq!(owner(ui), Some(want), "step {i}: {action}");
    }
}

struct Scene {
    ui: UiTestApp,
    intermediate: Entity,
    ctrl: Entity,
}

/// `ctrl` under the stand-in for a plain node, with focus mode `mode`, focused.
fn scene(mode: u8) -> Scene {
    let mut ui = UiTestApp::new();
    ui.step();
    let root = ui.root;
    let intermediate = control(&mut ui, root, FOCUS_NONE);
    let ctrl = top_level(&mut ui, intermediate, mode);
    grab_focus(ui.registry(), ctrl).unwrap();
    Scene {
        ui,
        intermediate,
        ctrl,
    }
}

#[test]
fn a_lone_node_keeps_the_focus() {
    for mode in [FOCUS_CLICK, FOCUS_ALL] {
        let mut s = scene(mode);
        let c = s.ctrl;
        walk(&mut s.ui, &[("ui_focus_next", c), ("ui_focus_prev", c)]);
    }
}

#[test]
fn the_roots_children_cycle_into_one_another() {
    let mut s = scene(FOCUS_CLICK);
    let root = s.ui.root;
    let c1 = control(&mut s.ui, root, FOCUS_ALL);
    let c2 = control(&mut s.ui, root, FOCUS_ALL);
    let c3 = control(&mut s.ui, c2, FOCUS_ALL);
    grab_focus(s.ui.registry(), c1).unwrap();
    let next = "ui_focus_next";
    walk(&mut s.ui, &[(next, c2), (next, c3), (next, c1)]);
    let prev = "ui_focus_prev";
    walk(&mut s.ui, &[(prev, c3), (prev, c2), (prev, c1)]);
}

/// Godot's sibling cases: `other` is a second root control next to `ctrl` (under the plain
/// node, or under the window when `ctrl` takes focus mode all).
#[test]
fn a_sibling_root_control_is_reached_only_through_next_and_prev() {
    for mode in [FOCUS_CLICK, FOCUS_ALL] {
        for other_mode in [FOCUS_ALL, FOCUS_CLICK, FOCUS_NONE] {
            for link in ["none", "next", "prev", "next hidden", "prev hidden"] {
                let mut s = scene(mode);
                let (c, intermediate, root) = (s.ctrl, s.intermediate, s.ui.root);
                let other = if mode == FOCUS_CLICK {
                    top_level(&mut s.ui, intermediate, other_mode)
                } else {
                    control(&mut s.ui, root, other_mode)
                };
                if link.starts_with("next") {
                    s.ui.get_mut::<UiFocus>(c).next = Some(other);
                }
                if link.starts_with("prev") {
                    s.ui.get_mut::<UiFocus>(c).prev = Some(other);
                }
                if link.ends_with("hidden") {
                    s.ui.get_mut::<UiCanvas>(other).visible = false;
                }
                let reach = other_mode != FOCUS_NONE && !link.ends_with("hidden");
                for action in ["ui_focus_next", "ui_focus_prev"] {
                    let jumps = reach && link.starts_with(&action["ui_focus_".len()..]);
                    let want = if jumps { other } else { c };
                    s.ui.action(action);
                    assert_eq!(
                        owner(&mut s.ui),
                        Some(want),
                        "ctrl mode {mode}, other mode {other_mode}, {link}, {action}"
                    );
                    grab_focus(s.ui.registry(), c).unwrap();
                }
            }
        }
    }
}

/// Godot's control tree under `ctrl` (focus mode all): `c0` and `c1`, then `x` standing in for
/// the `Node2D`; with `more`, three children of focus mode all under each (`x`'s top level).
struct Tree {
    s: Scene,
    c0: Entity,
    c1: Entity,
    x: Entity,
    /// `kids[i][j]` is Godot's `ctrl_i_j`.
    kids: Vec<Vec<Entity>>,
}

fn tree(more: bool) -> Tree {
    let mut s = scene(FOCUS_ALL);
    let ctrl = s.ctrl;
    let c0 = control(&mut s.ui, ctrl, FOCUS_ALL);
    let c1 = control(&mut s.ui, ctrl, FOCUS_ALL);
    let x = control(&mut s.ui, ctrl, FOCUS_NONE);
    let mut kids = Vec::new();
    if more {
        for (parent, top) in [(c0, false), (c1, false), (x, true)] {
            let row = (0..3)
                .map(|_| match top {
                    true => top_level(&mut s.ui, parent, FOCUS_ALL),
                    false => control(&mut s.ui, parent, FOCUS_ALL),
                })
                .collect();
            kids.push(row);
        }
    }
    Tree { s, c0, c1, x, kids }
}

const NEXT: &str = "ui_focus_next";
const PREV: &str = "ui_focus_prev";

#[test]
fn next_and_prev_walk_the_tree_in_order_and_wrap() {
    let mut t = tree(false);
    let (ctrl, c0, c1) = (t.s.ctrl, t.c0, t.c1);
    walk(&mut t.s.ui, &[(NEXT, c0), (NEXT, c1), (NEXT, ctrl)]);
    walk(&mut t.s.ui, &[(PREV, c1), (PREV, c0), (PREV, ctrl)]);
}

#[test]
fn next_and_prev_skip_hidden_unfocusable_and_top_level_nodes() {
    for skip in ["hidden", "none", "click", "top level"] {
        for action in [NEXT, PREV] {
            let mut t = tree(false);
            let (skipped, want) = if action == NEXT {
                (t.c0, t.c1)
            } else {
                (t.c1, t.c0)
            };
            match skip {
                "hidden" => t.s.ui.get_mut::<UiCanvas>(skipped).visible = false,
                "none" => t.s.ui.get_mut::<UiFocus>(skipped).mode = FOCUS_NONE,
                "click" => t.s.ui.get_mut::<UiFocus>(skipped).mode = FOCUS_CLICK,
                _ => t.s.ui.get_mut::<UiNode>(skipped).flags |= NODE_TOP_LEVEL,
            }
            t.s.ui.action(action);
            assert_eq!(owner(&mut t.s.ui), Some(want), "{skip}, {action}");
        }
    }
}

#[test]
fn next_enters_children_and_prev_ends_at_the_last_descendant() {
    let mut t = tree(true);
    let (ctrl, c0, c00) = (t.s.ctrl, t.c0, t.kids[0][0]);
    walk(&mut t.s.ui, &[(NEXT, c0), (NEXT, c00)]);
    let mut t = tree(true);
    walk(&mut t.s.ui, &[(NEXT, c0), (PREV, ctrl)]);
    let mut t = tree(true);
    let c12 = t.kids[1][2];
    walk(&mut t.s.ui, &[(PREV, c12)]);
}

#[test]
fn a_top_level_subtree_is_its_own_cycle() {
    let mut t = tree(true);
    let (ctrl, c0, c1) = (t.s.ctrl, t.c0, t.c1);
    t.s.ui.get_mut::<UiNode>(c0).flags |= NODE_TOP_LEVEL;
    walk(&mut t.s.ui, &[(NEXT, c1), (PREV, ctrl)]);

    let (c00, c02) = (t.kids[0][0], t.kids[0][2]);
    grab_focus(t.s.ui.registry(), c0).unwrap();
    walk(&mut t.s.ui, &[(NEXT, c00), (PREV, c0)]);
    walk(&mut t.s.ui, &[(PREV, c02), (NEXT, c0)]);
}

#[test]
fn next_follows_the_next_overrides() {
    let chain = |t: &mut Tree| {
        let (ctrl, c0, c10, c21) = (t.s.ctrl, t.c0, t.kids[1][0], t.kids[2][1]);
        t.s.ui.get_mut::<UiNode>(c0).flags |= NODE_TOP_LEVEL;
        for (from, to) in [(ctrl, c21), (c21, c10), (c10, c0), (c0, ctrl)] {
            t.s.ui.get_mut::<UiFocus>(from).next = Some(to);
        }
    };
    let mut t = tree(true);
    chain(&mut t);
    let (ctrl, c0, c1) = (t.s.ctrl, t.c0, t.c1);
    let (c10, c21, c02) = (t.kids[1][0], t.kids[2][1], t.kids[0][2]);
    walk(
        &mut t.s.ui,
        &[(NEXT, c21), (NEXT, c10), (NEXT, c0), (NEXT, ctrl)],
    );
    walk(
        &mut t.s.ui,
        &[(NEXT, c21), (NEXT, c10), (NEXT, c0), (PREV, c02)],
    );
    grab_focus(t.s.ui.registry(), c10).unwrap();
    walk(&mut t.s.ui, &[(PREV, c1)]);
    grab_focus(t.s.ui.registry(), c21).unwrap();
    walk(&mut t.s.ui, &[(PREV, c21)]);

    let mut t = tree(true);
    chain(&mut t);
    let (x, c1) = (t.x, t.c1);
    t.s.ui.get_mut::<UiCanvas>(x).visible = false;
    walk(&mut t.s.ui, &[(NEXT, c1)]);
}

#[test]
fn prev_follows_the_prev_overrides() {
    let chain = |t: &mut Tree| {
        let (ctrl, c0) = (t.s.ctrl, t.c0);
        let (c02, c11, c20) = (t.kids[0][2], t.kids[1][1], t.kids[2][0]);
        t.s.ui.get_mut::<UiNode>(c0).flags |= NODE_TOP_LEVEL;
        for (from, to) in [(ctrl, c02), (c02, c11), (c11, c20), (c20, ctrl)] {
            t.s.ui.get_mut::<UiFocus>(from).prev = Some(to);
        }
    };
    let mut t = tree(true);
    chain(&mut t);
    let (ctrl, c0) = (t.s.ctrl, t.c0);
    let (c02, c11, c12, c20) = (t.kids[0][2], t.kids[1][1], t.kids[1][2], t.kids[2][0]);
    walk(
        &mut t.s.ui,
        &[(PREV, c02), (PREV, c11), (PREV, c20), (PREV, ctrl)],
    );
    walk(
        &mut t.s.ui,
        &[(PREV, c02), (PREV, c11), (PREV, c20), (NEXT, c20)],
    );
    grab_focus(t.s.ui.registry(), c11).unwrap();
    walk(&mut t.s.ui, &[(NEXT, c12)]);
    grab_focus(t.s.ui.registry(), c02).unwrap();
    walk(&mut t.s.ui, &[(NEXT, c0)]);

    let mut t = tree(true);
    chain(&mut t);
    let (c0, c12) = (t.c0, t.kids[1][2]);
    t.s.ui.get_mut::<UiCanvas>(c0).visible = false;
    walk(&mut t.s.ui, &[(PREV, c12)]);
}

#[test]
fn a_hidden_subtree_is_skipped() {
    let mut t = tree(true);
    let (ctrl, c0, c1) = (t.s.ctrl, t.c0, t.c1);
    t.s.ui.get_mut::<UiCanvas>(c0).visible = false;
    walk(&mut t.s.ui, &[(NEXT, c1), (PREV, ctrl)]);
}

/// A 3 × 3 grid of 40 × 40 nodes of focus mode all, 60 apart from (100, 100); `g[row][col]`.
/// They share a parent filling the screen: the search in a direction stays in the root's child
/// it starts in.
fn grid() -> (UiTestApp, Vec<Vec<Entity>>) {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let page = control(&mut ui, root, FOCUS_NONE);
    set_anchors_and_offsets_preset(
        ui.registry(),
        page,
        LayoutPreset::FullRect,
        PresetMode::MinSize,
        0,
    )
    .unwrap();
    let root = page;
    let g = (0..3)
        .map(|row| {
            (0..3)
                .map(|col| {
                    let e = control(&mut ui, root, FOCUS_ALL);
                    let at = [100.0 + 60.0 * col as f32, 100.0 + 60.0 * row as f32];
                    set_position(ui.registry(), e, at, false).unwrap();
                    set_size(ui.registry(), e, [40.0, 40.0], false).unwrap();
                    e
                })
                .collect()
        })
        .collect();
    ui.step();
    (ui, g)
}

#[test]
fn arrows_move_to_the_nearest_node_in_their_direction() {
    let (mut ui, g) = grid();
    grab_focus(ui.registry(), g[1][1]).unwrap();
    walk(
        &mut ui,
        &[
            ("ui_left", g[1][0]),
            ("ui_up", g[0][0]),
            ("ui_right", g[0][1]),
            ("ui_down", g[1][1]),
            ("ui_down", g[2][1]),
            ("ui_down", g[2][1]),
        ],
    );
}

#[test]
fn neighbor_overrides_win_and_pass_over_nodes_that_take_no_focus() {
    let (mut ui, g) = grid();
    let root = ui.root;
    grab_focus(ui.registry(), g[1][1]).unwrap();
    ui.get_mut::<UiFocus>(g[1][1]).neighbors[SIDE_LEFT] = Some(g[2][2]);
    walk(&mut ui, &[("ui_left", g[2][2])]);
    let n = control(&mut ui, root, FOCUS_NONE);
    ui.get_mut::<UiFocus>(n).neighbors[SIDE_LEFT] = Some(g[0][0]);
    ui.get_mut::<UiFocus>(g[2][2]).neighbors[SIDE_LEFT] = Some(n);
    walk(&mut ui, &[("ui_left", g[0][0])]);
}

#[test]
fn a_focusable_container_around_the_owner_is_no_target() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let center = ui.spawn("center", root);
    ui.get_mut::<UiFocus>(center).mode = FOCUS_ALL;
    set_size(ui.registry(), center, [200.0, 200.0], false).unwrap();
    let a = control(&mut ui, center, FOCUS_ALL);
    ui.place(a).min_size = [40.0, 40.0];
    ui.step();
    grab_focus(ui.registry(), a).unwrap();
    walk(&mut ui, &[("ui_down", a), ("ui_right", a)]);
}

#[test]
fn without_an_owner_navigation_starts_from_the_roots_first_child() {
    let (mut ui, g) = grid();
    walk(&mut ui, &[(NEXT, g[0][0])]);
}

#[test]
fn an_arrow_finding_no_node_shows_the_hidden_focus() {
    let (mut ui, g) = grid();
    ui.click([110.0, 230.0]);
    assert_eq!(owner(&mut ui), Some(g[2][0]));
    assert_eq!(ui.state(g[2][0]) & STATE_FOCUS_VISIBLE, 0);
    walk(&mut ui, &[("ui_down", g[2][0])]);
    assert_ne!(ui.state(g[2][0]) & STATE_FOCUS_VISIBLE, 0);
}

#[test]
fn a_focused_node_consuming_arrows_keeps_them_from_navigating() {
    let (mut ui, g) = grid();
    grab_focus(ui.registry(), g[1][1]).unwrap();
    let w = ui.registry();
    let blob = w.register_blob(CONSUMES);
    w.set_blob(g[1][1], blob, b"ui_left\nui_right".to_vec());
    walk(&mut ui, &[("ui_left", g[1][1]), ("ui_right", g[1][1])]);
    walk(&mut ui, &[("ui_up", g[0][1])]);
}

#[test]
fn navigation_needs_the_exact_modifiers_and_follows_key_repeat() {
    let (mut ui, g) = grid();
    grab_focus(ui.registry(), g[1][1]).unwrap();
    ui.key("shift+ArrowLeft", true);
    assert_eq!(owner(&mut ui), Some(g[1][1]));
    ui.key("ArrowLeft", false);
    assert_eq!(owner(&mut ui), Some(g[1][1]), "a release does not navigate");
    let repeat = luna_platform::InputEvent::Key(luna_platform::KeyInput {
        code: None,
        key: luna_platform::Key::Named(luna_platform::NamedKey::ArrowLeft),
        text: None,
        pressed: true,
        repeat: true,
        modifiers: Default::default(),
    });
    ui.input(vec![repeat]);
    assert_eq!(owner(&mut ui), Some(g[1][0]));
}

#[test]
fn a_stick_moves_the_focus_once_per_push() {
    let (mut ui, g) = grid();
    grab_focus(ui.registry(), g[1][2]).unwrap();
    let axis = |value| luna_platform::InputEvent::GamepadAxis {
        gamepad: 0,
        axis: luna_platform::GamepadAxis::LeftX,
        value,
    };
    ui.input(vec![axis(-0.8)]);
    assert_eq!(owner(&mut ui), Some(g[1][1]));
    ui.input(vec![axis(-1.0)]);
    assert_eq!(owner(&mut ui), Some(g[1][1]), "still the same push");
    ui.input(vec![axis(0.0)]);
    ui.input(vec![axis(-0.9)]);
    assert_eq!(owner(&mut ui), Some(g[1][0]));
    ui.key("pad:dpad_right", true);
    assert_eq!(owner(&mut ui), Some(g[1][1]));
}
