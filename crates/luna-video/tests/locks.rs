//! The API table `luna.video` provides only grows from its lock in `api/`.

use luna_app::App;
use luna_ui::UiModule;
use luna_video::{VIDEO, VideoModule};

fn app() -> App {
    let mut app = App::new();
    app.add_module(UiModule::default()).unwrap();
    app.add_module(VideoModule).unwrap();
    app
}

#[test]
fn the_video_table_only_grows_from_its_lock() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("api");
    luna_app::testing::check_api_locks(app, VIDEO, &dir).unwrap();
}
