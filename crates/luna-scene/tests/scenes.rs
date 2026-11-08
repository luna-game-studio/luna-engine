use luna_abi::status;
use luna_app::{ApiCall, App, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Entity, Prefab, World, component};
use luna_scene::{BlobRef, CodecName, JSON_BLOB, SceneModule, codec_api, scene_api};
use serde_json::{Value, json};

component! {
    pub struct Joint { pub a: Option<Entity>, pub b: Option<Entity> }
}

/// A module whose blob `game::shape` holds a box's three f32 half extents, written in scene
/// files as `{"box": [x, y, z]}`.
struct Shapes;

const SHAPE: &str = "game::shape";

const SHAPE_CODEC: &str = r#"{
  "api": { "name": "game.shapes.codec.v1", "minor": 0 },
  "functions": [
    { "name": "decode", "since": 0, "thread": "exclusive",
      "input": { "name": "luna-scene::BlobRef", "size": 16, "align": 8, "fields": [
        { "name": "entity", "offset": 0, "kind": "entity" }, { "name": "blob", "offset": 8, "kind": "u32" } ] },
      "output": { "name": "luna-scene::Empty", "size": 0, "align": 1, "fields": [] } },
    { "name": "encode", "since": 0, "thread": "exclusive",
      "input": { "name": "luna-scene::BlobRef", "size": 16, "align": 8, "fields": [
        { "name": "entity", "offset": 0, "kind": "entity" }, { "name": "blob", "offset": 8, "kind": "u32" } ] },
      "output": { "name": "luna-scene::Empty", "size": 0, "align": 1, "fields": [] } }
  ]
}"#;

fn shape_codec(call: &mut ApiCall) -> i32 {
    let Ok(r) = call.input::<BlobRef>() else {
        return status::INVALID;
    };
    let entry = call.entry;
    let Some(w) = call.world.write() else {
        return status::WRONG_PHASE;
    };
    let (e, blob, json) = (
        r.entity.unwrap(),
        luna_ecs::BlobId(r.blob),
        w.register_blob(JSON_BLOB),
    );
    if entry == luna_scene::DECODE {
        let v: Value = serde_json::from_slice(w.blob(e, json).unwrap()).unwrap();
        let Some(half) = v["box"].as_array() else {
            return status::INVALID;
        };
        let bytes: Vec<u8> = half
            .iter()
            .flat_map(|x| (x.as_f64().unwrap() as f32).to_le_bytes())
            .collect();
        w.set_blob(e, blob, bytes);
    } else {
        let half: Vec<f32> = w
            .blob(e, blob)
            .unwrap()
            .chunks(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        w.set_blob(e, json, json!({ "box": half }).to_string().into_bytes());
    }
    status::OK
}

impl Module for Shapes {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.shapes", "0.1.0")
            .provides_api("game.shapes.codec.v1", 0)
            .uses_api("luna.scene.codec.v1", 0)
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide_api(SHAPE_CODEC, shape_codec)?;
        ctx.world().register_blob(SHAPE);
        let registry = ctx.api("luna.scene.codec.v1")?;
        let world = ctx.world();
        let name = CodecName {
            blob: world.intern(SHAPE).0,
            codec: world.intern("game.shapes.codec.v1").0,
        };
        codec_api::register(&registry, world, &name)
            .map_err(|s| ModuleError::Failed(format!("register failed: {s}")))?;
        Ok(())
    }
}

fn app() -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(Shapes).unwrap();
    app.world.register::<Joint>();
    app
}

fn crate_scene() -> Value {
    json!({ "entities": [
        { "id": 1, "components": { "luna-ecs::Prefab": {} } },
        { "id": 2, "parent": 1, "components": { "luna-scene::Joint": { "a": 1, "b": null } },
          "blobs": { "game::shape": { "box": [2.0, 1.0, 2.0] } } }
    ] })
}

fn entity(v: &Value) -> Entity {
    Entity::from_bits(v.as_u64().unwrap()).unwrap()
}

#[test]
fn a_scene_loaded_and_saved_through_capabilities_converts_blobs_with_their_codec() {
    let mut app = app();
    let root = app
        .invoke("scene.load", json!({ "scene": crate_scene() }))
        .unwrap();
    let root = entity(&root["root"]);
    let part = app.world.children(root).next().unwrap();
    let shape = app.world.blob_id(SHAPE).unwrap();
    let half: Vec<u8> = [2.0f32, 1.0, 2.0]
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    assert_eq!(app.world.blob(part, shape), Some(&half[..]));
    assert!(app.world.get::<Prefab>(part).is_some());

    let saved = app
        .invoke("scene.save", json!({ "root": root.to_bits() }))
        .unwrap();
    assert_eq!(saved, crate_scene());
}

#[test]
fn instantiating_through_the_capability_and_the_api_table_remaps_the_copy() {
    let mut app = app();
    let prefab = app
        .invoke("scene.load", json!({ "scene": crate_scene() }))
        .unwrap();
    let prefab = entity(&prefab["root"]);
    let level = app.world.spawn_empty();

    let copy = app
        .invoke(
            "scene.instantiate",
            json!({ "prefab": prefab.to_bits(), "parent": level.to_bits() }),
        )
        .unwrap();
    let copy = entity(&copy["root"]);
    assert_eq!(app.world.parent(copy), Some(level));
    let part = app.world.children(copy).next().unwrap();
    assert_eq!(app.world.get::<Joint>(part).unwrap().a, Some(copy));

    let api = app.api(scene_api::NAME).unwrap();
    let input = luna_scene::Instantiate {
        prefab: Some(prefab),
        parent: None,
    };
    let copy = scene_api::instantiate(&api, &mut app.world, &input)
        .unwrap()
        .root
        .unwrap();
    let part = app.world.children(copy).next().unwrap();
    assert_eq!(app.world.get::<Joint>(part).unwrap().a, Some(copy));
    assert!(app.world.get::<Prefab>(copy).is_none());
}

#[test]
fn the_api_table_saves_and_loads_binary_scenes_through_a_blob() {
    let mut app = app();
    let w: &mut World = &mut app.world;
    let root = w.spawn((Joint { a: None, b: None },));
    let child = w.spawn((Joint {
        a: Some(root),
        b: None,
    },));
    w.attach(child, root, None).unwrap();
    let holder = w.spawn_empty();

    let api = app.api(scene_api::NAME).unwrap();
    let save = luna_scene::Save {
        root: Some(root),
        target: Some(holder),
    };
    scene_api::save(&api, &mut app.world, &save).unwrap();
    let load = luna_scene::Load {
        source: Some(holder),
        parent: None,
    };
    let copy = scene_api::load(&api, &mut app.world, &load)
        .unwrap()
        .root
        .unwrap();
    let kid = app.world.children(copy).next().unwrap();
    assert_eq!(app.world.get::<Joint>(kid).unwrap().a, Some(copy));
}
