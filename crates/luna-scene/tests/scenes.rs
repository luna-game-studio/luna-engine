use luna_app::App;
use luna_ecs::{Entity, Prefab, Registry, component};
use luna_scene::{SceneModule, scene_api};
use serde_json::{Value, json};

component! {
    pub struct Joint { pub a: Option<Entity>, pub b: Option<Entity> }
}

fn app() -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.registry.register::<Joint>();
    app
}

fn prefab() -> Value {
    json!({ "scene": { "Prefab": {} }, "entity": [{ "name": "part", "Joint": { "a": "&root" } }] })
}

fn entity(v: &Value) -> Entity {
    Entity::from_bits(v.as_u64().unwrap()).unwrap()
}

#[test]
fn instantiating_through_the_api_table_remaps_the_copy_under_its_parent() {
    let mut app = app();
    let prefab = app
        .invoke("scene.load", json!({ "scene": prefab() }))
        .unwrap();
    let prefab = entity(&prefab["root"]);
    let level = app.registry.spawn_empty();

    let api = app.api(scene_api::NAME).unwrap();
    let input = luna_scene::Instantiate {
        prefab: Some(prefab),
        parent: Some(level),
    };
    let copy = scene_api::instantiate(&api, &mut app.registry, &input)
        .unwrap()
        .root
        .unwrap();
    assert_eq!(app.registry.parent(copy), Some(level));
    let part = app.registry.children(copy).next().unwrap();
    assert_eq!(app.registry.get::<Joint>(part).unwrap().a, Some(copy));
    assert!(app.registry.get::<Prefab>(copy).is_none());
}

#[test]
fn the_api_table_saves_and_loads_binary_scenes_through_a_blob() {
    let mut app = app();
    let w: &mut Registry = &mut app.registry;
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
    scene_api::save(&api, &mut app.registry, &save).unwrap();
    let load = luna_scene::Load {
        source: Some(holder),
        parent: None,
    };
    let copy = scene_api::load(&api, &mut app.registry, &load)
        .unwrap()
        .root
        .unwrap();
    let kid = app.registry.children(copy).next().unwrap();
    assert_eq!(app.registry.get::<Joint>(kid).unwrap().a, Some(copy));
}
