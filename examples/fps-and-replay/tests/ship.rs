//! The design examples' `models/ship.gltf.import` applied to a stand-in model (the renderer's
//! glTF test asset): its settings, the extracted and replaced materials, the body added to a
//! node and the removed helpers hold after every import, in this session and the next.

use std::path::{Path, PathBuf};

use luna::luna_ecs::Symbol;
use luna::luna_renderer::{Backend, Camera, Material, MaterialSlots, RendererConfig, Target};
use luna::luna_scene::{AssetId, Name};
use luna::{App, Entity};
use luna_physics_module::RigidBody;
use serde_json::json;

const EXAMPLES: &str = "../../docs/design/assets-examples";
const MODEL: &str = "../../crates/luna-renderer/tests/assets";

/// A copy of the examples' project (its ship description, the extracted material and the red
/// paint among its files) with the stand-in model beside the description.
fn project() -> PathBuf {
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
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ship-example");
    let _ = std::fs::remove_dir_all(&root);
    copy(&here.join(EXAMPLES), &root);
    // The combat module's library is not built into the examples.
    std::fs::remove_dir_all(root.join("modules")).unwrap();
    for file in ["ship.gltf", "ship.bin", "flag.png"] {
        let to = root.join("models").join(file);
        std::fs::copy(here.join(MODEL).join(file), to).unwrap();
    }
    root
}

fn open(root: &Path) -> App {
    let renderer = RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 48,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    };
    fps_and_replay::app_in(renderer, root.to_str().unwrap())
}

fn name(app: &App, e: Entity) -> String {
    let name = app.registry.get::<Name>(e).unwrap().name;
    app.registry.symbol_name(Symbol(name)).unwrap().to_string()
}

fn children(app: &App, e: Entity) -> Vec<String> {
    app.registry.children(e).map(|c| name(app, c)).collect()
}

fn part(app: &App, e: Entity, path: &str) -> Entity {
    path.split('/').fold(e, |at, n| {
        let found = app.registry.children(at).find(|&c| name(app, c) == n);
        found.unwrap_or_else(|| panic!("no `{n}` of `{path}`"))
    })
}

fn id_of(app: &App, e: Entity) -> String {
    app.registry.get::<AssetId>(e).unwrap().to_string()
}

/// Imports the ship and checks what its description's entries say; returns the asset.
fn check(app: &mut App, force: bool) -> Entity {
    let args = json!({ "path": "models/ship.gltf", "force": force });
    let out = app.invoke("asset.import", args).unwrap();
    let ship = Entity::from_bits(out["asset"].as_u64().unwrap()).unwrap();
    assert_eq!(id_of(app, ship), "w84e430t70");
    assert_eq!(
        children(app, part(app, ship, "materials")),
        Vec::<String>::new()
    );
    let scene = part(app, ship, "scene");
    assert_eq!(
        children(app, scene),
        ["hull", "camera", "sun", "lamp", "torch"]
    );
    assert!(
        app.registry
            .get::<Camera>(part(app, scene, "camera"))
            .is_none()
    );

    let hull = part(app, scene, "hull");
    let body = app.registry.get::<RigidBody>(hull).expect("the added body");
    assert_eq!((body.motion_type, body.layer), (0, 0));
    let shape = part(app, hull, "hull_shape");
    assert_eq!(body.shape, Some(shape));

    let mesh = part(app, ship, "meshes/hull");
    let slots = app.registry.get::<MaterialSlots>(mesh).unwrap().materials;
    let (paint, flag) = (slots[0].unwrap(), slots[1].unwrap());
    assert_eq!(
        (id_of(app, paint), id_of(app, flag)),
        ("shjzn0f7en".into(), "e4k62kd2pa".into())
    );
    let m = app.registry.get::<Material>(paint).unwrap();
    assert_eq!((m.metallic, m.roughness), (0.1, 0.35));
    let albedo = part(app, ship, "textures/hull_albedo");
    assert_eq!(
        m.base_color_tex,
        Some(albedo),
        "the extracted file names the part"
    );
    ship
}

#[test]
fn an_entry_adds_a_body_to_a_gltf_node_after_every_import() {
    let root = project();
    let mut app = open(&root);
    let ship = check(&mut app, false);
    let hull = part(&app, ship, "scene/hull");
    assert_eq!(check(&mut app, true), ship);
    assert_eq!(
        part(&app, ship, "scene/hull"),
        hull,
        "imported into the same entities"
    );

    let mut next = open(&root);
    check(&mut next, false);
}
