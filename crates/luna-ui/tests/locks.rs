//! The API tables `luna.ui` and `luna.ui_import` provide only grow from their locks in `api/`.

use luna_app::App;
use luna_scene::{AssetsModule, SceneModule};
use luna_ui::{UI, UI_IMPORT, UiImportModule, UiModule};

fn app() -> App {
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ui-locks");
    std::fs::create_dir_all(&root).unwrap();
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(UiModule::default()).unwrap();
    app.add_module(UiImportModule).unwrap();
    app
}

#[test]
fn the_ui_and_import_tables_only_grow_from_their_locks() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("api");
    luna_app::testing::check_api_locks(app, UI, &dir).unwrap();
    luna_app::testing::check_api_locks(app, UI_IMPORT, &dir).unwrap();
}

#[test]
fn existing_basic_widget_tables_keep_their_entry_numbers() {
    let mut app = app();
    let w = &mut app.registry;
    let line = luna_ui::spawn(w, "line_edit", None).unwrap();
    let text = luna_ui::spawn(w, "text_edit", None).unwrap();
    let popup = luna_ui::spawn(w, "popup_menu", None).unwrap();

    for (table, entry, node, argument) in [
        ("luna.ui.line_edit.v1", 1, line, 1),
        ("luna.ui.menu.v1", 2, popup, 0),
        ("luna.ui.text_edit.v1", 7, text, 1),
    ] {
        let handle = app.api(table).unwrap();
        let entity = node.to_bits().to_ne_bytes();
        let mut input = [0; 16];
        input[..8].copy_from_slice(&entity);
        input[8..12].copy_from_slice(&u32::to_ne_bytes(argument));
        let input = if table == "luna.ui.menu.v1" {
            &input[..8]
        } else {
            &input[..]
        };
        assert_eq!(
            handle.call_raw(entry, (&mut app.registry).into(), input, &mut []),
            luna_abi::status::OK,
            "{table} entry {entry}"
        );
    }
}
