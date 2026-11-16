//! The API tables `luna.renderer` and `luna.render_import` provide only grow from their locks in
//! `api/`.

use luna_app::App;
use luna_renderer::{
    Backend, RENDER_IMPORT, RENDERER, RenderImportModule, RendererConfig, RendererModule, Target,
};
use luna_scene::{AssetsModule, SceneModule};

fn app() -> App {
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("renderer-locks");
    std::fs::create_dir_all(&root).unwrap();
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    let target = Target::Offscreen {
        width: 32,
        height: 24,
    };
    app.add_module(RendererModule::new(RendererConfig {
        target,
        backend: Backend::Null,
        ..RendererConfig::default()
    }))
    .unwrap();
    app.add_module(RenderImportModule).unwrap();
    app
}

#[test]
fn the_renderer_and_import_tables_only_grow_from_their_locks() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("api");
    luna_app::testing::check_api_locks(app, RENDERER, &dir).unwrap();
    luna_app::testing::check_api_locks(app, RENDER_IMPORT, &dir).unwrap();
}
