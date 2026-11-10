//! Keyboard focus: modes, grabbing and releasing, with Godot's expected results.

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

#[test]
fn a_node_takes_focus_only_with_a_focus_mode() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let c = control(&mut ui, root, FOCUS_NONE);
    assert_eq!(owner(&mut ui), None);
    assert!(grab_focus(ui.registry(), c).is_err());
    assert_eq!(owner(&mut ui), None);
    ui.get_mut::<UiFocus>(c).mode = FOCUS_ALL;
    grab_focus(ui.registry(), c).unwrap();
    assert_eq!(owner(&mut ui), Some(c));
}

#[test]
fn releasing_the_focus_leaves_no_owner() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let c = control(&mut ui, root, FOCUS_ALL);
    grab_focus(ui.registry(), c).unwrap();
    ui.events();
    release_focus(ui.registry(), c);
    assert_eq!(owner(&mut ui), None);
    assert_events!(ui, [("focus_exited", c)]);
    assert_eq!(ui.state(c) & STATE_FOCUSED, 0);
}

#[test]
fn only_one_node_holds_the_focus() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let a = control(&mut ui, root, FOCUS_ALL);
    let b = control(&mut ui, root, FOCUS_ALL);
    grab_focus(ui.registry(), a).unwrap();
    grab_focus(ui.registry(), b).unwrap();
    assert_eq!(owner(&mut ui), Some(b));
}

#[test]
fn hiding_the_owner_or_its_parent_releases_the_focus_for_good() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let parent = control(&mut ui, root, FOCUS_ALL);
    let child = control(&mut ui, parent, FOCUS_ALL);
    for (hidden, focused) in [(parent, parent), (parent, child)] {
        grab_focus(ui.registry(), focused).unwrap();
        ui.get_mut::<UiCanvas>(hidden).visible = false;
        ui.step();
        assert_eq!(owner(&mut ui), None);
        ui.get_mut::<UiCanvas>(hidden).visible = true;
        ui.step();
        assert_eq!(owner(&mut ui), None);
    }
}

#[test]
fn a_disabled_focus_behavior_keeps_the_node_and_its_children_from_focus() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let c = control(&mut ui, root, FOCUS_ALL);
    ui.get_mut::<UiFocus>(c).behavior_recursive = FOCUS_BEHAVIOR_DISABLED;
    assert!(grab_focus(ui.registry(), c).is_err());

    ui.get_mut::<UiFocus>(c).mode = FOCUS_NONE;
    ui.get_mut::<UiFocus>(c).behavior_recursive = FOCUS_BEHAVIOR_ENABLED;
    assert!(grab_focus(ui.registry(), c).is_err());

    ui.get_mut::<UiFocus>(c).mode = FOCUS_ALL;
    grab_focus(ui.registry(), c).unwrap();
    assert_eq!(owner(&mut ui), Some(c));

    let child = control(&mut ui, c, FOCUS_ALL);
    ui.get_mut::<UiFocus>(c).behavior_recursive = FOCUS_BEHAVIOR_INHERITED;
    grab_focus(ui.registry(), child).unwrap();
    assert_eq!(owner(&mut ui), Some(child));

    ui.get_mut::<UiFocus>(c).behavior_recursive = FOCUS_BEHAVIOR_DISABLED;
    ui.step();
    assert_eq!(
        owner(&mut ui),
        None,
        "disabling the behavior releases the focus"
    );
    assert!(grab_focus(ui.registry(), child).is_err());
}

#[test]
fn any_module_grabs_and_releases_the_focus_through_the_focus_table() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let c = control(&mut ui, root, FOCUS_ALL);
    let none = control(&mut ui, root, FOCUS_NONE);
    let api = ui.app.api(focus_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let node = |e| FocusNode { node: Some(e) };
    focus_api::grab(&api, &mut *w, &node(c)).unwrap();
    assert_eq!(focus_owner(w, root), Some(c));
    let failed = focus_api::grab(&api, &mut *w, &node(none));
    assert_eq!(failed.err(), Some(luna_abi::status::FAILED));
    focus_api::release(&api, &mut *w, &node(c)).unwrap();
    assert_eq!(focus_owner(w, root), None);
    let stray = w.spawn_empty();
    let missing = focus_api::grab(&api, &mut *w, &node(stray));
    assert_eq!(missing.err(), Some(luna_abi::status::NOT_FOUND));
}

#[test]
fn setting_the_owners_mode_to_none_releases_the_focus() {
    let mut ui = UiTestApp::new();
    let root = ui.root;
    let c = control(&mut ui, root, FOCUS_ALL);
    grab_focus(ui.registry(), c).unwrap();
    ui.get_mut::<UiFocus>(c).mode = FOCUS_NONE;
    ui.step();
    assert_eq!(owner(&mut ui), None);
}
