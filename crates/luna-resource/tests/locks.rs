//! The API table `luna.resources` provides only grows from its lock in `api/`.

use luna_app::App;
use luna_resource::{RESOURCE, ResourceModule};

fn app() -> App {
    let mut app = App::new();
    app.add_module(ResourceModule::default()).unwrap();
    app
}

#[test]
fn the_resources_table_only_grows_from_its_lock() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("api");
    luna_app::testing::check_api_locks(app, RESOURCE, &dir).unwrap();
}
