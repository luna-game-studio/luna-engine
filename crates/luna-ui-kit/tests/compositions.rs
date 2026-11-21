use luna_ecs::Entity;
use luna_ui::testing::UiTestApp;
use luna_ui::{UiCanvas, UiRect};
use luna_ui_kit::{UiFoldable, UiKitModule, part, spawn_foldable};

fn app() -> UiTestApp {
    let mut ui = UiTestApp::new();
    ui.app.add_module(UiKitModule).unwrap();
    ui
}

fn center(ui: &UiTestApp, node: Entity) -> [f32; 2] {
    let rect = ui.get::<UiRect>(node);
    let [_, _, _, _, x, y] = ui.get::<luna_ui::UiGlobal>(node).xform;
    [x + rect.size[0] / 2.0, y + rect.size[1] / 2.0]
}

#[test]
fn clicking_the_title_folds_the_content_and_emits_the_new_state() {
    let mut ui = app();
    let root = ui.root;
    let foldable = spawn_foldable(ui.registry(), Some(root), "Advanced").unwrap();
    let title = part(ui.registry(), foldable, "title").unwrap();
    let content = part(ui.registry(), foldable, "content").unwrap();
    ui.spawn("label", content);
    ui.step();

    ui.click(center(&ui, title));
    assert!(ui.get::<UiFoldable>(foldable).folded);
    assert!(!ui.get::<UiCanvas>(content).visible);
    let kind = ui.registry().intern("luna.ui_kit.foldable.folded").0;
    assert!(ui.events().iter().any(|(event, _)| {
        event.kind == kind && event.source == Some(foldable) && event.i[0] == 1
    }));
}

#[test]
fn a_spin_box_accepts_arithmetic_restores_canceled_text_and_steps_with_arrows() {
    use luna_ui::widgets::{line_edit, range};
    use luna_ui_kit::{SPIN_VALUE_CHANGED, spawn_spin_box};

    let mut ui = app();
    let root = ui.root;
    let spin = spawn_spin_box(ui.registry(), Some(root)).unwrap();
    luna_ui::set_size(ui.registry(), spin, [140.0, 48.0], false).unwrap();
    ui.step();
    let field = part(ui.registry(), spin, "line_edit").unwrap();
    ui.click(center(&ui, field));
    line_edit::select_all(ui.registry(), field);
    ui.text("3 * 7");
    assert_eq!(ui.get::<range::UiRange>(spin).value, 0.0);
    ui.action("ui_text_submit");
    assert_eq!(ui.get::<range::UiRange>(spin).value, 21.0);
    assert_eq!(luna_ui::text::text(ui.registry(), field), "21");

    ui.action("ui_text_submit");
    line_edit::select_all(ui.registry(), field);
    ui.text("99");
    ui.action("ui_cancel");
    assert_eq!(luna_ui::text::text(ui.registry(), field), "21");

    let up = part(ui.registry(), spin, "up").unwrap();
    ui.click(center(&ui, up));
    assert_eq!(ui.get::<range::UiRange>(spin).value, 22.0);
    let kind = ui.registry().intern(SPIN_VALUE_CHANGED).0;
    assert!(ui.events().iter().any(|(event, _)| {
        event.kind == kind && event.source == Some(spin) && event.f[0] == 22.0
    }));
}

#[test]
fn the_option_button_picks_by_keyboard_and_shows_the_selected_item() {
    use luna_ui::widgets::menu;
    use luna_ui_kit::{
        OPTION_ITEM_SELECTED, UiOptionButton, button_popup, option_add_item, spawn_option_button,
    };

    let mut ui = app();
    let root = ui.root;
    let option = spawn_option_button(ui.registry(), Some(root)).unwrap();
    option_add_item(ui.registry(), option, "Fast", 10).unwrap();
    option_add_item(ui.registry(), option, "Accurate", 42).unwrap();
    ui.step();
    let button = part(ui.registry(), option, "button").unwrap();
    let popup = button_popup(ui.registry(), option).unwrap();
    assert_eq!(luna_ui::text::text(ui.registry(), button), "Fast");
    luna_ui::grab_focus(ui.registry(), button).unwrap();
    ui.action("ui_accept");
    assert_eq!(menu::focused_item(ui.registry(), popup), Some(0));

    ui.action("ui_down");
    ui.action("ui_accept");
    assert!(!luna_ui::is_shown(ui.registry(), popup));
    assert_eq!(luna_ui::text::text(ui.registry(), button), "Accurate");
    assert_eq!(ui.get::<UiOptionButton>(option).selected, 1);
    let kind = ui.registry().intern(OPTION_ITEM_SELECTED).0;
    assert!(ui.events().iter().any(|(event, _)| {
        event.source == Some(option) && event.kind == kind && event.i == [1, 42]
    }));
}

#[test]
fn a_menu_button_tracks_its_popup_and_the_popup_despawns_with_it() {
    use luna_ui::widgets::{button, menu};
    use luna_ui_kit::{button_popup, spawn_menu_button};

    let mut ui = app();
    let root = ui.root;
    let owner = spawn_menu_button(ui.registry(), Some(root), "Actions").unwrap();
    let popup = button_popup(ui.registry(), owner).unwrap();
    menu::add_item(ui.registry(), popup, "Save", 123).unwrap();
    ui.step();
    let button = part(ui.registry(), owner, "button").unwrap();
    ui.click(center(&ui, button));
    assert!(luna_ui::is_shown(ui.registry(), popup));
    assert!(button::is_pressed(ui.registry(), button));
    ui.action("ui_cancel");
    ui.step();
    assert!(!button::is_pressed(ui.registry(), button));

    assert!(ui.registry().despawn(owner));
    assert!(!ui.registry().contains(popup));
}

#[test]
fn tabs_skip_disabled_choices_and_a_container_shows_only_the_selected_page() {
    use luna_ui_kit::{
        TAB_CONTAINER_CHANGED, UiTab, add_tab_page, current_tab, spawn_tab_container,
    };

    let mut ui = app();
    let root = ui.root;
    let container = spawn_tab_container(ui.registry(), Some(root)).unwrap();
    luna_ui::set_size(ui.registry(), container, [300.0, 120.0], false).unwrap();
    let first = luna_ui::spawn(ui.registry(), "label", None).unwrap();
    let middle = luna_ui::spawn(ui.registry(), "label", None).unwrap();
    let last = luna_ui::spawn(ui.registry(), "label", None).unwrap();
    let general = add_tab_page(ui.registry(), container, first, "General").unwrap();
    let disabled = add_tab_page(ui.registry(), container, middle, "Audio").unwrap();
    add_tab_page(ui.registry(), container, last, "Video").unwrap();
    ui.get_mut::<UiTab>(disabled).disabled = true;
    ui.step();

    assert!(ui.get::<UiCanvas>(first).visible);
    assert!(!ui.get::<UiCanvas>(last).visible);
    ui.click(center(&ui, general));
    ui.action("ui_right");
    assert_eq!(current_tab(ui.registry(), container), 2);
    assert!(!ui.get::<UiCanvas>(first).visible);
    assert!(ui.get::<UiCanvas>(last).visible);
    let kind = ui.registry().intern(TAB_CONTAINER_CHANGED).0;
    assert!(ui.events().iter().any(|(event, _)| {
        event.kind == kind && event.source == Some(container) && event.item == Some(last)
    }));
}

#[test]
fn attached_pages_get_named_tabs_and_reordering_keeps_the_selected_page() {
    use luna_ui_kit::{
        TAB_CONTAINER_CHANGED, UiTab, current_tab, move_tab, set_current_tab, spawn_tab_container,
        tab_entities,
    };

    let mut ui = app();
    let root = ui.root;
    let container = spawn_tab_container(ui.registry(), Some(root)).unwrap();
    luna_ui::set_size(ui.registry(), container, [300.0, 150.0], false).unwrap();
    let pages = ["General", "Audio", "Video"].map(|title| {
        let page = ui.spawn("control", container);
        let name = ui.registry().intern(title).0;
        ui.registry().insert(page, (luna_scene::Name { name },));
        page
    });
    ui.step();

    let tabs = tab_entities(ui.registry(), container);
    assert_eq!(tabs.len(), 3);
    for ((tab, page), title) in tabs.iter().zip(pages).zip(["General", "Audio", "Video"]) {
        assert_eq!(ui.get::<UiTab>(*tab).page, Some(page));
        let label = ui.registry().intern("tab_button").0;
        let registry = &ui.app.registry;
        let button = registry
            .children(*tab)
            .find(|&child| {
                registry
                    .get::<luna_ui::UiPart>(child)
                    .is_some_and(|part| part.part == label)
            })
            .unwrap();
        assert_eq!(luna_ui::text::text(ui.registry(), button), title);
    }
    assert_eq!(current_tab(ui.registry(), container), 0);
    set_current_tab(ui.registry(), container, 1).unwrap();
    ui.step();
    ui.events();

    ui.registry()
        .attach(pages[2], container, Some(pages[0]))
        .unwrap();
    ui.step();
    assert_eq!(
        tab_entities(ui.registry(), container),
        [tabs[2], tabs[0], tabs[1]]
    );
    assert_eq!(current_tab(ui.registry(), container), 2);
    assert_eq!(
        pages.map(|page| ui.get::<UiCanvas>(page).visible),
        [false, true, false]
    );
    let bar = part(ui.registry(), container, "tab_bar").unwrap();
    assert!(ui.get::<UiRect>(pages[1]).position[1] >= ui.size(bar)[1]);
    let changed = ui.registry().intern(TAB_CONTAINER_CHANGED).0;
    assert!(ui.events().iter().all(|(event, _)| event.kind != changed));

    move_tab(ui.registry(), container, 2, 0).unwrap();
    ui.step();
    let ordered: Vec<_> = ui
        .registry()
        .children(container)
        .filter(|page| pages.contains(page))
        .collect();
    assert_eq!(ordered, [pages[1], pages[2], pages[0]]);
    assert_eq!(current_tab(ui.registry(), container), 0);
}

#[test]
fn confirmation_dialogs_focus_ok_and_report_confirming_and_cancelling() {
    use luna_ui_kit::{DIALOG_CANCELED, DIALOG_CONFIRMED, show_dialog, spawn_confirmation_dialog};

    let mut ui = app();
    let dialog = spawn_confirmation_dialog(ui.registry(), None, "Apply changes?").unwrap();
    let ok = part(ui.registry(), dialog, "ok").unwrap();
    assert!(part(ui.registry(), dialog, "cancel").is_some());
    assert!(!luna_ui::is_shown(ui.registry(), dialog));

    show_dialog(ui.registry(), dialog, [200.0, 80.0]).unwrap();
    ui.step();
    assert_eq!(luna_ui::focus_owner(ui.registry(), dialog), Some(ok));
    ui.action("ui_accept");
    let events = ui.take(&[DIALOG_CONFIRMED, DIALOG_CANCELED]);
    assert_eq!(events, [(DIALOG_CONFIRMED.into(), dialog)]);
    assert!(!luna_ui::is_shown(ui.registry(), dialog));

    show_dialog(ui.registry(), dialog, [200.0, 80.0]).unwrap();
    ui.step();
    ui.action("ui_cancel");
    let events = ui.take(&[DIALOG_CONFIRMED, DIALOG_CANCELED]);
    assert_eq!(events, [(DIALOG_CANCELED.into(), dialog)]);
    assert!(!luna_ui::is_shown(ui.registry(), dialog));
}

#[test]
fn dragging_a_split_divider_respects_both_panes_minima_and_emits_its_position() {
    use luna_ui_kit::{SPLIT_DRAGGED, spawn_split};

    let mut ui = app();
    let root = ui.root;
    let split = spawn_split(ui.registry(), Some(root), false).unwrap();
    luna_ui::set_size(ui.registry(), split, [240.0, 100.0], false).unwrap();
    let left = ui.spawn("panel", split);
    let right = ui.spawn("panel", split);
    for pane in [left, right] {
        ui.place(pane).min_size = [55.0, 30.0];
        ui.place(pane).size_flags[0] = luna_ui::SIZE_EXPAND | luna_ui::SIZE_FILL;
    }
    ui.step();
    let divider = part(ui.registry(), split, "divider").unwrap();
    let initial = ui.size(left)[0];
    assert_eq!(initial, 116.0);
    let at = center(&ui, divider);
    ui.mouse_button(at, luna_platform::MouseButton::Left, true);
    ui.mouse_motion([at[0] + 90.0, at[1]]);
    ui.mouse_button(
        [at[0] + 90.0, at[1]],
        luna_platform::MouseButton::Left,
        false,
    );
    assert_eq!(ui.size(left)[0], 177.0);
    assert_eq!(ui.size(right)[0], 55.0);
    let kind = ui.registry().intern(SPLIT_DRAGGED).0;
    assert!(ui.events().iter().any(|(event, _)| {
        event.kind == kind && event.source == Some(split) && event.f[0] == 177.0
    }));
}

#[test]
fn a_foldable_group_keeps_one_section_open_and_exposes_its_expanded_state() {
    use luna_ui_kit::{UiFoldableGroup, set_foldable_group};

    let mut ui = app();
    let root = ui.root;
    let stack = ui.spawn("vbox", root);
    let first = spawn_foldable(ui.registry(), Some(stack), "First").unwrap();
    let second = spawn_foldable(ui.registry(), Some(stack), "Second").unwrap();
    let group = ui.registry().spawn((UiFoldableGroup::default(),));
    set_foldable_group(ui.registry(), first, Some(group)).unwrap();
    set_foldable_group(ui.registry(), second, Some(group)).unwrap();
    let title = part(ui.registry(), first, "title").unwrap();
    let second_title = part(ui.registry(), second, "title").unwrap();
    ui.step();
    assert_eq!(ui.a11y_tree().node(title).is_expanded(), Some(true));
    assert_eq!(ui.a11y_tree().node(second_title).is_expanded(), Some(false));
    ui.click(center(&ui, title));
    assert!(!ui.get::<UiFoldable>(first).folded);
    ui.click(center(&ui, second_title));
    assert!(ui.get::<UiFoldable>(first).folded);
    assert!(!ui.get::<UiFoldable>(second).folded);
}

#[test]
fn editing_with_the_wheel_and_holding_an_arrow_steps_the_spin_box() {
    use luna_ui::widgets::range::{UiRange, set_value};
    use luna_ui_kit::spawn_spin_box;

    let mut ui = app();
    let root = ui.root;
    let spin = spawn_spin_box(ui.registry(), Some(root)).unwrap();
    luna_ui::set_size(ui.registry(), spin, [140.0, 52.0], false).unwrap();
    set_value(ui.registry(), spin, 40.0).unwrap();
    ui.step();
    let field = part(ui.registry(), spin, "line_edit").unwrap();
    let at = center(&ui, field);
    ui.wheel(at, [0.0, 1.0]);
    assert_eq!(ui.get::<UiRange>(spin).value, 40.0);
    ui.click(at);
    ui.wheel(at, [0.0, -2.0]);
    assert_eq!(ui.get::<UiRange>(spin).value, 38.0);

    let up = part(ui.registry(), spin, "up").unwrap();
    let at = center(&ui, up);
    ui.mouse_button(at, luna_platform::MouseButton::Left, true);
    assert_eq!(ui.get::<UiRange>(spin).value, 39.0);
    ui.advance(0.65);
    assert_eq!(ui.get::<UiRange>(spin).value, 40.0);
    ui.mouse_button(at, luna_platform::MouseButton::Left, false);
    ui.advance(0.1);
    assert_eq!(ui.get::<UiRange>(spin).value, 40.0);
}

#[test]
fn a_hidden_active_tab_moves_selection_to_the_next_page() {
    use luna_ui_kit::{UiTab, add_tab_page, current_tab, spawn_tab_container};

    let mut ui = app();
    let root = ui.root;
    let container = spawn_tab_container(ui.registry(), Some(root)).unwrap();
    let first = luna_ui::spawn(ui.registry(), "label", None).unwrap();
    let second = luna_ui::spawn(ui.registry(), "label", None).unwrap();
    let tab = add_tab_page(ui.registry(), container, first, "First").unwrap();
    add_tab_page(ui.registry(), container, second, "Second").unwrap();
    ui.step();
    ui.get_mut::<UiTab>(tab).hidden = true;
    ui.step();
    assert_eq!(current_tab(ui.registry(), container), 1);
    assert!(!ui.get::<UiCanvas>(first).visible);
    assert!(ui.get::<UiCanvas>(second).visible);
}

#[test]
fn split_appearance_uses_themes_and_shows_the_grabber_on_hover() {
    use luna_ui::draw::{DRAW_BLOB, DrawList, spawn_texture};
    use luna_ui::style::{ThemeValue, UiStyleBoxFlat, set_override};
    use luna_ui_kit::{spawn_split, split_dividers};

    let mut ui = app();
    let root = ui.root;
    let split = spawn_split(ui.registry(), Some(root), false).unwrap();
    luna_ui::set_size(ui.registry(), split, [280.0, 90.0], false).unwrap();
    let left = ui.spawn("panel", split);
    let right = ui.spawn("panel", split);
    ui.place(left).min_size = [40.0, 10.0];
    let registry = ui.registry();
    let background = registry.spawn((UiStyleBoxFlat::default(),));
    let grabber = spawn_texture(registry, 4, 10, vec![255; 160]);
    for (name, value) in [
        (
            "split_bar_background",
            ThemeValue::StyleBox(Some(background)),
        ),
        ("h_grabber", ThemeValue::Icon(Some(grabber))),
        ("separation", ThemeValue::Constant(20)),
        ("autohide", ThemeValue::Constant(1)),
    ] {
        set_override(registry, split, name, value).unwrap();
    }
    ui.step();
    let divider = split_dividers(ui.registry(), split)[0];
    let draw = ui.registry().blob_id(DRAW_BLOB).unwrap();
    assert_eq!(ui.get::<UiRect>(right).position[0] - ui.size(left)[0], 20.0);
    let mut expected = DrawList::new();
    expected.style_box(background, [0.0, 0.0, 20.0, 90.0]);
    assert_eq!(
        ui.registry().blob(divider, draw),
        Some(expected.to_bytes().as_slice())
    );

    ui.mouse_motion(center(&ui, divider));
    expected.texture(grabber, [8.0, 40.0], [1.0; 4]);
    assert_eq!(
        ui.registry().blob(divider, draw),
        Some(expected.to_bytes().as_slice())
    );

    let mut background_only = DrawList::new();
    background_only.style_box(background, [0.0, 0.0, 20.0, 90.0]);
    use luna_ui_kit::{DRAGGER_HIDDEN, DRAGGER_HIDDEN_COLLAPSED, DRAGGER_VISIBLE, UiSplit};
    ui.get_mut::<UiSplit>(split).dragger_visibility = DRAGGER_HIDDEN;
    ui.step();
    assert_eq!(
        ui.registry().blob(divider, draw),
        Some(background_only.to_bytes().as_slice())
    );
    assert_eq!(ui.get::<UiRect>(right).position[0] - ui.size(left)[0], 20.0);

    ui.get_mut::<UiSplit>(split).dragger_visibility = DRAGGER_HIDDEN_COLLAPSED;
    ui.step();
    assert_eq!(ui.get::<UiRect>(right).position[0], ui.size(left)[0]);
    assert_eq!(ui.size(divider)[0], 6.0);
    assert!(
        ui.registry()
            .blob(divider, draw)
            .unwrap_or_default()
            .is_empty()
    );

    ui.get_mut::<UiSplit>(split).dragger_visibility = DRAGGER_VISIBLE;
    ui.step();
    assert_eq!(ui.get::<UiRect>(right).position[0] - ui.size(left)[0], 20.0);
}

#[test]
fn direct_writes_to_split_offsets_rearrange_both_panes() {
    use luna_ui_kit::{UiSplitDivider, spawn_split};

    let mut ui = app();
    let root = ui.root;
    let split = spawn_split(ui.registry(), Some(root), true).unwrap();
    luna_ui::set_size(ui.registry(), split, [140.0, 240.0], false).unwrap();
    let first = ui.spawn("panel", split);
    let second = ui.spawn("panel", split);
    for node in [first, second] {
        ui.place(node).size_flags[1] = luna_ui::SIZE_FILL | luna_ui::SIZE_EXPAND;
    }
    ui.step();
    assert_eq!(ui.size(first)[1], 116.0);
    let divider = part(ui.registry(), split, "divider").unwrap();
    ui.get_mut::<UiSplitDivider>(divider).offset = 12.0;
    ui.step();
    assert_eq!(ui.size(first)[1], 128.0);
    assert_eq!(ui.size(second)[1], 104.0);
}

#[test]
fn detaching_a_live_page_removes_its_tab_and_selects_a_page_still_in_the_container() {
    use luna_ui_kit::{add_tab_page, current_tab, spawn_tab_container, tab_entities};

    let mut ui = app();
    let root = ui.root;
    let container = spawn_tab_container(ui.registry(), Some(root)).unwrap();
    let first = luna_ui::spawn(ui.registry(), "label", None).unwrap();
    let second = luna_ui::spawn(ui.registry(), "label", None).unwrap();
    add_tab_page(ui.registry(), container, first, "First").unwrap();
    let remaining = add_tab_page(ui.registry(), container, second, "Second").unwrap();
    ui.step();
    ui.registry().detach(first).unwrap();
    ui.step();

    assert!(ui.registry().contains(first));
    assert_eq!(tab_entities(ui.registry(), container), [remaining]);
    assert_eq!(current_tab(ui.registry(), container), 0);
    assert!(ui.get::<UiCanvas>(second).visible);
}

#[test]
fn dropping_a_tab_on_another_bar_moves_its_toggle_group_with_it() {
    use luna_ui::widgets::button::{UiPressable, group_pressed_button};
    use luna_ui_kit::{UiTabBar, add_tab, spawn_tab_bar, tab_entities};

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
    let moved = add_tab(ui.registry(), left, "Move me").unwrap();
    let left_over = add_tab(ui.registry(), left, "Stay here").unwrap();
    let drop_on = add_tab(ui.registry(), right, "Drop here").unwrap();
    ui.step();
    let from = center(&ui, moved);
    let at = center(&ui, drop_on);
    ui.mouse_button(from, luna_platform::MouseButton::Left, true);
    ui.mouse_motion(at);
    assert!(luna_ui::dragging(ui.registry()));
    ui.mouse_button(at, luna_platform::MouseButton::Left, false);

    assert_eq!(tab_entities(ui.registry(), left), [left_over]);
    assert!(tab_entities(ui.registry(), right).contains(&moved));
    let registry = &ui.app.registry;
    let moved_button = registry
        .children(moved)
        .find(|&node| {
            registry
                .get::<UiPressable>(node)
                .is_some_and(|pressable| pressable.toggle_mode)
        })
        .unwrap();
    assert_eq!(
        group_pressed_button(ui.registry(), right),
        Some(moved_button)
    );
}

#[test]
fn explicitly_showing_a_page_selects_it_and_hiding_it_hands_selection_over() {
    use luna_ui_kit::{add_tab_page, current_tab, spawn_tab_container};

    let mut ui = app();
    let root = ui.root;
    let container = spawn_tab_container(ui.registry(), Some(root)).unwrap();
    let first = luna_ui::spawn(ui.registry(), "label", None).unwrap();
    let second = luna_ui::spawn(ui.registry(), "label", None).unwrap();
    add_tab_page(ui.registry(), container, first, "First").unwrap();
    add_tab_page(ui.registry(), container, second, "Second").unwrap();
    ui.step();
    ui.get_mut::<UiCanvas>(second).visible = true;
    ui.step();
    assert_eq!(current_tab(ui.registry(), container), 1);
    assert!(!ui.get::<UiCanvas>(first).visible);

    ui.get_mut::<UiCanvas>(second).visible = false;
    ui.step();
    assert_eq!(current_tab(ui.registry(), container), 0);
    assert!(ui.get::<UiCanvas>(first).visible);
}

#[test]
fn hiding_then_showing_one_of_three_panes_restores_the_others_sizes() {
    use luna_ui_kit::{set_split_offset, spawn_split};

    let mut ui = app();
    let root = ui.root;
    let split = spawn_split(ui.registry(), Some(root), false).unwrap();
    luna_ui::set_size(ui.registry(), split, [300.0, 75.0], false).unwrap();
    let first = ui.spawn("panel", split);
    let middle = ui.spawn("panel", split);
    let last = ui.spawn("panel", split);
    for node in [first, middle, last] {
        ui.place(node).min_size = [12.0, 15.0];
    }
    ui.step();
    set_split_offset(ui.registry(), split, 0, 90.0).unwrap();
    set_split_offset(ui.registry(), split, 1, 165.0).unwrap();
    ui.step();
    assert_eq!(
        [ui.size(first)[0], ui.size(middle)[0], ui.size(last)[0]],
        [90.0, 67.0, 127.0]
    );

    ui.get_mut::<UiCanvas>(first).visible = false;
    ui.step();
    assert_eq!(ui.size(middle)[0], 67.0);
    assert_eq!(ui.size(last)[0], 225.0);

    ui.app.disable_module(luna_ui_kit::UI_KIT).unwrap();
    ui.step();
    ui.app.enable_module(luna_ui_kit::UI_KIT).unwrap();
    ui.get_mut::<UiCanvas>(first).visible = true;
    ui.step();
    assert_eq!(
        [ui.size(first)[0], ui.size(middle)[0], ui.size(last)[0]],
        [90.0, 67.0, 127.0]
    );

    ui.registry().move_before(middle, first).unwrap();
    ui.step();
    assert_eq!(
        [ui.size(middle)[0], ui.size(first)[0], ui.size(last)[0]],
        [67.0, 90.0, 127.0]
    );
}
