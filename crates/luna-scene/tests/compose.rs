//! Composition in entity files: `from` instances of assets with overrides on their parts,
//! `without`, `removed`, added entities, variants and `use`, expanded into plain rows at load
//! and written back in the compact form.

use luna_app::{App, CapError};
use luna_data::toml::{self as luna_toml, Width};
use luna_ecs::{Entity, Prefab, Registry, Symbol, component};
use luna_scene::{Asset, AssetId, AssetsModule, Name, PrefabInstance, SceneModule, Transform};
use serde_json::json;

component! {
    pub struct Body {
        #[unit(kg)] pub mass: f32,
        pub shape: Option<Entity>,
    }
}

impl Default for Body {
    fn default() -> Self {
        Body {
            mass: 1.0,
            shape: None,
        }
    }
}

component! {
    #[derive(Default)]
    pub struct Look { pub material: Option<Entity> }
}

component! {
    #[derive(Default)]
    pub struct Tint { pub rgb: [f32; 3] }
}

const NOTE: &str = "game::note";

const CRATE: &str = r#"[scene]
id = "q5p7tre7gk"
Body = { mass = 20, shape = "&shape" }
Look = { material = "&wood" }
Transform = { scale = [0.5, 0.5, 0.5] }

[[entity]]
name = "shape"
note = "box"

[[entity]]
name = "wood"
Tint = { rgb = [0.5, 0.3, 0.1] }

[[entity]]
name = "lid"
Look = { material = "&wood" }
Transform = { translation = [0, 1.1, 0] }
"#;

const HEAVY: &str = r#"[scene]
id = "8fmkxebgn4"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
Body = { mass = 80 }

[[entity]]
name = "root/lid"
Look = { material = "&iron" }

[[entity]]
name = "iron"
Tint = { rgb = [0.35, 0.37, 0.4] }
"#;

/// An App over a fresh, empty project.
fn app() -> App {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("compose-{n}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.registry.register::<Body>();
    app.registry.register::<Look>();
    app.registry.register::<Tint>();
    app.registry.register::<Transform>();
    app.registry.register_blob(NOTE);
    app
}

/// Loads TOML `text` through `scene.load`, as the JSON it sends.
fn load(app: &mut App, text: &str) -> Result<Entity, CapError> {
    let scene = luna_toml::parse(text).unwrap().to_json();
    let root = app.invoke("scene.load", json!({ "scene": scene }))?;
    Ok(Entity::from_bits(root["root"].as_u64().unwrap()).unwrap())
}

/// The tree of `root` as new TOML text.
fn save(app: &mut App, root: Entity) -> String {
    let w = &app.registry;
    let model = luna_scene::write_scene(w, root, &luna_scene::codecs(w)).unwrap();
    luna_toml::write(&model, Width::F32)
}

/// The errors of loading `text`, one per line, each at its JSON Pointer.
fn error(app: &mut App, text: &str) -> String {
    let before = app.registry.entity_count();
    let err = load(app, text).unwrap_err().to_string();
    assert_eq!(app.registry.entity_count(), before, "nothing is spawned");
    err
}

/// Writes `text` as the project file `path` and loads it as the asset database does: a
/// `scene` is a prefab, its tree tagged `Prefab`.
fn prefab(app: &mut App, text: &str, path: &str) -> Entity {
    let args = json!({ "path": path, "text": text });
    app.invoke("asset.save", args).unwrap();
    let root = luna_scene::load_path(&mut app.registry, path).unwrap();
    assert!(app.registry.get::<Prefab>(root).is_some());
    assert!(app.registry.get::<Asset>(root).is_some());
    root
}

fn name(w: &Registry, e: Entity) -> &str {
    w.symbol_name(Symbol(w.get::<Name>(e).unwrap().name))
        .unwrap()
}

/// The child of `e` with name `n`.
fn child(w: &Registry, e: Entity, n: &str) -> Option<Entity> {
    w.children(e).find(|&c| name(w, c) == n)
}

#[test]
fn an_instance_copies_the_asset_and_applies_its_keys() {
    let mut app = app();
    let crate_ = prefab(&mut app, CRATE, "prefabs/crate.scene.toml");
    let text = r#"[scene]

[[entity]]
name = "crate_1"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
Transform = { translation = [-2, 0.5, 0] }
"#;
    let root = load(&mut app, text).unwrap();
    let w = &app.registry;
    let copy = child(w, root, "crate_1").unwrap();
    assert_eq!(w.get::<PrefabInstance>(copy).unwrap().prefab, Some(crate_));
    assert!(
        w.get::<AssetId>(copy).is_none(),
        "the copy is not the asset"
    );
    let t = w.get::<Transform>(copy).unwrap();
    assert_eq!((t.translation, t.scale), ([-2.0, 0.5, 0.0], [0.5; 3]));
    let shape = child(w, copy, "shape").unwrap();
    let wood = child(w, copy, "wood").unwrap();
    let lid = child(w, copy, "lid").unwrap();
    assert_ne!(Some(shape), child(w, crate_, "shape"));
    assert_eq!(
        *w.get::<Body>(copy).unwrap(),
        Body {
            mass: 20.0,
            shape: Some(shape)
        }
    );
    assert_eq!(w.get::<Look>(lid).unwrap().material, Some(wood));
    for e in [copy, shape, wood, lid] {
        assert!(w.get::<Prefab>(e).is_none(), "the copy is live");
    }
    assert_eq!(save(&mut app, root), text);
}

#[test]
fn an_instance_of_a_part_of_an_asset_copies_that_part() {
    let mut app = app();
    let ship = r#"[scene]
id = "w84e430t70"

[[entity]]
name = "scene"

[[entity]]
name = "hull"
parent = "scene"
Look = { material = "&paint" }

[[entity]]
name = "materials"

[[entity]]
name = "paint"
parent = "materials"
Tint = { rgb = [0, 0, 1] }
"#;
    let ship = prefab(&mut app, ship, "models/ship.scene.toml");
    let text = r#"[scene]

[[entity]]
name = "ship"
from = "@models/ship.scene.toml#w84e430t70:scene"
Transform = { translation = [0, 0, -20] }
"#;
    let root = load(&mut app, text).unwrap();
    let w = &app.registry;
    let copy = child(w, root, "ship").unwrap();
    let scene = child(w, ship, "scene").unwrap();
    let paint = child(w, child(w, ship, "materials").unwrap(), "paint").unwrap();
    assert_eq!(w.get::<PrefabInstance>(copy).unwrap().prefab, Some(scene));
    let hull = child(w, copy, "hull").unwrap();
    assert_eq!(
        w.get::<Look>(hull).unwrap().material,
        Some(paint),
        "references to the rest of the asset keep pointing at it"
    );
    assert_eq!(save(&mut app, root), text);
}

#[test]
fn a_part_override_by_name_path_changes_only_the_fields_it_writes() {
    let mut app = app();
    prefab(&mut app, CRATE, "prefabs/crate.scene.toml");
    let text = r#"[scene]

[[entity]]
name = "paint"
Tint = { rgb = [1, 0, 0] }

[[entity]]
name = "crate_2"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"

[[entity]]
name = "crate_2/lid"
Look = { material = "&paint" }
Transform = { scale = [2, 2, 2] }
"#;
    let root = load(&mut app, text).unwrap();
    let w = &app.registry;
    let paint = child(w, root, "paint").unwrap();
    let copy = child(w, root, "crate_2").unwrap();
    let lid = child(w, copy, "lid").unwrap();
    assert_eq!(w.get::<Look>(lid).unwrap().material, Some(paint));
    let t = w.get::<Transform>(lid).unwrap();
    assert_eq!(
        (t.translation, t.scale),
        ([0.0, 1.1, 0.0], [2.0; 3]),
        "fields the entry does not write keep the asset's values"
    );
    assert_eq!(save(&mut app, root), text);
}

#[test]
fn a_part_path_that_matches_nothing_is_an_error() {
    let mut app = app();
    prefab(&mut app, CRATE, "prefabs/crate.scene.toml");
    let instance =
        "[[entity]]\nname = \"crate_1\"\nfrom = \"@prefabs/crate.scene.toml#q5p7tre7gk\"\n";
    let err = error(
        &mut app,
        &format!("[scene]\n\n{instance}\n[[entity]]\nname = \"crate_1/knob\"\nTint = {{}}\n"),
    );
    assert!(
        err.contains("/entity/1/name:") && err.contains("crate_1/knob"),
        "{err}"
    );
    let err = error(
        &mut app,
        "[scene]\n\n[[entity]]\nname = \"nobody/lid\"\nremoved = true\n",
    );
    assert!(
        err.contains("/entity/0/name:") && err.contains("nobody/lid"),
        "{err}"
    );
    let err = error(
        &mut app,
        "[scene]\n\n[[entity]]\nname = \"crate_1\"\nfrom = \"@prefabs/crate.scene.toml#zzzzzzzzzz\"\n",
    );
    assert!(
        err.contains("/entity/0/from:") && err.contains("zzzzzzzzzz"),
        "{err}"
    );
}

#[test]
fn without_takes_components_and_blobs_off_an_instance_and_off_a_variant_root() {
    let mut app = app();
    prefab(&mut app, CRATE, "prefabs/crate.scene.toml");
    let text = r#"[scene]

[[entity]]
name = "crate_3"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
without = ["Body"]
Transform = { translation = [2, 0.5, 0] }

[[entity]]
name = "crate_3/shape"
without = ["note"]
"#;
    let root = load(&mut app, text).unwrap();
    let w = &app.registry;
    let copy = child(w, root, "crate_3").unwrap();
    assert!(w.get::<Body>(copy).is_none());
    assert!(w.get::<Look>(copy).is_some(), "the rest stays");
    let shape = child(w, copy, "shape").unwrap();
    assert_eq!(w.blobs_of(shape).count(), 0);
    assert_eq!(save(&mut app, root), text);

    let prop = r#"[scene]
id = "6mq1c2s8tp"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
without = ["Body", "Look"]
"#;
    let root = load(&mut app, prop).unwrap();
    let w = &app.registry;
    assert!(w.get::<Body>(root).is_none() && w.get::<Look>(root).is_none());
    assert!(w.get::<Transform>(root).is_some());
    assert_eq!(save(&mut app, root), prop);

    let err = error(
        &mut app,
        "[scene]\n\n[[entity]]\nname = \"a\"\nwithout = [\"Body\"]\n",
    );
    assert!(
        err.contains("/entity/0/without:")
            && err.contains("an instance, a part or a variant's root"),
        "{err}"
    );
    let err = error(
        &mut app,
        "[scene]\nfrom = \"@prefabs/crate.scene.toml#q5p7tre7gk\"\nwithout = [\"Tint\"]\n",
    );
    assert!(
        err.contains("/scene/without/0:") && err.contains("does not hold"),
        "{err}"
    );
}

#[test]
fn removed_drops_a_part_and_its_subtree() {
    let mut app = app();
    let shelf = r#"[scene]
id = "1t0p5h2e1f"

[[entity]]
name = "top"

[[entity]]
name = "knob"
parent = "top"

[[entity]]
name = "base"
"#;
    prefab(&mut app, shelf, "prefabs/shelf.scene.toml");
    let text = r#"[scene]

[[entity]]
name = "shelf_1"
from = "@prefabs/shelf.scene.toml#1t0p5h2e1f"

[[entity]]
name = "shelf_1/top"
removed = true
"#;
    let root = load(&mut app, text).unwrap();
    let w = &app.registry;
    let copy = child(w, root, "shelf_1").unwrap();
    let names: Vec<&str> = w.children(copy).map(|c| name(w, c)).collect();
    assert_eq!(names, ["base"]);
    assert_eq!(w.descendants(copy).count(), 1, "the knob went with the top");
    assert_eq!(save(&mut app, root), text);

    let err = error(
        &mut app,
        "[scene]\n\n[[entity]]\nname = \"shelf_1\"\nfrom = \"@prefabs/shelf.scene.toml#1t0p5h2e1f\"\n\n[[entity]]\nname = \"shelf_1/top\"\nremoved = true\nTint = {}\n",
    );
    assert!(
        err.contains("/entity/1/Tint:") && err.contains("holds nothing else"),
        "{err}"
    );
}

#[test]
fn an_entity_added_with_parent_inside_an_instance_is_saved_back_under_that_part() {
    let mut app = app();
    prefab(&mut app, CRATE, "prefabs/crate.scene.toml");
    let text = r#"[scene]

[[entity]]
name = "crate_1"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"

[[entity]]
name = "label"
parent = "crate_1/lid"
Look = { material = "&crate_1/wood" }
Transform = { translation = [0, 0.6, 0] }
"#;
    let root = load(&mut app, text).unwrap();
    let w = &app.registry;
    let copy = child(w, root, "crate_1").unwrap();
    let lid = child(w, copy, "lid").unwrap();
    let label = child(w, lid, "label").unwrap();
    let wood = child(w, copy, "wood").unwrap();
    assert_eq!(w.get::<Look>(label).unwrap().material, Some(wood));
    assert_eq!(save(&mut app, root), text);
}

#[test]
fn a_variant_copies_its_base_and_applies_its_keys() {
    let mut app = app();
    let crate_ = prefab(&mut app, CRATE, "prefabs/crate.scene.toml");
    let root = load(&mut app, HEAVY).unwrap();
    let w = &app.registry;
    assert_eq!(w.get::<AssetId>(root).unwrap().to_string(), "8fmkxebgn4");
    assert_eq!(name(w, root), "root");
    assert_eq!(w.get::<PrefabInstance>(root).unwrap().prefab, Some(crate_));
    let shape = child(w, root, "shape").unwrap();
    assert_eq!(
        *w.get::<Body>(root).unwrap(),
        Body {
            mass: 80.0,
            shape: Some(shape)
        }
    );
    let iron = child(w, root, "iron").unwrap();
    let lid = child(w, root, "lid").unwrap();
    assert_eq!(w.get::<Look>(lid).unwrap().material, Some(iron));
    assert_eq!(
        w.get::<Transform>(lid).unwrap().translation,
        [0.0, 1.1, 0.0],
        "the base's values where the variant writes none"
    );
    assert_eq!(save(&mut app, root), HEAVY);
}

#[test]
fn a_variant_of_a_variant_flattens() {
    let mut app = app();
    prefab(&mut app, CRATE, "prefabs/crate.scene.toml");
    let heavy = prefab(&mut app, HEAVY, "prefabs/crate_heavy.scene.toml");
    let text = r#"[scene]
id = "3v4ghq1m0a"
from = "@prefabs/crate_heavy.scene.toml#8fmkxebgn4"
Body = { mass = 200 }
"#;
    let root = load(&mut app, text).unwrap();
    let w = &app.registry;
    assert_eq!(w.get::<PrefabInstance>(root).unwrap().prefab, Some(heavy));
    assert_eq!(w.get::<Body>(root).unwrap().mass, 200.0);
    let names: Vec<&str> = w.children(root).map(|c| name(w, c)).collect();
    assert_eq!(names, ["shape", "wood", "lid", "iron"]);
    let lid = child(w, root, "lid").unwrap();
    let iron = child(w, root, "iron").unwrap();
    assert_eq!(w.get::<Look>(lid).unwrap().material, Some(iron));
    assert_eq!(save(&mut app, root), text);
}

#[test]
fn use_replaces_a_part_and_redirects_references_to_it() {
    let mut app = app();
    prefab(&mut app, CRATE, "prefabs/crate.scene.toml");
    let red = prefab(
        &mut app,
        "[scene]\nid = \"e4k62kd2pa\"\n",
        "materials/red.scene.toml",
    );
    let text = r#"[scene]

[[entity]]
name = "crate_1"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"

[[entity]]
name = "crate_1/wood"
use = "@materials/red.scene.toml#e4k62kd2pa"

[[entity]]
name = "sign"
Look = { material = "&crate_1/wood" }
"#;
    let root = load(&mut app, text).unwrap();
    let w = &app.registry;
    let copy = child(w, root, "crate_1").unwrap();
    assert_eq!(child(w, copy, "wood"), None, "the part is dropped");
    let lid = child(w, copy, "lid").unwrap();
    let sign = child(w, root, "sign").unwrap();
    for e in [copy, lid, sign] {
        assert_eq!(w.get::<Look>(e).unwrap().material, Some(red));
    }
}

#[test]
fn editing_a_part_in_the_registry_shows_up_as_one_override_when_saved() {
    let mut app = app();
    prefab(&mut app, CRATE, "prefabs/crate.scene.toml");
    let text = r#"[scene]

[[entity]]
name = "crate_1"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
"#;
    let root = load(&mut app, text).unwrap();
    let copy = child(&app.registry, root, "crate_1").unwrap();
    let lid = child(&app.registry, copy, "lid").unwrap();
    app.registry.get_mut::<Transform>(lid).unwrap().translation = [0.0, 2.0, 0.0];
    assert_eq!(
        save(&mut app, root),
        format!(
            "{text}\n[[entity]]\nname = \"crate_1/lid\"\nTransform = {{ translation = [0, 2, 0] }}\n"
        )
    );

    // A renamed part is one removal plus one addition.
    let knob = app.registry.intern("knob").0;
    app.registry.get_mut::<Name>(lid).unwrap().name = knob;
    assert_eq!(
        save(&mut app, root),
        format!(
            "{text}\n[[entity]]\nname = \"knob\"\nparent = \"crate_1\"\nLook = {{ material = \"&crate_1/wood\" }}\n\
             Transform = {{ translation = [0, 2, 0] }}\n\n[[entity]]\nname = \"crate_1/lid\"\nremoved = true\n"
        )
    );
}

#[test]
fn nested_instances_are_addressed_by_longer_paths() {
    let mut app = app();
    let crate_ = prefab(&mut app, CRATE, "prefabs/crate.scene.toml");
    let shelf = r#"[scene]
id = "a1b2c3d4e5"

[[entity]]
name = "box"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
Transform = { translation = [0, 1, 0] }
"#;
    prefab(&mut app, shelf, "prefabs/shelf.scene.toml");
    let text = r#"[scene]

[[entity]]
name = "shelf_1"
from = "@prefabs/shelf.scene.toml#a1b2c3d4e5"

[[entity]]
name = "shelf_1/box/lid"
Transform = { translation = [0, 2, 0] }
"#;
    let root = load(&mut app, text).unwrap();
    let w = &app.registry;
    let copy = child(w, root, "shelf_1").unwrap();
    let boxed = child(w, copy, "box").unwrap();
    let lid = child(w, boxed, "lid").unwrap();
    assert_eq!(
        w.get::<Transform>(lid).unwrap().translation,
        [0.0, 2.0, 0.0]
    );
    assert_eq!(w.get::<PrefabInstance>(boxed).unwrap().prefab, Some(crate_));
    assert_eq!(save(&mut app, root), text);
}
