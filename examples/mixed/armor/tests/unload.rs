//! The Rust part's `unload` of a module of Rust and JavaScript runs only for a load of it that
//! succeeded. A test binary of its own: the count is the process's.

use std::sync::atomic::Ordering;

use luna_app::App;
use luna_script::{Library, ScriptHost};
use luna_test_mixed_edges::{REFUSE, UNLOADS};

fn load(refuse: bool) -> Result<App, String> {
    let mut app = App::new();
    app.add_module(ScriptHost).unwrap();
    if refuse {
        app.registry.singleton(REFUSE);
    }
    let library = Library::Linked(luna_test_mixed_edges::linked());
    luna_script::add_library(&mut app, "t.edges", library);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/edges");
    luna_script::load(&mut app, dir.join("module.toml")).map_err(|e| e.to_string())?;
    Ok(app)
}

#[test]
fn the_rust_part_unloads_only_after_its_load_succeeded() {
    let why = load(true).err().unwrap_or_default();
    assert!(why.contains("DENIED"), "{why}");
    assert_eq!(UNLOADS.load(Ordering::Relaxed), 0);
    let app = load(false).unwrap();
    drop(app);
    assert_eq!(UNLOADS.load(Ordering::Relaxed), 1);
}
