//! Drag and drop: the drag state machine, typed payloads, drop targets, the preview and
//! cancelling, with Godot's expected results.

use luna_ecs::Entity;
use luna_platform::MouseButton::{Left, Middle, Right};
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
    set_position(ui.world(), e, at, false).unwrap();
    set_size(ui.world(), e, size, false).unwrap();
    e
}

fn scene() -> Scene {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let item = ui.world().intern("item").0;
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
    set_position(ui.world(), g, [10.0, 100.0], false).unwrap();
    set_size(ui.world(), g, [10.0, 10.0], false).unwrap();
    ui.step();
    ui.events();
    Scene { ui, a, d, g, item }
}

fn source(ui: &mut UiTestApp, e: Entity, kind: u32, payload: &[u8]) {
    ui.world().insert(
        e,
        (UiDragSource {
            kind,
            preview: None,
        },),
    );
    let blob = ui.world().register_blob(DRAG_DATA);
    ui.world().set_blob(e, blob, payload.to_vec());
}

fn target(ui: &mut UiTestApp, e: Entity, kind: u32, area: [f32; 4]) {
    ui.world().insert(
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
        let s = settings_entity(self.ui.world()).unwrap();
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
