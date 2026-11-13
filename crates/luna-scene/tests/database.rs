//! The asset database: the project's files indexed by id and path, assets loaded once by id,
//! repairs after files move, and the capabilities agents work on files with.

use std::path::{Path, PathBuf};

use luna_abi::status;
use luna_app::{App, CapError};
use luna_ecs::{Entity, Prefab, Symbol, component};
use luna_scene::{ASSETS, Asset, AssetId, AssetsModule, KindName, SceneModule, assets_api};
use serde_json::{Value, json};

component! {
    #[derive(Default)]
    pub struct Draw { pub mesh: Option<Entity>, pub parts: [Option<Entity>; 2] }
}

component! {
    #[derive(Default)]
    pub struct Paint { pub tint: [f32; 3] }
}

const RED: &str = "e4k62kd2pa";

/// A fresh project named after `test` holding `files`.
fn project(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("database-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// An App over the project at `root`, with `paint` the data kind of `Paint`.
fn app(root: &Path) -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.registry.register::<Draw>();
    app.registry.register::<Paint>();
    app.registry.register::<luna_scene::Transform>();
    let api = app.api(assets_api::NAME).unwrap();
    let kind = KindName {
        kind: app.registry.intern("paint").0,
        component: app.registry.intern("luna-scene::Paint").0,
    };
    assets_api::register_kind(&api, &mut app.registry, &kind).unwrap();
    app
}

fn bits(id: &str) -> u64 {
    luna_format::AssetId::parse(id).unwrap().bits()
}

fn entity(v: &Value) -> Entity {
    Entity::from_bits(v.as_u64().unwrap()).unwrap()
}

fn load(app: &mut App, text: &str) -> Result<Entity, CapError> {
    let out = app.invoke("scene.load", json!({ "scene": text }))?;
    Ok(entity(&out["root"]))
}

fn save(app: &mut App, root: Entity) -> String {
    let out = app.invoke("scene.save", json!({ "root": root.to_bits() }));
    out.unwrap().as_str().unwrap().to_string()
}

fn read(root: &Path, path: &str) -> String {
    std::fs::read_to_string(root.join(path)).unwrap()
}

fn list(app: &mut App) -> Vec<(String, String, String)> {
    let out = app.invoke("asset.list", json!({})).unwrap();
    let row = |a: &Value| {
        let s = |k: &str| a[k].as_str().unwrap().to_string();
        (s("path"), s("kind"), s("id"))
    };
    out.as_array().unwrap().iter().map(row).collect()
}

fn kind(app: &App, e: Entity) -> &str {
    let a = app.registry.get::<Asset>(e).unwrap();
    app.registry.symbol_name(Symbol(a.kind)).unwrap()
}

const RED_FILE: &str = "[paint id=e4k62kd2pa]\nPaint.tint = (1, 0, 0)\n";

#[test]
fn a_scan_indexes_every_luna_file_by_id_and_path() {
    let root = project(
        "scan",
        &[
            ("level.luna", "// The level.\n[scene id=q5p7tre7gk]\n"),
            ("paint/red.luna", RED_FILE),
            ("notes.txt", "hello"),
            (
                "notes.txt.luna",
                "[import id=w84e430t70 importer=game.text]\n",
            ),
            ("project.luna", "[project]\n"),
            ("target/skipped.luna", "[scene id=6x7v05xdyj]\n"),
            (".hidden/skipped.luna", "[scene id=34ymbsdj8c]\n"),
        ],
    );
    let mut app = app(&root);
    assert_eq!(
        list(&mut app),
        [
            ("level.luna".into(), "scene".into(), "q5p7tre7gk".into()),
            ("notes.txt".into(), "import".into(), "w84e430t70".into()),
            ("paint/red.luna".into(), "paint".into(), RED.into()),
        ]
    );
    let index = read(&root, ".luna-cache/index.luna");
    let doc = luna_format::parse(&index).unwrap();
    assert_eq!(doc.sections[0].kind, "index");
    let paths: Vec<String> = doc.sections[1..]
        .iter()
        .map(|s| s.attrs[0].1.to_text())
        .collect();
    assert_eq!(
        paths,
        [
            r#""level.luna""#,
            r#""notes.txt""#,
            r#""notes.txt.luna""#,
            r#""paint/red.luna""#,
            r#""project.luna""#,
        ]
    );
    let got = app.invoke("asset.get", json!({ "id": RED })).unwrap();
    assert_eq!(got["path"], "paint/red.luna");
    assert_eq!(got["text"], RED_FILE);
}

#[test]
fn a_warm_scan_rehashes_only_changed_files() {
    let root = project(
        "warm",
        &[("a.luna", "[scene id=q5p7tre7gk]\n"), ("b.txt", "one")],
    );
    let mut app = app(&root);
    let check = |app: &mut App| app.invoke("asset.check", json!({})).unwrap()["hashed"].clone();
    assert_eq!(check(&mut app), 0, "the load's scan read everything");

    std::fs::write(root.join("b.txt"), "three").unwrap();
    assert_eq!(check(&mut app), 1);

    // Same size and time: the scan trusts the index and reads nothing.
    let file = root.join("a.luna");
    let time = std::fs::metadata(&file).unwrap().modified().unwrap();
    std::fs::write(&file, "[scene id=6x7v05xdyj]\n").unwrap();
    let f = std::fs::File::options().write(true).open(&file).unwrap();
    f.set_modified(time).unwrap();
    assert_eq!(check(&mut app), 0);
    assert_eq!(list(&mut app)[0].2, "q5p7tre7gk");

    // A new App reads the index the last one wrote.
    let mut again = self::app(&root);
    assert_eq!(list(&mut again)[0].2, "q5p7tre7gk");
}

#[test]
fn a_referenced_data_asset_loads_once_and_is_shared() {
    let root = project("shared", &[("paint/red.luna", RED_FILE)]);
    let mut app = app(&root);
    let text = format!("[scene]\nDraw.mesh = @paint/red.luna#{RED}\n");
    let a = load(&mut app, &text).unwrap();
    let b = load(&mut app, &text).unwrap();
    let red = app.registry.get::<Draw>(a).unwrap().mesh.unwrap();
    assert_eq!(app.registry.get::<Draw>(b).unwrap().mesh, Some(red));
    assert_eq!(
        app.registry.get::<Paint>(red).unwrap().tint,
        [1.0, 0.0, 0.0]
    );
    assert!(
        app.registry.get::<Prefab>(red).is_none(),
        "a data asset is live"
    );
    assert_eq!(kind(&app, red), "paint");
    assert_eq!(luna_scene::find(&app.registry, bits(RED)), Some(red));
    assert_eq!(
        luna_scene::find_path(&app.registry, "./paint/red.luna"),
        Some(red)
    );
    assert_eq!(save(&mut app, a), text);
}

#[test]
fn an_asset_entity_that_was_despawned_is_no_longer_found_by_its_id() {
    let root = project("despawned", &[("paint/red.luna", RED_FILE)]);
    let mut app = app(&root);
    let text = format!("[scene]\nDraw.mesh = @paint/red.luna#{RED}\n");
    let a = load(&mut app, &text).expect("the scene loads");
    let red = app.registry.get::<Draw>(a).unwrap().mesh.unwrap();
    assert_eq!(luna_scene::find(&app.registry, bits(RED)), Some(red));

    // The database keeps what it loaded by id; an entity that is gone must not be handed back.
    app.registry.despawn(red);
    assert_eq!(luna_scene::find(&app.registry, bits(RED)), None);
    assert_eq!(luna_scene::find_path(&app.registry, "paint/red.luna"), None);
}

#[test]
fn a_referenced_scene_loads_as_a_prefab() {
    let crate_file = "[scene id=q5p7tre7gk]\n\n[entity lid]\nDraw\n";
    let root = project("prefab", &[("prefabs/crate.luna", crate_file)]);
    let mut app = app(&root);
    let text = "[scene]\nDraw.parts = [@prefabs/crate.luna#q5p7tre7gk, @prefabs/crate.luna#q5p7tre7gk:lid]\n";
    let level = load(&mut app, text).unwrap();
    let [crate_, lid] = app
        .registry
        .get::<Draw>(level)
        .unwrap()
        .parts
        .map(Option::unwrap);
    assert_eq!(app.registry.children(crate_).collect::<Vec<_>>(), [lid]);
    assert!(app.registry.get::<Prefab>(crate_).is_some());
    assert!(app.registry.get::<Prefab>(lid).is_some());
    assert_eq!(kind(&app, crate_), "scene");
    let api = app.api(assets_api::NAME).unwrap();
    let key = luna_scene::AssetKey {
        id: bits("q5p7tre7gk"),
        path: u32::MAX,
    };
    let found = assets_api::find(&api, &app.registry, &key).unwrap();
    assert_eq!(found.asset, Some(crate_));
}

#[test]
fn loading_a_broken_file_fails_and_loading_a_missing_one_is_not_found() {
    let root = project("status", &[("paint/broken.luna", "[scene\nnot a file")]);
    let mut app = app(&root);
    let api = app.api(assets_api::NAME).unwrap();
    let mut load = |path: &str| {
        let path = luna_scene::AssetPath {
            path: app.registry.intern(path).0,
        };
        assets_api::load_path(&api, &mut app.registry, &path).map(|found| found.asset)
    };
    // A file the project holds that cannot be read is a failure, with or without an id in it
    // and however the path is spelled.
    assert_eq!(load("paint/broken.luna"), Err(status::FAILED));
    assert_eq!(load("./paint/broken.luna"), Err(status::FAILED));
    assert_eq!(load("paint/missing.luna"), Err(status::NOT_FOUND));
}

#[test]
fn references_survive_moving_and_renaming_the_target_file() {
    let level = format!("[scene id=q5p7tre7gk]\nDraw.mesh = @paint/red.luna#{RED}\n");
    let root = project(
        "moved",
        &[("paint/red.luna", RED_FILE), ("level.luna", &level)],
    );
    std::fs::create_dir_all(root.join("colors")).unwrap();
    std::fs::rename(
        root.join("paint/red.luna"),
        root.join("colors/crimson.luna"),
    )
    .unwrap();

    let mut app = app(&root);
    let out = app
        .invoke("scene.load", json!({ "path": "level.luna" }))
        .unwrap();
    let level = entity(&out["root"]);
    let red = app.registry.get::<Draw>(level).unwrap().mesh.unwrap();
    assert_eq!(
        app.registry.get::<Paint>(red).unwrap().tint,
        [1.0, 0.0, 0.0]
    );
    assert!(
        save(&mut app, level).contains(&format!("@colors/crimson.luna#{RED}")),
        "the writer writes where the asset is now"
    );
}

#[test]
fn a_stale_path_hint_is_rewritten_by_check_with_fix() {
    let level =
        format!("// The level.\n[scene id=q5p7tre7gk]\nDraw.mesh = @paint/red.luna#{RED} // red\n");
    let root = project(
        "stale",
        &[("paint/red.luna", RED_FILE), ("level.luna", &level)],
    );
    std::fs::rename(root.join("paint/red.luna"), root.join("crimson.luna")).unwrap();
    let mut app = app(&root);

    let out = app
        .invoke("asset.check", json!({ "path": "level.luna" }))
        .unwrap();
    let errors = out["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{out}");
    assert_eq!(
        (errors[0]["line"].as_u64(), errors[0]["col"].as_u64()),
        (Some(3), Some(1))
    );
    assert!(
        errors[0]["message"]
            .as_str()
            .unwrap()
            .contains("crimson.luna"),
        "{out}"
    );

    let out = app.invoke("asset.check", json!({ "fix": true })).unwrap();
    assert_eq!(out["fixed"], json!(["level.luna"]));
    assert_eq!(
        read(&root, "level.luna"),
        format!("// The level.\n[scene id=q5p7tre7gk]\nDraw.mesh = @crimson.luna#{RED} // red\n")
    );
    let out = app.invoke("asset.check", json!({})).unwrap();
    assert_eq!(out["errors"], json!([]));
}

#[test]
fn an_unknown_id_falls_back_to_the_path_hint() {
    let root = project("hint", &[("paint/red.luna", RED_FILE)]);
    let mut app = app(&root);
    let level = load(
        &mut app,
        "[scene]\nDraw.mesh = @paint/red.luna#zzzzzzzzzz\n",
    )
    .unwrap();
    let red = app.registry.get::<Draw>(level).unwrap().mesh.unwrap();
    assert_eq!(app.registry.get::<AssetId>(red).unwrap().to_string(), RED);
    assert_eq!(
        save(&mut app, level),
        format!("[scene]\nDraw.mesh = @paint/red.luna#{RED}\n")
    );

    let err = load(
        &mut app,
        "[scene]\nDraw.mesh = @paint/blue.luna#zzzzzzzzzz\n",
    )
    .unwrap_err();
    assert!(err.to_string().contains("zzzzzzzzzz"), "{err}");
}

#[test]
fn a_source_that_lost_its_description_gets_it_back_by_content_hash() {
    let root = project(
        "orphan",
        &[
            ("notes.txt", "hello"),
            (
                "notes.txt.luna",
                "[import id=w84e430t70 importer=game.text]\n",
            ),
            ("other.txt", "other"),
        ],
    );
    drop(app(&root));
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::rename(root.join("notes.txt"), root.join("docs/readme.txt")).unwrap();

    let mut app = app(&root);
    assert!(!root.join("notes.txt.luna").exists());
    assert_eq!(
        read(&root, "docs/readme.txt.luna"),
        "[import id=w84e430t70 importer=game.text]\n"
    );
    assert_eq!(
        list(&mut app),
        [(
            "docs/readme.txt".into(),
            "import".into(),
            "w84e430t70".into()
        )]
    );
}

#[test]
fn duplicate_ids_keep_the_first_path_and_rewrite_references_to_the_other() {
    let user = format!("[scene id=q5p7tre7gk]\nDraw.parts = [@a.luna#{RED}, @b.luna#{RED}]\n");
    let root = project(
        "duplicate",
        &[
            ("a.luna", RED_FILE),
            ("b.luna", RED_FILE),
            ("user.luna", &user),
        ],
    );
    let mut app = app(&root);
    let ids: Vec<(String, String)> = list(&mut app).into_iter().map(|a| (a.0, a.2)).collect();
    assert_eq!(ids[0], ("a.luna".into(), RED.into()));
    let new = &ids[1].1;
    assert_eq!(ids[1].0, "b.luna");
    assert_ne!(new, RED);
    assert_eq!(
        read(&root, "b.luna"),
        format!("[paint id={new}]\nPaint.tint = (1, 0, 0)\n")
    );
    assert_eq!(
        read(&root, "user.luna"),
        format!("[scene id=q5p7tre7gk]\nDraw.parts = [@a.luna#{RED}, @b.luna#{new}]\n")
    );
}

#[test]
fn reference_cycles_between_files_load() {
    let root = project(
        "cycle",
        &[
            (
                "a.luna",
                "[paint id=e4k62kd2pa]\nDraw.mesh = @b.luna#34ymbsdj8c\nPaint\n",
            ),
            (
                "b.luna",
                "[paint id=34ymbsdj8c]\nDraw.mesh = @a.luna#e4k62kd2pa\nPaint\n",
            ),
        ],
    );
    let mut app = app(&root);
    let a = luna_scene::load_asset(&mut app.registry, bits(RED), "").unwrap();
    let b = app.registry.get::<Draw>(a).unwrap().mesh.unwrap();
    assert_eq!(app.registry.get::<Draw>(b).unwrap().mesh, Some(a));
}

#[test]
fn asset_save_writes_canonical_text_and_gives_a_new_file_an_id() {
    let root = project("save", &[]);
    let mut app = app(&root);
    let text = "// Up.\n[scene]\nTransform.translation=(0,1,0) // one metre\n";
    let out = app
        .invoke(
            "asset.save",
            json!({ "path": "scenes/up.luna", "text": text }),
        )
        .unwrap();
    let id = out["id"].as_str().unwrap().to_string();
    assert_eq!(out["path"], "scenes/up.luna");
    assert_eq!(
        read(&root, "scenes/up.luna"),
        format!("// Up.\n[scene id={id}]\nTransform.translation = (0, 1, 0) // one metre\n")
    );
    let again = app
        .invoke(
            "asset.save",
            json!({ "path": "scenes/up.luna", "text": "[scene]\n" }),
        )
        .unwrap();
    assert_eq!(again["id"], id.as_str(), "a file keeps its id");
    assert!(list(&mut app).contains(&("scenes/up.luna".into(), "scene".into(), id)));
}

#[test]
fn asset_save_refuses_text_with_errors_and_lists_them() {
    let root = project("refused", &[]);
    let mut app = app(&root);
    let text = "[scene]\nDraw.mesj = none\n\n[entity a]\nPant.tint = (1, 0, 0)\n";
    let err = app
        .invoke("asset.save", json!({ "path": "bad.luna", "text": text }))
        .unwrap_err();
    assert_eq!(err.status(), status::INVALID);
    let lines: Vec<String> = err.to_string().lines().map(str::to_string).collect();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("bad.luna:2:6:") && l.contains("mesh")),
        "{err}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("bad.luna:5:1:") && l.contains("Paint")),
        "{err}"
    );
    assert!(!root.join("bad.luna").exists());
}

#[test]
fn asset_create_extracts_an_entity_and_rewrites_references_to_it() {
    let root = project("create", &[]);
    let mut app = app(&root);
    let text = "\
[scene]
Draw.mesh = &red

[entity red]
Paint.tint = (1, 0, 0)

[entity user]
Draw.parts = [&red, none]
";
    let level = load(&mut app, text).unwrap();
    let red = app.registry.children(level).next().unwrap();
    let out = app
        .invoke(
            "asset.create",
            json!({ "entity": red.to_bits(), "path": "paint/red.luna" }),
        )
        .unwrap();
    let id = out["id"].as_str().unwrap();
    let asset = entity(&out["asset"]);
    assert!(!app.registry.contains(red));
    assert_eq!(app.registry.get::<Draw>(level).unwrap().mesh, Some(asset));
    assert_eq!(
        read(&root, "paint/red.luna"),
        format!("[paint id={id}]\nPaint.tint = (1, 0, 0)\n")
    );
    assert_eq!(
        save(&mut app, level),
        format!(
            "[scene]\nDraw.mesh = @paint/red.luna#{id}\n\n[entity user]\nDraw.parts = [@paint/red.luna#{id}, none]\n"
        )
    );
}

#[test]
fn asset_move_moves_a_source_with_its_description() {
    let user = "[scene id=q5p7tre7gk]\nDraw.mesh = @notes.txt#w84e430t70\n";
    let root = project(
        "move",
        &[
            ("notes.txt", "hello"),
            (
                "notes.txt.luna",
                "[import id=w84e430t70 importer=game.text]\n",
            ),
            ("user.luna", user),
        ],
    );
    let mut app = app(&root);
    let out = app
        .invoke(
            "asset.move",
            json!({ "from": "notes.txt", "to": "text/notes.txt" }),
        )
        .unwrap();
    assert_eq!(
        out["moved"],
        json!([
            ["notes.txt", "text/notes.txt"],
            ["notes.txt.luna", "text/notes.txt.luna"]
        ])
    );
    assert_eq!(out["rewritten"], json!(["user.luna"]));
    assert_eq!(read(&root, "text/notes.txt"), "hello");
    assert!(root.join("text/notes.txt.luna").exists() && !root.join("notes.txt").exists());
    assert_eq!(
        read(&root, "user.luna"),
        "[scene id=q5p7tre7gk]\nDraw.mesh = @text/notes.txt#w84e430t70\n"
    );
    let err = app
        .invoke(
            "asset.move",
            json!({ "from": "user.luna", "to": "text/notes.txt" }),
        )
        .unwrap_err();
    assert_eq!(err.status(), status::CONFLICT);

    let out = app
        .invoke("asset.remove", json!({ "path": "text/notes.txt" }))
        .unwrap();
    assert_eq!(out["dangling"], json!(["user.luna"]));
    assert!(!root.join("text/notes.txt.luna").exists());
}

#[test]
fn scene_save_to_a_path_keeps_the_file_id_and_its_comments() {
    let file = "// A crate.\n[scene id=q5p7tre7gk]\nTransform.translation = (1, 0, 0) // here\n\n// Its lid.\n[entity lid]\nDraw\n// The end.\n";
    let root = project("scene-path", &[("crate.luna", file)]);
    let mut app = app(&root);
    let out = app
        .invoke("scene.load", json!({ "path": "crate.luna" }))
        .unwrap();
    let crate_ = entity(&out["root"]);
    app.registry
        .get_mut::<luna_scene::Transform>(crate_)
        .unwrap()
        .translation = [0.0, 0.0, 1.0];
    let out = app
        .invoke(
            "scene.save",
            json!({ "root": crate_.to_bits(), "path": "crate.luna" }),
        )
        .unwrap();
    assert_eq!(out, json!({ "path": "crate.luna", "id": "q5p7tre7gk" }));
    assert_eq!(
        read(&root, "crate.luna"),
        "// A crate.\n[scene id=q5p7tre7gk]\nTransform.translation = (0, 0, 1) // here\n\n// Its lid.\n[entity lid]\nDraw\n// The end.\n"
    );
}

/// Imports `.txt` files as nothing, for the `asset.import` example.
struct Texts;

impl luna_app::Module for Texts {
    fn manifest(&self) -> luna_app::ModuleManifest {
        luna_app::ModuleManifest::new("game.texts", "0.1.0")
            .provides_api("game.texts.v1", 0)
            .uses_api(luna_scene::importer_api::NAME, 0)
    }

    fn load(&mut self, ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
        let desc = r#"{ "api": { "name": "game.texts.v1", "minor": 0 }, "functions": [
            { "name": "import", "since": 0, "thread": "exclusive",
              "input": { "name": "luna-scene::Import", "size": 24, "align": 8, "fields": [
                { "name": "asset", "offset": 0, "kind": "entity" },
                { "name": "source", "offset": 8, "kind": "entity" },
                { "name": "settings", "offset": 16, "kind": "entity" } ] },
              "output": { "name": "luna-scene::Empty", "size": 0, "align": 1, "fields": [] } } ] }"#;
        ctx.provide_api(desc, |_| status::OK)?;
        let importers = ctx.api(luna_scene::importer_api::NAME)?;
        let w = ctx.registry();
        let name = luna_scene::ImporterName {
            extension: w.intern("txt").0,
            importer: w.intern("game.texts.v1").0,
            settings: u32::MAX,
            version: 1,
        };
        luna_scene::importer_api::register(&importers, w, &name).unwrap();
        Ok(())
    }
}

/// An App over a fresh copy of the examples' project, with a small scene loaded (the
/// `asset.create` example extracts its `lid`).
fn examples() -> App {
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
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = project(&format!("examples-{n}"), &[]);
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/design/assets-examples");
    copy(&examples, &root);
    let mut app = app(&root);
    app.add_module(Texts).unwrap();
    let scene = load(&mut app, "[scene]\n\n[entity lid]\nTransform\n").unwrap();
    let lid = app.registry.children(scene).next().unwrap();
    assert_eq!(
        lid.to_bits(),
        4294967299,
        "the `asset.create` example's entity"
    );
    app
}

#[test]
fn asset_capabilities_pass_check_capabilities_and_check_docs() {
    luna_app::testing::check_module(examples, ASSETS).unwrap();
    luna_app::testing::check_capabilities(examples, ASSETS).unwrap();
    luna_app::testing::check_docs(examples, ASSETS).unwrap();
}

#[test]
fn agents_list_read_and_write_the_examples_project() {
    let mut app = examples();
    let assets = list(&mut app);
    assert!(assets.contains(&("materials/red.luna".into(), "material".into(), RED.into())));
    assert!(assets.contains(&("checker.png".into(), "import".into(), "7n6g68cgg2".into())));
    let got = app.invoke("asset.get", json!({ "id": RED })).unwrap();
    let users = json!([
        "materials/red_glossy.luna",
        "models/ship.gltf.luna",
        "scenes/warehouse.luna"
    ]);
    assert_eq!(got["referenced_by"], users);
    let out = app
        .invoke(
            "asset.move",
            json!({ "from": "materials/red.luna", "to": "paint/red.luna" }),
        )
        .unwrap();
    assert_eq!(out["rewritten"], users);
    let warehouse = app
        .invoke("asset.get", json!({ "path": "scenes/warehouse.luna" }))
        .unwrap();
    let text = warehouse["text"].as_str().unwrap();
    assert!(text.contains("@paint/red.luna#e4k62kd2pa"), "{text}");
}
