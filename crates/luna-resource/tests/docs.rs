//! The module's structured docs cover what it registers.

use luna_app::App;
use luna_resource::ResourceModule;

#[test]
fn the_module_documents_what_it_registers() {
    luna_app::testing::check_docs(
        || {
            let mut app = App::new();
            app.add_module(ResourceModule::default()).unwrap();
            app
        },
        "luna.resource",
    )
    .unwrap();
}
