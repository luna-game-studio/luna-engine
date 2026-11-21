use luna_ui::testing::UiTestApp;
use luna_ui::widgets::{button, menu};
use luna_ui_kit::{
    MENU_ITEM_PRESSED, UiKitModule, button_popup, part, show_button_popup, spawn_menu_button,
};

#[test]
fn an_accelerator_activates_a_closed_menu_only_while_its_button_is_usable() {
    let mut ui = UiTestApp::new();
    ui.app.add_module(UiKitModule).unwrap();
    let root = ui.root;
    let owner = spawn_menu_button(ui.registry(), Some(root), "Actions").unwrap();
    let button = part(ui.registry(), owner, "button").unwrap();
    let popup = button_popup(ui.registry(), owner).unwrap();
    let save = menu::add_item(ui.registry(), popup, "Save", 5).unwrap();
    let accel = ui.registry().intern("ctrl+s").0;
    ui.get_mut::<menu::UiMenuItem>(save).accel = accel;
    ui.step();

    let kind = ui.registry().intern(MENU_ITEM_PRESSED).0;
    ui.events();
    ui.key("ctrl+s", true);
    assert!(!luna_ui::is_shown(ui.registry(), popup));
    assert!(ui.events().iter().any(|(event, _)| {
        event.kind == kind && event.source == Some(owner) && event.i == [5, 0]
    }));

    ui.get_mut::<menu::UiMenuAccelerators>(popup).disabled = true;
    ui.key("ctrl+s", false);
    ui.key("ctrl+s", true);
    assert!(ui.events().iter().all(|(event, _)| event.kind != kind));
    ui.get_mut::<menu::UiMenuAccelerators>(popup).disabled = false;

    button::set_disabled(ui.registry(), button, true);
    ui.key("ctrl+s", false);
    ui.key("ctrl+s", true);
    assert!(ui.events().iter().all(|(event, _)| event.kind != kind));

    button::set_disabled(ui.registry(), button, false);
    ui.get_mut::<luna_ui::UiCanvas>(owner).visible = false;
    ui.key("ctrl+s", false);
    ui.key("ctrl+s", true);
    assert!(ui.events().iter().all(|(event, _)| event.kind != kind));
}

#[test]
fn a_closed_submenu_routes_accelerators_with_its_parent_open_or_closed() {
    let mut ui = UiTestApp::new();
    ui.app.add_module(UiKitModule).unwrap();
    let root = ui.root;
    let owner = spawn_menu_button(ui.registry(), Some(root), "File").unwrap();
    let popup = button_popup(ui.registry(), owner).unwrap();
    let submenu = luna_ui::spawn(ui.registry(), "popup_menu", None).unwrap();
    menu::add_submenu_item(ui.registry(), popup, "Export", submenu, 1).unwrap();
    let item = menu::add_item(ui.registry(), submenu, "Export mesh", 2).unwrap();
    let accel = ui.registry().intern("ctrl+e").0;
    ui.get_mut::<menu::UiMenuItem>(item).accel = accel;
    ui.step();

    let kind = ui.registry().intern("id_pressed").0;
    for open in [false, true] {
        if open {
            show_button_popup(ui.registry(), owner, luna_ui::events::CAUSE_API).unwrap();
            ui.step();
        }
        assert_eq!(luna_ui::is_shown(ui.registry(), popup), open);
        assert!(!luna_ui::is_shown(ui.registry(), submenu));
        ui.events();
        ui.key("ctrl+e", true);
        let activations = ui
            .events()
            .iter()
            .filter(|(event, _)| {
                event.kind == kind && event.source == Some(submenu) && event.item == Some(item)
            })
            .count();
        assert_eq!(activations, 1, "parent popup was open: {open}");
        assert!(!luna_ui::is_shown(ui.registry(), popup));
        ui.key("ctrl+e", false);
    }
}

#[test]
fn hiding_a_menu_buttons_parent_closes_its_popup() {
    let mut ui = UiTestApp::new();
    ui.app.add_module(UiKitModule).unwrap();
    let parent = ui.spawn("control", ui.root);
    let node = spawn_menu_button(ui.registry(), Some(parent), "File").unwrap();
    let popup = button_popup(ui.registry(), node).unwrap();
    menu::add_item(ui.registry(), popup, "Save", 1).unwrap();
    ui.step();
    show_button_popup(ui.registry(), node, luna_ui::events::CAUSE_API).unwrap();
    assert!(luna_ui::is_shown(ui.registry(), popup));

    ui.get_mut::<luna_ui::UiCanvas>(parent).visible = false;
    ui.step();
    assert!(!luna_ui::is_shown(ui.registry(), popup));
}

#[test]
fn an_open_menu_switches_to_the_sibling_under_the_pointer() {
    let mut ui = UiTestApp::new();
    ui.app.add_module(UiKitModule).unwrap();
    let row = ui.spawn("hbox", ui.root);
    let file = spawn_menu_button(ui.registry(), Some(row), "File").unwrap();
    let edit = spawn_menu_button(ui.registry(), Some(row), "Edit").unwrap();
    let file_popup = button_popup(ui.registry(), file).unwrap();
    let edit_popup = button_popup(ui.registry(), edit).unwrap();
    menu::add_item(ui.registry(), file_popup, "Save", 1).unwrap();
    menu::add_item(ui.registry(), edit_popup, "Copy", 2).unwrap();
    ui.get_mut::<luna_ui_kit::UiMenuButton>(edit)
        .switch_on_hover = true;
    ui.step();

    let center = |ui: &mut UiTestApp, node| {
        let button = part(ui.registry(), node, "button").unwrap();
        let [w, h] = ui.get::<luna_ui::UiRect>(button).size;
        let [_, _, _, _, x, y] = ui.get::<luna_ui::UiGlobal>(button).xform;
        [x + w / 2.0, y + h / 2.0]
    };
    let at_file = center(&mut ui, file);
    let at_edit = center(&mut ui, edit);
    ui.click(at_file);
    assert!(luna_ui::is_shown(ui.registry(), file_popup));
    ui.mouse_motion(at_edit);
    assert!(luna_ui::is_shown(ui.registry(), edit_popup));
    assert!(!luna_ui::is_shown(ui.registry(), file_popup));
}
