//! The design's composition examples, read against the engine's components: the materials,
//! the crate prefab and its variant, and the warehouse that places them. Each loads from a copy
//! of the examples' project, whose database loads the files it names (meshes, the texture and
//! the ship stand in as bare asset entities, since their sources are not there), and a save
//! back to its file gives the file back.

use std::path::Path;

use luna::luna_ecs::Prefab;
use luna::luna_renderer::{Backend, RendererConfig, Target};
use luna::luna_scene::{AssetId, Name};
use luna::{App, Entity};
use serde_json::{Value, json};

const EXAMPLES: &str = "../../docs/design/assets-examples";

/// The examples, each naming only files before it.
const FILES: [&str; 5] = [
    "materials/red.material.toml",
    "materials/red_glossy.material.toml",
    "prefabs/crate.scene.toml",
    "prefabs/crate_heavy.scene.toml",
    "scenes/warehouse.scene.toml",
];

fn examples() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(EXAMPLES)
}

fn text(dir: &Path, path: &str) -> String {
    std::fs::read_to_string(dir.join(path)).unwrap()
}

/// `v` with every number as a float: a float field written `1` reads back as `1.0`.
fn numbers(v: Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().unwrap()),
        Value::Array(xs) => Value::Array(xs.into_iter().map(numbers).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, numbers(v))).collect()),
        v => v,
    }
}

/// A bare asset entity with an id.
fn stand_in(app: &mut App, id: &str) -> Entity {
    let id = AssetId {
        id: luna_data::AssetId::parse(id).unwrap().bits(),
    };
    app.registry.spawn((id,))
}

/// The demo App over a fresh copy of the examples' project, with the stand-ins, and the copy.
fn project() -> (App, std::path::PathBuf) {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for item in std::fs::read_dir(from).unwrap().flatten() {
            let target = to.join(item.file_name());
            if item.file_type().unwrap().is_dir() {
                copy(&item.path(), &target);
            } else {
                std::fs::copy(item.path(), target).unwrap();
            }
        }
    }
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("composition-examples");
    let _ = std::fs::remove_dir_all(&root);
    copy(&examples(), &root);
    // The combat module's library is not built into the examples.
    std::fs::remove_dir_all(root.join("modules")).unwrap();
    let renderer = RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    let mut app = luna_demo::app_in(renderer, root.to_str().unwrap());
    stand_in(&mut app, "14xjzccnr6");
    stand_in(&mut app, "2jcsb9g1a3");
    let ship = stand_in(&mut app, "w84e430t70");
    let scene = app.registry.intern("scene").0;
    let scene = app.registry.spawn((Name { name: scene }, Prefab {}));
    app.registry.attach(scene, ship, None).unwrap();
    (app, root)
}

#[test]
fn saving_a_loaded_scene_writes_instances_as_from_and_differences() {
    let (mut app, dir) = project();
    for path in FILES {
        let text = text(&dir, path);
        let out = app.invoke("scene.load", json!({ "path": path })).unwrap();
        let root = Entity::from_bits(out["root"].as_u64().unwrap()).unwrap();
        let saved = app
            .invoke("scene.save", json!({ "root": root.to_bits() }))
            .unwrap();
        let file = luna_data::toml::parse(&text).unwrap().to_json();
        assert_eq!(numbers(saved), numbers(file), "{path}");
        let args = json!({ "root": root.to_bits(), "path": path });
        app.invoke("scene.save", args).unwrap();
        assert_eq!(self::text(&dir, path), text, "{path}: the save is an edit");
    }
}
