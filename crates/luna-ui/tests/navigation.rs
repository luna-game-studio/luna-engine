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
    focus_owner(ui.world(), root)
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
    grab_focus(ui.world(), ctrl).unwrap();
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
    grab_focus(s.ui.world(), c1).unwrap();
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
                    grab_focus(s.ui.world(), c).unwrap();
                }
            }
        }
    }
}
