use luna_app::{App, CapError, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{ChannelDesc, Component, Entity, component};
use serde_json::json;

struct Named(&'static str, &'static [&'static str]);

impl Module for Named {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(self.0, "2.0.0", self.1)
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
}

#[test]
fn the_core_module_is_always_present_and_cannot_be_disabled() {
    let mut app = App::new();
    assert_eq!(app.module_state("luna.core"), Some(ModuleState::Enabled));
    assert_eq!(
        app.disable_module("luna.core").unwrap_err(),
        ModuleError::Core("luna.core".into())
    );
}

#[test]
fn modules_are_listed_and_toggled_through_capabilities() {
    let mut app = App::new();
    app.add_module(Named("luna.renderer", &[])).unwrap();
    app.add_module(Named("game.hud", &["luna.renderer"]))
        .unwrap();

    let list = app.invoke("module.list", json!({})).unwrap();
    let renderer = list["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "luna.renderer")
        .unwrap();
    assert_eq!(
        *renderer,
        json!({ "name": "luna.renderer", "version": "2.0.0", "dependencies": [], "plugin": null,
                "state": "enabled", "systems": [], "capabilities": [] })
    );

    let err = app
        .invoke("module.disable", json!({ "name": "luna.renderer" }))
        .unwrap_err();
    assert!(
        matches!(&err, CapError::Failed(m) if m.contains("game.hud")),
        "{err:?}"
    );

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
            "ecs.components",
            "ecs.despawn",
            "ecs.events",
            "ecs.get",
            "ecs.query",
            "ecs.spawn",
            "module.disable",
            "module.enable",
            "module.list",
            "module.load_hot",
            "module.reload"
        ]
    );
}

component! {
    pub struct Position { pub x: f32, pub y: f32 }
}
component! {
    pub struct Frozen {}
}

#[test]
fn ecs_components_lists_registered_component_descriptors() {
    let mut app = App::new();
    app.world.register::<Position>();
    let got = app.invoke("ecs.components", json!({})).unwrap();
    assert_eq!(
        got["components"],
        json!([{ "name": "luna-app::Position", "size": 8, "align": 4, "fields": [
            { "name": "x", "offset": 0, "kind": "f32", "count": 1 },
            { "name": "y", "offset": 4, "kind": "f32", "count": 1 },
        ]}])
    );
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
    let path = common::install("core_capabilities", common::Target::Wasm, "");
    let mut app = App::new();
    let loaded = app
        .invoke("module.load_hot", json!({ "path": path.to_str().unwrap() }))
        .unwrap();
    assert_eq!(loaded, json!({ "name": "counter", "state": "enabled" }));
    assert!(app.capabilities().get("counter.total").is_some());
    let reloaded = app
        .invoke("module.reload", json!({ "name": "counter" }))
        .unwrap();
    assert_eq!(reloaded, json!({ "name": "counter", "state": "enabled" }));
    let err = app
        .invoke("module.load_hot", json!({ "path": "no/such/module.wasm" }))
        .unwrap_err();
    assert!(err.to_string().contains("no/such/module.wasm"), "{err}");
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
        .invoke("ecs.events", json!({ "channel": "luna-app::Note" }))
        .unwrap();
    assert_eq!(
        got,
        json!({ "events": [{ "seq": 1, "record": note(1), "payload": [0, 255] },
                           { "seq": 2, "record": note(2), "payload": "two" }],
                "next": 3, "missed": 1 })
    );
    let got = app
        .invoke(
            "ecs.events",
            json!({ "channel": "luna-app::Note", "since": 1, "limit": 1 }),
        )
        .unwrap();
    assert_eq!(
        got,
        json!({ "events": [{ "seq": 1, "record": note(1), "payload": [0, 255] }], "next": 2, "missed": 0 })
    );
    assert!(matches!(
        app.invoke("ecs.events", json!({ "channel": "nope::Event" })),
        Err(CapError::InvalidArgs(m)) if m.contains("nope::Event")
    ));
}
