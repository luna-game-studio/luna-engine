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
