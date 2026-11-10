use luna_app::App;
use luna_ecs::{Entity, Symbol, World, component};
use luna_scene::{ASSET_REFS_BLOB, AssetId, Name, SceneModule};
use serde_json::{Value, json};

component! {
    pub struct Draw { pub mesh: Option<Entity>, pub parts: [Option<Entity>; 2] }
}

const ROCK: &str = "7n6g68cgg2";

fn rock_id() -> AssetId {
    AssetId {
        id: luna_format::AssetId::parse(ROCK).unwrap().bits(),
    }
}

/// An App with the asset `ROCK` and its part `lid`, after `empties` other entities.
fn app(empties: usize) -> (App, Entity, Entity) {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.world.register::<Draw>();
    for _ in 0..empties {
        app.world.spawn_empty();
    }
    let rock = app.world.spawn((rock_id(),));
    let lid = named(&mut app.world, "lid");
    app.world.attach(lid, rock, None).unwrap();
    (app, rock, lid)
}

fn named(w: &mut World, name: &str) -> Entity {
    let name = w.intern(name).0;
    w.spawn((Name { name },))
}

fn name(w: &World, e: Entity) -> Option<&str> {
    w.symbol_name(Symbol(w.get::<Name>(e)?.name))
}

fn entity(v: &Value) -> Entity {
    Entity::from_bits(v.as_u64().unwrap()).unwrap()
}

fn statue() -> Value {
    json!({ "entities": [
        { "id": 1, "components": { "luna-scene::Draw": {
            "mesh": ROCK, "parts": [2, format!("{ROCK}:lid")]
        } } },
        { "id": 2, "parent": 1, "components": {} }
    ] })
}

#[test]
fn a_json_scene_references_an_asset_by_id_and_saves_the_id_back() {
    let (mut app, rock, lid) = app(0);
    let root = app
        .invoke("scene.load", json!({ "scene": statue() }))
        .unwrap();
    let root = entity(&root["root"]);
    let part = app.world.children(root).next().unwrap();
    let draw = app.world.get::<Draw>(root).unwrap();
    assert_eq!(draw.mesh, Some(rock));
    assert_eq!(draw.parts, [Some(part), Some(lid)]);
    assert_eq!(app.world.blobs_of(root).count(), 0, "no trace of the ids");

    let saved = app
        .invoke("scene.save", json!({ "root": root.to_bits() }))
        .unwrap();
    assert_eq!(saved, statue());
}

#[test]
fn a_saved_tree_keeps_references_to_assets_outside_it_by_id() {
    let (mut a, rock, lid) = app(0);
    let stray = a.world.spawn_empty();
    let root = a.world.spawn_empty();
    let part = a.world.spawn((Draw {
        mesh: Some(stray),
        parts: [None, None],
    },));
    a.world.attach(part, root, None).unwrap();
    a.world.insert(
        root,
        (Draw {
            mesh: Some(rock),
            parts: [Some(part), Some(lid)],
        },),
    );
    let bytes = luna_scene::save(&a.world, root).unwrap();

    let mut scratch = World::new();
    let copy = scratch.load_remapped(&bytes).unwrap()[0].1;
    let refs = scratch.blob_id(ASSET_REFS_BLOB).unwrap();
    assert!(scratch.blob(copy, refs).is_some(), "the ids are written");

    let (mut b, rock, lid) = app(5);
    let loaded = luna_scene::load(&mut b.world, &bytes, None).unwrap();
    let part = b.world.children(loaded).next().unwrap();
    let draw = *b.world.get::<Draw>(loaded).unwrap();
    assert_eq!(draw.mesh, Some(rock));
    assert_eq!(draw.parts, [Some(part), Some(lid)]);
    assert_eq!(
        b.world.get::<Draw>(part).unwrap().mesh,
        None,
        "a reference to an entity without an id is cleared"
    );
    assert_eq!(b.world.blobs_of(loaded).count(), 0, "no trace of the ids");

    let mut c = App::new();
    c.add_module(SceneModule).unwrap();
    let before = c.world.entity_count();
    let err = luna_scene::load(&mut c.world, &bytes, None).unwrap_err();
    assert!(err.to_string().contains(ROCK), "{err}");
    assert_eq!(c.world.entity_count(), before, "nothing is spawned");
}

#[test]
fn names_survive_save_and_load() {
    let (mut a, _, _) = app(0);
    let root = named(&mut a.world, "crate");
    let lid = named(&mut a.world, "crate.lid");
    a.world.attach(lid, root, None).unwrap();
    let bytes = luna_scene::save(&a.world, root).unwrap();

    let mut b = App::new();
    b.add_module(SceneModule).unwrap();
    b.world.intern("something.else");
    let loaded = luna_scene::load(&mut b.world, &bytes, None).unwrap();
    let kid = b.world.children(loaded).next().unwrap();
    assert_eq!(name(&b.world, loaded), Some("crate"));
    assert_eq!(name(&b.world, kid), Some("crate.lid"));

    let saved = b
        .invoke("scene.save", json!({ "root": loaded.to_bits() }))
        .unwrap();
    assert_eq!(
        saved["entities"][1]["components"]["luna-scene::Name"],
        json!({ "name": "crate.lid" })
    );
}

#[test]
fn a_json_scene_naming_an_unknown_id_does_not_load() {
    let (mut app, _, _) = app(0);
    let before = app.world.entity_count();
    let scene = json!({ "entities": [
        { "id": 1, "components": { "luna-scene::Draw": { "mesh": "zzzzzzzzzz" } } }
    ] });
    let err = app
        .invoke("scene.load", json!({ "scene": scene }))
        .unwrap_err();
    assert!(err.to_string().contains("zzzzzzzzzz"), "{err}");
    assert_eq!(app.world.entity_count(), before);

    for bad in [
        "rock",
        "0123456789abcdef0011223344556677",
        "7n6g68cgg2:nope",
    ] {
        let scene = json!({ "entities": [
            { "id": 1, "components": { "luna-scene::Draw": { "mesh": bad } } }
        ] });
        assert!(
            app.invoke("scene.load", json!({ "scene": scene })).is_err(),
            "{bad}"
        );
    }
    assert_eq!(app.world.entity_count(), before);
}
