//! The demo's web package cooks into one pack, and the demo runs from that pack alone, as the
//! browser runs it.

use std::path::Path;

use fps_and_replay::{BodiesModule, CameraModule, UiPanelModule};
use luna::luna_ecs::Symbol;
use luna::luna_renderer::{Backend, RendererConfig, RendererModule, Target};
use luna::luna_scene::{Asset, Name, Pack};
use luna::{AddLinked, App, ModuleError, Plugin, Project};
use serde_json::json;

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for item in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(item.file_name());
        if item.file_name() == ".luna-cache" {
            continue;
        }
        if item.file_type().unwrap().is_dir() {
            copy(&item.path(), &target);
        } else {
            std::fs::copy(item.path(), target).unwrap();
        }
    }
}

fn renderer() -> RendererConfig {
    RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    }
}

/// Cooks the demo's `web` package from a copy of its project; the pack's bytes.
fn cook() -> Vec<u8> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("demo-web-pack");
    let _ = std::fs::remove_dir_all(&dir);
    let root = dir.join("assets");
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"), &root);
    let mut app = fps_and_replay::app_in(renderer(), root.to_str().unwrap());
    let out = app
        .invoke("asset.pack", json!({ "package": "web" }))
        .unwrap();
    assert!(
        out["output"]
            .as_str()
            .unwrap()
            .ends_with("web/pkg/demo.lpk"),
        "{out}"
    );
    std::fs::read(dir.join("web/pkg/demo.lpk")).unwrap()
}

#[test]
fn the_web_package_is_the_examples_package() {
    let demo = include_str!("../assets/packages/web.package");
    let example = include_str!("../../../docs/design/assets-examples/packages/web.package");
    assert_eq!(demo.replace("tags = [\"fixture\"]\n", ""), example);
}

#[test]
fn the_demo_runs_from_its_web_pack_alone() {
    let bytes = cook();
    let pack = Pack::read(bytes.clone()).unwrap();
    let mut paths: Vec<(&str, &str)> = pack.entries().map(|e| (e.path, e.kind)).collect();
    paths.sort();
    for (path, kind) in [
        ("demo.scene", "scene"),
        ("sphere.lvgm", "import"),
        ("cube.lvgm", "import"),
        ("checker.png", "import"),
        ("fonts/Inter_Regular.woff2", "import"),
        ("fonts/LICENSE.Inter.txt", "raw"),
        ("video/clip.ogv", "import"),
        ("luna.json", "project"),
        ("modules/counter/module.json", "module"),
        ("modules/counter/counter.js", "raw"),
        ("docs/example.counter_js.json", "docs"),
        ("docs/example.counter_js.zh-CN.json", "docs"),
        ("docs/luna.ui.zh-CN.json", "docs"),
    ] {
        assert!(
            paths.contains(&(path, kind)),
            "{path} ({kind}) in {paths:?}"
        );
    }
    assert!(!paths.iter().any(|p| p.0.ends_with(".import")), "{paths:?}");

    // The browser's App: the project and everything else from the pack, the demo's modules
    // without the sources the native binary imports.
    let project = Project::from_pack(bytes).unwrap();
    let demo = |app: &mut App| -> Result<(), ModuleError> {
        let demo = Plugin::new("demo").with(CameraModule).with(BodiesModule);
        app.add_plugin(demo.with(UiPanelModule))
    };
    let renderer = |app: &mut App| app.add_module(RendererModule::new(renderer()));
    let linked: [(&str, AddLinked); 2] = [("demo", &demo), ("luna.renderer", &renderer)];
    let mut app = project.app(&linked).unwrap();
    assert!(
        app.module("example.counter_js").is_some(),
        "the script module from the pack"
    );
    let mut names = vec![];
    let w = &mut app.registry;
    w.query::<&Name>().for_each(w, |n| names.push(n.name));
    let named = |n: &str| {
        names
            .iter()
            .any(|&s| app.registry.symbol_name(Symbol(s)) == Some(n))
    };
    assert!(named("ground_paint"), "the main scene is loaded");
    let mut kinds = vec![];
    let w = &mut app.registry;
    w.query::<&Asset>()
        .for_each(w, |a| kinds.push((a.kind, a.state)));
    let imports = kinds.iter().filter(|(k, s)| {
        app.registry.symbol_name(Symbol(*k)) == Some("import") && *s == Asset::READY
    });
    assert!(
        imports.count() >= 3,
        "the meshes and the texture: {kinds:?}"
    );
    for _ in 0..3 {
        app.update();
    }
}
