//! A hot module reads the `jump` action's presses from the Registry, step by step.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use luna_app::App;
use luna_platform::{InputEvent, Instant, KeyCode, KeyInput, Time, parse_key};
use luna_platform_module::{PlatformFrame, PlatformModule};
use serde_json::json;

/// Builds the example jump module natively and copies it to `jump.<ext>`, the file the App loads,
/// with its manifest and docs. Runs once per test binary: tests run in parallel, and copying over
/// the file while another test opens it makes that open fail.
fn install() -> PathBuf {
    static INSTALLED: OnceLock<PathBuf> = OnceLock::new();
    INSTALLED.get_or_init(build_and_install).clone()
}

fn build_and_install() -> PathBuf {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target_dir = workspace.join("target/hot-modules/jump");
    let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .current_dir(&workspace)
        .args(["build", "-q", "-p", "luna-example-hot-jump", "--target-dir"])
        .arg(&target_dir)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "building the jump module failed");
    let built = target_dir.join("debug").join(format!(
        "{}luna_example_hot_jump{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    let dir = target_dir.join("installed");
    std::fs::create_dir_all(&dir).unwrap();
    let dst = dir.join(format!("jump.{}", std::env::consts::DLL_EXTENSION));
    std::fs::copy(built, &dst).unwrap();
    let manifest = workspace.join("crates/luna-example-hot-jump/jump.luna");
    std::fs::copy(manifest, dst.with_extension("luna")).unwrap();
    let docs = dir.join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    for f in std::fs::read_dir(workspace.join("crates/luna-example-hot-jump/docs")).unwrap() {
        let f = f.unwrap().path();
        std::fs::copy(&f, docs.join(f.file_name().unwrap())).unwrap();
    }
    dst
}

fn space(pressed: bool) -> InputEvent {
    InputEvent::Key(KeyInput {
        code: Some(KeyCode::Space),
        key: parse_key("Space").unwrap(),
        text: None,
        pressed,
        repeat: false,
        modifiers: Default::default(),
    })
}

fn frame(app: &mut App, events: Vec<InputEvent>, ms: u64) {
    let start = Instant::now();
    let mut time = Time::new(start);
    time.tick(start + Duration::from_millis(ms));
    luna_platform_module::hand(&app.registry, PlatformFrame { events, time });
    app.update();
}

#[test]
fn a_hot_module_counts_jump_presses_once_each_across_fixed_steps() {
    let mut app = App::new();
    app.add_module(PlatformModule).unwrap();
    app.load_hot_module(install()).unwrap();
    let count = |app: &mut App| app.invoke("jump.count", json!({})).unwrap();

    frame(&mut app, vec![space(true), space(false)], 34);
    assert_eq!(count(&mut app), json!({ "presses": 1, "steps": 2 }));
    frame(&mut app, vec![space(true)], 5);
    assert_eq!(count(&mut app)["presses"], 1, "no fixed step ran");
    frame(&mut app, vec![], 17);
    assert_eq!(count(&mut app), json!({ "presses": 2, "steps": 3 }));
}

#[test]
fn the_jump_module_documents_everything_it_registers() {
    let path = install();
    let make_app = || {
        let mut app = App::new();
        app.add_module(PlatformModule).unwrap();
        app.load_hot_module(&path).unwrap();
        app
    };
    luna_app::testing::check_docs(make_app, "jump").unwrap();
}

#[test]
fn two_linked_modules_coexist_in_one_binary() {
    let mut app = App::new();
    app.add_module(PlatformModule).unwrap();
    let linked = [
        luna_example_hot_counter::linked(),
        luna_example_hot_jump::linked(),
    ];
    app.add_linked_modules(&linked).unwrap();
    app.invoke("counter.spawn", json!({})).unwrap();
    frame(&mut app, vec![space(true), space(false)], 34);
    let jumps = app.invoke("jump.count", json!({})).unwrap();
    assert_eq!(jumps, json!({ "presses": 1, "steps": 2 }));
    let total = app.invoke("counter.total.get", json!({})).unwrap();
    assert_eq!(total, json!({ "total": 1 }));
    for name in ["counter", "jump"] {
        let build = app.module(name).unwrap().manifest.build;
        assert_eq!(build, luna_app::Build::Linked, "{name}");
    }
}
