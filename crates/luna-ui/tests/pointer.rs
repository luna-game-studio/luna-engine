//! Pointer routing: hit testing, hover, click focus, bubbling and capture, with Godot's
//! expected results.

use luna_ecs::Entity;
use luna_platform::MouseButton::{Left, Right};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// The scene of Godot's viewport input tests:
///
/// - root
///   - a (0, 0, 30 × 30)
///   - b (10, 10, 30 × 30)
///     - c (a transform-only node: ignores the mouse, no size)
///       - d (10, 10, 30 × 30)
///   - e (10, 100, 10 × 10)
///     - g (top level at 10, 100, 10 × 10: not placed or hovered through e)
///   - h (10, 120, 10 × 10)
///     - i (2, 0, 10 × 10)
///       - j (2, 0, 10 × 10)
///
/// Every node but c takes focus on click.
struct Scene {
    ui: UiTestApp,
    a: Entity,
    b: Entity,
    c: Entity,
    d: Entity,
    e: Entity,
    g: Entity,
    h: Entity,
    i: Entity,
    j: Entity,
}

const ON_A: [f32; 2] = [5.0, 5.0];
const ON_B: [f32; 2] = [15.0, 15.0];
const ON_D: [f32; 2] = [25.0, 25.0];
const ON_E: [f32; 2] = [15.0, 105.0];
const ON_G: [f32; 2] = [15.0, 105.0];
const ON_I: [f32; 2] = [13.0, 125.0];
const ON_J: [f32; 2] = [15.0, 125.0];
const ON_BACKGROUND: [f32; 2] = [500.0, 500.0];
const ON_OUTSIDE: [f32; 2] = [-1.0, -1.0];

fn add(ui: &mut UiTestApp, parent: Entity, at: [f32; 2], size: [f32; 2]) -> Entity {
    let e = ui.spawn("control", parent);
    set_position(ui.registry(), e, at, false).unwrap();
    set_size(ui.registry(), e, size, false).unwrap();
    ui.get_mut::<UiFocus>(e).mode = FOCUS_CLICK;
    e
}

fn scene() -> Scene {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let a = add(&mut ui, root, [0.0, 0.0], [30.0, 30.0]);
    let b = add(&mut ui, root, [10.0, 10.0], [30.0, 30.0]);
    let c = ui.spawn("control", b);
    ui.get_mut::<UiMouse>(c).filter = MOUSE_IGNORE;
    let d = add(&mut ui, c, [10.0, 10.0], [30.0, 30.0]);
    let e = add(&mut ui, root, [10.0, 100.0], [10.0, 10.0]);
    let g = ui.spawn("control", e);
    ui.get_mut::<UiNode>(g).flags |= NODE_TOP_LEVEL;
    set_position(ui.registry(), g, [10.0, 100.0], false).unwrap();
    set_size(ui.registry(), g, [10.0, 10.0], false).unwrap();
    ui.get_mut::<UiFocus>(g).mode = FOCUS_CLICK;
    let h = add(&mut ui, root, [10.0, 120.0], [10.0, 10.0]);
    let i = add(&mut ui, h, [2.0, 0.0], [10.0, 10.0]);
    let j = add(&mut ui, i, [2.0, 0.0], [10.0, 10.0]);
    ui.step();
    ui.events();
    Scene {
        ui,
        a,
        b,
        c,
        d,
        e,
        g,
        h,
        i,
        j,
    }
}

impl Scene {
    fn find(&mut self, at: [f32; 2]) -> Option<Entity> {
        find_control(self.ui.registry(), at)
    }

    fn filter(&mut self, e: Entity, filter: u8) {
        self.ui.get_mut::<UiMouse>(e).filter = filter;
    }

    fn focus(&mut self) -> Option<Entity> {
        let root = self.ui.root;
        focus_owner(self.ui.registry(), root)
    }

    fn press(&mut self, at: [f32; 2], button: luna_platform::MouseButton) {
        self.ui.mouse_button(at, button, true);
    }

    fn release(&mut self, at: [f32; 2], button: luna_platform::MouseButton) {
        self.ui.mouse_button(at, button, false);
    }
}

#[test]
fn the_control_at_a_point_is_the_topmost_one_under_it() {
    let mut s = scene();
    assert_eq!(s.find(ON_A), Some(s.a));
    assert_eq!(s.find(ON_B), Some(s.b));
    assert_eq!(s.find(ON_D), Some(s.d));
    assert_eq!(s.find(ON_E), Some(s.g), "the top-level g lies over e");
    assert_eq!(s.find(ON_G), Some(s.g));
    assert_eq!(s.find(ON_BACKGROUND), None);
}

#[test]
fn hidden_nodes_are_never_found() {
    let mut s = scene();
    s.ui.get_mut::<UiCanvas>(s.d).visible = false;
    assert_eq!(s.find(ON_D), Some(s.b));
    s.ui.get_mut::<UiCanvas>(s.b).visible = false;
    assert_eq!(s.find(ON_B), Some(s.a));
}

#[test]
fn a_node_is_found_where_its_parents_transform_puts_it() {
    let mut s = scene();
    let root = s.ui.root;
    s.ui.registry().attach(s.c, root, None).unwrap();
    set_position(s.ui.registry(), s.c, [50.0, 50.0], false).unwrap();
    s.ui.step();
    assert_eq!(s.find([65.0, 65.0]), Some(s.d));
}

#[test]
fn a_node_clipping_its_contents_hides_its_children_outside_it() {
    let mut s = scene();
    let beyond_b = [ON_D[0] + 20.0, ON_D[1] + 20.0];
    assert_eq!(s.find(beyond_b), Some(s.d));
    s.ui.get_mut::<UiCanvas>(s.b).clip_contents = true;
    assert_eq!(s.find(ON_D), Some(s.d));
    assert_eq!(s.find(beyond_b), None);
}

#[test]
fn a_top_level_node_is_placed_against_the_root_not_its_parent() {
    let mut s = scene();
    let beyond_b = [ON_D[0] + 20.0, ON_D[1] + 20.0];
    assert_eq!(s.find(beyond_b), Some(s.d));
    s.ui.get_mut::<UiNode>(s.d).flags |= NODE_TOP_LEVEL;
    s.ui.step();
    assert_eq!(s.find(beyond_b), None);
    assert_eq!(s.find(ON_B), Some(s.d));
}

#[test]
fn a_left_click_focuses_the_clicked_node() {
    let mut s = scene();
    assert_eq!(s.focus(), None);
    s.press(ON_A, Left);
    assert_eq!(s.focus(), Some(s.a));
    s.release(ON_A, Left);
}

#[test]
fn a_left_click_takes_the_focus_from_another_node() {
    let mut s = scene();
    grab_focus(s.ui.registry(), s.a).unwrap();
    assert_eq!(s.focus(), Some(s.a));
    s.press(ON_D, Left);
    assert_eq!(s.focus(), Some(s.d));
    s.release(ON_D, Left);
}

#[test]
fn a_top_level_node_takes_focus_where_it_lies() {
    let mut s = scene();
    s.press([15.0, 105.0], Left);
    assert_eq!(s.focus(), Some(s.g));
    s.release([15.0, 105.0], Left);
}

#[test]
fn a_click_on_the_background_changes_no_focus() {
    let mut s = scene();
    s.press(ON_BACKGROUND, Left);
    assert_eq!(s.focus(), None);
    s.release(ON_BACKGROUND, Left);
    grab_focus(s.ui.registry(), s.a).unwrap();
    s.press(ON_BACKGROUND, Left);
    s.release(ON_BACKGROUND, Left);
    assert_eq!(s.focus(), Some(s.a));
}

#[test]
fn a_press_while_another_button_is_held_steals_no_focus() {
    let mut s = scene();
    s.press(ON_A, Left);
    assert_eq!(s.focus(), Some(s.a));
    s.press(ON_B, Right);
    assert_eq!(s.focus(), Some(s.a));
    s.release(ON_B, Right);
    s.release(ON_B, Left);
    assert_eq!(s.focus(), Some(s.a));
}

#[test]
fn a_left_press_focuses_while_a_button_held_over_the_background_is_down() {
    let mut s = scene();
    s.press(ON_BACKGROUND, Right);
    assert_eq!(s.focus(), None);
    s.press(ON_A, Left);
    assert_eq!(s.focus(), Some(s.a));
    s.release(ON_A, Left);
    assert_eq!(s.focus(), Some(s.a));
    s.press(ON_B, Left);
    assert_eq!(s.focus(), Some(s.b));
    s.release(ON_D, Left);
    s.release(ON_D, Right);
    assert_eq!(s.focus(), Some(s.b));
}

#[test]
fn a_node_ignoring_the_mouse_takes_no_focus_from_a_click() {
    let mut s = scene();
    grab_focus(s.ui.registry(), s.d).unwrap();
    s.filter(s.d, MOUSE_IGNORE);
    assert_eq!(s.focus(), Some(s.d));
    s.press(ON_D, Left);
    assert_eq!(s.focus(), Some(s.b));
    s.release(ON_D, Left);
}

#[test]
fn the_right_button_takes_no_focus() {
    let mut s = scene();
    grab_focus(s.ui.registry(), s.a).unwrap();
    s.press(ON_D, Right);
    s.release(ON_D, Right);
    assert_eq!(s.focus(), Some(s.a));
}

#[test]
fn a_node_without_click_focus_takes_no_focus() {
    let mut s = scene();
    s.ui.get_mut::<UiFocus>(s.g).mode = FOCUS_NONE;
    s.press(ON_G, Left);
    s.release(ON_G, Left);
    assert_eq!(s.focus(), None);
    s.ui.get_mut::<UiFocus>(s.g).mode = FOCUS_CLICK;
    s.press(ON_G, Left);
    s.release(ON_G, Left);
    assert_eq!(s.focus(), Some(s.g));
}

#[test]
fn focus_changed_is_emitted_only_when_the_owner_changes() {
    let mut s = scene();
    let root = s.ui.root;
    s.ui.click(ON_A);
    let changed: Vec<_> =
        s.ui.events()
            .into_iter()
            .filter(|(ev, _)| s.ui.kind_name(ev.kind) == "focus_changed")
            .map(|(ev, _)| (ev.source, ev.item))
            .collect();
    assert_eq!(changed, [(Some(root), Some(s.a))]);
    s.ui.click(ON_A);
    assert_eq!(s.focus(), Some(s.a));
    assert_events!(s.ui, "focus_changed", []);
}

#[test]
fn focus_moves_with_exit_then_change_then_enter() {
    let mut s = scene();
    let root = s.ui.root;
    s.ui.click(ON_A);
    s.ui.events();
    s.ui.click(ON_B);
    assert_events!(
        s.ui,
        [
            ("focus_exited", s.a),
            ("focus_changed", root),
            ("focus_entered", s.b)
        ]
    );
}

#[test]
fn an_unfocusable_node_passing_the_mouse_hands_focus_to_its_parent() {
    let mut s = scene();
    s.ui.get_mut::<UiFocus>(s.d).mode = FOCUS_NONE;
    s.filter(s.d, MOUSE_PASS);
    let beyond_b = [ON_D[0] + 20.0, ON_D[1] + 20.0];
    s.press(beyond_b, Left);
    assert_eq!(s.focus(), Some(s.b));
    s.release(beyond_b, Left);

    // A child of the root hands focus to nothing.
    s.ui.get_mut::<UiFocus>(s.a).mode = FOCUS_NONE;
    s.filter(s.a, MOUSE_PASS);
    s.ui.click(ON_A);
    assert_eq!(s.focus(), Some(s.b));
}

#[test]
fn a_top_level_node_stops_focus_going_up() {
    let mut s = scene();
    s.ui.get_mut::<UiFocus>(s.d).mode = FOCUS_NONE;
    s.filter(s.d, MOUSE_PASS);
    s.ui.get_mut::<UiNode>(s.c).flags |= NODE_TOP_LEVEL;
    s.ui.step();
    s.ui.click(ON_B);
    assert_eq!(s.focus(), None);
    s.ui.get_mut::<UiFocus>(s.d).mode = FOCUS_CLICK;
    s.ui.click(ON_B);
    assert_eq!(s.focus(), Some(s.d));
}

/// The (source, input kind) of each logged `input` event.
fn inputs(ui: &mut UiTestApp) -> Vec<(Entity, u32)> {
    let evs = ui.events();
    let evs = evs
        .into_iter()
        .filter(|(ev, _)| ui.kind_name(ev.kind) == "input");
    evs.map(|(ev, _)| (ev.source.unwrap(), ev.i[0] as u32))
        .collect()
}

#[test]
fn a_disabled_subtree_receives_no_buttons() {
    let mut s = scene();
    s.ui.registry().insert(s.a, (UiInputLog {},));
    s.ui.get_mut::<UiMouse>(s.a).behavior_recursive = MOUSE_BEHAVIOR_DISABLED;
    s.ui.click(ON_A);
    assert_eq!(inputs(&mut s.ui), []);
    s.ui.get_mut::<UiMouse>(s.a).behavior_recursive = MOUSE_BEHAVIOR_ENABLED;
    s.ui.click(ON_A);
    let button = luna_platform_module::INPUT_MOUSE_BUTTON;
    assert_eq!(inputs(&mut s.ui), [(s.a, button), (s.a, button)]);
}

const IN: (bool, bool) = (true, false);
const SELF: (bool, bool) = (true, true);
const OUT: (bool, bool) = (false, false);

impl Scene {
    fn hover(&self, e: Entity) -> (bool, bool) {
        self.ui.hovered(e)
    }

    fn moved(&mut self, at: [f32; 2]) {
        self.ui.mouse_motion(at);
    }

    /// The `mouse_entered` and `mouse_exited` events since the last call, in order.
    fn crossings(&mut self) -> Vec<(String, Entity)> {
        self.ui.take(&["mouse_entered", "mouse_exited"])
    }
}

fn entered(e: Entity) -> (String, Entity) {
    ("mouse_entered".into(), e)
}

fn exited(e: Entity) -> (String, Entity) {
    ("mouse_exited".into(), e)
}

#[test]
fn moving_the_mouse_changes_the_hovered_node() {
    let mut s = scene();
    s.moved(ON_BACKGROUND);
    assert_eq!(s.hover(s.a), OUT);
    s.moved(ON_A);
    assert_eq!(s.hover(s.a), SELF);
    s.moved([ON_A[0] + 1.0, ON_A[1] + 1.0]);
    assert_eq!(s.hover(s.a), SELF);
    s.moved(ON_D);
    assert_eq!(s.hover(s.a), OUT);
    assert_eq!(s.hover(s.d), SELF);
    s.moved(ON_BACKGROUND);
    assert_eq!(s.hover(s.d), OUT);
    assert_eq!(
        s.crossings(),
        [entered(s.a), exited(s.a), entered(s.d), exited(s.d)]
    );
}

#[test]
fn a_disabled_mouse_behavior_turns_hover_off_for_the_subtree() {
    let mut s = scene();
    s.filter(s.i, MOUSE_PASS);
    let behave = |s: &mut Scene, h: u8, i: u8, hovered: (bool, bool)| {
        s.ui.get_mut::<UiMouse>(s.h).behavior_recursive = h;
        s.ui.get_mut::<UiMouse>(s.i).behavior_recursive = i;
        s.moved(ON_I);
        assert_eq!(s.hover(s.i), hovered, "h {h}, i {i}");
    };
    behave(
        &mut s,
        MOUSE_BEHAVIOR_INHERITED,
        MOUSE_BEHAVIOR_INHERITED,
        SELF,
    );
    behave(
        &mut s,
        MOUSE_BEHAVIOR_ENABLED,
        MOUSE_BEHAVIOR_INHERITED,
        SELF,
    );
    behave(
        &mut s,
        MOUSE_BEHAVIOR_DISABLED,
        MOUSE_BEHAVIOR_INHERITED,
        OUT,
    );
    behave(
        &mut s,
        MOUSE_BEHAVIOR_DISABLED,
        MOUSE_BEHAVIOR_ENABLED,
        SELF,
    );
    behave(&mut s, MOUSE_BEHAVIOR_ENABLED, MOUSE_BEHAVIOR_DISABLED, OUT);
}

#[test]
fn hover_reaches_the_ancestors_a_passing_node_lets_through() {
    let mut s = scene();
    s.filter(s.d, MOUSE_PASS);
    s.filter(s.g, MOUSE_PASS);
    s.moved(ON_BACKGROUND);
    assert_eq!((s.hover(s.b), s.hover(s.d)), (OUT, OUT));

    // b is over d too: only a node ignoring the mouse lies between them.
    s.moved(ON_D);
    assert_eq!((s.hover(s.b), s.hover(s.d)), (IN, SELF));
    s.moved(ON_BACKGROUND);
    assert_eq!((s.hover(s.b), s.hover(s.d)), (OUT, OUT));
    assert_eq!(
        s.crossings(),
        [entered(s.b), entered(s.d), exited(s.d), exited(s.b)]
    );

    // e is not over the top-level g.
    s.moved(ON_G);
    assert_eq!((s.hover(s.e), s.hover(s.g)), (OUT, SELF));
    s.moved(ON_BACKGROUND);
    assert_eq!((s.hover(s.e), s.hover(s.g)), (OUT, OUT));
    assert_eq!(s.crossings(), [entered(s.g), exited(s.g)]);
}

#[test]
fn moving_into_a_child_and_back_keeps_the_parent_hovered() {
    let mut s = scene();
    s.filter(s.j, MOUSE_PASS);
    s.moved(ON_BACKGROUND);
    assert_eq!((s.hover(s.i), s.hover(s.j)), (OUT, OUT));
    s.moved(ON_I);
    assert_eq!((s.hover(s.i), s.hover(s.j)), (SELF, OUT));
    assert_eq!(s.crossings(), [entered(s.i)]);
    s.moved(ON_J);
    assert_eq!((s.hover(s.i), s.hover(s.j)), (IN, SELF));
    assert_eq!(s.crossings(), [entered(s.j)]);
    s.moved(ON_I);
    assert_eq!((s.hover(s.i), s.hover(s.j)), (SELF, OUT));
    assert_eq!(s.crossings(), [exited(s.j)]);
    s.moved(ON_BACKGROUND);
    assert_eq!((s.hover(s.i), s.hover(s.j)), (OUT, OUT));
    assert_eq!(s.crossings(), [exited(s.i)]);
}

#[test]
fn a_top_level_node_ends_the_hover_chain() {
    let mut s = scene();
    for top in [s.c, s.i] {
        s.ui.get_mut::<UiNode>(top).flags |= NODE_TOP_LEVEL;
    }
    set_position(s.ui.registry(), s.c, [10.0, 10.0], false).unwrap();
    set_position(s.ui.registry(), s.i, [10.0, 120.0], false).unwrap();
    for pass in [s.d, s.i, s.j] {
        s.filter(pass, MOUSE_PASS);
    }
    s.ui.step();
    s.moved(ON_BACKGROUND);
    s.moved(ON_D);
    assert_eq!((s.hover(s.b), s.hover(s.d)), (OUT, SELF));
    s.moved(ON_BACKGROUND);
    assert_eq!((s.hover(s.b), s.hover(s.d)), (OUT, OUT));
    s.moved(ON_J);
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [OUT, IN, SELF]);
    s.moved(ON_BACKGROUND);
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [OUT; 3]);
    assert_eq!(
        s.crossings(),
        [
            entered(s.d),
            exited(s.d),
            entered(s.i),
            entered(s.j),
            exited(s.j),
            exited(s.i)
        ]
    );
}

#[test]
fn a_node_stopping_the_mouse_ends_the_hover_chain() {
    let mut s = scene();
    s.filter(s.j, MOUSE_PASS);
    s.moved(ON_BACKGROUND);
    s.moved(ON_J);
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [OUT, IN, SELF]);
    s.moved(ON_BACKGROUND);
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [OUT; 3]);
}

#[test]
fn a_node_ignoring_the_mouse_is_left_out_of_the_hover_chain() {
    let mut s = scene();
    s.filter(s.i, MOUSE_IGNORE);
    s.filter(s.j, MOUSE_PASS);
    s.moved(ON_BACKGROUND);
    s.moved(ON_J);
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, OUT, SELF]);
    s.moved(ON_BACKGROUND);
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [OUT; 3]);
    assert_eq!(
        s.crossings(),
        [entered(s.h), entered(s.j), exited(s.j), exited(s.h)]
    );
}

#[test]
fn turning_top_level_on_and_off_rebuilds_the_hover_chain_in_place() {
    let mut s = scene();
    for pass in [s.d, s.i, s.j] {
        s.filter(pass, MOUSE_PASS);
    }
    s.moved(ON_D);
    assert_eq!((s.hover(s.b), s.hover(s.d)), (IN, SELF));

    s.ui.get_mut::<UiNode>(s.c).flags |= NODE_TOP_LEVEL;
    s.ui.step();
    assert_eq!((s.hover(s.b), s.hover(s.d)), (OUT, SELF));
    s.ui.get_mut::<UiNode>(s.c).flags &= !NODE_TOP_LEVEL;
    s.ui.step();
    assert_eq!((s.hover(s.b), s.hover(s.d)), (IN, SELF));
    s.crossings();

    s.moved(ON_J);
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, IN, SELF]);
    assert_eq!(
        s.crossings(),
        [
            exited(s.d),
            exited(s.b),
            entered(s.h),
            entered(s.i),
            entered(s.j)
        ]
    );
    s.ui.get_mut::<UiNode>(s.i).flags |= NODE_TOP_LEVEL;
    s.ui.step();
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [OUT, IN, SELF]);
    assert_eq!(s.crossings(), [exited(s.h)]);
    s.ui.get_mut::<UiNode>(s.i).flags &= !NODE_TOP_LEVEL;
    s.ui.step();
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, IN, SELF]);
    assert_eq!(s.crossings(), [entered(s.h)]);
}

#[test]
fn a_parent_turning_to_stop_ends_the_hover_chain_in_place() {
    let mut s = scene();
    s.filter(s.i, MOUSE_PASS);
    s.filter(s.j, MOUSE_PASS);
    s.moved(ON_J);
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, IN, SELF]);
    s.crossings();
    s.filter(s.i, MOUSE_STOP);
    s.ui.step();
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [OUT, IN, SELF]);
    assert_eq!(s.crossings(), [exited(s.h)]);
    s.filter(s.i, MOUSE_PASS);
    s.ui.step();
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, IN, SELF]);
    assert_eq!(s.crossings(), [entered(s.h)]);
}

#[test]
fn a_node_turning_to_ignore_leaves_the_hover_chain_in_place() {
    let mut s = scene();
    s.filter(s.i, MOUSE_PASS);
    s.filter(s.j, MOUSE_PASS);
    s.moved(ON_J);
    s.crossings();
    s.filter(s.i, MOUSE_IGNORE);
    s.ui.step();
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, OUT, SELF]);
    assert_eq!(s.crossings(), [exited(s.i)]);
    s.filter(s.i, MOUSE_PASS);
    s.ui.step();
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, IN, SELF]);
    assert_eq!(s.crossings(), [entered(s.i)]);

    // The hovered node itself: the pointer has to move for its parent to become hovered.
    s.filter(s.j, MOUSE_IGNORE);
    s.moved(ON_J);
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, SELF, OUT]);
    assert_eq!(s.crossings(), [exited(s.j)]);
    s.filter(s.j, MOUSE_PASS);
    s.moved(ON_J);
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, IN, SELF]);
    assert_eq!(s.crossings(), [entered(s.j)]);
}

#[test]
fn removing_the_hovered_node_takes_it_and_its_children_out_of_the_chain() {
    let mut s = scene();
    s.filter(s.i, MOUSE_PASS);
    s.filter(s.j, MOUSE_PASS);
    s.moved(ON_J);
    s.crossings();
    s.ui.registry().detach(s.i).unwrap();
    s.ui.step();
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, OUT, OUT]);
    assert_eq!(s.crossings(), [exited(s.j), exited(s.i)]);
    s.ui.registry().attach(s.i, s.h, None).unwrap();
    s.ui.step();
    s.moved(ON_J);
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, IN, SELF]);
    assert_eq!(s.crossings(), [entered(s.i), entered(s.j)]);
}

#[test]
fn hiding_the_hovered_node_takes_it_and_its_children_out_of_the_chain() {
    let mut s = scene();
    s.filter(s.i, MOUSE_PASS);
    s.filter(s.j, MOUSE_PASS);
    s.moved(ON_J);
    s.crossings();
    s.ui.get_mut::<UiCanvas>(s.i).visible = false;
    s.ui.step();
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, OUT, OUT]);
    assert_eq!(s.crossings(), [exited(s.j), exited(s.i)]);
    s.ui.get_mut::<UiCanvas>(s.i).visible = true;
    s.ui.step();
    s.moved(ON_J);
    assert_eq!([s.hover(s.h), s.hover(s.i), s.hover(s.j)], [IN, IN, SELF]);
    assert_eq!(s.crossings(), [entered(s.i), entered(s.j)]);
}

#[test]
fn the_root_reports_the_pointer_leaving_and_entering_the_window() {
    let mut s = scene();
    let root = s.ui.root;
    s.moved(ON_OUTSIDE);
    assert_events!(s.ui, "window_mouse_entered", []);
    assert_events!(s.ui, "window_mouse_exited", [root]);
    s.moved(ON_A);
    assert_events!(s.ui, "window_mouse_entered", [root]);
    assert_events!(s.ui, "window_mouse_exited", []);
    s.ui.pointer_left();
    assert_events!(s.ui, "window_mouse_exited", [root]);
    assert_eq!(s.hover(s.a), OUT, "leaving drops the hover chain");
}

#[test]
fn a_disabled_subtree_receives_no_motion() {
    let mut s = scene();
    s.ui.registry().insert(s.a, (UiInputLog {},));
    s.ui.get_mut::<UiMouse>(s.a).behavior_recursive = MOUSE_BEHAVIOR_DISABLED;
    s.moved(ON_A);
    assert_eq!(inputs(&mut s.ui), []);
    s.ui.get_mut::<UiMouse>(s.a).behavior_recursive = MOUSE_BEHAVIOR_ENABLED;
    s.moved(ON_A);
    let moved = luna_platform_module::INPUT_POINTER_MOVED;
    assert_eq!(inputs(&mut s.ui), [(s.a, moved)]);
}
