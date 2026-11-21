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

#[test]
fn a_ui_click_from_a_sandbox_checks_the_platform_grant() {
    use luna::luna_script::{ScriptHost, ScriptSettings, TRUST_NONE, load_files};
    use serde_json::json;

    let mut app = App::new();
    app.add_module(PlatformModule).unwrap();
    app.add_module(UiModule::default()).unwrap();
    app.add_module(ScriptHost).unwrap();
    let host = app.registry.find_singleton("luna.script").unwrap();
    app.registry.get_mut::<ScriptSettings>(host).unwrap().trust = TRUST_NONE;
    let load = |app: &mut App, name: &str, areas: &[&str]| {
        let manifest = json!({
            "module": {
                "name": format!("test.{name}"),
                "version": "1.0.0",
                "script": "main.js",
                "grants": { "invoke": areas },
            }
        });
        let js = format!(
            r#"import {{ capability }} from "luna";
               export function load() {{
                 capability({{ id: "{name}.click", effects: "mutating", summary: "Clicks UI." }},
                   (cx) => cx.invoke("ui.input.click", {{ at: [10, 10] }}));
               }}"#
        );
        load_files(app, &manifest.to_string(), [("main.js", &*js)]).unwrap();
    };
    load(&mut app, "ui_only", &["ui"]);
    load(&mut app, "ui_and_platform", &["ui", "platform"]);

    let denied = app.invoke("ui_only.click", json!({})).unwrap_err();
    assert!(matches!(denied, luna_app::CapError::Denied(_)), "{denied}");
    assert!(
        denied.message().contains("platform.input.simulate"),
        "{denied}"
    );

    let result = app.invoke("ui_and_platform.click", json!({})).unwrap();
    assert_eq!(result["queued"], 3);
    let trusted = app
        .invoke("ui.input.click", json!({ "at": [10, 10] }))
        .unwrap();
    assert_eq!(trusted["queued"], 3);
}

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
    app.add_module(luna::luna_ui_kit::UiKitModule).unwrap();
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
        "luna-ui-kit",
        "luna-script",
        "luna-i18n",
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

/// `test-all` and `clippy-all` run every backend only while their feature lists name every crate
/// that has a `vulkan` feature: a crate left out is tested and linted on the WebGPU paths alone,
/// and nothing fails.
#[test]
fn the_whole_workspace_aliases_turn_on_the_vulkan_feature_of_every_crate_that_has_one() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.cargo/config.toml");
    let config = std::fs::read_to_string(path).unwrap();
    let packages = packages();
    let with_vulkan: Vec<String> = (packages.iter())
        .filter(|p| p["features"].get("vulkan").is_some())
        .map(|p| format!("{}/vulkan", p["name"].as_str().unwrap()))
        .collect();
    assert!(with_vulkan.len() >= 2, "{with_vulkan:?}");
    for alias in ["test-all", "clippy-all"] {
        let line = (config.lines())
            .find(|l| l.starts_with(&format!("{alias} = ")))
            .unwrap_or_else(|| panic!("no `{alias}` alias in {path}"));
        let features = line.split("--features ").nth(1).unwrap_or_default();
        let listed: Vec<&str> = features.trim_end_matches('"').split(',').collect();
        let missing: Vec<&String> = (with_vulkan.iter())
            .filter(|f| !listed.contains(&f.as_str()))
            .collect();
        assert!(missing.is_empty(), "`{alias}` leaves out {missing:?}");
    }
}
