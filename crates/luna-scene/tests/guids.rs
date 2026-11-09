use luna_app::App;
use luna_ecs::{Entity, component};
use luna_scene::{Guid, SceneModule, scene_api};
use serde_json::{Value, json};

component! {
    pub struct Draw { pub mesh: Option<Entity>, pub parts: [Option<Entity>; 2] }
}

const ROCK: &str = "000000000000000000000000000000ab";

/// An App with an entity the scene files call `ROCK`.
fn app() -> (App, Entity) {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.world.register::<Draw>();
    let rock = app.world.spawn((Guid::from_hex(ROCK).unwrap(),));
    (app, rock)
}

fn entity(v: &Value) -> Entity {
    Entity::from_bits(v.as_u64().unwrap()).unwrap()
}

fn statue() -> Value {
    json!({ "entities": [
        { "id": 1, "components": { "luna-scene::Draw": { "mesh": ROCK, "parts": [2, ROCK] } } },
        { "id": 2, "parent": 1, "components": {} }
    ] })
}

#[test]
fn a_guid_is_written_as_32_hex_digits() {
    let guid = Guid::from_hex("0123456789abcdef0011223344556677").unwrap();
    assert_eq!(guid.value, [0x01234567, 0x89abcdef, 0x00112233, 0x44556677]);
    assert_eq!(guid.to_hex(), "0123456789abcdef0011223344556677");
    assert_eq!(Guid::from_hex("0123"), None);
    assert_eq!(Guid::from_hex("0123456789abcdef001122334455667g"), None);
}

#[test]
fn a_scene_references_an_entity_by_guid_and_saves_the_guid_back() {
    let (mut app, rock) = app();
    let root = app
        .invoke("scene.load", json!({ "scene": statue() }))
        .unwrap();
    let root = entity(&root["root"]);
    let part = app.world.children(root).next().unwrap();
    let draw = app.world.get::<Draw>(root).unwrap();
    assert_eq!(draw.mesh, Some(rock));
    assert_eq!(draw.parts, [Some(part), Some(rock)]);
    assert_eq!(app.world.blobs_of(root).count(), 0, "no trace of the GUIDs");

    let saved = app
        .invoke("scene.save", json!({ "root": root.to_bits() }))
        .unwrap();
    assert_eq!(saved, statue());
}

#[test]
fn copies_and_binary_scenes_keep_references_by_guid() {
    let (mut app, rock) = app();
    let root = app
        .invoke("scene.load", json!({ "scene": statue() }))
        .unwrap();
    let root = entity(&root["root"]);

    let api = app.api(scene_api::NAME).unwrap();
    let input = luna_scene::Instantiate {
        prefab: Some(root),
        parent: None,
    };
    let copy = scene_api::instantiate(&api, &mut app.world, &input);
    let copy = copy.unwrap().root.unwrap();
    assert_eq!(app.world.get::<Draw>(copy).unwrap().mesh, Some(rock));

    let holder = app.world.spawn_empty();
    let save = luna_scene::Save {
        root: Some(root),
        target: Some(holder),
    };
    scene_api::save(&api, &mut app.world, &save).unwrap();
    let load = luna_scene::Load {
        source: Some(holder),
        parent: None,
    };
    let loaded = scene_api::load(&api, &mut app.world, &load).unwrap();
    let draw = app.world.get::<Draw>(loaded.root.unwrap()).unwrap();
    assert_eq!(draw.mesh, Some(rock));
    assert_eq!(draw.parts[1], Some(rock));
}

#[test]
fn a_scene_naming_an_unknown_guid_does_not_load() {
    let (mut app, _) = app();
    let before = app.world.entity_count();
    let scene = json!({ "entities": [
        { "id": 1, "components": { "luna-scene::Draw": { "mesh": "ffffffffffffffffffffffffffffffff" } } }
    ] });
    let err = app
        .invoke("scene.load", json!({ "scene": scene }))
        .unwrap_err();
    assert!(
        err.to_string().contains("ffffffffffffffffffffffffffffffff"),
        "{err}"
    );
    assert_eq!(app.world.entity_count(), before);

    let bad = json!({ "entities": [
        { "id": 1, "components": { "luna-scene::Draw": { "mesh": "rock" } } }
    ] });
    assert!(app.invoke("scene.load", json!({ "scene": bad })).is_err());
}
