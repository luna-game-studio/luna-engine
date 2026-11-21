use luna_app::{
    App, CapError, CapabilityDesc, Effects, Module, ModuleContext, ModuleError, ModuleManifest,
    ModuleState,
};
use luna_ecs::{Entity, component};
use serde_json::{Value, json};

#[test]
fn script_limits_deserialize_a_deadline_and_heap_budget() {
    let limits: luna_app::Limits =
        serde_json::from_value(json!({ "timeout_ms": 250, "memory_mb": 32 })).unwrap();
    assert_eq!((limits.timeout_ms, limits.memory_mb), (250, 32));
    let defaults = luna_app::Limits::default();
    assert_eq!((defaults.timeout_ms, defaults.memory_mb), (30_000, 64));
}

struct Named(&'static str, &'static [&'static str]);

impl Module for Named {
    fn manifest(&self) -> ModuleManifest {
        let m = ModuleManifest::new(self.0, "2.0.0");
        self.1.iter().fold(m, |m, d| m.requires(*d, "^2"))
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

#[test]
fn the_core_is_always_present_cannot_be_disabled_and_is_listed_as_the_core() {
    let mut app = App::new();
    assert_eq!(app.module_state("luna.core"), Some(ModuleState::Core));
    assert_eq!(
        app.disable_module("luna.core").unwrap_err(),
        ModuleError::Core("luna.core".into())
    );
    let list = app.invoke("module.list", json!({})).unwrap();
    let core = &list["modules"][0];
    assert_eq!(
        (&core["name"], &core["state"], core.get("requires")),
        (&json!("luna.core"), &json!("core"), None),
        "the core has no manifest: {core}"
    );
    assert!(core["capabilities"].as_array().unwrap().len() > 10);
}

#[test]
fn modules_are_listed_and_toggled_through_capabilities() {
    let mut app = App::new();
    app.add_module(Named("luna.renderer", &[])).unwrap();
    app.add_module(Named("game.hud", &["luna.renderer"]))
        .unwrap();

    let list = app.invoke("module.list", json!({})).unwrap();
    let find = |name: &str| {
        list["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(
        find("luna.renderer"),
        json!({ "name": "luna.renderer", "version": "2.0.0", "abi": null, "build": "static",
                "determinism": "none", "requires": [], "provides": { "labels": [], "apis": [] },
                "uses": { "apis": [] }, "contract": null,
                "grants": { "registry_write": [], "send": [], "invoke": [], "gpu": false,
                            "modules": false, "io_read": false, "io_write": false },
                "limits": { "timeout_ms": 30_000, "memory_mb": 64 },
                "docs": null, "plugin": null, "state": "enabled", "systems": [], "capabilities": [] })
    );
    assert_eq!(
        find("game.hud")["requires"],
        json!([{ "name": "luna.renderer", "version": "^2" }])
    );

    assert_eq!(
        app.invoke("module.disable", json!({ "name": "luna.renderer" }))
            .unwrap(),
        json!({ "name": "luna.renderer", "state": "disabled" })
    );
    assert_eq!(app.module_state("game.hud"), Some(ModuleState::Suspended));
    assert_eq!(
        app.invoke("module.enable", json!({ "name": "luna.renderer" }))
            .unwrap(),
        json!({ "name": "luna.renderer", "state": "enabled" })
    );
    assert_eq!(app.module_state("game.hud"), Some(ModuleState::Enabled));

    assert_eq!(
        app.invoke("module.disable", json!({ "name": "game.hud" }))
            .unwrap(),
        json!({ "name": "game.hud", "state": "disabled" })
    );
    assert_eq!(app.module_state("game.hud"), Some(ModuleState::Disabled));
    assert_eq!(
        app.invoke("module.enable", json!({ "name": "game.hud" }))
            .unwrap(),
        json!({ "name": "game.hud", "state": "enabled" })
    );

    assert!(matches!(
        app.invoke("module.enable", json!({})),
        Err(CapError::InvalidArgs(_))
    ));
}

#[test]
fn the_core_capabilities_are_in_the_catalog() {
    let app = App::new();
    let core = app.module("luna.core").unwrap();
    let mut ids = core.capabilities.clone();
    ids.sort();
    assert_eq!(
        ids,
        [
            "docs.get",
            "docs.search",
            "ecs.component.list",
            "ecs.snapshot.restore",
            "ecs.snapshot.save",
            "ecs.symbol.list",
            "module.disable",
            "module.enable",
            "module.list",
            "module.load",
            "module.reload",
            "schedule.list"
        ]
    );
}

component! {
    pub struct Position { pub x: f32, pub y: f32 }
}
component! {
    pub struct Frozen {}
}

/// The descriptor named `name` in an `ecs.component.list` result.
fn component(got: &Value, name: &str) -> Value {
    let all = got["components"].as_array().unwrap();
    all.iter().find(|c| c["name"] == name).unwrap().clone()
}

#[test]
fn ecs_components_lists_registered_component_descriptors() {
    let mut app = App::new();
    app.registry.register::<Position>();
    let got = app.invoke("ecs.component.list", json!({})).unwrap();
    assert_eq!(got["components"][0]["name"], "luna-ecs::Hierarchy");
    assert_eq!(got["components"][0]["flags"], json!(["managed"]));
    assert_eq!(got["components"][1]["name"], "luna-ecs::Prefab");
    assert_eq!(got["components"][2]["name"], "luna-ecs::Disabled");
    assert_eq!(
        component(&got, "luna-app::Position"),
        json!({ "name": "luna-app::Position", "size": 8, "align": 4, "fields": [
            { "name": "x", "offset": 0, "kind": "f32", "count": 1 },
            { "name": "y", "offset": 4, "kind": "f32", "count": 1 },
        ]})
    );
    // The hierarchy, the two core tags, the core's catalog version and clocks, and `Position`.
    assert_eq!(got["components"].as_array().unwrap().len(), 7);
}

#[test]
fn ecs_component_list_shows_hints() {
    let mut app = App::new();
    let got = app.invoke("ecs.component.list", json!({})).unwrap();
    let time = component(&got, "luna-ecs::Time");
    assert_eq!(time["fields"][0]["hint"], json!({ "unit": "s" }));
    assert_eq!(
        time["fields"][2].get("hint"),
        None,
        "a field without a hint has none"
    );
}

/// Its capability `spawner.spawn` spawns an entity and adds a second component to it.
struct Spawner;

impl Module for Spawner {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("t.spawner", "1.0.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.capability(
            CapabilityDesc::new("spawner.spawn", Effects::Mutating),
            |app, _| {
                let e = app.registry.spawn((Position { x: 1.0, y: 0.0 },));
                app.registry.insert(e, (Frozen {},));
                Ok(json!(e.to_bits()))
            },
        )
    }
}

#[test]
fn a_capability_invocation_takes_one_tick_for_all_its_writes() {
    let mut app = App::new();
    app.registry.register::<Position>();
    app.registry.register::<Frozen>();
    app.add_module(Spawner).unwrap();
    let before = app.registry.change_tick();
    app.invoke("spawner.spawn", json!({})).unwrap();
    assert_eq!(app.registry.change_tick().wrapping_sub(before), 1);
    assert!(!app.registry.in_run(), "the run ends with the invocation");
}

mod common;

#[test]
fn hot_modules_can_be_loaded_and_reloaded_through_capabilities() {
    let path = common::install("core_capabilities", "");
    let mut app = App::new();
    let loaded = app
        .invoke("module.load", json!({ "path": path.to_str().unwrap() }))
        .unwrap();
    assert_eq!(loaded, json!({ "name": "counter", "state": "enabled" }));
    assert!(app.capabilities().get("counter.total.get").is_some());
    let reloaded = app
        .invoke("module.reload", json!({ "name": "counter" }))
        .unwrap();
    assert_eq!(reloaded, json!({ "name": "counter", "state": "enabled" }));
    let err = app
        .invoke("module.load", json!({ "path": "no/such/libmodule.so" }))
        .unwrap_err();
    assert!(err.to_string().contains("no/such/libmodule.so"), "{err}");
}

component! {
    pub struct Mass { pub kg: f32, pub fixed: bool }
}

impl Default for Mass {
    fn default() -> Self {
        Mass {
            kg: 1.0,
            fixed: true,
        }
    }
}

component! {
    pub struct Rect { pub w: f32 }
    flags: OUTPUT
}

#[test]
fn ecs_components_shows_defaults_and_flags() {
    let mut app = App::new();
    app.registry.register::<Mass>();
    app.registry.register::<Rect>();
    let got = app.invoke("ecs.component.list", json!({})).unwrap();
    assert_eq!(
        component(&got, "luna-app::Mass")["default"],
        json!({ "kg": 1.0, "fixed": true })
    );
    assert_eq!(
        component(&got, "luna-app::Rect")["flags"],
        json!(["output"])
    );
}

#[test]
fn ecs_symbol_list_lists_interned_names_in_id_order() {
    let mut app = App::new();
    app.registry.intern("status.burning");
    app.registry.intern("jump");
    assert_eq!(
        app.invoke("ecs.symbol.list", json!({})).unwrap(),
        json!({ "symbols": ["", "status", "status.burning", "jump"] })
    );
}

#[test]
fn a_snapshot_saved_through_a_capability_restores_exactly_or_loads_remapped() {
    let mut app = App::new();
    app.registry.register::<Position>();
    let e = app.registry.spawn((Position { x: 1.0, y: 2.0 },));
    let saved = app.invoke("ecs.snapshot.save", json!({})).unwrap();
    assert!(saved["snapshot"].as_array().unwrap().len() > 8);

    let later = app.registry.spawn((Position { x: 5.0, y: 5.0 },));
    app.registry.get_mut::<Position>(e).unwrap().x = 7.0;
    let got = app.invoke("ecs.snapshot.restore", saved.clone()).unwrap();
    assert_eq!(got, json!({ "entities": 1 }));
    assert_eq!(app.registry.get::<Position>(e).unwrap().x, 1.0);
    assert!(!app.registry.contains(later));

    let mut args = saved.clone();
    args["remap"] = json!(true);
    let got = app.invoke("ecs.snapshot.restore", args).unwrap();
    let pair = &got["remapped"][0];
    assert_eq!(pair[0], json!(e.to_bits()));
    let copy = Entity::from_bits(pair[1].as_u64().unwrap()).unwrap();
    assert_ne!(copy, e);
    assert_eq!(app.registry.get::<Position>(copy).unwrap().x, 1.0);
    assert_eq!(got["entities"], json!(2));

    let err = app
        .invoke("ecs.snapshot.restore", json!({ "snapshot": [1, 2, 3] }))
        .unwrap_err();
    assert!(matches!(err, CapError::InvalidArgs(_)), "{err:?}");
}

#[test]
fn the_core_exports_what_every_registry_registers() {
    let app = App::new();
    let core = app.exports("luna.core").unwrap();
    for name in ["luna-ecs::Hierarchy", "luna-ecs::Prefab", "luna-ecs::Time"] {
        assert!(core.owned.components.iter().any(|c| c == name), "{name}");
    }
}
