//! Screen roots take their size from the platform's window.

use luna_app::App;
use luna_platform_module::{PLATFORM, Window};
use luna_ui::*;

#[test]
fn screen_roots_follow_the_platform_window() {
    let mut app = App::new();
    app.add_module(UiModule::default()).unwrap();
    let platform = app.registry.singleton(PLATFORM);
    let window = Window {
        width: 800.0,
        height: 600.0,
        scale: 2.0,
    };
    app.registry.insert(platform, (window,));
    app.update();
    let root = screen_root(&mut app.registry).unwrap();
    let r = *app.registry.get::<UiRoot>(root).unwrap();
    assert_eq!((r.size, r.scale), ([800.0, 600.0], 2.0));
}
