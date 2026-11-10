//! Godot's `test_tab_bar.cpp`: tab operations, the current tab's rules, initialization out of a
//! tree, layout with clipping and offsets, and the mouse.

use luna_ecs::Entity;
use luna_platform::MouseButton;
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

/// The tab events `src` sent since the last check, in order, as (kind, tab index); other events
/// are dropped.
fn sent(ui: &mut UiTestApp, src: Entity) -> Vec<(String, i64)> {
    let evs = ui.events();
    evs.into_iter()
        .filter(|e| e.0.source == Some(src))
        .map(|e| (ui.kind_name(e.0.kind), e.0.i[0]))
        .filter(|(k, _)| k.starts_with("tab_") || k == "active_tab_rearranged")
        .collect()
}

fn evs(list: &[(&str, i64)]) -> Vec<(String, i64)> {
    list.iter().map(|&(k, i)| (k.to_string(), i)).collect()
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
        add_tab(ui.registry(), b, t).unwrap();
    }
}

fn state(ui: &mut UiTestApp, b: Entity) -> (usize, i32, i32) {
    let n = tab_entities(ui.registry(), b).len();
    (
        n,
        current_tab(ui.registry(), b),
        previous_tab(ui.registry(), b),
    )
}

fn tab_mut(ui: &mut UiTestApp, b: Entity, i: i32) -> &mut UiTab {
    let t = tab_at(ui.registry(), b, i).unwrap();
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
    set_deselect_enabled(ui.registry(), b, false).unwrap();
    add_tab(ui.registry(), b, "tab0").unwrap();
    assert_eq!(state(&mut ui, b), (1, 0, -1));
    assert_eq!(signals(&mut ui, b), (vec![0], vec![0]));
    add_tab(ui.registry(), b, "tab1").unwrap();
    assert_eq!(state(&mut ui, b), (2, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);
    add_tab(ui.registry(), b, "tab2").unwrap();
    assert_eq!(state(&mut ui, b), (3, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);
    for i in 0..3 {
        assert_eq!(tab_title(ui.registry(), b, i), format!("tab{i}"));
        let t = tab_at(ui.registry(), b, i).unwrap();
        assert_eq!(ui.get::<UiTab>(t), UiTab::default());
        assert_eq!(
            ui.get::<text::UiLabel>(t).text_direction,
            text::TEXT_DIR_INHERITED
        );
    }

    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    set_deselect_enabled(ui.registry(), b, true).unwrap();
    add_tab(ui.registry(), b, "tab0").unwrap();
    assert_eq!(state(&mut ui, b), (1, -1, -1));
    add_tab(ui.registry(), b, "tab1").unwrap();
    assert_eq!(state(&mut ui, b), (2, -1, -1));
    assert_eq!(signals(&mut ui, b), NONE);
}

#[test]
fn setting_the_tab_count_adds_untitled_tabs_and_removes_from_the_end_silently() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    set_tab_count(ui.registry(), b, 3).unwrap();
    assert_eq!(state(&mut ui, b), (3, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);
    for i in 0..3 {
        assert_eq!(tab_title(ui.registry(), b, i), "");
    }
    for i in 0..3 {
        set_tab_title(ui.registry(), b, i, &format!("tab{i}")).unwrap();
    }
    set_tab_count(ui.registry(), b, 2).unwrap();
    assert_eq!(state(&mut ui, b), (2, 0, -1));
    assert_eq!(tab_title(ui.registry(), b, 0), "tab0");
    assert_eq!(tab_title(ui.registry(), b, 1), "tab1");
    set_tab_count(ui.registry(), b, 0).unwrap();
    assert_eq!(state(&mut ui, b), (0, -1, -1));
}

#[test]
fn clearing_tabs_is_silent() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    set_tab_count(ui.registry(), b, 2).unwrap();
    assert_eq!(state(&mut ui, b), (2, 0, -1));
    ui.events();
    clear_tabs(ui.registry(), b).unwrap();
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    assert_eq!(signals(&mut ui, b), NONE);
}

#[test]
fn removing_tabs_keeps_the_current_tab_and_changes_it_only_when_it_goes() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    set_current_tab(ui.registry(), b, 1).unwrap();
    assert_eq!(state(&mut ui, b), (3, 1, 0));
    ui.events();

    remove_tab(ui.registry(), b, 0).unwrap();
    assert_eq!(state(&mut ui, b), (2, 0, 0));
    assert_eq!(tab_title(ui.registry(), b, 0), "tab1");
    assert_eq!(tab_title(ui.registry(), b, 1), "tab2");
    assert_eq!(signals(&mut ui, b), NONE);

    remove_tab(ui.registry(), b, 1).unwrap();
    assert_eq!(state(&mut ui, b), (1, 0, 0));
    assert_eq!(tab_title(ui.registry(), b, 0), "tab1");
    assert_eq!(signals(&mut ui, b), NONE);

    remove_tab(ui.registry(), b, 0).unwrap();
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    assert_eq!(signals(&mut ui, b), (vec![], vec![-1]));

    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    set_current_tab(ui.registry(), b, 1).unwrap();
    set_current_tab(ui.registry(), b, 2).unwrap();
    assert_eq!(state(&mut ui, b), (3, 2, 1));
    ui.events();
    remove_tab(ui.registry(), b, 2).unwrap();
    assert_eq!(state(&mut ui, b), (2, 1, 1));
    assert_eq!(signals(&mut ui, b), (vec![], vec![1]));
}

#[test]
fn despawning_a_tab_node_removes_the_tab_by_the_same_rules() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    set_current_tab(ui.registry(), b, 2).unwrap();
    ui.events();
    let t = tab_at(ui.registry(), b, 2).unwrap();
    ui.registry().despawn(t);
    ui.step();
    assert_eq!(state(&mut ui, b), (2, 1, 0));
    assert_eq!(signals(&mut ui, b), (vec![], vec![1]));
}

#[test]
fn moving_tabs_keeps_the_current_tab_on_its_tab_silently() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    set_current_tab(ui.registry(), b, 1).unwrap();
    ui.events();
    let titles = |ui: &mut UiTestApp| {
        (0..3)
            .map(|i| tab_title(ui.registry(), b, i))
            .collect::<Vec<_>>()
    };

    move_tab(ui.registry(), b, 0, 0).unwrap();
    assert_eq!(titles(&mut ui), ["tab0", "tab1", "tab2"]);
    assert_eq!(state(&mut ui, b), (3, 1, 0));

    move_tab(ui.registry(), b, 0, 2).unwrap();
    assert_eq!(titles(&mut ui), ["tab1", "tab2", "tab0"]);
    assert_eq!(state(&mut ui, b), (3, 0, 2));

    move_tab(ui.registry(), b, 1, 0).unwrap();
    assert_eq!(titles(&mut ui), ["tab2", "tab1", "tab0"]);
    assert_eq!(state(&mut ui, b), (3, 1, 2));
    assert_eq!(signals(&mut ui, b), NONE);

    // Moving tab nodes in the Registry is moving tabs.
    let last = tab_at(ui.registry(), b, 2).unwrap();
    let first = tab_at(ui.registry(), b, 0).unwrap();
    ui.registry().attach(last, b, Some(first)).unwrap();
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

    set_current_tab(ui.registry(), b, 1).unwrap();
    assert_eq!(state(&mut ui, b), (3, 1, 0));
    assert_eq!(signals(&mut ui, b), (vec![1], vec![1]));

    set_current_tab(ui.registry(), b, 1).unwrap();
    assert_eq!(state(&mut ui, b), (3, 1, 1));
    assert_eq!(signals(&mut ui, b), (vec![1], vec![]));

    assert!(set_current_tab(ui.registry(), b, -5).is_err());
    assert!(set_current_tab(ui.registry(), b, 5).is_err());
    assert_eq!(state(&mut ui, b), (3, 1, 1));
    assert_eq!(signals(&mut ui, b), NONE);
}

#[test]
fn deselection_allows_no_current_tab_and_disabling_it_selects_the_first_available() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    ui.events();

    set_deselect_enabled(ui.registry(), b, true).unwrap();
    assert!(ui.get::<UiTabBar>(b).deselect_enabled);
    assert_eq!(state(&mut ui, b), (3, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);

    set_current_tab(ui.registry(), b, -1).unwrap();
    assert_eq!(state(&mut ui, b), (3, -1, 0));
    assert_eq!(signals(&mut ui, b), (vec![-1], vec![-1]));

    clear_tabs(ui.registry(), b).unwrap();
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    assert_eq!(state(&mut ui, b), (3, -1, -1));
    assert_eq!(signals(&mut ui, b), NONE);
    set_current_tab(ui.registry(), b, -1).unwrap();
    ui.events();

    set_deselect_enabled(ui.registry(), b, false).unwrap();
    assert!(!ui.get::<UiTabBar>(b).deselect_enabled);
    assert_eq!(state(&mut ui, b), (3, 0, -1));
    assert_eq!(signals(&mut ui, b), (vec![0], vec![0]));

    assert!(set_current_tab(ui.registry(), b, -1).is_err());
    assert_eq!(state(&mut ui, b), (3, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);

    set_deselect_enabled(ui.registry(), b, true).unwrap();
    tab_mut(&mut ui, b, 0).disabled = true;
    tab_mut(&mut ui, b, 1).hidden = true;
    set_current_tab(ui.registry(), b, -1).unwrap();
    ui.events();
    set_deselect_enabled(ui.registry(), b, false).unwrap();
    assert_eq!(state(&mut ui, b), (3, 2, -1));
    assert_eq!(signals(&mut ui, b), (vec![2], vec![2]));
}

#[test]
fn hiding_a_tab_keeps_the_current_tab_and_moves_the_later_tabs_over() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    set_current_tab(ui.registry(), b, 1).unwrap();
    ui.step();
    ui.events();
    let rects: Vec<_> = (0..3).map(|i| tab_rect(ui.registry(), b, i)).collect();
    assert!(
        rects[1][0] > rects[0][0] && rects[2][0] > rects[1][0],
        "{rects:?}"
    );

    tab_mut(&mut ui, b, 1).hidden = true;
    ui.step();
    assert_eq!(state(&mut ui, b), (3, 1, 0));
    assert_eq!(signals(&mut ui, b), NONE);
    assert_eq!(tab_rect(ui.registry(), b, 0), rects[0]);
    assert_eq!(tab_rect(ui.registry(), b, 2), rects[1]);

    tab_mut(&mut ui, b, 1).hidden = false;
    ui.step();
    assert_eq!(state(&mut ui, b), (3, 1, 0));
    assert_eq!(signals(&mut ui, b), NONE);
    for (i, r) in rects.iter().enumerate() {
        assert_eq!(&tab_rect(ui.registry(), b, i as i32), r);
    }
}

#[test]
fn disabling_a_tab_keeps_the_current_tab() {
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["tab0", "tab1", "tab2"]);
    set_current_tab(ui.registry(), b, 1).unwrap();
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
    set_current_tab(ui.registry(), b, 0).unwrap();
    assert_eq!(state(&mut ui, b), (5, 0, 0));
    ui.events();

    assert!(select_next_available(ui.registry(), b));
    assert_eq!(state(&mut ui, b), (5, 1, 0));
    assert_eq!(signals(&mut ui, b), (vec![1], vec![1]));
    assert!(select_next_available(ui.registry(), b));
    assert_eq!(state(&mut ui, b), (5, 4, 1));
    assert_eq!(signals(&mut ui, b), (vec![4], vec![4]));
    assert!(!select_next_available(ui.registry(), b));
    assert_eq!(state(&mut ui, b), (5, 4, 1));
    assert_eq!(signals(&mut ui, b), NONE);

    remove_tab(ui.registry(), b, 0).unwrap();
    remove_tab(ui.registry(), b, 3).unwrap();
    assert_eq!(state(&mut ui, b), (3, 0, 0));
    ui.events();
    assert!(!select_next_available(ui.registry(), b));
    assert_eq!(state(&mut ui, b), (3, 0, 0));
    assert_eq!(signals(&mut ui, b), NONE);

    remove_tab(ui.registry(), b, 0).unwrap();
    assert_eq!(state(&mut ui, b), (2, -1, 0));
    ui.events();
    assert!(!select_next_available(ui.registry(), b));
    assert_eq!(state(&mut ui, b), (2, -1, 0));

    clear_tabs(ui.registry(), b).unwrap();
    assert!(!select_next_available(ui.registry(), b));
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
    set_current_tab(ui.registry(), b, 4).unwrap();
    assert_eq!(state(&mut ui, b), (5, 4, 0));
    ui.events();

    assert!(select_previous_available(ui.registry(), b));
    assert_eq!(state(&mut ui, b), (5, 3, 4));
    assert_eq!(signals(&mut ui, b), (vec![3], vec![3]));
    assert!(select_previous_available(ui.registry(), b));
    assert_eq!(state(&mut ui, b), (5, 0, 3));
    assert_eq!(signals(&mut ui, b), (vec![0], vec![0]));
    assert!(!select_previous_available(ui.registry(), b));
    assert_eq!(state(&mut ui, b), (5, 0, 3));

    remove_tab(ui.registry(), b, 4).unwrap();
    remove_tab(ui.registry(), b, 3).unwrap();
    assert_eq!(state(&mut ui, b), (3, 0, 2));
    ui.events();
    assert!(!select_previous_available(ui.registry(), b));
    assert_eq!(state(&mut ui, b), (3, 0, 2));

    remove_tab(ui.registry(), b, 0).unwrap();
    assert_eq!(state(&mut ui, b), (2, -1, 1));
    ui.events();
    assert!(!select_previous_available(ui.registry(), b));
    assert_eq!(state(&mut ui, b), (2, -1, 1));

    clear_tabs(ui.registry(), b).unwrap();
    assert!(!select_previous_available(ui.registry(), b));
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    assert_eq!(signals(&mut ui, b), NONE);
}

/// A tab bar out of any root's tree.
fn loose_bar(ui: &mut UiTestApp) -> Entity {
    let b = spawn(ui.registry(), "tab_bar", None).unwrap();
    ui.events();
    b
}

#[test]
fn a_current_tab_set_before_the_tabs_applies_when_the_tab_count_is_first_set() {
    let mut ui = UiTestApp::new();
    let b = loose_bar(&mut ui);
    set_current_tab(ui.registry(), b, 1).unwrap();
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    assert_eq!(signals(&mut ui, b), NONE);

    set_tab_count(ui.registry(), b, 2).unwrap();
    assert_eq!(state(&mut ui, b), (2, 1, 0));
    assert_eq!(signals(&mut ui, b), (vec![1], vec![1]));

    // Only the first time.
    assert!(set_current_tab(ui.registry(), b, 2).is_err());
    assert_eq!(state(&mut ui, b), (2, 1, 0));
    set_tab_count(ui.registry(), b, 3).unwrap();
    assert_eq!(state(&mut ui, b), (3, 1, 0));
    assert_eq!(signals(&mut ui, b), NONE);
}

#[test]
fn without_a_current_tab_set_before_the_first_tab_count_selects_the_first_tab_silently() {
    let mut ui = UiTestApp::new();
    let b = loose_bar(&mut ui);
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    set_tab_count(ui.registry(), b, 2).unwrap();
    assert_eq!(state(&mut ui, b), (2, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);
}

#[test]
fn a_current_tab_set_before_the_tabs_past_the_new_count_is_dropped() {
    let mut ui = UiTestApp::new();
    let b = loose_bar(&mut ui);
    set_current_tab(ui.registry(), b, 100).unwrap();
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    set_tab_count(ui.registry(), b, 2).unwrap();
    assert_eq!(state(&mut ui, b), (2, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);
}

#[test]
fn a_current_tab_set_before_the_tabs_is_dropped_when_the_bar_enters_a_tree_first() {
    let mut ui = UiTestApp::new();
    let b = loose_bar(&mut ui);
    set_current_tab(ui.registry(), b, 1).unwrap();
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    let root = ui.root;
    ui.registry().attach(b, root, None).unwrap();
    ui.step();
    assert_eq!(state(&mut ui, b), (0, -1, -1));
    assert_eq!(signals(&mut ui, b), NONE);
    set_tab_count(ui.registry(), b, 2).unwrap();
    assert_eq!(state(&mut ui, b), (2, 0, -1));
    assert_eq!(signals(&mut ui, b), NONE);
}

/// A tab bar with three tabs of different widths, laid out at its minimum size.
fn three_tabs(ui: &mut UiTestApp) -> (Entity, [f32; 2], Vec<[f32; 4]>) {
    let b = bar(ui);
    titled(ui, b, &["tab0", "tab1 ", "tab2    "]);
    ui.step();
    let rects = (0..3).map(|i| tab_rect(ui.registry(), b, i)).collect();
    ui.events();
    (b, ui.size(b), rects)
}

fn icon_width(ui: &mut UiTestApp, e: Entity, name: &str) -> f32 {
    let t = style::value(ui.registry(), e, style::DATA_ICON, name)
        .entity()
        .unwrap();
    ui.get::<draw::UiTexture>(t).width as f32
}

#[test]
fn tabs_sit_next_to_each_other_filling_the_bar() {
    let mut ui = UiTestApp::new();
    let (_, all, r) = three_tabs(&mut ui);
    assert_eq!(r[0][0], 0.0);
    assert_eq!(r[1][0], r[0][2]);
    assert_eq!(r[2][0], r[1][0] + r[1][2]);
    assert_eq!(r[2][0] + r[2][2], all[0]);
    assert!(r.iter().all(|r| r[2] > 0.0 && r[1] == 0.0));
    assert!(r[0][3] == r[1][3] && r[1][3] == r[2][3]);
    // Wider titles make wider tabs.
    assert!(r[0][2] < r[1][2] && r[1][2] < r[2][2], "{r:?}");
}

#[test]
fn tab_alignment_puts_the_tabs_at_the_start_end_or_centre() {
    let mut ui = UiTestApp::new();
    let (b, all, _) = three_tabs(&mut ui);
    set_size(ui.registry(), b, [all[0] + 100.0, all[1]], false).unwrap();
    let rects = |ui: &mut UiTestApp| {
        (0..3)
            .map(|i| tab_rect(ui.registry(), b, i))
            .collect::<Vec<_>>()
    };

    ui.get_mut::<UiTabBar>(b).alignment = ALIGNMENT_LEFT;
    ui.step();
    let r = rects(&mut ui);
    assert_eq!(r[0][0], 0.0);
    assert_eq!(r[1][0], r[0][2]);
    assert_eq!(r[2][0], r[1][0] + r[1][2]);

    ui.get_mut::<UiTabBar>(b).alignment = ALIGNMENT_RIGHT;
    ui.step();
    let r = rects(&mut ui);
    assert_eq!(r[2][0], ui.size(b)[0] - r[2][2]);
    assert_eq!(r[1][0], r[2][0] - r[1][2]);
    assert_eq!(r[0][0], r[1][0] - r[0][2]);

    ui.get_mut::<UiTabBar>(b).alignment = ALIGNMENT_CENTER;
    ui.step();
    let r = rects(&mut ui);
    assert_eq!(r[0][0], ui.size(b)[0] / 2.0 - all[0] / 2.0);
    assert_eq!(r[1][0], r[0][0] + r[0][2]);
    assert_eq!(r[2][0], r[1][0] + r[1][2]);
}

#[test]
fn clipping_tabs_shrinks_the_minimum_to_the_widest_tab_and_the_arrows() {
    let mut ui = UiTestApp::new();
    let (b, all, r) = three_tabs(&mut ui);
    assert_eq!(ui.get::<UiTabBar>(b).offset, 0);
    assert_eq!(ui.get::<UiMeasure>(b).min, ui.size(b));
    assert_eq!(all[0], r[0][2] + r[1][2] + r[2][2]);
    assert_eq!(all[1], r[0][3].max(r[1][3]).max(r[2][3]));

    ui.get_mut::<UiTabBar>(b).clip_tabs = true;
    ui.step();
    assert_eq!(ui.get::<UiTabBar>(b).offset, 0);
    let arrows = icon_width(&mut ui, b, "decrement") + icon_width(&mut ui, b, "increment");
    let widest = r[0][2].max(r[1][2]).max(r[2][2]);
    assert_eq!(ui.get::<UiMeasure>(b).min, [arrows + widest, all[1]]);
    assert_eq!(ui.size(b), [arrows + widest, all[1]]);
}

#[test]
fn ensure_tab_visible_scrolls_the_offset_only_as_far_as_needed() {
    let mut ui = UiTestApp::new();
    let (b, all, r) = three_tabs(&mut ui);
    ui.get_mut::<UiTabBar>(b).scroll_to_selected = false;
    ui.get_mut::<UiTabBar>(b).clip_tabs = true;
    let arrows = icon_width(&mut ui, b, "decrement") + icon_width(&mut ui, b, "increment");
    set_size(
        ui.registry(),
        b,
        [r[2][2] + r[1][2] + arrows, all[1]],
        false,
    )
    .unwrap();
    ui.step();
    assert_eq!(ui.get::<UiTabBar>(b).offset, 0);
    assert!(offset_buttons_visible(ui.registry(), b));

    ensure_tab_visible(ui.registry(), b, 2).unwrap();
    assert_eq!(ui.get::<UiTabBar>(b).offset, 1);
    assert_eq!(tab_rect(ui.registry(), b, 1)[0], 0.0);
    assert_eq!(tab_rect(ui.registry(), b, 2)[0], r[1][2]);

    set_tab_offset(ui.registry(), b, 2).unwrap();
    assert_eq!(ui.get::<UiTabBar>(b).offset, 2);
    assert_eq!(tab_rect(ui.registry(), b, 2)[0], 0.0);

    ensure_tab_visible(ui.registry(), b, 1).unwrap();
    assert_eq!(ui.get::<UiTabBar>(b).offset, 1);
    assert_eq!(tab_rect(ui.registry(), b, 1)[0], 0.0);
    assert_eq!(tab_rect(ui.registry(), b, 2)[0], r[1][2]);

    ensure_tab_visible(ui.registry(), b, 2).unwrap();
    assert_eq!(ui.get::<UiTabBar>(b).offset, 1);
    assert_eq!(tab_rect(ui.registry(), b, 2)[0], r[1][2]);
}

fn press(ui: &mut UiTestApp, at: [f32; 2]) {
    ui.mouse_button(at, MouseButton::Left, true);
}

fn release(ui: &mut UiTestApp, at: [f32; 2]) {
    ui.mouse_button(at, MouseButton::Left, false);
}

fn titles(ui: &mut UiTestApp, b: Entity) -> Vec<String> {
    let n = tab_entities(ui.registry(), b).len() as i32;
    (0..n).map(|i| tab_title(ui.registry(), b, i)).collect()
}

fn pos(r: [f32; 4]) -> [f32; 2] {
    [r[0], r[1]]
}

#[test]
fn hovering_tabs_reports_each_newly_hovered_tab_once() {
    let mut ui = UiTestApp::new();
    let (b, _, r) = three_tabs(&mut ui);
    assert_eq!(hovered_tab(ui.registry(), b), -1);

    ui.mouse_motion(pos(r[0]));
    assert_eq!(sent(&mut ui, b), evs(&[("tab_hovered", 0)]));
    assert_eq!(hovered_tab(ui.registry(), b), 0);

    ui.mouse_motion([r[0][0] + 2.0, r[0][1] + 2.0]);
    assert_eq!(sent(&mut ui, b), evs(&[]));
    assert_eq!(hovered_tab(ui.registry(), b), 0);

    ui.mouse_motion(pos(r[1]));
    assert_eq!(sent(&mut ui, b), evs(&[("tab_hovered", 1)]));
    assert_eq!(hovered_tab(ui.registry(), b), 1);

    ui.mouse_motion([500.0, 500.0]);
    assert_eq!(sent(&mut ui, b), evs(&[]));
    assert_eq!(hovered_tab(ui.registry(), b), -1);
}

#[test]
fn pressing_a_tab_makes_it_current_and_reports_the_click() {
    let mut ui = UiTestApp::new();
    let (b, _, r) = three_tabs(&mut ui);
    assert_eq!(state(&mut ui, b), (3, 0, -1));

    press(&mut ui, pos(r[1]));
    assert_eq!(state(&mut ui, b), (3, 1, 0));
    assert_eq!(
        sent(&mut ui, b),
        evs(&[
            ("tab_hovered", 1),
            ("tab_selected", 1),
            ("tab_changed", 1),
            ("tab_clicked", 1)
        ])
    );
    release(&mut ui, pos(r[1]));

    press(&mut ui, pos(r[1]));
    assert_eq!(state(&mut ui, b), (3, 1, 1));
    assert_eq!(
        sent(&mut ui, b),
        evs(&[("tab_selected", 1), ("tab_clicked", 1)])
    );
}

#[test]
fn the_close_button_reports_its_tab_on_release_without_selecting_or_removing_it() {
    let mut ui = UiTestApp::new();
    let (b, _, _) = three_tabs(&mut ui);
    let close = {
        let t = style::value(ui.registry(), b, style::DATA_ICON, "close")
            .entity()
            .unwrap();
        let t = ui.get::<draw::UiTexture>(t);
        [t.width as f32, t.height as f32]
    };
    let sep = style::value(ui.registry(), b, style::DATA_CONSTANT, "h_separation").int() as f32;
    let hovered = style::value(ui.registry(), b, style::DATA_STYLEBOX, "tab_hovered").entity();
    let margin = style::StyleBox::get(ui.registry(), hovered.unwrap())
        .unwrap()
        .margin(style::SIDE_RIGHT);
    ui.get_mut::<UiTabBar>(b).close_policy = CLOSE_BUTTON_SHOW_ALWAYS;
    ui.step();
    let r = tab_rect(ui.registry(), b, 0);
    let at = [
        r[0] + r[2] - close[0] - sep - margin + 1.0,
        r[1] + (r[3] - close[1]) / 2.0 + 1.0,
    ];
    ui.mouse_motion(at);
    ui.events();
    press(&mut ui, at);
    release(&mut ui, at);
    assert_eq!(sent(&mut ui, b), evs(&[("tab_close_pressed", 0)]));
    assert_eq!(state(&mut ui, b), (3, 0, -1));
}

#[test]
fn dragging_a_tab_rearranges_the_bar_only_when_enabled() {
    let mut ui = UiTestApp::new();
    let (b, _, r) = three_tabs(&mut ui);
    let order = ["tab0", "tab1 ", "tab2    "];
    assert!(!ui.get::<UiTabBar>(b).drag_to_rearrange);
    press(&mut ui, pos(r[0]));
    ui.mouse_motion(pos(r[1]));
    assert!(!dragging(ui.registry()));
    release(&mut ui, pos(r[1]));
    assert!(!dragging(ui.registry()));
    assert_eq!(titles(&mut ui, b), order);
    let log = sent(&mut ui, b);
    assert!(
        log.iter()
            .all(|(k, _)| k != "active_tab_rearranged" && k != "tab_changed")
    );

    ui.get_mut::<UiTabBar>(b).drag_to_rearrange = true;
    // Dropped on the tab it came from: nothing moves.
    press(&mut ui, pos(r[0]));
    ui.mouse_motion(pos(r[1]));
    ui.mouse_motion(pos(r[0]));
    assert!(dragging(ui.registry()));
    release(&mut ui, pos(r[0]));
    assert!(!dragging(ui.registry()));
    assert_eq!(titles(&mut ui, b), order);
    let log = sent(&mut ui, b);
    assert!(
        log.iter()
            .all(|(k, _)| k != "active_tab_rearranged" && k != "tab_changed")
    );

    // The first tab after the second.
    press(&mut ui, pos(r[0]));
    ui.mouse_motion(pos(r[1]));
    assert!(dragging(ui.registry()));
    ui.events();
    release(&mut ui, [r[1][0] + r[1][2] / 2.0 + 1.0, r[1][1]]);
    assert!(!dragging(ui.registry()));
    assert_eq!(titles(&mut ui, b), ["tab1 ", "tab0", "tab2    "]);
    assert_eq!(current_tab(ui.registry(), b), 1);
    let log = sent(&mut ui, b);
    assert!(
        log.contains(&("active_tab_rearranged".into(), 1)),
        "{log:?}"
    );
    assert!(log.contains(&("tab_selected".into(), 1)), "{log:?}");
    assert!(!log.iter().any(|(k, _)| k == "tab_changed"), "{log:?}");

    // The last tab first.
    let r: Vec<_> = (0..3).map(|i| tab_rect(ui.registry(), b, i)).collect();
    press(&mut ui, pos(r[2]));
    ui.mouse_motion(pos(r[0]));
    assert!(dragging(ui.registry()));
    let log = sent(&mut ui, b);
    assert!(log.contains(&("tab_changed".into(), 2)), "{log:?}");
    release(&mut ui, pos(r[0]));
    assert_eq!(titles(&mut ui, b), ["tab2    ", "tab1 ", "tab0"]);
    assert_eq!(current_tab(ui.registry(), b), 0);
    let log = sent(&mut ui, b);
    assert!(
        log.contains(&("active_tab_rearranged".into(), 0)),
        "{log:?}"
    );
    assert!(log.contains(&("tab_selected".into(), 0)), "{log:?}");
    assert!(!log.iter().any(|(k, _)| k == "tab_changed"), "{log:?}");
}

#[test]
fn dragging_a_tab_to_another_bar_needs_both_enabled_and_one_rearrange_group() {
    let mut ui = UiTestApp::new();
    let (b, all, _) = three_tabs(&mut ui);
    let target = bar(&mut ui);
    add_tab(ui.registry(), target, "other_tab0").unwrap();
    set_position(ui.registry(), target, all, false).unwrap();
    ui.step();
    let tr = tab_rect(ui.registry(), target, 0);
    ui.get_mut::<UiTabBar>(b).drag_to_rearrange = true;
    ui.get_mut::<UiTabBar>(b).rearrange_group = 1;
    let after_first = [all[0] + tr[0] + tr[2] / 2.0 + 1.0, all[1] + tr[1]];

    let drag = |ui: &mut UiTestApp, to: [f32; 2]| {
        let at = pos(tab_rect(ui.registry(), b, 0));
        press(ui, at);
        ui.mouse_motion([at[0] + 20.0, at[1]]);
        ui.mouse_motion(to);
        assert!(dragging(ui.registry()));
        release(ui, to);
        assert!(!dragging(ui.registry()));
    };
    let counts = |ui: &mut UiTestApp| {
        (
            tab_entities(ui.registry(), b).len(),
            tab_entities(ui.registry(), target).len(),
        )
    };

    // The target does not take drags.
    drag(&mut ui, after_first);
    assert_eq!(counts(&mut ui), (3, 1));
    // No group.
    ui.get_mut::<UiTabBar>(target).drag_to_rearrange = true;
    ui.get_mut::<UiTabBar>(b).rearrange_group = -1;
    drag(&mut ui, after_first);
    assert_eq!(counts(&mut ui), (3, 1));
    // Another group.
    ui.get_mut::<UiTabBar>(b).rearrange_group = 1;
    ui.get_mut::<UiTabBar>(target).rearrange_group = 2;
    drag(&mut ui, after_first);
    assert_eq!(counts(&mut ui), (3, 1));
    let log = sent(&mut ui, b);
    assert!(
        !log.iter()
            .any(|(k, _)| k == "tab_changed" || k == "active_tab_rearranged")
    );

    // One group: the tab moves after the target's first tab and becomes current there.
    ui.get_mut::<UiTabBar>(target).rearrange_group = 1;
    drag(&mut ui, after_first);
    assert_eq!(counts(&mut ui), (2, 2));
    assert_eq!(titles(&mut ui, b), ["tab1 ", "tab2    "]);
    assert_eq!(titles(&mut ui, target), ["other_tab0", "tab0"]);
    assert_eq!(current_tab(ui.registry(), b), 0);
    assert_eq!(current_tab(ui.registry(), target), 1);
    let log = sent(&mut ui, b);
    assert_eq!(
        log.iter()
            .filter(|(k, _)| k != "tab_hovered")
            .cloned()
            .collect::<Vec<_>>(),
        evs(&[("tab_selected", 0), ("tab_clicked", 0), ("tab_changed", 0)])
    );

    // At the target's start.
    let start = all;
    drag(&mut ui, start);
    assert_eq!(counts(&mut ui), (1, 3));
    assert_eq!(titles(&mut ui, b), ["tab2    "]);
    assert_eq!(titles(&mut ui, target), ["tab1 ", "other_tab0", "tab0"]);
    assert_eq!(current_tab(ui.registry(), b), 0);
    assert_eq!(current_tab(ui.registry(), target), 0);
    let log = sent(&mut ui, b);
    assert_eq!(
        log.iter()
            .filter(|(k, _)| k != "tab_hovered")
            .cloned()
            .collect::<Vec<_>>(),
        evs(&[("tab_selected", 0), ("tab_clicked", 0), ("tab_changed", 0)])
    );
}

#[test]
fn arrow_keys_select_the_next_and_previous_available_tab_of_the_focused_bar() {
    let mut ui = UiTestApp::new();
    let (b, _, _) = three_tabs(&mut ui);
    tab_mut(&mut ui, b, 1).disabled = true;
    grab_focus(ui.registry(), b).unwrap();
    ui.step();
    ui.events();
    ui.key("ArrowRight", true);
    ui.key("ArrowRight", false);
    assert_eq!(current_tab(ui.registry(), b), 2);
    assert_eq!(signals(&mut ui, b), (vec![2], vec![2]));
    ui.key("ArrowRight", true);
    ui.key("ArrowRight", false);
    assert_eq!(current_tab(ui.registry(), b), 2);
    ui.key("ArrowLeft", true);
    ui.key("ArrowLeft", false);
    assert_eq!(current_tab(ui.registry(), b), 0);
}

#[test]
fn clipped_tabs_scroll_with_the_wheel_and_the_offset_arrows() {
    let mut ui = UiTestApp::new();
    let (b, all, r) = three_tabs(&mut ui);
    ui.get_mut::<UiTabBar>(b).scroll_to_selected = false;
    ui.get_mut::<UiTabBar>(b).clip_tabs = true;
    let arrows = icon_width(&mut ui, b, "decrement") + icon_width(&mut ui, b, "increment");
    let width = r[2][2] + r[1][2] + arrows;
    set_size(ui.registry(), b, [width, all[1]], false).unwrap();
    ui.step();
    assert!(offset_buttons_visible(ui.registry(), b));
    let mid = all[1] / 2.0;

    ui.wheel([5.0, mid], [0.0, -1.0]);
    ui.step();
    assert_eq!(ui.get::<UiTabBar>(b).offset, 1);
    ui.wheel([5.0, mid], [0.0, 1.0]);
    ui.step();
    assert_eq!(ui.get::<UiTabBar>(b).offset, 0);

    // The increment arrow is the last one; the decrement arrow sits before it.
    ui.click([width - 2.0, mid]);
    assert_eq!(ui.get::<UiTabBar>(b).offset, 1);
    ui.click([width - arrows + 2.0, mid]);
    assert_eq!(ui.get::<UiTabBar>(b).offset, 0);
    // Arrows never select.
    assert_eq!(current_tab(ui.registry(), b), 0);
}

#[test]
fn the_api_table_selects_steps_moves_and_scrolls_tabs() {
    use luna_abi::status::{FAILED, INVALID, NOT_FOUND};
    use luna_ui::widgets::tabs::*;
    let mut ui = UiTestApp::new();
    let b = bar(&mut ui);
    titled(&mut ui, b, &["a", "b", "c"]);
    let api = ui.app.api(tabs_api::NAME).unwrap();
    let w = &mut ui.app.registry;
    let sel = |tab| TabSelect { node: Some(b), tab };
    tabs_api::select(&api, &mut *w, &sel(2)).unwrap();
    assert_eq!(current_tab(w, b), 2);
    assert_eq!(
        tabs_api::select(&api, &mut *w, &sel(7)).unwrap_err(),
        INVALID
    );
    let step = |forward| TabStep {
        node: Some(b),
        forward,
    };
    tabs_api::select_available(&api, &mut *w, &step(0)).unwrap();
    assert_eq!(current_tab(w, b), 1);
    tabs_api::select_available(&api, &mut *w, &step(1)).unwrap();
    assert_eq!(
        tabs_api::select_available(&api, &mut *w, &step(1)).unwrap_err(),
        FAILED
    );
    let mv = TabMove {
        node: Some(b),
        from: 2,
        to: 0,
    };
    tabs_api::move_tab(&api, &mut *w, &mv).unwrap();
    assert_eq!(tab_title(w, b, 0), "c");
    assert_eq!(current_tab(w, b), 0);
    tabs_api::ensure_visible(&api, &mut *w, &sel(1)).unwrap();
    let nobody = TabSelect {
        node: Some(w.spawn((UiTab::default(),))),
        tab: 0,
    };
    assert_eq!(
        tabs_api::select(&api, &mut *w, &nobody).unwrap_err(),
        NOT_FOUND
    );
}
