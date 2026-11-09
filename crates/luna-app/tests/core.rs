use luna_app::{App, CapError, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{ChannelDesc, Component, Entity, component};
use serde_json::{Value, json};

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
                "grants": { "world_write": [], "send": [], "invoke": [], "gpu": false,
                            "modules": false, "io_read": false, "io_write": false },
                "limits": { "fuel_per_frame": 200_000_000, "memory_mb": 64 },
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
            "ecs.attach",
            "ecs.child.list",
            "ecs.component.list",
            "ecs.despawn",
            "ecs.detach",
            "ecs.event.read",
            "ecs.get",
            "ecs.query",
            "ecs.set",
            "ecs.singleton.get",
            "ecs.snapshot.restore",
            "ecs.snapshot.save",
            "ecs.spawn",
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
    app.world.register::<Position>();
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
fn entities_are_spawned_read_queried_and_despawned_by_component_name() {
    let mut app = App::new();
    app.world.register::<Position>();
    app.world.register::<Frozen>();

    let spawned = app
        .invoke(
            "ecs.spawn",
            json!({ "components": { "luna-app::Position": { "x": 1.5 }, "luna-app::Frozen": {} } }),
        )
        .unwrap();
    let bits = spawned["entity"].as_u64().unwrap();
    let e = Entity::from_bits(bits).unwrap();
    assert_eq!(
        app.world.get::<Position>(e),
        Some(&Position { x: 1.5, y: 0.0 })
    );
    app.world.spawn((Position { x: 9.0, y: 9.0 },));

    let got = app.invoke("ecs.get", json!({ "entity": bits })).unwrap();
    assert_eq!(
        got,
        json!({ "entity": bits, "components": { "luna-app::Position": { "x": 1.5, "y": 0.0 }, "luna-app::Frozen": {} },
                "blobs": {} })
    );

    let q = app
        .invoke("ecs.query", json!({ "components": ["luna-app::Position"] }))
        .unwrap();
    assert_eq!(q["total"], json!(2));
    let q = app
        .invoke(
            "ecs.query",
            json!({ "components": ["luna-app::Position", "luna-app::Frozen"] }),
        )
        .unwrap();
    assert_eq!(q, json!({ "entities": [bits], "total": 1 }));
    let q = app
        .invoke(
            "ecs.query",
            json!({ "components": ["luna-app::Position"], "limit": 1 }),
        )
        .unwrap();
    assert_eq!(
        (q["entities"].as_array().unwrap().len(), &q["total"]),
        (1, &json!(2))
    );

    assert_eq!(
        app.invoke("ecs.despawn", json!({ "entity": bits }))
            .unwrap(),
        json!({ "despawned": true })
    );
    assert!(!app.world.contains(e));
    assert_eq!(
        app.invoke("ecs.despawn", json!({ "entity": bits }))
            .unwrap(),
        json!({ "despawned": false })
    );
}

#[test]
fn a_capability_invocation_takes_one_tick_for_all_its_writes() {
    let mut app = App::new();
    app.world.register::<Position>();
    app.world.register::<Frozen>();
    let before = app.world.change_tick();
    app.invoke(
        "ecs.spawn",
        json!({ "components": { "luna-app::Position": { "x": 1.0 }, "luna-app::Frozen": {} } }),
    )
    .unwrap();
    assert_eq!(app.world.change_tick().wrapping_sub(before), 1);
    assert!(!app.world.in_run(), "the run ends with the invocation");
}

#[test]
fn ecs_capabilities_report_bad_arguments() {
    let mut app = App::new();
    app.world.register::<Position>();
    let invalid = |app: &mut App, id: &str, args: serde_json::Value| match app.invoke(id, args) {
        Err(CapError::InvalidArgs(m)) => m,
        other => panic!("expected invalid args, got {other:?}"),
    };
    assert!(
        invalid(
            &mut app,
            "ecs.spawn",
            json!({ "components": { "nope::Thing": {} } })
        )
        .contains("nope::Thing")
    );
    assert!(
        invalid(
            &mut app,
            "ecs.spawn",
            json!({ "components": { "luna-app::Position": { "z": 1 } } })
        )
        .contains("z")
    );
    assert!(
        invalid(
            &mut app,
            "ecs.query",
            json!({ "components": ["nope::Thing"] })
        )
        .contains("nope::Thing")
    );
    assert!(invalid(&mut app, "ecs.get", json!({ "entity": "x" })).contains("entity"));
    let dead = app.world.spawn_empty();
    app.world.despawn(dead);
    assert!(matches!(
        app.invoke("ecs.get", json!({ "entity": dead.to_bits() })),
        Err(CapError::Failed(_))
    ));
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

#[test]
fn blobs_are_spawned_and_read_by_name_as_text_or_bytes() {
    let mut app = App::new();
    app.world.register::<Position>();
    let text = app.world.register_blob("luna-app::text");
    app.world.register_blob("luna-app::raw");
    let spawned = app
        .invoke(
            "ecs.spawn",
            json!({ "components": { "luna-app::Position": {} },
                    "blobs": { "luna-app::text": "hi", "luna-app::raw": [0, 255] } }),
        )
        .unwrap();
    let bits = spawned["entity"].as_u64().unwrap();
    let e = Entity::from_bits(bits).unwrap();
    assert_eq!(app.world.blob(e, text), Some(&b"hi"[..]));
    let got = app.invoke("ecs.get", json!({ "entity": bits })).unwrap();
    assert_eq!(
        got["blobs"],
        json!({ "luna-app::text": "hi", "luna-app::raw": [0, 255] })
    );

    let bad = app.invoke(
        "ecs.spawn",
        json!({ "components": {}, "blobs": { "nope::blob": "x" } }),
    );
    assert!(
        matches!(&bad, Err(CapError::InvalidArgs(m)) if m.contains("nope::blob")),
        "{bad:?}"
    );
}

component! {
    pub struct Note { pub from: Entity, pub value: i32, pub pad: u32 }
}

#[test]
fn ecs_events_reads_a_channel_with_records_decoded_by_field() {
    let mut app = App::new();
    let ch = app
        .world
        .register_channel(ChannelDesc {
            record: Note::descriptor(),
            capacity: 2,
            payload_bytes: 64,
        })
        .unwrap();
    let from = app.world.spawn((Frozen {},));
    for (value, payload) in [(0i32, &b""[..]), (1, &[0, 255][..]), (2, &b"two"[..])] {
        let record = [
            &from.to_bits().to_ne_bytes()[..],
            &value.to_ne_bytes(),
            &[0; 4],
        ]
        .concat();
        app.world.send_event(ch, &record, payload).unwrap();
    }
    let note = |value: i32| json!({ "from": from.to_bits(), "value": value, "pad": 0 });

    let got = app
        .invoke("ecs.event.read", json!({ "channel": "luna-app::Note" }))
        .unwrap();
    assert_eq!(
        got,
        json!({ "events": [{ "seq": 1, "step": 0, "resimulating": false, "record": note(1), "payload": [0, 255] },
                           { "seq": 2, "step": 0, "resimulating": false, "record": note(2), "payload": "two" }],
                "next": 3, "missed": 1 })
    );
    let got = app
        .invoke(
            "ecs.event.read",
            json!({ "channel": "luna-app::Note", "since": 1, "limit": 1 }),
        )
        .unwrap();
    assert_eq!(
        got,
        json!({ "events": [{ "seq": 1, "step": 0, "resimulating": false, "record": note(1), "payload": [0, 255] }], "next": 2, "missed": 0 })
    );
    assert!(matches!(
        app.invoke("ecs.event.read", json!({ "channel": "nope::Event" })),
        Err(CapError::InvalidArgs(m)) if m.contains("nope::Event")
    ));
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

component! {
    pub struct Link { pub to: u32 }
    flags: MANAGED
}

#[test]
fn spawn_without_fields_gets_the_component_defaults() {
    let mut app = App::new();
    app.world.register::<Mass>();
    let spawned = app
        .invoke(
            "ecs.spawn",
            json!({ "components": { "luna-app::Mass": {} } }),
        )
        .unwrap();
    let e = Entity::from_bits(spawned["entity"].as_u64().unwrap()).unwrap();
    assert_eq!(
        app.world.get::<Mass>(e),
        Some(&Mass {
            kg: 1.0,
            fixed: true
        })
    );
    let spawned = app
        .invoke(
            "ecs.spawn",
            json!({ "components": { "luna-app::Mass": { "kg": 3.0 } } }),
        )
        .unwrap();
    let e = Entity::from_bits(spawned["entity"].as_u64().unwrap()).unwrap();
    assert_eq!(
        app.world.get::<Mass>(e),
        Some(&Mass {
            kg: 3.0,
            fixed: true
        })
    );
}

#[test]
fn ecs_set_writes_the_given_fields_and_adds_missing_components_from_defaults() {
    let mut app = App::new();
    app.world.register::<Mass>();
    let e = app.world.spawn((Position { x: 1.0, y: 2.0 },));
    let got = app
        .invoke(
            "ecs.set",
            json!({ "entity": e.to_bits(), "components": {
                "luna-app::Position": { "y": 5.0 }, "luna-app::Mass": { "kg": 2.0 } } }),
        )
        .unwrap();
    assert_eq!(got, json!({ "entity": e.to_bits() }));
    assert_eq!(
        app.world.get::<Position>(e),
        Some(&Position { x: 1.0, y: 5.0 })
    );
    assert_eq!(
        app.world.get::<Mass>(e),
        Some(&Mass {
            kg: 2.0,
            fixed: true
        })
    );
}

#[test]
fn ecs_set_on_an_output_or_managed_component_is_denied_and_writes_nothing() {
    let mut app = App::new();
    app.world.register::<Rect>();
    app.world.register::<Link>();
    let e = app
        .world
        .spawn((Position { x: 1.0, y: 2.0 }, Rect { w: 4.0 }));
    for name in ["luna-app::Rect", "luna-app::Link"] {
        let r = app.invoke(
            "ecs.set",
            json!({ "entity": e.to_bits(), "components": {
                "luna-app::Position": { "x": 9.0 }, name: { } } }),
        );
        assert!(
            matches!(&r, Err(CapError::Denied(m)) if m.contains(name)),
            "{r:?}"
        );
        assert_eq!(r.unwrap_err().status(), luna_abi::status::DENIED);
    }
    assert_eq!(
        app.world.get::<Position>(e),
        Some(&Position { x: 1.0, y: 2.0 })
    );
    assert_eq!(app.world.get::<Rect>(e), Some(&Rect { w: 4.0 }));
}

#[test]
fn ecs_set_on_a_missing_entity_is_not_found() {
    let mut app = App::new();
    let dead = app.world.spawn_empty();
    app.world.despawn(dead);
    let r = app.invoke(
        "ecs.set",
        json!({ "entity": dead.to_bits(), "components": {} }),
    );
    assert!(matches!(r, Err(CapError::NotFound(_))), "{r:?}");
}

#[test]
fn ecs_components_shows_defaults_and_flags() {
    let mut app = App::new();
    app.world.register::<Mass>();
    app.world.register::<Rect>();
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
    app.world.intern("status.burning");
    app.world.intern("jump");
    assert_eq!(
        app.invoke("ecs.symbol.list", json!({})).unwrap(),
        json!({ "symbols": ["", "status", "status.burning", "jump"] })
    );
}

#[test]
fn ecs_singleton_get_reads_a_singleton_by_name() {
    let mut app = App::new();
    let s = app.world.singleton("game.rules");
    app.world.insert(s, (Position { x: 3.0, y: 4.0 },));
    let got = app
        .invoke("ecs.singleton.get", json!({ "name": "game.rules" }))
        .unwrap();
    assert_eq!(
        got,
        json!({ "name": "game.rules", "entity": s.to_bits(),
                "components": { "luna-app::Position": { "x": 3.0, "y": 4.0 } }, "blobs": {} })
    );
    let r = app.invoke("ecs.singleton.get", json!({ "name": "nope" }));
    assert!(matches!(r, Err(CapError::NotFound(_))), "{r:?}");
}

#[test]
fn entities_are_attached_listed_and_detached_through_capabilities() {
    let mut app = App::new();
    let [root, a, b] = [(); 3].map(|_| app.world.spawn_empty().to_bits());
    let attach = |app: &mut App, args| app.invoke("ecs.attach", args).unwrap();
    attach(&mut app, json!({ "entity": b, "parent": root }));
    assert_eq!(
        attach(
            &mut app,
            json!({ "entity": a, "parent": root, "before": b })
        ),
        json!({ "entity": a, "parent": root })
    );
    let list = |app: &mut App, e| {
        app.invoke("ecs.child.list", json!({ "entity": e }))
            .unwrap()
    };
    assert_eq!(
        list(&mut app, root),
        json!({ "entity": root, "parent": null, "children": [a, b] })
    );
    assert_eq!(list(&mut app, b)["parent"], json!(root));

    assert_eq!(
        app.invoke("ecs.detach", json!({ "entity": a })).unwrap(),
        json!({ "entity": a })
    );
    assert_eq!(list(&mut app, root)["children"], json!([b]));

    app.invoke("ecs.despawn", json!({ "entity": root }))
        .unwrap();
    assert!(!app.world.contains(Entity::from_bits(b).unwrap()));
    assert!(app.world.contains(Entity::from_bits(a).unwrap()));
}

#[test]
fn hierarchy_capabilities_refuse_cycles_dead_entities_and_generic_writes() {
    let mut app = App::new();
    let [root, a] = [(); 2].map(|_| app.world.spawn_empty().to_bits());
    app.invoke("ecs.attach", json!({ "entity": a, "parent": root }))
        .unwrap();
    let r = app.invoke("ecs.attach", json!({ "entity": root, "parent": a }));
    assert!(matches!(r, Err(CapError::InvalidArgs(_))), "{r:?}");
    let dead = app.world.spawn_empty();
    app.world.despawn(dead);
    let r = app.invoke(
        "ecs.attach",
        json!({ "entity": dead.to_bits(), "parent": root }),
    );
    assert!(matches!(r, Err(CapError::NotFound(_))), "{r:?}");
    let r = app.invoke("ecs.child.list", json!({ "entity": dead.to_bits() }));
    assert!(matches!(r, Err(CapError::NotFound(_))), "{r:?}");
    let r = app.invoke(
        "ecs.set",
        json!({ "entity": a, "components": { "luna-ecs::Hierarchy": {} } }),
    );
    assert!(matches!(r, Err(CapError::Denied(_))), "{r:?}");
}

#[test]
fn a_snapshot_saved_through_a_capability_restores_exactly_or_loads_remapped() {
    let mut app = App::new();
    app.world.register::<Position>();
    let e = app.world.spawn((Position { x: 1.0, y: 2.0 },));
    let saved = app.invoke("ecs.snapshot.save", json!({})).unwrap();
    assert!(saved["snapshot"].as_array().unwrap().len() > 8);

    let later = app.world.spawn((Position { x: 5.0, y: 5.0 },));
    app.world.get_mut::<Position>(e).unwrap().x = 7.0;
    let got = app.invoke("ecs.snapshot.restore", saved.clone()).unwrap();
    assert_eq!(got, json!({ "entities": 1 }));
    assert_eq!(app.world.get::<Position>(e).unwrap().x, 1.0);
    assert!(!app.world.contains(later));

    let mut args = saved.clone();
    args["remap"] = json!(true);
    let got = app.invoke("ecs.snapshot.restore", args).unwrap();
    let pair = &got["remapped"][0];
    assert_eq!(pair[0], json!(e.to_bits()));
    let copy = Entity::from_bits(pair[1].as_u64().unwrap()).unwrap();
    assert_ne!(copy, e);
    assert_eq!(app.world.get::<Position>(copy).unwrap().x, 1.0);
    assert_eq!(got["entities"], json!(2));

    let err = app
        .invoke("ecs.snapshot.restore", json!({ "snapshot": [1, 2, 3] }))
        .unwrap_err();
    assert!(matches!(err, CapError::InvalidArgs(_)), "{err:?}");
}

#[test]
fn the_core_exports_what_every_world_registers() {
    let app = App::new();
    let core = app.exports("luna.core").unwrap();
    for name in ["luna-ecs::Hierarchy", "luna-ecs::Prefab", "luna-ecs::Time"] {
        assert!(core.owned.components.iter().any(|c| c == name), "{name}");
    }
}
