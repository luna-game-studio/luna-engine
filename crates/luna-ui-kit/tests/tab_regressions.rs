use luna_abi::status::INVALID;
use luna_app::provided_api;
use luna_ecs::Entity;
use luna_platform::MouseButton;
use luna_ui::events::CAUSE_API;
use luna_ui::style::{ThemeValue, UiStyleBoxEmpty, set_override};
use luna_ui::testing::UiTestApp;
use luna_ui::{UiGlobal, UiMeasure, UiRect};
use luna_ui_kit::{
    TAB_CHANGED, TAB_CONTAINER_CHANGED, TAB_CONTAINER_CLICKED, TAB_CONTAINER_SELECTED,
    TAB_SELECTED, TabInsert, UiKitModule, UiTabBar, UiTabContainer, add_tab, add_tab_page,
    current_tab, kit_api, part, set_current_tab, spawn_tab_bar, spawn_tab_container, tab_entities,
};

fn app() -> UiTestApp {
    let mut ui = UiTestApp::new();
    ui.app.add_module(UiKitModule).unwrap();
    ui
}

#[test]
fn a_tab_container_rejects_one_of_its_parts_as_a_page() {
    let mut ui = app();
    let root = ui.root;
    let w = ui.registry();
    let container = spawn_tab_container(w, Some(root)).unwrap();
    let bar = part(w, container, "tab_bar").unwrap();
    let row = part(w, bar, "row").unwrap();
    let parent = w.parent(row);
    let api = provided_api(w, kit_api::NAME).unwrap();
    let args = TabInsert {
        node: Some(container),
        page: Some(row),
        title: 0,
    };

    assert_eq!(kit_api::add_tab(&api, &mut *w, &args).unwrap_err(), INVALID);
    assert_eq!(w.parent(row), parent);
}

#[test]
fn a_missing_tab_strip_keeps_a_page_with_its_original_parent() {
    let mut ui = app();
    let root = ui.root;
    let w = ui.registry();
    let container = spawn_tab_container(w, Some(root)).unwrap();
    let bar = part(w, container, "tab_bar").unwrap();
    let row = part(w, bar, "row").unwrap();
    w.detach(row).unwrap();
    let page = luna_ui::spawn(w, "label", Some(root)).unwrap();
    let api = provided_api(w, kit_api::NAME).unwrap();
    let args = TabInsert {
        node: Some(container),
        page: Some(page),
        title: 0,
    };

    assert_eq!(kit_api::add_tab(&api, &mut *w, &args).unwrap_err(), INVALID);
    assert_eq!(w.parent(page), Some(root));
}

#[test]
fn a_cyclic_page_attachment_leaves_the_existing_tree_intact() {
    let mut ui = app();
    let root = ui.root;
    let w = ui.registry();
    let parent = luna_ui::spawn(w, "control", Some(root)).unwrap();
    let container = spawn_tab_container(w, Some(parent)).unwrap();
    let api = provided_api(w, kit_api::NAME).unwrap();
    let args = TabInsert {
        node: Some(container),
        page: Some(parent),
        title: 0,
    };

    assert_eq!(kit_api::add_tab(&api, &mut *w, &args).unwrap_err(), INVALID);
    assert!(tab_entities(w, container).is_empty());
    assert_eq!(w.parent(container), Some(parent));
    assert_eq!(w.parent(parent), Some(root));
}

#[test]
fn the_first_tab_selects_and_emits_events_once_if_deselection_is_disabled() {
    let mut ui = app();
    let root = ui.root;
    let selected = ui.registry().intern(TAB_SELECTED).0;
    let changed = ui.registry().intern(TAB_CHANGED).0;
    let bar = spawn_tab_bar(ui.registry(), Some(root)).unwrap();
    let tab = add_tab(ui.registry(), bar, "First").unwrap();
    add_tab(ui.registry(), bar, "Second").unwrap();
    assert_eq!(current_tab(ui.registry(), bar), 0);
    let seen = ui
        .events()
        .into_iter()
        .filter(|(ev, _)| ev.source == Some(bar) && [selected, changed].contains(&ev.kind))
        .map(|(ev, _)| (ev.kind, ev.item, ev.i[0], ev.cause))
        .collect::<Vec<_>>();
    assert_eq!(
        seen,
        [
            (selected, Some(tab), 0, CAUSE_API),
            (changed, Some(tab), 0, CAUSE_API)
        ]
    );

    let bar = spawn_tab_bar(ui.registry(), Some(root)).unwrap();
    ui.get_mut::<UiTabBar>(bar).deselect_enabled = true;
    add_tab(ui.registry(), bar, "Optional").unwrap();
    assert_eq!(current_tab(ui.registry(), bar), -1);
    assert!(ui.take(&[TAB_SELECTED, TAB_CHANGED]).is_empty());
}

#[test]
fn the_first_page_emits_selection_events_with_the_page_as_item() {
    let mut ui = app();
    let root = ui.root;
    let selected = ui.registry().intern(TAB_CONTAINER_SELECTED).0;
    let changed = ui.registry().intern(TAB_CONTAINER_CHANGED).0;
    let container = spawn_tab_container(ui.registry(), Some(root)).unwrap();
    let page = ui.spawn("label", root);
    add_tab_page(ui.registry(), container, page, "First").unwrap();
    assert_eq!(current_tab(ui.registry(), container), 0);
    let seen = ui
        .events()
        .into_iter()
        .filter(|(ev, _)| ev.source == Some(container) && [selected, changed].contains(&ev.kind))
        .map(|(ev, _)| (ev.kind, ev.item, ev.i[0], ev.cause))
        .collect::<Vec<_>>();
    assert_eq!(
        seen,
        [
            (selected, Some(page), 0, CAUSE_API),
            (changed, Some(page), 0, CAUSE_API)
        ]
    );

    let detached = spawn_tab_container(ui.registry(), None).unwrap();
    let page = ui.spawn("label", root);
    add_tab_page(ui.registry(), detached, page, "Prepared offscreen").unwrap();
    ui.registry().attach(detached, root, None).unwrap();
    ui.step();
    assert_eq!(current_tab(ui.registry(), detached), 0);
    assert!(
        ui.take(&[TAB_CONTAINER_SELECTED, TAB_CONTAINER_CHANGED])
            .is_empty()
    );
}

#[test]
fn despawning_the_current_tab_selects_its_successor_or_predecessor() {
    for (removed, expected) in [(1, 2), (2, 1)] {
        let mut ui = app();
        let root = ui.root;
        let changed = ui.registry().intern(TAB_CHANGED).0;
        let bar = spawn_tab_bar(ui.registry(), Some(root)).unwrap();
        let tabs = ["A", "B", "C"].map(|title| add_tab(ui.registry(), bar, title).unwrap());
        set_current_tab(ui.registry(), bar, removed as i32).unwrap();
        ui.events();
        assert!(ui.registry().despawn(tabs[removed]));
        ui.step();

        assert_eq!(current_tab(ui.registry(), bar), 1);
        assert_eq!(ui.get::<UiTabBar>(bar).selected, Some(tabs[expected]));
        let seen = ui
            .events()
            .into_iter()
            .filter(|(ev, _)| ev.source == Some(bar) && ev.kind == changed)
            .map(|(ev, _)| (ev.item, ev.i[0]))
            .collect::<Vec<_>>();
        assert_eq!(seen, [(Some(tabs[expected]), 1)]);
    }
}

fn center(ui: &UiTestApp, node: Entity) -> [f32; 2] {
    let [_, _, _, _, x, y] = ui.get::<UiGlobal>(node).xform;
    let [w, h] = ui.get::<UiRect>(node).size;
    [x + w / 2.0, y + h / 2.0]
}

#[test]
fn moving_the_current_tab_to_another_strip_selects_its_successor_in_the_source() {
    let mut ui = app();
    let root = ui.root;
    let left = spawn_tab_bar(ui.registry(), Some(root)).unwrap();
    let right = spawn_tab_bar(ui.registry(), Some(root)).unwrap();
    for (bar, y) in [(left, 10.0), (right, 100.0)] {
        luna_ui::set_position(ui.registry(), bar, [10.0, y], false).unwrap();
        luna_ui::set_size(ui.registry(), bar, [230.0, 38.0], false).unwrap();
        let state = ui.get_mut::<UiTabBar>(bar);
        state.drag_to_rearrange = true;
        state.rearrange_group = 7;
    }
    let [a, b, c] = ["A", "B", "C"].map(|title| add_tab(ui.registry(), left, title).unwrap());
    let target = add_tab(ui.registry(), right, "Target").unwrap();
    ui.step();
    let from = center(&ui, b);
    let to = center(&ui, target);
    ui.mouse_button(from, MouseButton::Left, true);
    assert_eq!(ui.get::<UiTabBar>(left).selected, Some(b));
    ui.mouse_motion(to);
    assert!(luna_ui::dragging(ui.registry()));
    ui.mouse_button(to, MouseButton::Left, false);

    assert_eq!(tab_entities(ui.registry(), left), [a, c]);
    assert_eq!(ui.get::<UiTabBar>(left).selected, Some(c));
    assert_eq!(ui.get::<UiTabBar>(right).selected, Some(b));
}

#[test]
fn clipping_leaves_room_for_the_widest_tab_and_its_navigation() {
    let mut ui = app();
    let root = ui.root;
    let bar = spawn_tab_bar(ui.registry(), Some(root)).unwrap();
    let first = add_tab(ui.registry(), bar, "The first wide tab").unwrap();
    assert!(ui.get::<UiTabBar>(bar).clip_tabs);
    ui.step();
    let scroll = part(ui.registry(), bar, "scroll").unwrap();
    assert!(ui.size(first)[0] > 0.0);
    assert!(ui.size(scroll)[0] >= ui.size(first)[0]);

    let second = add_tab(ui.registry(), bar, "The widest tab in the strip").unwrap();
    let third = add_tab(ui.registry(), bar, "A third wide tab").unwrap();
    ui.step();
    let previous = part(ui.registry(), bar, "previous").unwrap();
    let next = part(ui.registry(), bar, "next").unwrap();
    let min_width = |node| ui.get::<UiMeasure>(node).min[0];
    let arrows = min_width(previous) + min_width(next);
    assert!(arrows > 0.0);
    assert!(min_width(bar) >= min_width(second) + arrows);
    assert!(min_width(bar) < min_width(first) + min_width(second) + min_width(third));
}

#[test]
fn clicking_a_tab_reports_its_page_from_the_container() {
    let mut ui = app();
    let root = ui.root;
    let selected = ui.registry().intern(TAB_CONTAINER_SELECTED).0;
    let changed = ui.registry().intern(TAB_CONTAINER_CHANGED).0;
    let clicked = ui.registry().intern(TAB_CONTAINER_CLICKED).0;
    let container = spawn_tab_container(ui.registry(), Some(root)).unwrap();
    luna_ui::set_size(ui.registry(), container, [320.0, 160.0], false).unwrap();
    let first = ui.spawn("label", root);
    let second = ui.spawn("label", root);
    add_tab_page(ui.registry(), container, first, "First").unwrap();
    let tab = add_tab_page(ui.registry(), container, second, "Second").unwrap();
    ui.step();
    ui.events();
    ui.mouse_button(center(&ui, tab), MouseButton::Left, true);

    let seen = ui
        .events()
        .into_iter()
        .filter(|(ev, _)| {
            ev.source == Some(container) && [selected, changed, clicked].contains(&ev.kind)
        })
        .map(|(ev, _)| (ev.kind, ev.item, ev.i[0]))
        .collect::<Vec<_>>();
    assert_eq!(
        seen,
        [
            (selected, Some(second), 1),
            (changed, Some(second), 1),
            (clicked, Some(second), 1)
        ]
    );
}

#[test]
fn a_hidden_page_contributes_its_minimum_plus_all_panel_margins() {
    let mut ui = app();
    let root = ui.root;
    let container = spawn_tab_container(ui.registry(), Some(root)).unwrap();
    ui.get_mut::<UiTabContainer>(container).tabs_visible = false;
    let page_panel = part(ui.registry(), container, "pages").unwrap();
    let style = ui.registry().spawn((UiStyleBoxEmpty {
        content_margins: [5.0, 7.0, 11.0, 13.0],
    },));
    set_override(
        ui.registry(),
        page_panel,
        "panel",
        ThemeValue::StyleBox(Some(style)),
    )
    .unwrap();
    let first = ui.spawn("control", root);
    let second = ui.spawn("control", root);
    ui.place(first).min_size = [20.0, 10.0];
    ui.place(second).min_size = [220.0, 110.0];
    add_tab_page(ui.registry(), container, first, "First").unwrap();
    add_tab_page(ui.registry(), container, second, "Second").unwrap();
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(container).min, [36.0, 30.0]);

    ui.get_mut::<UiTabContainer>(container)
        .use_hidden_tabs_for_min_size = true;
    ui.step();
    assert_eq!(ui.get::<UiMeasure>(container).min, [236.0, 130.0]);
}
