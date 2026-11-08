//! Names, kinds and settings are World data: symbols, `UiKindDef` entities and the `luna.ui`
//! singleton.

use luna_ecs::Symbol;
use luna_ui::testing::UiTestApp;
use luna_ui::*;

#[test]
fn kind_and_event_names_are_world_symbols() {
    let mut ui = UiTestApp::new();
    let label = ui.spawn("label", ui.root);
    let kind = ui.get::<UiKind>(label).kind;
    assert_eq!(ui.world().symbol_name(Symbol(kind)), Some("label"));
    ui.step();
    let ev = ui
        .events()
        .into_iter()
        .next()
        .expect("the first layout sends events");
    let name = ui
        .world()
        .symbol_name(Symbol(ev.0.kind))
        .unwrap()
        .to_string();
    assert!(
        ["resized", "rect_changed", "minimum_size_changed"].contains(&name.as_str()),
        "{name}"
    );
}

#[test]
fn the_settings_live_on_the_luna_ui_singleton() {
    let mut ui = UiTestApp::new();
    let single = ui
        .world()
        .find_singleton(UI)
        .expect("luna.ui has a singleton");
    assert_eq!(settings_entity(ui.world()), Some(single));
    assert!(ui.world().get::<UiSettings>(single).is_some());
}
