//! The sub-viewport host: its size and the size of the root it shows, and input routed into
//! that root (pointer, hover, cursor, drag and drop, focus and keys), with Godot's expected
//! results where its tests have them.

use luna_ecs::Entity;
use luna_platform::MouseButton::Left;
use luna_platform_module::{PLATFORM, PointerCursor};
use luna_renderer::GpuTexture;
use luna_ui::draw::spawn_offscreen_root;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

const CAN_DROP: u32 = 7;
const FORBIDDEN: u32 = 8;
/// The smallest movement that starts a drag at the default threshold of 10.
const MIN_GRAB: f32 = 11.0;

fn add(ui: &mut UiTestApp, parent: Entity, at: [f32; 2], size: [f32; 2]) -> Entity {
    let e = ui.spawn("control", parent);
    set_position(ui.registry(), e, at, false).unwrap();
    set_size(ui.registry(), e, size, false).unwrap();
    e
}

/// A host at `at` of `size` on the screen showing a new offscreen root of `root_size`.
fn host(ui: &mut UiTestApp, at: [f32; 2], size: [f32; 2], root_size: [u32; 2]) -> (Entity, Entity) {
    let screen = ui.root;
    let h = ui.spawn("sub_viewport_container", screen);
    set_position(ui.registry(), h, at, false).unwrap();
    set_size(ui.registry(), h, size, false).unwrap();
    let (root, _) = spawn_offscreen_root(ui.registry(), root_size, 1.0);
    ui.get_mut::<UiSubViewportHost>(h).root = Some(root);
    (h, root)
}

fn cursor(ui: &mut UiTestApp) -> u32 {
    let platform = ui.registry().find_singleton(PLATFORM).unwrap();
    ui.get::<PointerCursor>(platform).shape
}

fn source(ui: &mut UiTestApp, e: Entity, kind: u32) {
    ui.registry().insert(
        e,
        (UiDragSource {
            kind,
            preview: None,
        },),
    );
    let blob = ui.registry().register_blob(DRAG_DATA);
    ui.registry().set_blob(e, blob, b"Drag Data".to_vec());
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

/// Events of `kind` since the last call: (source, other, f0, f1).
fn take(ui: &mut UiTestApp, kind: &str) -> Vec<(Entity, Option<Entity>, f64, f64)> {
    let evs = ui.events();
    evs.into_iter()
        .filter(|(ev, _)| ui.kind_name(ev.kind) == kind)
        .map(|(ev, _)| (ev.source.unwrap(), ev.other, ev.f[0], ev.f[1]))
        .collect()
}

#[test]
fn a_host_takes_the_size_of_its_root_unless_it_stretches_it() {
    let mut ui = UiTestApp::new();
    let (h, root) = host(&mut ui, [0.0, 0.0], [0.0, 0.0], [120, 80]);
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(h).min, [120.0, 80.0]);
    assert_eq!(ui.size(h), [120.0, 80.0]);

    ui.get_mut::<UiRoot>(root).size = [50.0, 40.0];
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(h).min, [50.0, 40.0], "follows the root");

    let host = ui.get_mut::<UiSubViewportHost>(h);
    (host.stretch, host.shrink) = (true, 3);
    set_size(ui.registry(), h, [100.0, 61.0], false).unwrap();
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(h).min, [0.0, 0.0]);
    assert_eq!(ui.get::<UiRoot>(root).size, [33.0, 20.0], "truncated");
    let texture = ui.get::<UiRoot>(root).target.unwrap();
    let t = ui.get::<GpuTexture>(texture);
    assert_eq!((t.width, t.height), (33, 20));
}

#[test]
fn the_pointer_reaches_the_hosted_root_through_the_host_and_its_shrink() {
    let mut ui = UiTestApp::new();
    let (h, root) = host(&mut ui, [200.0, 50.0], [100.0, 100.0], [100, 100]);
    let inside = add(&mut ui, root, [10.0, 10.0], [10.0, 10.0]);
    ui.registry().insert(inside, (UiInputLog {},));
    ui.step();
    ui.mouse_motion([215.0, 65.0]);
    ui.events();
    ui.click([215.0, 65.0]);
    assert_eq!(find_control(ui.registry(), [215.0, 65.0]), Some(inside));
    let logged = take(&mut ui, "input");
    assert_eq!(logged.len(), 2, "press and release");
    assert_eq!((logged[0].2, logged[0].3), (5.0, 5.0));

    let host = ui.get_mut::<UiSubViewportHost>(h);
    (host.stretch, host.shrink) = (true, 2);
    ui.step();
    ui.mouse_motion([230.0, 80.0]);
    ui.events();
    // (230, 80) is (30, 30) in the host, (15, 15) in the root.
    ui.click([230.0, 80.0]);
    let logged = take(&mut ui, "input");
    assert_eq!(logged.len(), 2);
    assert_eq!((logged[0].0, logged[0].2, logged[0].3), (inside, 5.0, 5.0));
}

#[test]
fn input_no_node_in_the_root_stops_goes_on_to_the_host() {
    let mut ui = UiTestApp::new();
    let (h, root) = host(&mut ui, [0.0, 0.0], [100.0, 100.0], [100, 100]);
    let inside = add(&mut ui, root, [0.0, 0.0], [50.0, 50.0]);
    ui.get_mut::<UiMouse>(inside).filter = MOUSE_PASS;
    ui.registry().insert(inside, (UiInputLog {},));
    ui.registry().insert(h, (UiInputLog {},));
    ui.step();
    ui.mouse_motion([10.0, 10.0]);
    ui.events();
    ui.mouse_button([10.0, 10.0], Left, true);
    let sources: Vec<Entity> = take(&mut ui, "input").iter().map(|e| e.0).collect();
    assert_eq!(sources, [inside, h]);
    ui.mouse_button([10.0, 10.0], Left, false);

    ui.get_mut::<UiMouse>(inside).filter = MOUSE_STOP;
    ui.step();
    ui.events();
    ui.mouse_button([10.0, 10.0], Left, true);
    let sources: Vec<Entity> = take(&mut ui, "input").iter().map(|e| e.0).collect();
    assert_eq!(sources, [inside], "a stopping node handles it");
}

#[test]
fn the_hover_chain_holds_the_host_and_the_nodes_under_the_pointer_in_its_root() {
    let mut ui = UiTestApp::new();
    let (h, root) = host(&mut ui, [0.0, 0.0], [100.0, 100.0], [100, 100]);
    let inside = add(&mut ui, root, [0.0, 0.0], [50.0, 50.0]);
    ui.step();
    ui.events();
    ui.mouse_motion([10.0, 10.0]);
    assert_eq!(ui.hovered(inside), (true, true));
    assert_eq!(
        ui.hovered(h),
        (true, false),
        "a stopping node inside keeps its host"
    );
    let entered: Vec<Entity> = take(&mut ui, "mouse_entered").iter().map(|e| e.0).collect();
    assert_eq!(entered, [h, inside], "outermost first");

    ui.mouse_motion([80.0, 80.0]);
    assert_eq!(ui.hovered(inside), (false, false));
    assert_eq!(ui.hovered(h), (true, true));
    ui.mouse_motion([500.0, 500.0]);
    assert_eq!(ui.hovered(h), (false, false));
}

#[test]
fn godot_the_cursor_over_a_subviewport_is_the_one_its_node_wants() {
    // Godot: "Mouse cursor is not overridden by SubViewportContainer".
    let mut ui = UiTestApp::new();
    let (h, root) = host(&mut ui, [0.0, 0.0], [100.0, 100.0], [100, 100]);
    let c = add(&mut ui, root, [0.0, 0.0], [100.0, 100.0]);
    ui.get_mut::<UiMouse>(h).cursor = 0;
    ui.get_mut::<UiMouse>(c).cursor = FORBIDDEN as u8;
    ui.step();
    ui.mouse_motion([5.0, 5.0]);
    assert_eq!(cursor(&mut ui), FORBIDDEN);
}

#[test]
fn a_host_leaves_the_cursor_to_its_root_where_no_node_is() {
    let mut ui = UiTestApp::new();
    let (h, _) = host(&mut ui, [0.0, 0.0], [100.0, 100.0], [100, 100]);
    let screen = ui.root;
    ui.get_mut::<UiMouse>(screen).cursor = 0;
    ui.get_mut::<UiMouse>(h).cursor = 2;
    ui.step();
    ui.mouse_motion([5.0, 5.0]);
    assert_eq!(cursor(&mut ui), 0, "the host's own shape has no effect");
}

/// Godot's "Drag to a different Viewport" scene: on the screen a source `a` (0, 0, 30 × 30) and
/// a target `d` (20, 20, 30 × 30, left half); a host at (200, 50, 100 × 100) showing a 100 × 100
/// root with a source at (10, 10, 10 × 10) and a target at (30, 30, 20 × 20, left half).
struct Viewports {
    ui: UiTestApp,
    a: Entity,
    d: Entity,
    host: Entity,
    sv_a: Entity,
    sv_b: Entity,
}

const ON_A: [f32; 2] = [5.0, 5.0];
const ON_D: [f32; 2] = [25.0, 25.0];
const ON_SVA: [f32; 2] = [215.0, 65.0];
const ON_SVB: [f32; 2] = [235.0, 85.0];

fn viewports() -> Viewports {
    let mut ui = UiTestApp::new();
    let item = ui.registry().intern("item").0;
    let screen = ui.root;
    let a = add(&mut ui, screen, [0.0, 0.0], [30.0, 30.0]);
    source(&mut ui, a, item);
    let d = add(&mut ui, screen, [20.0, 20.0], [30.0, 30.0]);
    target(&mut ui, d, item, [0.0, 0.0, 15.0, 30.0]);
    let (h, root) = host(&mut ui, [200.0, 50.0], [100.0, 100.0], [100, 100]);
    let sv_a = add(&mut ui, root, [10.0, 10.0], [10.0, 10.0]);
    source(&mut ui, sv_a, item);
    let sv_b = add(&mut ui, root, [30.0, 30.0], [20.0, 20.0]);
    target(&mut ui, sv_b, item, [0.0, 0.0, 10.0, 20.0]);
    ui.step();
    ui.events();
    Viewports {
        ui,
        a,
        d,
        host: h,
        sv_a,
        sv_b,
    }
}

fn dragging(ui: &mut UiTestApp) -> bool {
    luna_ui::dragging(ui.registry())
}

#[test]
fn godot_drag_to_a_subviewport() {
    let Viewports {
        mut ui, a, sv_b, ..
    } = viewports();
    ui.mouse_button(ON_A, Left, true);
    ui.mouse_motion([ON_A[0] + MIN_GRAB, ON_A[1]]);
    assert!(dragging(&mut ui));
    ui.mouse_motion(ON_SVB);
    assert_eq!(cursor(&mut ui), CAN_DROP);
    ui.events();
    ui.mouse_button(ON_SVB, Left, false);
    assert_eq!(take(&mut ui, "dropped"), [(sv_b, Some(a), 5.0, 5.0)]);
    assert!(!dragging(&mut ui));
}

#[test]
fn godot_drag_from_a_subviewport() {
    let Viewports {
        mut ui, d, sv_a, ..
    } = viewports();
    ui.mouse_button(ON_SVA, Left, true);
    ui.mouse_motion([ON_SVA[0] + MIN_GRAB, ON_SVA[1]]);
    assert!(dragging(&mut ui));
    ui.mouse_motion(ON_D);
    assert_eq!(cursor(&mut ui), CAN_DROP);
    ui.events();
    ui.mouse_button(ON_D, Left, false);
    assert_eq!(take(&mut ui, "dropped"), [(d, Some(sv_a), 5.0, 5.0)]);
}

#[test]
fn with_mouse_target_drops_land_on_the_host() {
    let Viewports {
        mut ui, a, host, ..
    } = viewports();
    let item = ui.registry().intern("item").0;
    ui.get_mut::<UiSubViewportHost>(host).mouse_target = true;
    target(&mut ui, host, item, [0.0; 4]);
    ui.mouse_button(ON_A, Left, true);
    ui.mouse_motion([ON_A[0] + MIN_GRAB, ON_A[1]]);
    ui.mouse_motion(ON_SVB);
    ui.events();
    ui.mouse_button(ON_SVB, Left, false);
    assert_eq!(take(&mut ui, "dropped"), [(host, Some(a), 35.0, 35.0)]);
}

#[test]
fn a_click_focuses_the_node_in_the_root_and_the_host_which_hands_it_keys_first() {
    let mut ui = UiTestApp::new();
    let screen = ui.root;
    let (h, root) = host(&mut ui, [0.0, 0.0], [100.0, 100.0], [100, 100]);
    let inside = add(&mut ui, root, [0.0, 0.0], [50.0, 50.0]);
    ui.get_mut::<UiFocus>(inside).mode = FOCUS_ALL;
    ui.registry().insert(inside, (UiInputLog {},));
    ui.registry().insert(h, (UiInputLog {},));
    ui.step();
    ui.click([10.0, 10.0]);
    assert_eq!(focus_owner(ui.registry(), root), Some(inside));
    assert_eq!(focus_owner(ui.registry(), screen), Some(h));
    ui.events();
    ui.key("code:KeyA", true);
    let sources: Vec<Entity> = take(&mut ui, "input").iter().map(|e| e.0).collect();
    assert_eq!(
        sources,
        [inside, h],
        "the root's owner first, then the host"
    );
}

#[test]
fn keys_nobody_on_the_screen_handles_reach_an_unfocused_hosts_root() {
    let mut ui = UiTestApp::new();
    let screen = ui.root;
    let (_, root) = host(&mut ui, [0.0, 0.0], [100.0, 100.0], [100, 100]);
    let inside = add(&mut ui, root, [0.0, 0.0], [50.0, 50.0]);
    ui.get_mut::<UiFocus>(inside).mode = FOCUS_ALL;
    ui.registry().insert(inside, (UiInputLog {},));
    let other = add(&mut ui, screen, [300.0, 0.0], [50.0, 50.0]);
    ui.get_mut::<UiFocus>(other).mode = FOCUS_ALL;
    ui.registry().insert(other, (UiInputLog {},));
    ui.step();
    grab_focus(ui.registry(), inside).unwrap();
    grab_focus(ui.registry(), other).unwrap();
    ui.events();
    ui.key("code:KeyA", true);
    let sources: Vec<Entity> = take(&mut ui, "input").iter().map(|e| e.0).collect();
    assert_eq!(sources, [other, inside]);
}
