//! Godot's `test_tab_container.cpp`: pages as tabs, the current page, initialization out of a
//! tree, the header's layout, and the mouse.

use luna_ecs::{Entity, World};
use luna_platform::MouseButton;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A tab container under the screen root.
fn container(ui: &mut UiTestApp) -> Entity {
    let c = ui.spawn("tab_container", ui.root);
    ui.step();
    ui.events();
    c
}

/// A tab container out of any root's tree.
fn loose_container(ui: &mut UiTestApp) -> Entity {
    let c = spawn(ui.world(), "tab_container", None).unwrap();
    ui.events();
    c
}

fn set_name(world: &mut World, e: Entity, name: &str) {
    let id = world.register_blob(NAME_BLOB);
    world.set_blob(e, id, name.as_bytes().to_vec());
}

/// A page named `name`, not yet in any container.
fn page(ui: &mut UiTestApp, name: &str) -> Entity {
    let p = spawn(ui.world(), "control", None).unwrap();
    set_name(ui.world(), p, name);
    p
}

/// Adds `p` as the last page of `c` and applies it.
fn add(ui: &mut UiTestApp, c: Entity, p: Entity) {
    ui.world().attach(p, c, None).unwrap();
    ui.step();
}

fn remove(ui: &mut UiTestApp, p: Entity) {
    ui.world().detach(p).unwrap();
    ui.step();
}

fn signals(ui: &mut UiTestApp, src: Entity) -> (Vec<i64>, Vec<i64>) {
    let evs = ui.events();
    let of = |ui: &UiTestApp, k: &str| {
        evs.iter()
            .filter(|e| e.0.source == Some(src) && ui.kind_name(e.0.kind) == k)
            .map(|e| e.0.i[0])
            .collect::<Vec<_>>()
    };
    (of(ui, "tab_selected"), of(ui, "tab_changed"))
}

const NONE: (Vec<i64>, Vec<i64>) = (vec![], vec![]);

fn state(ui: &mut UiTestApp, c: Entity) -> (usize, i32, i32) {
    let n = tab_entities(ui.world(), c).len();
    (n, current_tab(ui.world(), c), previous_tab(ui.world(), c))
}

fn shown(ui: &mut UiTestApp, pages: &[Entity]) -> Vec<bool> {
    pages.iter().map(|&p| ui.get::<UiCanvas>(p).visible).collect()
}

fn show(ui: &mut UiTestApp, p: Entity, visible: bool) {
    ui.get_mut::<UiCanvas>(p).visible = visible;
    ui.step();
}

fn idx(ui: &mut UiTestApp, c: Entity, p: Entity) -> i32 {
    tab_idx_from_control(ui.world(), c, p).unwrap()
}

#[test]
fn children_become_tabs_titled_with_their_names() {
    let mut ui = UiTestApp::new();
    let c = container(&mut ui);
    let (t0, t1) = (page(&mut ui, "tab0"), page(&mut ui, "tab1"));
    assert_eq!(state(&mut ui, c), (0, -1, -1));

    add(&mut ui, c, t0);
    assert_eq!(state(&mut ui, c), (1, 0, -1));
    assert_eq!(signals(&mut ui, c), (vec![0], vec![0]));
    add(&mut ui, c, t1);
    assert_eq!(state(&mut ui, c), (2, 0, -1));
    assert_eq!(signals(&mut ui, c), NONE);

    for (i, p) in [t0, t1].into_iter().enumerate() {
        assert_eq!(tab_control(ui.world(), c, i as i32), Some(p));
        assert_eq!(idx(&mut ui, c, p), i as i32);
        assert_eq!(tab_title(ui.world(), c, i as i32), format!("tab{i}"));
        let t = tab_at(ui.world(), c, i as i32).unwrap();
        let tab = ui.get::<UiTab>(t);
        assert!(!tab.disabled && !tab.hidden);
        assert_eq!(tab.page, Some(p));
    }
}

#[test]
fn removing_children_removes_their_tabs() {
    let mut ui = UiTestApp::new();
    let c = container(&mut ui);
    let t: Vec<_> = ["tab0", "tab1", "tab2"].map(|n| page(&mut ui, n)).into();
    for &p in &t {
        add(&mut ui, c, p);
    }
    set_current_tab(ui.world(), c, 1).unwrap();
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    ui.events();

    remove(&mut ui, t[0]);
    assert_eq!(state(&mut ui, c), (2, 0, 0));
    assert_eq!(tab_title(ui.world(), c, 0), "tab1");
    assert_eq!(tab_title(ui.world(), c, 1), "tab2");
    assert_eq!((idx(&mut ui, c, t[1]), idx(&mut ui, c, t[2])), (0, 1));
    assert_eq!(signals(&mut ui, c), NONE);

    remove(&mut ui, t[2]);
    assert_eq!(state(&mut ui, c), (1, 0, 0));
    assert_eq!(tab_title(ui.world(), c, 0), "tab1");
    assert_eq!(signals(&mut ui, c), NONE);

    remove(&mut ui, t[1]);
    assert_eq!(state(&mut ui, c), (0, -1, -1));
    assert_eq!(signals(&mut ui, c), (vec![], vec![-1]));

    for &p in &t {
        add(&mut ui, c, p);
    }
    set_current_tab(ui.world(), c, 1).unwrap();
    set_current_tab(ui.world(), c, 2).unwrap();
    assert_eq!(state(&mut ui, c), (3, 2, 1));
    ui.events();
    remove(&mut ui, t[2]);
    assert_eq!(state(&mut ui, c), (2, 1, 1));
    assert_eq!(signals(&mut ui, c), (vec![], vec![1]));
}

#[test]
fn moving_children_moves_their_tabs() {
    let mut ui = UiTestApp::new();
    let c = container(&mut ui);
    let t: Vec<_> = ["tab0", "tab1", "tab2"].map(|n| page(&mut ui, n)).into();
    for &p in &t {
        add(&mut ui, c, p);
    }
    set_current_tab(ui.world(), c, 1).unwrap();
    ui.events();

    ui.world().attach(t[0], c, None).unwrap();
    ui.step();
    let order = |ui: &mut UiTestApp| t.iter().map(|&p| idx(ui, c, p)).collect::<Vec<_>>();
    assert_eq!(order(&mut ui), [2, 0, 1]);
    assert_eq!(state(&mut ui, c), (3, 0, 2));

    ui.world().attach(t[2], c, Some(t[1])).unwrap();
    ui.step();
    assert_eq!(order(&mut ui), [2, 1, 0]);
    assert_eq!(state(&mut ui, c), (3, 1, 2));
    assert_eq!(signals(&mut ui, c), NONE);

    // Moving a tab moves its page.
    move_tab(ui.world(), c, 0, 2).unwrap();
    assert_eq!(order(&mut ui), [1, 0, 2]);
    assert_eq!(state(&mut ui, c), (3, 0, 1));
}

#[test]
fn only_the_current_page_shows() {
    let mut ui = UiTestApp::new();
    let c = container(&mut ui);
    let t: Vec<_> = ["tab0", "tab1", "tab2"].map(|n| page(&mut ui, n)).into();
    for &p in &t {
        add(&mut ui, c, p);
    }
    assert_eq!(state(&mut ui, c), (3, 0, -1));
    assert_eq!(signals(&mut ui, c), (vec![0], vec![0]));
    assert_eq!(shown(&mut ui, &t), [true, false, false]);

    set_current_tab(ui.world(), c, 1).unwrap();
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![1]));
    ui.step();
    assert_eq!(shown(&mut ui, &t), [false, true, false]);

    set_current_tab(ui.world(), c, 1).unwrap();
    assert_eq!(state(&mut ui, c), (3, 1, 1));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![]));

    assert!(set_current_tab(ui.world(), c, -5).is_err());
    assert!(set_current_tab(ui.world(), c, 5).is_err());
    assert_eq!(state(&mut ui, c), (3, 1, 1));
    assert_eq!(signals(&mut ui, c), NONE);
    ui.step();
    assert_eq!(shown(&mut ui, &t), [false, true, false]);
}

#[test]
fn showing_a_page_makes_it_current_and_hiding_the_current_page_hands_over() {
    let mut ui = UiTestApp::new();
    let c = container(&mut ui);
    let t: Vec<_> = ["tab0", "tab1", "tab2"].map(|n| page(&mut ui, n)).into();
    for &p in &t {
        add(&mut ui, c, p);
    }
    ui.events();
    assert_eq!(shown(&mut ui, &t), [true, false, false]);

    show(&mut ui, t[1], true);
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![1]));
    assert_eq!(shown(&mut ui, &t), [false, true, false]);

    // The next tab.
    show(&mut ui, t[1], false);
    assert_eq!(state(&mut ui, c), (3, 2, 1));
    assert_eq!(signals(&mut ui, c), (vec![2], vec![2]));
    assert_eq!(shown(&mut ui, &t), [false, false, true]);

    // The previous tab when there is no next.
    show(&mut ui, t[2], false);
    assert_eq!(state(&mut ui, c), (3, 1, 2));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![1]));
    assert_eq!(shown(&mut ui, &t), [false, true, false]);

    // The only tab stays shown unless tabs can be deselected.
    remove(&mut ui, t[1]);
    remove(&mut ui, t[2]);
    assert_eq!(state(&mut ui, c), (1, 0, 0));
    ui.events();
    assert_eq!(shown(&mut ui, &t[..1]), [true]);
    show(&mut ui, t[0], false);
    assert_eq!(state(&mut ui, c), (1, 0, 0));
    assert_eq!(signals(&mut ui, c), NONE);
    assert_eq!(shown(&mut ui, &t[..1]), [true]);

    set_deselect_enabled(ui.world(), c, true).unwrap();
    show(&mut ui, t[0], false);
    assert_eq!(state(&mut ui, c), (1, -1, 0));
    assert_eq!(signals(&mut ui, c), (vec![-1], vec![-1]));
    assert_eq!(shown(&mut ui, &t[..1]), [false]);
}

#[test]
fn hiding_a_tab_hides_its_page_and_hands_over_the_current_tab() {
    let mut ui = UiTestApp::new();
    let c = container(&mut ui);
    let t: Vec<_> = ["tab0", "tab1", "tab2"].map(|n| page(&mut ui, n)).into();
    for &p in &t {
        add(&mut ui, c, p);
    }
    ui.events();
    let tab = tab_at(ui.world(), c, 0).unwrap();
    ui.get_mut::<UiTab>(tab).hidden = true;
    ui.step();
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    assert_eq!(shown(&mut ui, &t), [false, true, false]);
}

/// The three named pages of the Godot tests, not yet in a container.
fn three_pages(ui: &mut UiTestApp) -> Vec<Entity> {
    ["tab0", "tab1 ", "tab2    "].map(|n| page(ui, n)).into()
}

#[test]
fn children_added_before_entering_a_tree_keep_the_first_tab_silently() {
    let mut ui = UiTestApp::new();
    let c = loose_container(&mut ui);
    let t = three_pages(&mut ui);
    assert_eq!(state(&mut ui, c), (0, -1, -1));
    add(&mut ui, c, t[0]);
    assert_eq!(state(&mut ui, c), (1, 0, -1));
    add(&mut ui, c, t[1]);
    assert_eq!(state(&mut ui, c), (2, 0, -1));
    let root = ui.root;
    add(&mut ui, root, c);
    assert_eq!(state(&mut ui, c), (2, 0, -1));
    assert_eq!(signals(&mut ui, c), NONE);
    assert_eq!(shown(&mut ui, &t[..2]), [true, false]);
}

#[test]
fn a_current_tab_set_before_the_children_applies_on_entering_a_tree() {
    let mut ui = UiTestApp::new();
    let c = loose_container(&mut ui);
    let t = three_pages(&mut ui);
    set_current_tab(ui.world(), c, 1).unwrap();
    assert_eq!(state(&mut ui, c), (0, -1, -1));
    for &p in &t {
        add(&mut ui, c, p);
        assert_eq!(current_tab(ui.world(), c), 0);
    }
    assert_eq!(state(&mut ui, c), (3, 0, -1));
    assert_eq!(signals(&mut ui, c), NONE);

    let root = ui.root;
    add(&mut ui, root, c);
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![1]));
    assert_eq!(shown(&mut ui, &t), [false, true, false]);
}

#[test]
fn a_current_tab_set_before_the_children_past_them_is_dropped() {
    let mut ui = UiTestApp::new();
    let c = loose_container(&mut ui);
    let t = three_pages(&mut ui);
    set_current_tab(ui.world(), c, 100).unwrap();
    add(&mut ui, c, t[0]);
    add(&mut ui, c, t[1]);
    assert_eq!(state(&mut ui, c), (2, 0, -1));
    let root = ui.root;
    add(&mut ui, root, c);
    assert_eq!(state(&mut ui, c), (2, 0, -1));
    assert_eq!(signals(&mut ui, c), NONE);
}

#[test]
fn page_visibility_before_entering_a_tree_picks_the_tab_shown_there() {
    let mut ui = UiTestApp::new();
    let c = loose_container(&mut ui);
    let t = three_pages(&mut ui);
    // A hidden first child shows: it is the current tab.
    ui.get_mut::<UiCanvas>(t[0]).visible = false;
    add(&mut ui, c, t[0]);
    assert_eq!(state(&mut ui, c), (1, 0, -1));
    assert_eq!(shown(&mut ui, &t[..1]), [true]);
    // A later child hides.
    add(&mut ui, c, t[1]);
    assert_eq!(shown(&mut ui, &t[..2]), [true, false]);
    // Showing it waits for the tree.
    show(&mut ui, t[1], true);
    assert_eq!(state(&mut ui, c), (2, 0, -1));
    assert_eq!(signals(&mut ui, c), NONE);
    assert_eq!(shown(&mut ui, &t[..2]), [true, true]);

    let root = ui.root;
    add(&mut ui, root, c);
    assert_eq!(state(&mut ui, c), (2, 1, 0));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![1]));
    assert_eq!(shown(&mut ui, &t[..2]), [false, true]);
}

#[test]
fn before_entering_a_tree_the_last_of_showing_a_page_and_setting_the_tab_wins() {
    let mut ui = UiTestApp::new();
    let c = loose_container(&mut ui);
    let t = three_pages(&mut ui);
    for &p in &t {
        add(&mut ui, c, p);
    }
    assert_eq!(state(&mut ui, c), (3, 0, -1));
    show(&mut ui, t[2], true);
    assert_eq!(state(&mut ui, c), (3, 0, -1));
    assert_eq!(shown(&mut ui, &t), [true, false, true]);
    set_current_tab(ui.world(), c, 1).unwrap();
    assert_eq!(state(&mut ui, c), (3, 0, -1));

    let root = ui.root;
    add(&mut ui, root, c);
    assert_eq!(state(&mut ui, c), (3, 1, 0));
    assert_eq!(signals(&mut ui, c), (vec![1], vec![1]));
    assert_eq!(shown(&mut ui, &t), [false, true, false]);
}
