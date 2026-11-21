use luna_i18n::{I18nModule, set_language};
use luna_ui::testing::UiTestApp;
use luna_ui_kit::{UiKitModule, part, show_dialog, spawn_confirmation_dialog, spawn_spin_box};

#[test]
fn dialog_buttons_and_accessibility_names_follow_the_active_language() {
    let mut ui = UiTestApp::new();
    ui.app.add_module(UiKitModule).unwrap();
    let root = ui.root;
    let spin = spawn_spin_box(ui.registry(), Some(root)).unwrap();
    let up = part(ui.registry(), spin, "up").unwrap();
    let dialog = spawn_confirmation_dialog(ui.registry(), None, "Apply changes?").unwrap();
    let ok = part(ui.registry(), dialog, "ok").unwrap();
    let cancel = part(ui.registry(), dialog, "cancel").unwrap();
    show_dialog(ui.registry(), dialog, [200.0, 80.0]).unwrap();
    ui.step();
    assert_eq!(luna_ui::text::shown(ui.registry(), ok), "OK");
    assert_eq!(luna_ui::text::shown(ui.registry(), cancel), "Cancel");
    assert_eq!(ui.a11y_tree().node(up).label(), Some("Increase"));

    ui.app.add_module(I18nModule::default()).unwrap();
    set_language(ui.registry(), "zh-CN").unwrap();
    ui.step();
    assert_eq!(luna_ui::text::shown(ui.registry(), ok), "确定");
    assert_eq!(luna_ui::text::shown(ui.registry(), cancel), "取消");
    assert_eq!(ui.a11y_tree().node(up).label(), Some("增大"));

    set_language(ui.registry(), "en").unwrap();
    ui.step();
    assert_eq!(luna_ui::text::shown(ui.registry(), ok), "OK");
    assert_eq!(ui.a11y_tree().node(up).label(), Some("Increase"));
}

#[test]
fn the_kit_strings_are_documented_and_translated() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("strings");
    let report = luna_i18n::testing::check_strings(dir, "ui_kit.").unwrap();
    assert_eq!(report.languages.len(), 1);
    let zh = &report.languages[0];
    assert_eq!(zh.language, "zh-CN");
    assert!(zh.missing.is_empty() && zh.stale.is_empty(), "{zh:#?}");
}
