//! Accessibility of native windows: each OS window that may take the system focus gets a tree
//! of its own for its reader, in that window's pixels, with its own focus, and the main
//! window's tree leaves its content out; a window that never takes the focus (a popup) is read
//! in its owner's tree.

use luna_ecs::Entity;
use luna_platform::accesskit::Role;
use luna_platform::{Services, takes_focus};
use luna_platform_module::NativeWindow;
use luna_ui::a11y::{self, A11yTree, WINDOW_NODE, node_id};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

fn services(ui: &mut UiTestApp) -> Services {
    luna_platform_module::services(ui.registry()).unwrap()
}

/// A button `text` at (10, 10), 50 × 20, under `parent`.
fn button(ui: &mut UiTestApp, parent: Entity, text: &str) -> Entity {
    let e = ui.spawn("button", parent);
    text::set_text(ui.registry(), e, text);
    set_position(ui.registry(), e, [10.0, 10.0], false).unwrap();
    set_size(ui.registry(), e, [50.0, 20.0], false).unwrap();
    e
}

/// A harness whose platform opens native windows, with a button `Main` on the screen and a
/// forced-native window at (100, 100), 80 × 60, holding a button `Inside`.
struct Scene {
    ui: UiTestApp,
    main: Entity,
    window: Entity,
    inside: Entity,
}

fn scene() -> Scene {
    let mut ui = UiTestApp::new();
    services(&mut ui).emulate_native_windows(1.0);
    let root = ui.root;
    let main = button(&mut ui, root, "Main");
    let window = luna_ui::spawn(ui.registry(), "window", None).unwrap();
    ui.get_mut::<UiWindow>(window).force_native = true;
    let inside = button(&mut ui, window, "Inside");
    popup(ui.registry(), window, [100.0, 100.0, 80.0, 60.0]).unwrap();
    ui.input(vec![]);
    ui.step();
    assert!(overlay::is_native(ui.registry(), window));
    Scene {
        ui,
        main,
        window,
        inside,
    }
}

/// The updates waiting for window `w`'s reader (0 the main window's).
fn updates(ui: &mut UiTestApp, w: u64) -> Vec<a11y::accesskit::TreeUpdate> {
    services(ui).take_a11y_updates_in(w)
}

#[test]
fn a_native_windows_content_leaves_the_main_tree_for_a_tree_of_its_own() {
    let Scene {
        mut ui,
        main,
        window,
        inside,
    } = scene();
    let tree = ui.a11y_tree();
    assert!(tree.get(main).is_some());
    assert!(tree.get(window).is_none() && tree.get(inside).is_none());

    let own = a11y::window_tree(ui.registry(), window);
    assert_eq!(own.root, WINDOW_NODE);
    let top = &own.nodes[&WINDOW_NODE];
    assert_eq!(top.role(), Role::Window);
    assert_eq!(top.children(), [node_id(window)]);
    assert_eq!(
        top.transform().unwrap().as_coeffs(),
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        "the window node scales to its pixels"
    );
    let w = own.node(window);
    assert_eq!(w.role(), Role::Window);
    assert_eq!(
        w.transform()
            .map_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], |t| t.as_coeffs()),
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        "the window's own pixels start at its corner"
    );
    assert!(w.children().contains(&node_id(inside)));
    assert_eq!(own.node(inside).label(), Some("Inside"));
    assert!(own.get(main).is_none());
    assert_eq!(
        own.focus,
        node_id(window),
        "the window without a focus owner"
    );
}

#[test]
fn each_windows_reader_gets_its_own_tree_then_only_what_changed() {
    let Scene {
        mut ui,
        main,
        window,
        inside,
    } = scene();
    let id = window.to_bits();
    services(&mut ui).activate_a11y();
    services(&mut ui).activate_a11y_in(id);
    ui.input(vec![]);
    let mut mirror = A11yTree::default();
    let first = updates(&mut ui, id);
    assert_eq!(first.len(), 1);
    assert!(first[0].tree.is_some(), "the whole tree first");
    mirror.apply(first[0].clone());
    assert_eq!(mirror, a11y::window_tree(ui.registry(), window));
    let mut main_mirror = A11yTree::default();
    for u in updates(&mut ui, 0) {
        main_mirror.apply(u);
    }
    assert_eq!(main_mirror, ui.a11y_tree());

    text::set_text(ui.registry(), inside, "Changed");
    ui.step();
    let changed = updates(&mut ui, id);
    assert_eq!(changed.len(), 1);
    let ids: Vec<_> = changed[0].nodes.iter().map(|n| n.0).collect();
    assert_eq!(ids, [node_id(inside)], "only the changed button");
    mirror.apply(changed[0].clone());
    assert_eq!(mirror, a11y::window_tree(ui.registry(), window));
    assert!(
        updates(&mut ui, 0).is_empty(),
        "the main window's reader hears nothing of it"
    );

    text::set_text(ui.registry(), main, "Other");
    ui.step();
    assert!(updates(&mut ui, id).is_empty());
    assert_eq!(updates(&mut ui, 0).len(), 1);
}

#[test]
fn each_tree_has_the_focus_of_its_own_window() {
    let Scene {
        mut ui,
        main,
        window,
        inside,
    } = scene();
    grab_focus(ui.registry(), main).unwrap();
    ui.step();
    grab_focus(ui.registry(), inside).unwrap();
    ui.step();
    assert_eq!(overlay::focused_window(ui.registry()), Some(window));
    assert_eq!(
        a11y::window_tree(ui.registry(), window).focus,
        node_id(inside)
    );
    assert_eq!(ui.a11y_tree().focus, node_id(main));

    let id = window.to_bits();
    services(&mut ui).activate_a11y_in(id);
    ui.input(vec![]);
    let mut mirror = A11yTree::default();
    for u in updates(&mut ui, id) {
        mirror.apply(u);
    }
    assert_eq!(mirror.focus, node_id(inside));
    release_focus(ui.registry(), inside);
    ui.step();
    for u in updates(&mut ui, id) {
        mirror.apply(u);
    }
    assert_eq!(
        mirror.focus,
        node_id(window),
        "the window without a focus owner"
    );
}

#[test]
fn a_window_turning_embedded_rejoins_the_main_readers_tree() {
    let Scene {
        mut ui,
        window,
        inside,
        ..
    } = scene();
    services(&mut ui).activate_a11y();
    services(&mut ui).activate_a11y_in(window.to_bits());
    ui.input(vec![]);
    let mut mirror = A11yTree::default();
    for u in updates(&mut ui, 0) {
        mirror.apply(u);
    }
    assert!(mirror.get(inside).is_none());

    ui.get_mut::<UiWindow>(window).force_native = false;
    ui.input(vec![]);
    ui.step();
    assert!(!overlay::is_native(ui.registry(), window));
    for u in updates(&mut ui, 0) {
        mirror.apply(u);
    }
    assert_eq!(mirror, ui.a11y_tree());
    assert_eq!(mirror.node(inside).label(), Some("Inside"));
    assert!(updates(&mut ui, window.to_bits()).is_empty());
    assert!(!services(&mut ui).a11y_active_in(window.to_bits()));
}

/// Shows a forced-native popup owned by `owner` at `rect`, holding a button `Item`.
fn native_popup(ui: &mut UiTestApp, owner: Entity, rect: [f32; 4]) -> (Entity, Entity) {
    let p = luna_ui::spawn(ui.registry(), "popup", None).unwrap();
    ui.get_mut::<UiWindow>(p).force_native = true;
    ui.get_mut::<UiWindow>(p).owner = Some(owner);
    let item = button(ui, p, "Item");
    popup(ui.registry(), p, rect).unwrap();
    ui.input(vec![]);
    ui.step();
    (p, item)
}

fn translation(tree: &A11yTree, e: Entity) -> [f64; 2] {
    let c = tree.node(e).transform().unwrap().as_coeffs();
    [c[4], c[5]]
}

#[test]
fn a_native_popup_that_never_takes_the_focus_is_read_in_its_owners_tree() {
    let Scene {
        mut ui,
        main,
        window,
        inside,
    } = scene();
    let (p, item) = native_popup(&mut ui, main, [300.0, 200.0, 80.0, 60.0]);
    let flags = ui.registry().get::<NativeWindow>(p).unwrap().flags;
    assert!(!takes_focus(flags), "an OS popup");
    let flags = ui.registry().get::<NativeWindow>(window).unwrap().flags;
    assert!(takes_focus(flags), "an OS window");
    let tree = ui.a11y_tree();
    assert!(
        tree.nodes[&WINDOW_NODE].children().contains(&node_id(p)),
        "read through the main window"
    );
    assert_eq!(translation(&tree, p), [300.0, 200.0]);
    assert_eq!(tree.node(item).label(), Some("Item"));
    assert!(tree.get(window).is_none(), "a tree of its own");

    let (q, inner) = native_popup(&mut ui, inside, [120.0, 130.0, 50.0, 40.0]);
    let own = a11y::window_tree(ui.registry(), window);
    assert_eq!(
        own.nodes[&WINDOW_NODE].children(),
        [node_id(window), node_id(q)],
        "read through the window owning it"
    );
    assert_eq!(
        translation(&own, q),
        [20.0, 30.0],
        "in that window's pixels"
    );
    assert_eq!(own.node(inner).label(), Some("Item"));
    assert!(ui.a11y_tree().get(q).is_none());
    grab_focus(ui.registry(), inner).unwrap();
    ui.step();
    assert_eq!(
        a11y::window_tree(ui.registry(), window).focus,
        node_id(inner)
    );
}
