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
