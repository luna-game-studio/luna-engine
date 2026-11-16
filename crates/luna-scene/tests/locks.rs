//! The API tables `luna.scene` and `luna.assets` provide only grow from their locks in `api/`.

use luna_app::App;
use luna_scene::{ASSETS, AssetsModule, SCENE, SceneModule};

fn app() -> App {
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("scene-locks");
    std::fs::create_dir_all(&root).unwrap();
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app
}

#[test]
fn the_scene_and_assets_tables_only_grow_from_their_locks() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("api");
    luna_app::testing::check_api_locks(app, SCENE, &dir).unwrap();
    luna_app::testing::check_api_locks(app, ASSETS, &dir).unwrap();
}
