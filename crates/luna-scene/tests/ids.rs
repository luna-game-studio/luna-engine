use luna_app::App;
use luna_ecs::{Entity, Registry, Symbol, component};
use luna_scene::{ASSET_REFS_BLOB, AssetId, Name, SceneModule};
use serde_json::json;

component! {
    pub struct Draw { pub mesh: Option<Entity>, pub parts: [Option<Entity>; 2] }
}

const ROCK: &str = "7n6g68cgg2";

fn rock_id() -> AssetId {
    AssetId {
        id: luna_data::AssetId::parse(ROCK).unwrap().bits(),
    }
}

/// An App with the asset `ROCK` and its part `lid`, after `empties` other entities.
fn app(empties: usize) -> (App, Entity, Entity) {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.registry.register::<Draw>();
    for _ in 0..empties {
        app.registry.spawn_empty();
    }
    let rock = app.registry.spawn((rock_id(),));
    let lid = named(&mut app.registry, "lid");
    app.registry.attach(lid, rock, None).unwrap();
    (app, rock, lid)
}

fn named(w: &mut Registry, name: &str) -> Entity {
    let name = w.intern(name).0;
    w.spawn((Name { name },))
}

fn name(w: &Registry, e: Entity) -> Option<&str> {
    w.symbol_name(Symbol(w.get::<Name>(e)?.name))
}

#[test]
fn a_saved_tree_keeps_references_to_assets_outside_it_by_id() {
    let (mut a, rock, lid) = app(0);
    let stray = a.registry.spawn_empty();
    let root = a.registry.spawn_empty();
    let part = a.registry.spawn((Draw {
        mesh: Some(stray),
        parts: [None, None],
    },));
    a.registry.attach(part, root, None).unwrap();
    a.registry.insert(
        root,
        (Draw {
            mesh: Some(rock),
            parts: [Some(part), Some(lid)],
        },),
    );
    let bytes = luna_scene::save(&a.registry, root).unwrap();

    let mut scratch = Registry::new();
    let copy = scratch.load_remapped(&bytes).unwrap()[0].1;
    let refs = scratch.blob_id(ASSET_REFS_BLOB).unwrap();
    assert!(scratch.blob(copy, refs).is_some(), "the ids are written");

    let (mut b, rock, lid) = app(5);
    let loaded = luna_scene::load(&mut b.registry, &bytes, None).unwrap();
    let part = b.registry.children(loaded).next().unwrap();
    let draw = *b.registry.get::<Draw>(loaded).unwrap();
    assert_eq!(draw.mesh, Some(rock));
    assert_eq!(draw.parts, [Some(part), Some(lid)]);
    assert_eq!(
        b.registry.get::<Draw>(part).unwrap().mesh,
        None,
        "a reference to an entity without an id is cleared"
    );
    assert_eq!(
        b.registry.blobs_of(loaded).count(),
        0,
        "no trace of the ids"
    );

    let mut c = App::new();
    c.add_module(SceneModule).unwrap();
    let before = c.registry.entity_count();
    let err = luna_scene::load(&mut c.registry, &bytes, None).unwrap_err();
    assert!(err.to_string().contains(ROCK), "{err}");
    assert_eq!(c.registry.entity_count(), before, "nothing is spawned");
}

#[test]
fn names_survive_save_and_load() {
    let (mut a, _, _) = app(0);
    let root = named(&mut a.registry, "crate");
    let lid = named(&mut a.registry, "crate.lid");
    a.registry.attach(lid, root, None).unwrap();
    let bytes = luna_scene::save(&a.registry, root).unwrap();

    let mut b = App::new();
    b.add_module(SceneModule).unwrap();
    b.registry.intern("something.else");
    let loaded = luna_scene::load(&mut b.registry, &bytes, None).unwrap();
    let kid = b.registry.children(loaded).next().unwrap();
    assert_eq!(name(&b.registry, loaded), Some("crate"));
    assert_eq!(name(&b.registry, kid), Some("crate.lid"));

    let saved = b
        .invoke("scene.save", json!({ "root": loaded.to_bits() }))
        .unwrap();
    assert_eq!(
        saved,
        json!({ "scene": {}, "entity": [{ "name": "crate.lid" }] }),
        "the file as the data model"
    );
}
