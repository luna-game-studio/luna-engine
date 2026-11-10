//! Drag and drop: the drag state machine, typed payloads, drop targets, the preview and
//! cancelling, with Godot's expected results.

use luna_ecs::Entity;
use luna_platform::MouseButton::{Left, Middle, Right};
use luna_platform_module::{PLATFORM, PointerCursor};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// The scene of Godot's viewport input tests, with `a` a drag source of kind `item` (payload
/// `Drag Data`) and `d` a target of `item` payloads on its left half:
///
/// - root
///   - a (0, 0, 30 × 30)
///   - b (10, 10, 30 × 30)
///     - c (a transform-only node: ignores the mouse, no size)
///       - d (10, 10, 30 × 30)
///   - e (10, 100, 10 × 10)
///     - g (top level at 10, 100, 10 × 10)
struct Scene {
    ui: UiTestApp,
    a: Entity,
    d: Entity,
    g: Entity,
    item: u32,
}

const ON_A: [f32; 2] = [5.0, 5.0];
const ON_D: [f32; 2] = [25.0, 25.0];
const ON_G: [f32; 2] = [15.0, 105.0];
const ON_BACKGROUND: [f32; 2] = [500.0, 500.0];
const ON_OUTSIDE: [f32; 2] = [-1.0, -1.0];
/// The smallest movement that starts a drag at the default threshold of 10.
const MIN_GRAB: f32 = 11.0;

fn add(ui: &mut UiTestApp, parent: Entity, at: [f32; 2], size: [f32; 2]) -> Entity {
    let e = ui.spawn("control", parent);
    set_position(ui.registry(), e, at, false).unwrap();
    set_size(ui.registry(), e, size, false).unwrap();
    e
}

fn scene() -> Scene {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let item = ui.registry().intern("item").0;
    let a = add(&mut ui, root, [0.0, 0.0], [30.0, 30.0]);
    source(&mut ui, a, item, b"Drag Data");
    let b = add(&mut ui, root, [10.0, 10.0], [30.0, 30.0]);
    let c = ui.spawn("control", b);
    ui.get_mut::<UiMouse>(c).filter = MOUSE_IGNORE;
    let d = add(&mut ui, c, [10.0, 10.0], [30.0, 30.0]);
    target(&mut ui, d, item, [0.0, 0.0, 15.0, 30.0]);
    let e = add(&mut ui, root, [10.0, 100.0], [10.0, 10.0]);
    let g = ui.spawn("control", e);
    ui.get_mut::<UiNode>(g).flags |= NODE_TOP_LEVEL;
    set_position(ui.registry(), g, [10.0, 100.0], false).unwrap();
    set_size(ui.registry(), g, [10.0, 10.0], false).unwrap();
    ui.step();
    ui.events();
    Scene { ui, a, d, g, item }
}

fn source(ui: &mut UiTestApp, e: Entity, kind: u32, payload: &[u8]) {
    ui.registry().insert(
        e,
        (UiDragSource {
            kind,
            preview: None,
        },),
    );
    let blob = ui.registry().register_blob(DRAG_DATA);
    ui.registry().set_blob(e, blob, payload.to_vec());
}

fn target(ui: &mut UiTestApp, e: Entity, kind: u32, area: [f32; 4]) {
    ui.registry().insert(
        e,
        (UiDropTarget {
            kinds: [kind, 0, 0, 0],
            area,
        },),
    );
}

fn plus(p: [f32; 2], dx: f32, dy: f32) -> [f32; 2] {
    [p[0] + dx, p[1] + dy]
}

impl Scene {
    fn drag(&mut self) -> UiDrag {
        let s = settings_entity(self.ui.registry()).unwrap();
        self.ui.get::<UiDrag>(s)
    }

    fn dragging(&mut self) -> bool {
        self.drag().dragging
    }

    fn successful(&mut self) -> bool {
        self.drag().successful
    }

    fn press(&mut self, at: [f32; 2]) {
        self.ui.mouse_button(at, Left, true);
    }

    fn release(&mut self, at: [f32; 2]) {
        self.ui.mouse_button(at, Left, false);
    }
}

#[test]
fn a_drag_starts_only_when_the_pointer_moves_past_the_threshold() {
    let mut s = scene();
    s.press(ON_A);
    assert!(!s.dragging());
    s.ui.mouse_motion(plus(ON_A, 0.0, MIN_GRAB - 1.0));
    assert!(!s.dragging(), "10 px do not start a drag");
    s.ui.mouse_motion(plus(ON_A, 0.0, MIN_GRAB));
    assert!(s.dragging(), "11 px start a drag");
}

const ARROW: u32 = 0;
const CAN_DROP: u32 = 7;
const FORBIDDEN: u32 = 8;

impl Scene {
    fn cursor(&mut self) -> u32 {
        let platform = self.ui.registry().find_singleton(PLATFORM).unwrap();
        self.ui.get::<PointerCursor>(platform).shape
    }

    /// Presses on `at` and moves just far enough right to start a drag.
    fn start_drag(&mut self, at: [f32; 2]) {
        self.press(at);
        self.ui.mouse_motion(plus(at, MIN_GRAB, 0.0));
        assert!(self.dragging());
    }

    /// The events of `kind` since the last call: (source, other, i0, payload).
    fn take(&mut self, kind: &str) -> Vec<(Entity, Option<Entity>, i64, String)> {
        let evs = self.ui.events();
        let evs = evs
            .into_iter()
            .filter(|(ev, _)| self.ui.kind_name(ev.kind) == kind);
        evs.map(|(ev, p)| {
            let text = String::from_utf8(p.to_vec()).unwrap();
            (ev.source.unwrap(), ev.other, ev.i[0], text)
        })
        .collect()
    }
}

#[test]
fn a_drop_on_a_target_that_takes_the_payload_succeeds() {
    let mut s = scene();
    s.start_drag(ON_A);
    s.ui.mouse_motion(ON_D);
    assert_eq!(s.cursor(), CAN_DROP);
    assert!(s.dragging());
    assert!(!s.successful());
    s.ui.events();
    s.release(ON_D);
    assert!(!s.dragging());
    assert!(s.successful());
    let (a, d) = (s.a, s.d);
    assert_eq!(
        s.take("dropped"),
        [(d, Some(a), 0, "Drag Data".to_string())]
    );
}

#[test]
fn a_drop_on_a_node_that_takes_nothing_there_fails() {
    let mut s = scene();
    s.press(ON_A);
    s.ui.mouse_motion(plus(ON_A, 0.0, MIN_GRAB - 1.0));
    assert!(!s.dragging());
    s.ui.mouse_motion(plus(ON_A, 0.0, MIN_GRAB));
    assert!(s.dragging());
    s.ui.mouse_motion(ON_A);
    assert_eq!(s.cursor(), FORBIDDEN, "a is no drop target");
    let right_half_of_d = plus(ON_D, 20.0, 0.0);
    s.ui.mouse_motion(right_half_of_d);
    assert_eq!(s.cursor(), FORBIDDEN, "d takes drops on its left half only");
    assert!(s.dragging());
    s.ui.events();
    s.release(right_half_of_d);
    assert!(!s.dragging());
    assert!(!s.successful());
    assert_eq!(s.take("dropped"), []);
}

#[test]
fn a_drop_on_the_background_fails() {
    let mut s = scene();
    s.press(ON_A);
    s.ui.mouse_motion(plus(ON_A, MIN_GRAB - 1.0, 0.0));
    assert!(!s.dragging());
    s.ui.mouse_motion(plus(ON_A, MIN_GRAB, 0.0));
    assert!(s.dragging());
    s.ui.mouse_motion(ON_BACKGROUND);
    assert_eq!(s.cursor(), ARROW);
    assert!(s.dragging());
    s.release(ON_BACKGROUND);
    assert!(!s.dragging());
    assert!(!s.successful());
}

#[test]
fn a_drop_outside_the_window_fails() {
    let mut s = scene();
    s.start_drag(ON_A);
    s.ui.mouse_motion(ON_D);
    assert_eq!(s.cursor(), CAN_DROP);
    s.ui.mouse_motion(ON_OUTSIDE);
    assert!(s.dragging());
    s.release(ON_OUTSIDE);
    assert!(!s.dragging());
    assert!(!s.successful());
}

#[test]
fn only_the_left_button_drags() {
    let mut s = scene();
    s.ui.mouse_button(ON_A, Middle, true);
    assert!(!s.dragging());
    s.ui.mouse_motion(plus(ON_A, MIN_GRAB, 0.0));
    assert!(!s.dragging());
    s.ui.mouse_button(ON_A, Middle, false);
}

#[test]
fn the_source_never_sees_the_release_of_its_drag() {
    let mut s = scene();
    let a = s.a;
    s.ui.registry().insert(a, (UiInputLog {},));
    s.start_drag(ON_A);
    s.ui.events();
    s.release(ON_D);
    let inputs: Vec<_> = s.take("input").into_iter().filter(|e| e.0 == a).collect();
    assert_eq!(inputs, [], "a sees neither the move to d nor the release");
}

#[test]
fn a_drag_begins_and_ends_with_events_from_its_source() {
    let mut s = scene();
    let a = s.a;
    s.press(ON_A);
    s.ui.mouse_motion(plus(ON_A, MIN_GRAB, 0.0));
    assert_eq!(s.take("drag_begin"), [(a, None, 0, "item".to_string())]);
    s.release(ON_D);
    assert_eq!(s.take("drag_end"), [(a, None, 1, String::new())]);
}

/// The scene with a node of 10 × 10 at (0, 5) inside each of a and d, under a transform-only
/// node: `aaa` and `ddd`.
struct Nested {
    s: Scene,
    aaa: Entity,
    ddd: Entity,
}

const ON_AAA: [f32; 2] = [3.0, 7.0];
const ON_DDD: [f32; 2] = [23.0, 27.0];

fn nested() -> Nested {
    let mut s = scene();
    let (a, d) = (s.a, s.d);
    let inner = |ui: &mut UiTestApp, parent: Entity| {
        let link = ui.spawn("control", parent);
        ui.get_mut::<UiMouse>(link).filter = MOUSE_IGNORE;
        add(ui, link, [0.0, 5.0], [10.0, 10.0])
    };
    let aaa = inner(&mut s.ui, a);
    let ddd = inner(&mut s.ui, d);
    s.ui.step();
    s.ui.events();
    Nested { s, aaa, ddd }
}

impl Nested {
    fn filter(&mut self, e: Entity, filter: u8) {
        self.s.ui.get_mut::<UiMouse>(e).filter = filter;
    }

    fn top_level(&mut self, e: Entity, at: [f32; 2]) {
        self.s.ui.get_mut::<UiNode>(e).flags |= NODE_TOP_LEVEL;
        set_position(self.s.ui.registry(), e, at, false).unwrap();
        self.s.ui.step();
    }
}

#[test]
fn a_drag_and_a_drop_reach_the_parents_of_passing_nodes() {
    let mut n = nested();
    let (aaa, ddd) = (n.aaa, n.ddd);
    n.filter(aaa, MOUSE_PASS);
    n.filter(ddd, MOUSE_PASS);
    let s = &mut n.s;
    s.press(ON_AAA);
    assert!(!s.dragging());
    s.ui.mouse_motion(plus(ON_AAA, 0.0, MIN_GRAB));
    assert!(s.dragging(), "aaa passes the drag to a");
    s.ui.mouse_motion(ON_DDD);
    assert!(s.dragging());
    assert!(!s.successful());
    s.release(ON_DDD);
    assert!(!s.dragging());
    assert!(s.successful(), "ddd passes the drop to d");
}

#[test]
fn a_top_level_node_stops_the_search_for_a_drag_source() {
    let mut n = nested();
    let aaa = n.aaa;
    n.filter(aaa, MOUSE_PASS);
    n.top_level(aaa, [0.0, 5.0]);
    let s = &mut n.s;
    s.press(ON_AAA);
    assert!(!s.dragging());
    s.ui.mouse_motion(plus(ON_AAA, 0.0, MIN_GRAB));
    assert!(!s.dragging());
    s.release(ON_BACKGROUND);
}

#[test]
fn a_top_level_node_stops_the_search_for_a_drop_target() {
    let mut n = nested();
    let (aaa, ddd) = (n.aaa, n.ddd);
    n.filter(aaa, MOUSE_PASS);
    n.filter(ddd, MOUSE_PASS);
    n.top_level(ddd, [30.0, 100.0]);
    let s = &mut n.s;
    s.press(ON_AAA);
    assert!(!s.dragging());
    s.ui.mouse_motion(plus(ON_AAA, 0.0, MIN_GRAB));
    assert!(s.dragging());
    s.ui.mouse_motion([35.0, 105.0]);
    assert!(s.dragging());
    s.release([35.0, 105.0]);
    assert!(!s.dragging());
    assert!(!s.successful());
}

#[test]
fn a_node_outside_the_parents_tree_starts_no_drag() {
    // Godot's control under a plain node is a top-level node here.
    let mut s = scene();
    let g = s.g;
    s.ui.get_mut::<UiMouse>(g).filter = MOUSE_PASS;
    s.press(ON_G);
    s.ui.mouse_motion(plus(ON_G, 0.0, MIN_GRAB));
    assert!(!s.dragging());
    s.release(ON_BACKGROUND);
}

#[test]
fn a_drop_on_a_node_outside_the_parents_tree_ends_the_drag() {
    let mut n = nested();
    let g = n.s.g;
    let s = &mut n.s;
    s.ui.get_mut::<UiMouse>(g).filter = MOUSE_PASS;
    s.press(plus(ON_A, -1.0, -1.0));
    s.ui.mouse_motion(plus(ON_A, 0.0, MIN_GRAB));
    assert!(s.dragging());
    s.ui.mouse_motion(ON_G);
    s.release(ON_G);
    assert!(!s.dragging());
    assert!(!s.successful());
}

#[test]
fn a_forced_drag_drops_on_the_next_left_press_and_a_right_press_cancels_it() {
    let mut s = scene();
    let (a, item) = (s.a, s.item);
    s.ui.mouse_motion(ON_BACKGROUND);
    assert!(!s.dragging());
    force_drag(s.ui.registry(), a, item, None).unwrap();
    assert!(s.dragging());

    s.ui.mouse_motion(ON_D);
    s.ui.mouse_button(ON_D, Middle, true);
    s.ui.mouse_button(ON_A, Middle, false);
    assert!(s.dragging(), "only the left button drops");

    s.press(ON_D);
    assert!(!s.dragging());
    assert!(s.successful());
    s.release(ON_D);

    force_drag(s.ui.registry(), a, item, None).unwrap();
    assert!(s.dragging());
    s.ui.mouse_button(ON_D, Right, true);
    assert!(!s.dragging());
    assert!(!s.successful());
    s.ui.mouse_button(ON_A, Right, false);
}

#[test]
fn cancelling_a_drag_ends_it_without_a_drop() {
    let mut s = scene();
    s.start_drag(ON_A);
    s.ui.mouse_motion(ON_D);
    s.ui.events();
    cancel_drag(s.ui.registry());
    assert!(!s.dragging());
    assert!(!s.successful());
    let a = s.a;
    assert_eq!(s.take("drag_end"), [(a, None, 0, String::new())]);
    s.release(ON_D);
    assert_eq!(s.take("dropped"), []);
}

#[test]
fn a_second_drag_cannot_be_forced_while_one_is_in_progress() {
    let mut s = scene();
    let (a, item) = (s.a, s.item);
    force_drag(s.ui.registry(), a, item, None).unwrap();
    assert!(force_drag(s.ui.registry(), a, item, None).is_err());
}

#[test]
fn the_preview_follows_the_pointer_above_every_root_and_is_never_hit() {
    let mut s = scene();
    let a = s.a;
    let preview = spawn(s.ui.registry(), "control", None).unwrap();
    set_size(s.ui.registry(), preview, [40.0, 40.0], false).unwrap();
    s.ui.get_mut::<UiDragSource>(a).preview = Some(preview);
    let main = s.ui.root;

    s.start_drag(ON_A);
    let layer = tree::parent(s.ui.registry(), preview).expect("the preview is shown");
    assert_ne!(layer, main);
    assert!(s.ui.get::<UiRoot>(layer).layer > s.ui.get::<UiRoot>(main).layer);
    assert_eq!(screen_root(s.ui.registry()), Some(main));

    s.ui.mouse_motion(ON_D);
    s.ui.step();
    assert_eq!(s.ui.get::<UiGlobal>(preview).xform[4..], ON_D);
    assert_eq!(find_control(s.ui.registry(), ON_D), Some(s.d));
    assert_eq!(s.cursor(), CAN_DROP, "the preview hides no target");

    s.release(ON_D);
    assert_eq!(
        tree::parent(s.ui.registry(), preview),
        None,
        "hidden after the drop"
    );
    assert!(s.ui.registry().contains(preview), "kept for the next drag");
}

/// The scene plus a second screen root on a higher layer holding a source of `item` at
/// (210, 60, 10 × 10) and a target of `item` at (230, 80, 20 × 20) (Godot's drags between
/// viewports).
struct TwoRoots {
    s: Scene,
    other_source: Entity,
    other_target: Entity,
}

const ON_OTHER_SOURCE: [f32; 2] = [215.0, 65.0];
const ON_OTHER_TARGET: [f32; 2] = [235.0, 85.0];

fn two_roots() -> TwoRoots {
    let mut s = scene();
    let item = s.item;
    let other = spawn_root(s.ui.registry(), ROOT_SCREEN, [1920.0, 1080.0]);
    s.ui.get_mut::<UiRoot>(other).layer = 1;
    let other_source = add(&mut s.ui, other, [210.0, 60.0], [10.0, 10.0]);
    source(&mut s.ui, other_source, item, b"Drag Data");
    let other_target = add(&mut s.ui, other, [230.0, 80.0], [20.0, 20.0]);
    target(&mut s.ui, other_target, item, [0.0; 4]);
    s.ui.step();
    s.ui.events();
    TwoRoots {
        s,
        other_source,
        other_target,
    }
}

#[test]
fn a_drag_drops_on_a_target_in_another_root() {
    let mut t = two_roots();
    let (a, target) = (t.s.a, t.other_target);
    let s = &mut t.s;
    s.press(ON_A);
    s.ui.mouse_motion(plus(ON_A, MIN_GRAB, 0.0));
    assert!(s.dragging());
    assert_eq!(
        s.take("drag_begin").len(),
        1,
        "every root sees the drag begin"
    );
    s.ui.mouse_motion(ON_OTHER_TARGET);
    assert_eq!(s.cursor(), CAN_DROP);
    s.release(ON_OTHER_TARGET);
    assert!(s.successful());
    assert_eq!(
        s.take("dropped"),
        [(target, Some(a), 0, "Drag Data".to_string())]
    );
}

#[test]
fn a_drag_from_another_root_drops_on_a_target_in_the_main_one() {
    let mut t = two_roots();
    let (from, d) = (t.other_source, t.s.d);
    let s = &mut t.s;
    s.press(ON_OTHER_SOURCE);
    s.ui.mouse_motion(plus(ON_OTHER_SOURCE, MIN_GRAB, 0.0));
    assert!(s.dragging());
    s.ui.mouse_motion(ON_D);
    assert_eq!(s.cursor(), CAN_DROP);
    s.ui.events();
    s.release(ON_D);
    assert!(s.successful());
    assert_eq!(
        s.take("dropped"),
        [(d, Some(from), 0, "Drag Data".to_string())]
    );
}

#[test]
fn a_target_sees_the_payload_pass_over_it_where_it_does_not_take_it() {
    let mut s = scene();
    let (a, d) = (s.a, s.d);
    s.start_drag(ON_A);
    s.ui.events();
    s.ui.mouse_motion(plus(ON_D, 20.0, 0.0));
    let over: Vec<_> =
        s.ui.events()
            .into_iter()
            .filter(|(ev, _)| s.ui.kind_name(ev.kind) == "drag_over")
            .map(|(ev, _)| (ev.source, ev.other, ev.f[0], ev.f[1]))
            .collect();
    assert_eq!(over, [(Some(d), Some(a), 25.0, 5.0)]);
    assert_eq!(
        s.ui.state(d) & STATE_DRAG_OVER,
        0,
        "the right half takes nothing"
    );
    s.ui.mouse_motion(ON_D);
    assert_ne!(s.ui.state(d) & STATE_DRAG_OVER, 0);
    s.release(ON_D);
    assert_eq!(s.ui.state(d) & STATE_DRAG_OVER, 0);
}

impl Scene {
    /// `name` is pressed and released, one frame each.
    fn tap(&mut self, name: &str) {
        for pressed in [true, false] {
            let key = luna_platform::InputEvent::Key(luna_platform::KeyInput {
                code: luna_platform::parse_key_code(name),
                key: luna_platform::parse_key(name).unwrap(),
                text: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            });
            self.ui.input(vec![key]);
        }
    }

    /// Binds the keyboard drag-and-drop action, which has no default key, to F12.
    fn bind_keyboard_drag(&mut self) {
        let w = self.ui.registry();
        let action = luna_platform_module::action(w, "ui_accessibility_drag_and_drop").unwrap();
        let blob = w.register_blob(luna_platform_module::BINDINGS);
        w.set_blob(action, blob, b"F12".to_vec());
    }

    fn focus(&mut self, e: Entity) {
        self.ui.get_mut::<UiFocus>(e).mode = FOCUS_ALL;
        grab_focus(self.ui.registry(), e).unwrap();
    }
}

#[test]
fn escape_cancels_a_drag() {
    let mut s = scene();
    s.start_drag(ON_A);
    s.ui.mouse_motion(ON_D);
    s.tap("Escape");
    assert!(!s.dragging());
    assert!(!s.successful());
    s.release(ON_D);
    assert_eq!(s.take("dropped"), []);
}

#[test]
fn the_keyboard_drags_from_the_focused_node_and_drops_on_the_next_one() {
    let mut s = scene();
    let (a, d) = (s.a, s.d);
    s.bind_keyboard_drag();
    s.focus(a);
    s.tap("F12");
    assert!(s.dragging());
    assert_eq!(s.drag().source, Some(a));
    s.focus(d);
    s.ui.events();
    s.tap("F12");
    assert!(!s.dragging());
    assert!(
        s.successful(),
        "a keyboard drop takes no point into account"
    );
    assert_eq!(
        s.take("dropped"),
        [(d, Some(a), 0, "Drag Data".to_string())]
    );
}

#[test]
fn the_api_table_forces_and_cancels_drags() {
    use luna_ui::api::{Empty, ForceDrag, ui_api};
    let mut s = scene();
    let (a, item) = (s.a, s.item);
    let api = s.ui.app.api(ui_api::NAME).unwrap();
    let force = ForceDrag {
        source: Some(a),
        preview: None,
        kind: item,
    };
    ui_api::drag_force(&api, &mut s.ui.app.registry, &force).unwrap();
    assert!(s.dragging());
    let again = ui_api::drag_force(&api, &mut s.ui.app.registry, &force);
    assert_eq!(again.err(), Some(luna_abi::status::CONFLICT));
    ui_api::drag_cancel(&api, &mut s.ui.app.registry, &Empty {}).unwrap();
    assert!(!s.dragging());
    let nothing = ForceDrag {
        source: Some(s.ui.app.registry.spawn_empty()),
        ..force
    };
    let missing = ui_api::drag_force(&api, &mut s.ui.app.registry, &nothing);
    assert_eq!(missing.err(), Some(luna_abi::status::NOT_FOUND));
}

#[test]
fn the_keyboard_starts_no_drag_from_a_focused_node_without_a_source() {
    let mut s = scene();
    let d = s.d;
    s.bind_keyboard_drag();
    s.focus(d);
    s.tap("F12");
    assert!(!s.dragging());
}
