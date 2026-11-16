//! The API tables `luna.physics` provides only grow from their locks in `api/`.

use luna_app::App;
use luna_physics_module::{PHYSICS, PhysicsModule};

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    app
}

#[test]
fn the_physics_tables_only_grow_from_their_locks() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("api");
    luna_app::testing::check_api_locks(app, PHYSICS, &dir).unwrap();
}
