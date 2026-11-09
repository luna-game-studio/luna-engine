//! Godot's `test_tab_bar.cpp`: tab operations, the current tab's rules, initialization out of a
//! tree, layout with clipping and offsets, and the mouse.

use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

/// A tab bar under the screen root, tabs not clipped.
fn bar(ui: &mut UiTestApp) -> Entity {
    let b = ui.spawn("tab_bar", ui.root);
    ui.get_mut::<UiTabBar>(b).clip_tabs = false;
    ui.step();
    ui.events();
    b
}

/// The `kind` events `src` sent since the last check, as their tab indices; other events are
/// dropped.
fn sent(ui: &mut UiTestApp, src: Entity, kind: &str) -> Vec<i64> {
    let evs = ui.events();
    evs.into_iter()
        .filter(|e| e.0.source == Some(src) && ui.kind_name(e.0.kind) == kind)
        .map(|e| e.0.i[0])
        .collect()
}

/// The `tab_selected` and `tab_changed` events `src` sent since the last check.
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

fn titled(ui: &mut UiTestApp, b: Entity, titles: &[&str]) {
    for t in titles {
        add_tab(ui.world(), b, t).unwrap();
    }
}

fn state(ui: &mut UiTestApp, b: Entity) -> (usize, i32, i32) {
    let n = tab_entities(ui.world(), b).len();
    (n, current_tab(ui.world(), b), previous_tab(ui.world(), b))
}

fn tab_mut(ui: &mut UiTestApp, b: Entity, i: i32) -> &mut UiTab {
    let t = tab_at(ui.world(), b, i).unwrap();
    ui.get_mut::<UiTab>(t)
}

#[test]
fn a_new_tab_bar_has_no_tabs() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    assert_eq!(state(&mut ui, b), (0, -1, -1));
}

#[test]
fn adding_the_first_tab_selects_it_unless_deselection_is_enabled() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    set_deselect_enabled(ui.world(), b, false).unwrap();
    add_tab(ui.world(), b, "tab0").unwrap();
    assert_eq!(state(&mut ui, b), (1, 0, -1));
    assert_eq!(signals(&mut ui, b), (vec![0], vec![0]));
    add_tab(ui.world(), b, "tab1").unwrap();
    assert_eq!(state(&mut ui, b), (2, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);
    add_tab(ui.world(), b, "tab2").unwrap();
    assert_eq!(state(&mut ui, b), (3, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);
    for i in 0..3 {
        assert_eq!(tab_title(ui.world(), b, i), format!("tab{i}"));
        let t = tab_at(ui.world(), b, i).unwrap();
        assert_eq!(ui.get::<UiTab>(t), UiTab::default());
        assert_eq!(ui.get::<text::UiLabel>(t).text_direction, text::TEXT_DIR_INHERITED);
    }

    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    set_deselect_enabled(ui.world(), b, true).unwrap();
    add_tab(ui.world(), b, "tab0").unwrap();
    assert_eq!(state(&mut ui, b), (1, -1, -1));
    add_tab(ui.world(), b, "tab1").unwrap();
    assert_eq!(state(&mut ui, b), (2, -1, -1));
    assert_eq!(signals(&mut ui, b), NONE);
}

#[test]
fn setting_the_tab_count_adds_untitled_tabs_and_removes_from_the_end_silently() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    set_tab_count(ui.world(), b, 3).unwrap();
    assert_eq!(state(&mut ui, b), (3, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);
    for i in 0..3 {
        assert_eq!(tab_title(ui.world(), b, i), "");
    }
    for i in 0..3 {
        set_tab_title(ui.world(), b, i, &format!("tab{i}")).unwrap();
    }
    set_tab_count(ui.world(), b, 2).unwrap();
    assert_eq!(state(&mut ui, b), (2, 0, -1));
    assert_eq!(tab_title(ui.world(), b, 0), "tab0");
    assert_eq!(tab_title(ui.world(), b, 1), "tab1");
    set_tab_count(ui.world(), b, 0).unwrap();
    assert_eq!(state(&mut ui, b), (0, -1, -1));
}

#[test]
fn clearing_tabs_is_silent() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    set_tab_count(ui.world(), b, 2).unwrap();
    assert_eq!(state(&mut ui, b), (2, 0, -1));
    ui.events();
    clear_tabs(ui.world(), b).unwrap();
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    assert_eq!(signals(&mut ui, b), NONE);
}

#[test]
fn removing_tabs_keeps_the_current_tab_and_changes_it_only_when_it_goes() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    set_current_tab(ui.world(), b, 1).unwrap();
    assert_eq!(state(&mut ui, b), (3, 1, 0));
    ui.events();

    remove_tab(ui.world(), b, 0).unwrap();
    assert_eq!(state(&mut ui, b), (2, 0, 0));
    assert_eq!(tab_title(ui.world(), b, 0), "tab1");
    assert_eq!(tab_title(ui.world(), b, 1), "tab2");
    assert_eq!(signals(&mut ui, b), NONE);

    remove_tab(ui.world(), b, 1).unwrap();
    assert_eq!(state(&mut ui, b), (1, 0, 0));
    assert_eq!(tab_title(ui.world(), b, 0), "tab1");
    assert_eq!(signals(&mut ui, b), NONE);

    remove_tab(ui.world(), b, 0).unwrap();
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    assert_eq!(signals(&mut ui, b), (vec![], vec![-1]));

    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    set_current_tab(ui.world(), b, 1).unwrap();
    set_current_tab(ui.world(), b, 2).unwrap();
    assert_eq!(state(&mut ui, b), (3, 2, 1));
    ui.events();
    remove_tab(ui.world(), b, 2).unwrap();
    assert_eq!(state(&mut ui, b), (2, 1, 1));
    assert_eq!(signals(&mut ui, b), (vec![], vec![1]));
}

#[test]
fn despawning_a_tab_node_removes_the_tab_by_the_same_rules() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    set_current_tab(ui.world(), b, 2).unwrap();
    ui.events();
    let t = tab_at(ui.world(), b, 2).unwrap();
    ui.world().despawn(t);
    ui.step();
    assert_eq!(state(&mut ui, b), (2, 1, 0));
    assert_eq!(signals(&mut ui, b), (vec![], vec![1]));
}

#[test]
fn moving_tabs_keeps_the_current_tab_on_its_tab_silently() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    set_current_tab(ui.world(), b, 1).unwrap();
    ui.events();
    let titles = |ui: &mut UiTestApp| (0..3).map(|i| tab_title(ui.world(), b, i)).collect::<Vec<_>>();

    move_tab(ui.world(), b, 0, 0).unwrap();
    assert_eq!(titles(&mut ui), ["tab0", "tab1", "tab2"]);
    assert_eq!(state(&mut ui, b), (3, 1, 0));

    move_tab(ui.world(), b, 0, 2).unwrap();
    assert_eq!(titles(&mut ui), ["tab1", "tab2", "tab0"]);
    assert_eq!(state(&mut ui, b), (3, 0, 2));

    move_tab(ui.world(), b, 1, 0).unwrap();
    assert_eq!(titles(&mut ui), ["tab2", "tab1", "tab0"]);
    assert_eq!(state(&mut ui, b), (3, 1, 2));
    assert_eq!(signals(&mut ui, b), NONE);

    // Moving tab nodes in the World is moving tabs.
    let last = tab_at(ui.world(), b, 2).unwrap();
    let first = tab_at(ui.world(), b, 0).unwrap();
    ui.world().attach(last, b, Some(first)).unwrap();
    ui.step();
    assert_eq!(titles(&mut ui), ["tab0", "tab2", "tab1"]);
    assert_eq!(state(&mut ui, b), (3, 2, 0));
    assert_eq!(signals(&mut ui, b), NONE);
}

#[test]
fn setting_the_current_tab_selects_and_changes_once_and_rejects_out_of_range() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    assert_eq!(state(&mut ui, b), (3, 0, -1));
    assert_eq!(signals(&mut ui, b), (vec![0], vec![0]));

    set_current_tab(ui.world(), b, 1).unwrap();
    assert_eq!(state(&mut ui, b), (3, 1, 0));
    assert_eq!(signals(&mut ui, b), (vec![1], vec![1]));

    set_current_tab(ui.world(), b, 1).unwrap();
    assert_eq!(state(&mut ui, b), (3, 1, 1));
    assert_eq!(signals(&mut ui, b), (vec![1], vec![]));

    assert!(set_current_tab(ui.world(), b, -5).is_err());
    assert!(set_current_tab(ui.world(), b, 5).is_err());
    assert_eq!(state(&mut ui, b), (3, 1, 1));
    assert_eq!(signals(&mut ui, b), NONE);
}

#[test]
fn deselection_allows_no_current_tab_and_disabling_it_selects_the_first_available() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    ui.events();

    set_deselect_enabled(ui.world(), b, true).unwrap();
    assert!(ui.get::<UiTabBar>(b).deselect_enabled);
    assert_eq!(state(&mut ui, b), (3, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);

    set_current_tab(ui.world(), b, -1).unwrap();
    assert_eq!(state(&mut ui, b), (3, -1, 0));
    assert_eq!(signals(&mut ui, b), (vec![-1], vec![-1]));

    clear_tabs(ui.world(), b).unwrap();
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    assert_eq!(state(&mut ui, b), (3, -1, -1));
    assert_eq!(signals(&mut ui, b), NONE);
    set_current_tab(ui.world(), b, -1).unwrap();
    ui.events();

    set_deselect_enabled(ui.world(), b, false).unwrap();
    assert!(!ui.get::<UiTabBar>(b).deselect_enabled);
    assert_eq!(state(&mut ui, b), (3, 0, -1));
    assert_eq!(signals(&mut ui, b), (vec![0], vec![0]));

    assert!(set_current_tab(ui.world(), b, -1).is_err());
    assert_eq!(state(&mut ui, b), (3, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);

    set_deselect_enabled(ui.world(), b, true).unwrap();
    tab_mut(&mut ui, b, 0).disabled = true;
    tab_mut(&mut ui, b, 1).hidden = true;
    set_current_tab(ui.world(), b, -1).unwrap();
    ui.events();
    set_deselect_enabled(ui.world(), b, false).unwrap();
    assert_eq!(state(&mut ui, b), (3, 2, -1));
    assert_eq!(signals(&mut ui, b), (vec![2], vec![2]));
}

#[test]
fn hiding_a_tab_keeps_the_current_tab_and_moves_the_later_tabs_over() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    set_current_tab(ui.world(), b, 1).unwrap();
    ui.step();
    ui.events();
    let rects: Vec<_> = (0..3).map(|i| tab_rect(ui.world(), b, i)).collect();
    assert!(rects[1][0] > rects[0][0] && rects[2][0] > rects[1][0], "{rects:?}");

    tab_mut(&mut ui, b, 1).hidden = true;
    ui.step();
    assert_eq!(state(&mut ui, b), (3, 1, 0));
    assert_eq!(signals(&mut ui, b), NONE);
    assert_eq!(tab_rect(ui.world(), b, 0), rects[0]);
    assert_eq!(tab_rect(ui.world(), b, 2), rects[1]);

    tab_mut(&mut ui, b, 1).hidden = false;
    ui.step();
    assert_eq!(state(&mut ui, b), (3, 1, 0));
    assert_eq!(signals(&mut ui, b), NONE);
    for (i, r) in rects.iter().enumerate() {
        assert_eq!(&tab_rect(ui.world(), b, i as i32), r);
    }
}

#[test]
fn disabling_a_tab_keeps_the_current_tab() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    set_current_tab(ui.world(), b, 1).unwrap();
    ui.events();
    tab_mut(&mut ui, b, 1).disabled = true;
    ui.step();
    assert_eq!(state(&mut ui, b), (3, 1, 0));
    tab_mut(&mut ui, b, 1).disabled = false;
    ui.step();
    assert_eq!(state(&mut ui, b), (3, 1, 0));
    assert_eq!(signals(&mut ui, b), NONE);
}

#[test]
fn select_next_available_skips_disabled_and_hidden_tabs_without_wrapping() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2", "tab3", "tab4"]);
    tab_mut(&mut ui, b, 2).disabled = true;
    tab_mut(&mut ui, b, 3).hidden = true;
    set_current_tab(ui.world(), b, 0).unwrap();
    assert_eq!(state(&mut ui, b), (5, 0, 0));
    ui.events();

    assert!(select_next_available(ui.world(), b));
    assert_eq!(state(&mut ui, b), (5, 1, 0));
    assert_eq!(signals(&mut ui, b), (vec![1], vec![1]));
    assert!(select_next_available(ui.world(), b));
    assert_eq!(state(&mut ui, b), (5, 4, 1));
    assert_eq!(signals(&mut ui, b), (vec![4], vec![4]));
    assert!(!select_next_available(ui.world(), b));
    assert_eq!(state(&mut ui, b), (5, 4, 1));
    assert_eq!(signals(&mut ui, b), NONE);

    remove_tab(ui.world(), b, 0).unwrap();
    remove_tab(ui.world(), b, 3).unwrap();
    assert_eq!(state(&mut ui, b), (3, 0, 0));
    ui.events();
    assert!(!select_next_available(ui.world(), b));
    assert_eq!(state(&mut ui, b), (3, 0, 0));
    assert_eq!(signals(&mut ui, b), NONE);

    remove_tab(ui.world(), b, 0).unwrap();
    assert_eq!(state(&mut ui, b), (2, -1, 0));
    ui.events();
    assert!(!select_next_available(ui.world(), b));
    assert_eq!(state(&mut ui, b), (2, -1, 0));

    clear_tabs(ui.world(), b).unwrap();
    assert!(!select_next_available(ui.world(), b));
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    assert_eq!(signals(&mut ui, b), NONE);
}

#[test]
fn select_previous_available_skips_disabled_and_hidden_tabs_without_wrapping() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2", "tab3", "tab4"]);
    tab_mut(&mut ui, b, 1).disabled = true;
    tab_mut(&mut ui, b, 2).hidden = true;
    set_current_tab(ui.world(), b, 4).unwrap();
    assert_eq!(state(&mut ui, b), (5, 4, 0));
    ui.events();

    assert!(select_previous_available(ui.world(), b));
    assert_eq!(state(&mut ui, b), (5, 3, 4));
    assert_eq!(signals(&mut ui, b), (vec![3], vec![3]));
    assert!(select_previous_available(ui.world(), b));
    assert_eq!(state(&mut ui, b), (5, 0, 3));
    assert_eq!(signals(&mut ui, b), (vec![0], vec![0]));
    assert!(!select_previous_available(ui.world(), b));
    assert_eq!(state(&mut ui, b), (5, 0, 3));

    remove_tab(ui.world(), b, 4).unwrap();
    remove_tab(ui.world(), b, 3).unwrap();
    assert_eq!(state(&mut ui, b), (3, 0, 2));
    ui.events();
    assert!(!select_previous_available(ui.world(), b));
    assert_eq!(state(&mut ui, b), (3, 0, 2));

    remove_tab(ui.world(), b, 0).unwrap();
    assert_eq!(state(&mut ui, b), (2, -1, 1));
    ui.events();
    assert!(!select_previous_available(ui.world(), b));
    assert_eq!(state(&mut ui, b), (2, -1, 1));

    clear_tabs(ui.world(), b).unwrap();
    assert!(!select_previous_available(ui.world(), b));
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    assert_eq!(signals(&mut ui, b), NONE);
}
