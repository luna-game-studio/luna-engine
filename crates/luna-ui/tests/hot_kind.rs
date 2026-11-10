//! A hot module defines a widget kind as data and spawns a node of it.

use std::path::{Path, PathBuf};
use std::process::Command;

use luna_ecs::{Entity, Symbol};
use luna_ui::testing::UiTestApp;
use luna_ui::*;
use serde_json::json;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Builds the example badge module and copies it to `<test dir>/badge.<ext>`.
fn install(test: &str) -> PathBuf {
    let target_dir = workspace().join("target/hot-modules/ui");
    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cmd.current_dir(workspace())
        .args(["build", "-q", "-p", "luna-example-hot-ui", "--target-dir"])
        .arg(&target_dir);
    assert!(
        cmd.status().expect("cargo runs").success(),
        "building the badge module failed"
    );
    let built = target_dir.join("debug").join(format!(
        "{}luna_example_hot_ui{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    let dir = workspace().join("target/hot-modules/tests").join(test);
    std::fs::create_dir_all(&dir).unwrap();
    let dst = dir.join(format!("badge.{}", std::env::consts::DLL_EXTENSION));
    std::fs::copy(built, &dst).unwrap();
    std::fs::copy(
        workspace().join("crates/luna-example-hot-ui/badge.luna"),
        dir.join("badge.luna"),
    )
    .unwrap();
    let workspace = workspace();
    let docs = dir.join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    for f in std::fs::read_dir(workspace.join("crates/luna-example-hot-ui/docs")).unwrap() {
        let f = f.unwrap().path();
        std::fs::copy(&f, docs.join(f.file_name().unwrap())).unwrap();
    }
    dst
}

#[test]
fn a_native_hot_module_spawns_a_kind_it_defined() {
    let mut ui = UiTestApp::new();
    ui.app.load_hot_module(install("native_ui_kind")).unwrap();
    ui.app.invoke("badge.define", json!({})).unwrap();
    ui.app.invoke("badge.spawn", json!({})).unwrap();
    ui.step();
    let kind = ui
        .registry()
        .symbol("game.badge")
        .expect("the module interned its kind")
        .0;
    let mut nodes = Vec::new();
    let w = ui.registry();
    let mut q = w.query::<(Entity, &UiKind, &UiNode)>();
    q.for_each(w, |(e, k, _)| {
        if k.kind == kind {
            nodes.push(e);
        }
    });
    let [badge] = nodes[..] else {
        panic!("one badge node, got {nodes:?}");
    };
    assert_eq!(ui.get::<UiMouse>(badge).filter, MOUSE_IGNORE);
    let ty = ui.get::<UiStyle>(badge).type_name;
    assert_eq!(ui.registry().symbol_name(Symbol(ty)), Some("Label"));
    let root = ui.root;
    ui.registry().attach(badge, root, None).unwrap();
    ui.step();
    assert_eq!(ui.size(badge), [40.0, 20.0]);
}

#[test]
fn the_badge_module_documents_everything_it_registers() {
    let path = install("badge_docs");
    let make_app = || {
        let mut ui = UiTestApp::new();
        ui.app.load_hot_module(&path).unwrap();
        ui.app
    };
    luna_app::testing::check_docs(make_app, "badge").unwrap();
}
