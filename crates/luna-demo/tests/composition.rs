//! The design's composition examples, read against the engine's components: the materials,
//! the crate prefab and its variant, and the warehouse that places them. Each loads with the
//! files it names already loaded (meshes, the texture and the ship stand in as bare asset
//! entities) and saves back to its own text.

use luna::luna_ecs::Prefab;
use luna::luna_renderer::{Backend, RendererConfig, Target};
use luna::luna_scene::{Asset, AssetId, KindName, Name, assets_api};
use luna::{App, Entity};
use serde_json::json;

const EXAMPLES: &str = "../../docs/design/assets-examples";

/// The examples in an order in which each names only files before it.
const FILES: [&str; 5] = [
    "materials/red.luna",
    "materials/red_glossy.luna",
    "prefabs/crate.luna",
    "prefabs/crate_heavy.luna",
    "scenes/warehouse.luna",
];

fn text(path: &str) -> String {
    std::fs::read_to_string(format!("{}/{EXAMPLES}/{path}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn load(app: &mut App, text: &str) -> Entity {
    let root = app.invoke("scene.load", json!({ "scene": text })).unwrap();
    Entity::from_bits(root["root"].as_u64().unwrap()).unwrap()
}

/// A bare asset entity with an id and a path.
fn stand_in(app: &mut App, id: &str, path: &str) -> Entity {
    let w = &mut app.world;
    let id = AssetId {
        id: luna_format::AssetId::parse(id).unwrap().bits(),
    };
    let path = w.intern(path).0;
    w.spawn((
        id,
        Asset {
            path,
            ..Asset::default()
        },
    ))
}

/// The demo App with the stand-ins and the first `n` of [`FILES`] loaded as assets: data assets
/// live, scenes tagged `Prefab`.
fn project(n: usize) -> App {
    let mut app = luna_demo::app(RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    });
    let api = app.api(assets_api::NAME).unwrap();
    let kind = KindName {
        kind: app.world.intern("material").0,
        component: app.world.intern("luna-renderer::Material").0,
    };
    assets_api::register_kind(&api, &mut app.world, &kind).unwrap();
    stand_in(&mut app, "14xjzccnr6", "cube.lvgm");
    stand_in(&mut app, "2jcsb9g1a3", "textures/crate_albedo.png");
    let ship = stand_in(&mut app, "w84e430t70", "models/ship.gltf");
    let scene = app.world.intern("scene").0;
    let scene = app.world.spawn((Name { name: scene }, Prefab {}));
    app.world.attach(scene, ship, None).unwrap();

    for path in &FILES[..n] {
        let root = load(&mut app, &text(path));
        let w = &mut app.world;
        if !path.starts_with("materials/") {
            let tree: Vec<Entity> = std::iter::once(root).chain(w.descendants(root)).collect();
            for e in tree {
                w.insert(e, (Prefab {},));
            }
        }
        let path = w.intern(path).0;
        w.insert(
            root,
            (Asset {
                path,
                ..Asset::default()
            },),
        );
    }
    app
}

#[test]
fn saving_a_loaded_scene_writes_instances_as_from_and_differences() {
    for (n, path) in FILES.iter().enumerate() {
        let mut app = project(n);
        let text = text(path);
        let root = load(&mut app, &text);
        let saved = app
            .invoke("scene.save", json!({ "root": root.to_bits() }))
            .unwrap();
        // A save from the World has no comments to keep.
        let uncommented: String = text
            .lines()
            .filter(|l| !l.starts_with("//"))
            .map(|l| format!("{l}\n"))
            .collect();
        assert_eq!(saved.as_str().unwrap(), uncommented, "{path}");
    }
}
