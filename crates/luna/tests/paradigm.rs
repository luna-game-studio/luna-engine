//! Rules of the development paradigm that need the whole engine to check: what the Registry holds,
//! and how module crates depend on each other.

use std::process::Command;

use luna::luna_ecs::ChannelId;
use luna::luna_renderer::{Backend, RenderImportModule, RendererConfig, RendererModule, Target};
use luna::luna_scene::{AssetsModule, SceneModule};
use luna::luna_ui::UiModule;
use luna::{AgentLink, App, PlatformModule};
use luna_physics_module::{PhysicsModule, hair::PhysicsHairModule};
use serde_json::Value;

/// An App with every engine module enabled, after one frame.
fn engine() -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(".")).unwrap();
    app.add_module(luna::luna_logic::LogicModule).unwrap();
    app.add_module(PlatformModule).unwrap();
    let config = RendererConfig {
        backend: Backend::Null,
        target: Target::Offscreen {
            width: 64,
            height: 64,
        },
        ..RendererConfig::default()
    };
    app.add_module(RendererModule::new(config)).unwrap();
    app.add_module(RenderImportModule).unwrap();
    app.add_module(UiModule::default()).unwrap();
    app.add_module(luna::luna_ui::UiImportModule).unwrap();
    app.add_module(luna::luna_video::VideoModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    app.add_module(PhysicsHairModule::default()).unwrap();
    app.add_module(AgentLink { port: 0 }).unwrap();
    app.add_module(luna::luna_script::ScriptHost).unwrap();
    #[cfg(not(target_arch = "wasm32"))]
    app.add_module(luna_docs_http::DocsHttp { port: 0 })
        .unwrap();
    app.update();
    app
}

#[test]
fn the_registry_has_no_typed_resource_map() {
    let registry = include_str!("../../luna-ecs/src/registry.rs");
    for name in ["fn insert_resource", "fn resource", "fn remove_resource"] {
        assert!(!registry.contains(name), "Registry still has `{name}`");
    }
}

#[test]
fn everything_the_engine_registers_in_the_registry_has_a_descriptor() {
    let app = engine();
    let w = &app.registry;
    let mut bad = Vec::new();
    for (_, d) in w.components() {
        if !d.name.contains("::") {
            bad.push(format!(
                "component `{}` is not named `<crate>::<Type>`",
                d.name
            ));
        }
        if d.size > 0 && d.fields.is_empty() {
            bad.push(format!("component `{}` is opaque bytes", d.name));
        }
    }
    for c in (0..).map_while(|i| w.channel_desc(ChannelId(i))) {
        let d = &c.record;
        if !d.name.contains("::") || (d.size > 0 && d.fields.is_empty()) {
            bad.push(format!("channel `{}` has no record descriptor", d.name));
        }
    }
    for (_, name) in w.blob_names() {
        if !name.contains("::") {
            bad.push(format!("blob `{name}` is not named `<crate>::<name>`"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert!(
        w.components().count() > 100,
        "every engine module registered its contract"
    );
}

/// The workspace's packages, from `cargo metadata`.
fn packages() -> Vec<Value> {
    let out = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let meta: Value = serde_json::from_slice(&out.stdout).unwrap();
    meta["packages"].as_array().unwrap().clone()
}

#[test]
fn module_crates_depend_on_each_other_only_through_their_contract() {
    let packages = packages();
    let is_module = |p: &Value| {
        let f = &p["features"];
        f.get("contract").is_some() && f.get("module").is_some()
    };
    let modules: Vec<&str> = (packages.iter().filter(|p| is_module(p)))
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    for name in [
        "luna-scene",
        "luna-logic",
        "luna-platform-module",
        "luna-renderer",
        "luna-ui",
        "luna-physics-module",
        "luna-agent-link",
        "luna-docs-http",
        "luna-video",
        "luna-script",
    ] {
        assert!(
            modules.contains(&name),
            "{name} has no `contract` and `module` features"
        );
    }
    let mut bad = Vec::new();
    for p in packages.iter().filter(|p| is_module(p)) {
        let defaults = &p["features"]["default"];
        if !defaults
            .as_array()
            .is_some_and(|d| d.iter().any(|f| f == "module"))
        {
            bad.push(format!("{}: `module` is not a default feature", p["name"]));
        }
        for d in p["dependencies"].as_array().unwrap() {
            let dep = d["name"].as_str().unwrap();
            // Tests and examples may run another module whole.
            if !d["kind"].is_null() || !modules.contains(&dep) {
                continue;
            }
            let contract = d["features"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f == "contract");
            if d["uses_default_features"] != false || !contract {
                bad.push(format!(
                    "{} depends on module crate {dep} with more than its contract",
                    p["name"]
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
