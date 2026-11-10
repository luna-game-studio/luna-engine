//! Composition in scene files: `from=` instances of prefabs with overrides on their parts,
//! removals, added entities, variants and `use=`, expanded into plain rows at load and written
//! back in the compact form.

use luna_app::{App, CapError};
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

const CRATE: &str = "\
[scene id=q5p7tre7gk]
Body.mass = 20kg
Body.shape = &shape
Look.material = &wood
Transform.scale = (0.5, 0.5, 0.5)

[entity shape]
note = \"box\"

[entity wood]
Tint.rgb = (0.5, 0.3, 0.1)

[entity lid]
Look.material = &wood
Transform.translation = (0, 1.1, 0)
";

const HEAVY: &str = "\
[scene id=8fmkxebgn4 from=@prefabs/crate.luna#q5p7tre7gk]
Body.mass = 80kg

[entity root/lid]
Look.material = &iron

[entity iron]
Tint.rgb = (0.35, 0.37, 0.4)
";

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

fn load(app: &mut App, text: &str) -> Result<Entity, CapError> {
    let root = app.invoke("scene.load", json!({ "scene": text }))?;
    Ok(Entity::from_bits(root["root"].as_u64().unwrap()).unwrap())
}

fn save(app: &mut App, root: Entity) -> String {
    let saved = app
        .invoke("scene.save", json!({ "root": root.to_bits() }))
        .unwrap();
    saved.as_str().unwrap().to_string()
}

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
fn an_instance_copies_the_prefab_and_applies_its_lines() {
    let mut app = app();
    let crate_ = prefab(&mut app, CRATE, "prefabs/crate.luna");
    let text = "\
[scene]

[entity crate_1 from=@prefabs/crate.luna#q5p7tre7gk]
Transform.translation = (-2, 0.5, 0)
";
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
    let ship = "\
[scene id=w84e430t70]

[entity scene]

[entity hull parent=scene]
Look.material = &paint

[entity materials]

[entity paint parent=materials]
Tint.rgb = (0, 0, 1)
";
    let ship = prefab(&mut app, ship, "models/ship.luna");
    let text = "\
[scene]

[entity ship from=@models/ship.luna#w84e430t70:scene]
Transform.translation = (0, 0, -20)
";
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
fn a_part_override_writes_to_the_named_entity_inside_the_instance() {
    let mut app = app();
    prefab(&mut app, CRATE, "prefabs/crate.luna");
    let text = "\
[scene]

[entity paint]
Tint.rgb = (1, 0, 0)

[entity crate_2 from=@prefabs/crate.luna#q5p7tre7gk]

[entity crate_2/lid]
Look.material = &paint
";
    let root = load(&mut app, text).unwrap();
    let w = &app.registry;
    let paint = child(w, root, "paint").unwrap();
    let copy = child(w, root, "crate_2").unwrap();
    let lid = child(w, copy, "lid").unwrap();
    assert_eq!(w.get::<Look>(lid).unwrap().material, Some(paint));
    assert_eq!(
        w.get::<Transform>(lid).unwrap().translation,
        [0.0, 1.1, 0.0],
        "fields the section does not set keep the prefab's values"
    );
    assert_eq!(save(&mut app, root), text);
}

#[test]
fn a_part_path_that_matches_nothing_is_an_error() {
    let mut app = app();
    prefab(&mut app, CRATE, "prefabs/crate.luna");
    let err = error(
        &mut app,
        "[scene]\n\n[entity crate_1 from=@prefabs/crate.luna#q5p7tre7gk]\n\n[entity crate_1/knob]\nTint\n",
    );
    assert!(
        err.contains("5:1:") && err.contains("crate_1/knob"),
        "{err}"
    );
    let err = error(&mut app, "[scene]\n\n[remove nobody/lid]\n");
    assert!(err.contains("3:1:") && err.contains("nobody/lid"), "{err}");
    let err = error(
        &mut app,
        "[scene]\n\n[entity crate_1 from=@prefabs/crate.luna#zzzzzzzzzz]\n",
    );
    assert!(err.contains("3:1:") && err.contains("zzzzzzzzzz"), "{err}");
}

#[test]
fn removed_components_blobs_and_parts_are_gone_after_load() {
    let mut app = app();
    prefab(&mut app, CRATE, "prefabs/crate.luna");
    let text = "\
[scene]

[entity crate_3 from=@prefabs/crate.luna#q5p7tre7gk]
-Body
Transform.translation = (2, 0.5, 0)

[entity crate_3/shape]
-note

[remove crate_3/lid]
";
    let root = load(&mut app, text).unwrap();
    let w = &app.registry;
    let copy = child(w, root, "crate_3").unwrap();
    assert!(w.get::<Body>(copy).is_none());
    let shape = child(w, copy, "shape").unwrap();
    assert_eq!(w.blobs_of(shape).count(), 0);
    assert_eq!(child(w, copy, "lid"), None);
    assert_eq!(save(&mut app, root), text);

    let err = error(&mut app, "[scene]\n\n[entity a]\n-Body\n");
    assert!(err.contains("4:1:") && err.contains("-Body"), "{err}");
}

#[test]
fn an_entity_added_inside_an_instance_is_attached_to_the_part() {
    let mut app = app();
    prefab(&mut app, CRATE, "prefabs/crate.luna");
    let text = "\
[scene]

[entity crate_1 from=@prefabs/crate.luna#q5p7tre7gk]

[entity label parent=crate_1/lid]
Look.material = &crate_1/wood
Transform.translation = (0, 0.6, 0)
";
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
fn a_variant_loads_as_its_base_plus_its_lines() {
    let mut app = app();
    let crate_ = prefab(&mut app, CRATE, "prefabs/crate.luna");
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
    assert_eq!(save(&mut app, root), HEAVY);
}

#[test]
fn a_variant_of_a_variant_flattens() {
    let mut app = app();
    prefab(&mut app, CRATE, "prefabs/crate.luna");
    let heavy = prefab(&mut app, HEAVY, "prefabs/crate_heavy.luna");
    let text = "\
[scene id=3v4ghq1m0a from=@prefabs/crate_heavy.luna#8fmkxebgn4]
Body.mass = 200kg
";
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
    prefab(&mut app, CRATE, "prefabs/crate.luna");
    let red = prefab(&mut app, "[scene id=e4k62kd2pa]\n", "materials/red.luna");
    let text = "\
[scene]

[entity crate_1 from=@prefabs/crate.luna#q5p7tre7gk]

[entity crate_1/wood use=@materials/red.luna#e4k62kd2pa]

[entity sign]
Look.material = &crate_1/wood
";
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
    prefab(&mut app, CRATE, "prefabs/crate.luna");
    let text = "\
[scene]

[entity crate_1 from=@prefabs/crate.luna#q5p7tre7gk]
";
    let root = load(&mut app, text).unwrap();
    let copy = child(&app.registry, root, "crate_1").unwrap();
    let lid = child(&app.registry, copy, "lid").unwrap();
    app.registry.get_mut::<Transform>(lid).unwrap().translation = [0.0, 2.0, 0.0];
    assert_eq!(
        save(&mut app, root),
        format!("{text}\n[entity crate_1/lid]\nTransform.translation = (0, 2, 0)\n")
    );

    // A renamed part is one removal plus one addition.
    let knob = app.registry.intern("knob").0;
    app.registry.get_mut::<Name>(lid).unwrap().name = knob;
    assert_eq!(
        save(&mut app, root),
        format!(
            "{text}\n[entity knob parent=crate_1]\nLook.material = &crate_1/wood\n\
             Transform.translation = (0, 2, 0)\n\n[remove crate_1/lid]\n"
        )
    );
}

#[test]
fn nested_instances_are_addressed_by_longer_paths() {
    let mut app = app();
    let crate_ = prefab(&mut app, CRATE, "prefabs/crate.luna");
    let shelf = "\
[scene id=a1b2c3d4e5]

[entity box from=@prefabs/crate.luna#q5p7tre7gk]
Transform.translation = (0, 1, 0)
";
    prefab(&mut app, shelf, "prefabs/shelf.luna");
    let text = "\
[scene]

[entity shelf_1 from=@prefabs/shelf.luna#a1b2c3d4e5]

[entity shelf_1/box/lid]
Transform.translation = (0, 2, 0)
";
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
