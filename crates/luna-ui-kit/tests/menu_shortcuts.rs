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
