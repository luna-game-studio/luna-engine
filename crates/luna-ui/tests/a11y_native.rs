//! Accessibility of native windows: each OS window's reader gets a tree of its own, in that
//! window's pixels, with its own focus; the main window's tree leaves its content out.

use luna_ecs::Entity;
use luna_platform::Services;
use luna_platform::accesskit::Role;
use luna_ui::a11y::{self, A11yTree, WINDOW_NODE, node_id};
use luna_ui::testing::UiTestApp;
use luna_ui::*;

fn services(ui: &mut UiTestApp) -> Services {
    ui.world().resource::<Services>().unwrap().clone()
}

/// A button `text` at (10, 10), 50 × 20, under `parent`.
fn button(ui: &mut UiTestApp, parent: Entity, text: &str) -> Entity {
    let e = ui.spawn("button", parent);
    text::set_text(ui.world(), e, text);
    set_position(ui.world(), e, [10.0, 10.0], false).unwrap();
    set_size(ui.world(), e, [50.0, 20.0], false).unwrap();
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
    let window = luna_ui::spawn(ui.world(), "window", None).unwrap();
    ui.get_mut::<UiWindow>(window).force_native = true;
    let inside = button(&mut ui, window, "Inside");
    popup(ui.world(), window, [100.0, 100.0, 80.0, 60.0]).unwrap();
    ui.input(vec![]);
    ui.step();
    assert!(overlay::is_native(ui.world(), window));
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

    let own = a11y::window_tree(ui.world(), window);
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
    assert_eq!(mirror, a11y::window_tree(ui.world(), window));
    let mut main_mirror = A11yTree::default();
    for u in updates(&mut ui, 0) {
        main_mirror.apply(u);
    }
    assert_eq!(main_mirror, ui.a11y_tree());

    text::set_text(ui.world(), inside, "Changed");
    ui.step();
    let changed = updates(&mut ui, id);
    assert_eq!(changed.len(), 1);
    let ids: Vec<_> = changed[0].nodes.iter().map(|n| n.0).collect();
    assert_eq!(ids, [node_id(inside)], "only the changed button");
    mirror.apply(changed[0].clone());
    assert_eq!(mirror, a11y::window_tree(ui.world(), window));
    assert!(
        updates(&mut ui, 0).is_empty(),
        "the main window's reader hears nothing of it"
    );

    text::set_text(ui.world(), main, "Other");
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
    grab_focus(ui.world(), main).unwrap();
    ui.step();
    grab_focus(ui.world(), inside).unwrap();
    ui.step();
    assert_eq!(overlay::focused_window(ui.world()), Some(window));
    assert_eq!(a11y::window_tree(ui.world(), window).focus, node_id(inside));
    assert_eq!(ui.a11y_tree().focus, node_id(main));

    let id = window.to_bits();
    services(&mut ui).activate_a11y_in(id);
    ui.input(vec![]);
    let mut mirror = A11yTree::default();
    for u in updates(&mut ui, id) {
        mirror.apply(u);
    }
    assert_eq!(mirror.focus, node_id(inside));
    release_focus(ui.world(), inside);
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
    assert!(!overlay::is_native(ui.world(), window));
    for u in updates(&mut ui, 0) {
        mirror.apply(u);
    }
    assert_eq!(mirror, ui.a11y_tree());
    assert_eq!(mirror.node(inside).label(), Some("Inside"));
    assert!(updates(&mut ui, window.to_bits()).is_empty());
    assert!(!services(&mut ui).a11y_active_in(window.to_bits()));
}
