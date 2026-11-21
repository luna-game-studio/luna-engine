use luna_app::{App, provided_api, testing};
use luna_ui::testing::UiTestApp;
use luna_ui_kit::{
    CONFIRMATION_DIALOG, ShowDialog, SpawnWidget, TAB_CONTAINER, TabInsert, TabMove, TabSelect,
    UI_KIT, UiKitModule, current_tab, kit_api, part, tab_entities,
};

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_ui::UiModule::default()).unwrap();
    app.add_module(UiKitModule).unwrap();
    app
}

#[test]
fn the_kit_documents_its_contract_and_its_table_only_grows_from_the_lock() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("api");
    testing::check_api_locks(app, UI_KIT, &dir).unwrap();
    let report = testing::check_docs(app, UI_KIT).unwrap();
    assert_eq!(report.translations, []);
}

#[test]
fn broker_calls_build_a_tab_container_and_show_a_focused_dialog() {
    let mut ui = UiTestApp::new();
    ui.app.add_module(UiKitModule).unwrap();
    let root = ui.root;
    let registry = ui.registry();
    let api = provided_api(registry, kit_api::NAME).unwrap();
    let kind = registry.intern(TAB_CONTAINER).0;
    let container = kit_api::spawn(
        &api,
        &mut *registry,
        &SpawnWidget {
            kind,
            parent: Some(root),
        },
    )
    .unwrap()
    .node
    .unwrap();

    let page = luna_ui::spawn(registry, "label", None).unwrap();
    let title = registry.intern("Options").0;
    let first = kit_api::add_tab(
        &api,
        &mut *registry,
        &TabInsert {
            node: Some(container),
            page: Some(page),
            title,
        },
    )
    .unwrap()
    .node
    .unwrap();
    let page_two = luna_ui::spawn(registry, "label", None).unwrap();
    let second = kit_api::add_tab(
        &api,
        &mut *registry,
        &TabInsert {
            node: Some(container),
            page: Some(page_two),
            title: 0,
        },
    )
    .unwrap()
    .node
    .unwrap();
    kit_api::select_tab(
        &api,
        &mut *registry,
        &TabSelect {
            node: Some(container),
            index: 1,
        },
    )
    .unwrap();
    kit_api::move_tab(
        &api,
        &mut *registry,
        &TabMove {
            node: Some(container),
            from: 1,
            to: 0,
        },
    )
    .unwrap();
    assert_eq!(tab_entities(registry, container), [second, first]);
    assert_eq!(current_tab(registry, container), 0);

    let kind = registry.intern(CONFIRMATION_DIALOG).0;
    let dialog = kit_api::spawn(
        &api,
        &mut *registry,
        &SpawnWidget {
            kind,
            parent: Some(root),
        },
    )
    .unwrap()
    .node
    .unwrap();
    kit_api::show_dialog(
        &api,
        &mut *registry,
        &ShowDialog {
            dialog: Some(dialog),
            size: [220.0, 95.0],
        },
    )
    .unwrap();
    assert!(luna_ui::is_shown(registry, dialog));
    assert_eq!(
        luna_ui::focus_owner(registry, dialog),
        part(registry, dialog, "ok")
    );
}
