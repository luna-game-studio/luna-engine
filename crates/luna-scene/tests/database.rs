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

component! {
    #[derive(Default)]
    pub struct Material {
        pub base_color: [f32; 4],
        pub metallic: f32,
        pub roughness: f32,
        pub base_color_tex: Option<Entity>,
        pub normal_tex: Option<Entity>,
    }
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
    luna_data::AssetId::parse(id).unwrap().bits()
}

fn entity(v: &Value) -> Entity {
    Entity::from_bits(v.as_u64().unwrap()).unwrap()
}

/// Loads TOML `text` through `scene.load`, as the JSON it sends.
fn load(app: &mut App, text: &str) -> Result<Entity, CapError> {
    let scene = luna_data::toml::parse(text).unwrap().to_json();
    let out = app.invoke("scene.load", json!({ "scene": scene }))?;
    Ok(entity(&out["root"]))
}

/// The tree of `root` as new TOML text.
fn save(app: &mut App, root: Entity) -> String {
    let w = &app.registry;
    let model = luna_scene::write_scene(w, root, &luna_scene::codecs(w)).unwrap();
    luna_data::toml::write(&model, luna_data::toml::Width::F32)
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

/// The description of `notes.txt`.
const NOTES: &str = "[import]\nid = \"w84e430t70\"\nimporter = \"game.text\"\n";

const RED_FILE: &str = "[paint]\nid = \"e4k62kd2pa\"\nPaint = { tint = [1, 0, 0] }\n";

#[test]
fn the_scan_skips_node_modules_and_build() {
    let root = project(
        "scan-skips",
        &[
            ("luna.project", "[project]\n"),
            ("modules/shop/shop.js", "export function load() {}\n"),
            ("node_modules/typescript/lib/x.d.ts", "export {};\n"),
            ("modules/shop/node_modules/a.js", "export {};\n"),
            ("build/web/skipped.scene", "[scene]\nid = \"6x7v05xdyj\"\n"),
        ],
    );
    let mut app = app(&root);
    assert!(list(&mut app).is_empty());
    let index: Value = serde_json::from_str(&read(&root, ".luna-cache/index.json")).unwrap();
    let paths: Vec<&String> = index["files"].as_object().unwrap().keys().collect();
    assert_eq!(paths, ["luna.project", "modules/shop/shop.js"]);
}

#[test]
fn the_scan_skips_only_the_build_of_the_project_and_of_a_module() {
    let root = project(
        "scan-build",
        &[
            ("luna.project", "[project]\n"),
            (
                "modules/shop/luna.module",
                "[module]\nname = \"game.shop\"\nversion = \"0.1.0\"\nscript = \"shop.js\"\n",
            ),
            ("modules/shop/build/out.js", "export {};\n"),
            (
                "assets/ui/build/kept.scene",
                "[scene]\nid = \"34ymbsdj8c\"\n",
            ),
        ],
    );
    let mut app = app(&root);
    assert_eq!(list(&mut app).len(), 1);
    let index: Value = serde_json::from_str(&read(&root, ".luna-cache/index.json")).unwrap();
    let paths: Vec<&String> = index["files"].as_object().unwrap().keys().collect();
    assert_eq!(
        paths,
        [
            "assets/ui/build/kept.scene",
            "luna.project",
            "modules/shop/luna.module",
        ]
    );
}

#[test]
fn the_scan_distinguishes_type_extensions_from_sources_and_toml_files() {
    let root = project(
        "scan",
        &[
            (
                "level.scene",
                "# The level.\n[scene]\nid = \"q5p7tre7gk\"\n",
            ),
            ("paint/red.paint", RED_FILE),
            (
                "paint/red.paint.import",
                "[import]\nid = \"34ymbsdj8c\"\nimporter = \"game.text\"\n",
            ),
            ("notes.txt", "[txt]\nid = \"6x7v05xdyj\"\n"),
            ("notes.txt.import", NOTES),
            ("luna.project", "[project]\n"),
            ("old.scene.toml", "[scene]\nid = \"34ymbsdj8c\"\n"),
            ("Cargo.toml", "[package]\nname = \"game\"\n"),
            ("tools/rustfmt.toml", "edition = \"2024\"\n"),
            ("target/skipped.scene", "[scene]\nid = \"6x7v05xdyj\"\n"),
            (".hidden/skipped.scene", "[scene]\nid = \"34ymbsdj8c\"\n"),
        ],
    );
    let mut app = app(&root);
    assert_eq!(
        list(&mut app),
        [
            ("level.scene".into(), "scene".into(), "q5p7tre7gk".into()),
            ("notes.txt".into(), "import".into(), "w84e430t70".into()),
            ("paint/red.paint".into(), "paint".into(), RED.into()),
        ]
    );
    let index: Value = serde_json::from_str(&read(&root, ".luna-cache/index.json")).unwrap();
    let paths: Vec<&String> = index["files"].as_object().unwrap().keys().collect();
    assert_eq!(
        paths,
        [
            "level.scene",
            "luna.project",
            "notes.txt",
            "notes.txt.import",
            "paint/red.paint",
            "paint/red.paint.import",
        ],
        "plain .toml files stay outside the project index"
    );
    let err = app
        .invoke("asset.import", json!({ "path": "Cargo.toml" }))
        .unwrap_err();
    assert_ne!(err.status(), status::OK);
    let err = app
        .invoke("asset.import", json!({ "path": "paint/red.paint" }))
        .unwrap_err();
    assert_eq!(err.status(), status::INVALID);

    app.invoke("asset.remove", json!({ "path": "paint/red.paint" }))
        .unwrap();
    assert!(root.join("paint/red.paint.import").is_file());
    assert!(luna_scene::named_asset(&app.registry, "@paint/red.paint").is_err());
    std::fs::remove_file(root.join("notes.txt")).unwrap();
    app.invoke("asset.check", json!({})).unwrap();
    assert!(luna_scene::asset_path(&app.registry, bits("34ymbsdj8c")).is_none());
    let orphan = luna_scene::named_asset(&app.registry, "@notes.txt").unwrap();
    assert_eq!(
        (orphan.kind.as_str(), orphan.id),
        ("import", bits("w84e430t70"))
    );
}

#[test]
fn string_and_translation_tables_in_a_project_are_listed_and_are_not_assets() {
    let tables = ["strings/zh-CN.strings", "modules/combat/docs/zh-CN.docs"];
    // Broken TOML: a scan that opened them would report it.
    let root = project(
        "tables",
        &[
            ("level.scene", "[scene]\nid = \"q5p7tre7gk\"\n"),
            (tables[0], "[menu.start\ntext = \"开始\"\n"),
            (tables[1], "[op.combat.damage_zone]\nsummary = \n"),
        ],
    );
    let mut app = app(&root);
    assert_eq!(
        list(&mut app),
        [("level.scene".into(), "scene".into(), "q5p7tre7gk".into())]
    );
    let index: Value = serde_json::from_str(&read(&root, ".luna-cache/index.json")).unwrap();
    for table in tables {
        let e = &index["files"][table];
        assert!(e["hash"].is_string(), "{table} is listed: {index}");
        assert!(e.get("kind").is_none() && e.get("id").is_none(), "{e}");
    }
    let out = app.invoke("asset.check", json!({})).unwrap();
    assert_eq!(out["errors"], json!([]));
}

thread_local! {
    static LOGGED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Collects the warnings and errors logged on the test's thread.
struct ThreadLog;

impl log::Log for ThreadLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            LOGGED.with(|l| l.borrow_mut().push(record.args().to_string()));
        }
    }
    fn flush(&self) {}
}

/// What this thread logged since the last call, once logging is collected.
fn logged() -> Vec<String> {
    static LOGGER: ThreadLog = ThreadLog;
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(log::LevelFilter::Warn));
    LOGGED.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

#[test]
fn a_luna_file_in_a_project_is_not_an_asset_and_the_scan_says_so_once() {
    let root = project(
        "retired",
        &[
            ("level.scene", "[scene]\nid = \"q5p7tre7gk\"\n"),
            ("scenes/old.luna", "[scene id=6x7v05xdyj]\nTransform\n"),
            ("old/project.luna", "[project main=@scenes/old.luna]\n"),
        ],
    );
    logged();
    let mut app = app(&root);
    let said = logged();
    let about = |file: &str| said.iter().filter(|m| m.contains(file)).collect::<Vec<_>>();
    let old = about("scenes/old.luna");
    assert_eq!(old.len(), 1, "{said:?}");
    assert!(old[0].contains("`scenes/old.scene`"), "{said:?}");
    let project = about("old/project.luna");
    assert_eq!(project.len(), 1, "{said:?}");
    assert!(project[0].contains("`old/luna.project`"), "{said:?}");

    assert_eq!(
        list(&mut app),
        [("level.scene".into(), "scene".into(), "q5p7tre7gk".into())]
    );
    let err = app.invoke("asset.get", json!({ "id": "6x7v05xdyj" }));
    assert_eq!(err.unwrap_err().status(), status::NOT_FOUND);
    let out = app.invoke("asset.check", json!({})).unwrap();
    assert_eq!(out["errors"], json!([]));
    drop(app);
    let _again = self::app(&root);
    let again = logged();
    assert!(
        again
            .iter()
            .all(|m| !m.contains("old.luna") && !m.contains("project.luna")),
        "said again: {again:?}"
    );
}

#[test]
fn asset_check_given_a_table_s_path_reports_no_error() {
    let table = "modules/combat/docs/zh-CN.docs";
    let broken = "[op.combat.damage_zone]\nsummary = \n";
    let root = project("table-check", &[(table, broken)]);
    let mut app = app(&root);
    for args in [
        json!({ "path": table }),
        json!({ "path": table, "text": broken }),
        json!({ "path": "strings/zh-CN.strings", "text": "[menu]\ntext = 1\n" }),
    ] {
        let out = app.invoke("asset.check", args.clone()).unwrap();
        assert_eq!(out["errors"], json!([]), "{args}");
    }
}

#[test]
fn a_kind_table_that_disagrees_with_the_file_name_is_an_error_at_its_first_line() {
    let root = project(
        "kind",
        &[
            (
                "paint/red.paint",
                "\n# Red.\n[scene]\nid = \"e4k62kd2pa\"\n",
            ),
            (
                "level.scene",
                "[scene]\nid = \"q5p7tre7gk\"\nDraw = { mesh = \"@paint/red.paint#e4k62kd2pa\" }\n",
            ),
        ],
    );
    let mut app = app(&root);
    let out = app
        .invoke("asset.check", json!({ "path": "paint/red.paint" }))
        .unwrap();
    assert_eq!(
        out["errors"],
        json!([{ "path": "paint/red.paint", "line": 1, "col": 1,
                 "message": "a paint file starts with [paint]; this one has [scene]" }])
    );
    let err = app
        .invoke("scene.load", json!({ "path": "level.scene" }))
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("paint/red.paint:1:1: a paint file starts with [paint]"),
        "{err}"
    );
}

#[test]
fn the_index_is_json_and_a_rescan_hashes_only_changed_files() {
    let root = project(
        "warm",
        &[
            ("a.scene", "[scene]\nid = \"q5p7tre7gk\"\n"),
            ("b.txt", "one"),
        ],
    );
    let mut app = app(&root);
    let index: Value = serde_json::from_str(&read(&root, ".luna-cache/index.json")).unwrap();
    let a = &index["files"]["a.scene"];
    assert_eq!(
        (&a["id"], &a["kind"]),
        (&json!("q5p7tre7gk"), &json!("scene"))
    );
    assert_eq!(a["hash"].as_str().unwrap().len(), 32);
    assert!(a["size"].is_u64() && a["mtime"].is_u64());
    let check = |app: &mut App| app.invoke("asset.check", json!({})).unwrap()["hashed"].clone();
    assert_eq!(check(&mut app), 0, "the load's scan read everything");

    std::fs::write(root.join("b.txt"), "three").unwrap();
    assert_eq!(check(&mut app), 1);

    // Same size and time: the scan trusts the index and reads nothing.
    let file = root.join("a.scene");
    let time = std::fs::metadata(&file).unwrap().modified().unwrap();
    std::fs::write(&file, "[scene]\nid = \"6x7v05xdyj\"\n").unwrap();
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
    let root = project("shared", &[("paint/red.paint", RED_FILE)]);
    let mut app = app(&root);
    let text = format!("[scene]\nDraw = {{ mesh = \"@paint/red.paint#{RED}\" }}\n");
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
        luna_scene::find_path(&app.registry, "./paint/red.paint"),
        Some(red)
    );
    assert_eq!(save(&mut app, a), text);
}

#[test]
fn an_asset_entity_that_was_despawned_is_no_longer_found_by_its_id() {
    let root = project("despawned", &[("paint/red.paint", RED_FILE)]);
    let mut app = app(&root);
    let text = format!("[scene]\nDraw = {{ mesh = \"@paint/red.paint#{RED}\" }}\n");
    let a = load(&mut app, &text).expect("the scene loads");
    let red = app.registry.get::<Draw>(a).unwrap().mesh.unwrap();
    assert_eq!(luna_scene::find(&app.registry, bits(RED)), Some(red));

    // The database keeps what it loaded by id; an entity that is gone must not be handed back.
    app.registry.despawn(red);
    assert_eq!(luna_scene::find(&app.registry, bits(RED)), None);
    assert_eq!(
        luna_scene::find_path(&app.registry, "paint/red.paint"),
        None
    );
}

#[test]
fn a_referenced_scene_loads_as_a_prefab() {
    let crate_file = "[scene]\nid = \"q5p7tre7gk\"\n\n[[entity]]\nname = \"lid\"\nDraw = {}\n";
    let root = project("prefab", &[("prefabs/crate.scene", crate_file)]);
    let mut app = app(&root);
    let text = "[scene]\nDraw.parts = [\"@prefabs/crate.scene#q5p7tre7gk\", \"@prefabs/crate.scene#q5p7tre7gk:lid\"]\n";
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
fn a_path_only_reference_resolves_through_the_index_and_the_next_save_writes_its_id() {
    let crate_file = "[scene]\nid = \"q5p7tre7gk\"\n\n[[entity]]\nname = \"lid\"\nDraw = {}\n";
    let level = r#"[scene]
id = "6x7v05xdyj"
# By path alone.
Draw = { mesh = "@paint/red.paint", parts = ["@prefabs/crate.scene", "@prefabs/crate.scene:lid"] } # red
"#;
    let root = project(
        "path-only",
        &[
            ("paint/red.paint", RED_FILE),
            ("prefabs/crate.scene", crate_file),
            ("level.scene", level),
        ],
    );
    let mut app = app(&root);
    let out = app
        .invoke("scene.load", json!({ "path": "level.scene" }))
        .unwrap();
    let tree = entity(&out["root"]);
    let draw = *app.registry.get::<Draw>(tree).unwrap();
    let red = draw.mesh.unwrap();
    assert_eq!(
        app.registry.get::<Paint>(red).unwrap().tint,
        [1.0, 0.0, 0.0]
    );
    let [crate_, lid] = draw.parts.map(Option::unwrap);
    assert_eq!(app.registry.children(crate_).collect::<Vec<_>>(), [lid]);

    save_to(&mut app, tree, "level.scene");
    assert_eq!(
        read(&root, "level.scene"),
        level
            .replace("red.paint\"", "red.paint#e4k62kd2pa\"")
            .replace("crate.scene", "crate.scene#q5p7tre7gk"),
        "the ids are written in, nothing else changes"
    );
}

#[test]
fn loading_a_broken_file_fails_and_loading_a_missing_one_is_not_found() {
    let root = project("status", &[("paint/broken.paint", "[paint\nnot a file")]);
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
    assert_eq!(load("paint/broken.paint"), Err(status::FAILED));
    assert_eq!(load("./paint/broken.paint"), Err(status::FAILED));
    assert_eq!(load("paint/missing.paint"), Err(status::NOT_FOUND));
}

#[test]
fn references_survive_moving_and_renaming_the_target_file() {
    let level =
        format!("[scene]\nid = \"q5p7tre7gk\"\nDraw = {{ mesh = \"@paint/red.paint#{RED}\" }}\n");
    let root = project(
        "moved",
        &[("paint/red.paint", RED_FILE), ("level.scene", &level)],
    );
    std::fs::create_dir_all(root.join("colors")).unwrap();
    std::fs::rename(
        root.join("paint/red.paint"),
        root.join("colors/crimson.paint"),
    )
    .unwrap();

    let mut app = app(&root);
    let out = app
        .invoke("scene.load", json!({ "path": "level.scene" }))
        .unwrap();
    let level = entity(&out["root"]);
    let red = app.registry.get::<Draw>(level).unwrap().mesh.unwrap();
    assert_eq!(
        app.registry.get::<Paint>(red).unwrap().tint,
        [1.0, 0.0, 0.0]
    );
    assert!(
        save(&mut app, level).contains(&format!("@colors/crimson.paint#{RED}")),
        "the writer writes where the asset is now"
    );
}

#[test]
fn asset_check_reports_toml_text_by_line_and_column_and_data_by_pointer() {
    let level = format!(
        "# The level.\n[scene]\nid = \"q5p7tre7gk\"\nDraw.mesh = \"@paint/red.paint#{RED}\" # red\n"
    );
    let root = project(
        "stale",
        &[("paint/red.paint", RED_FILE), ("level.scene", &level)],
    );
    std::fs::rename(root.join("paint/red.paint"), root.join("crimson.paint")).unwrap();
    let mut app = app(&root);

    let out = app
        .invoke("asset.check", json!({ "path": "level.scene" }))
        .unwrap();
    let errors = out["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{out}");
    assert_eq!(
        (errors[0]["line"].as_u64(), errors[0]["col"].as_u64()),
        (Some(4), Some(13))
    );
    assert!(
        errors[0]["message"]
            .as_str()
            .unwrap()
            .contains("crimson.paint"),
        "{out}"
    );

    let text = "[scene]\nDraw = { mesj = \"\" }\n\n[[entity]]\nname = \"a\"\nPant = { tint = [1, 0, 0] }\n";
    let out = app
        .invoke("asset.check", json!({ "path": "bad.scene", "text": text }))
        .unwrap();
    let at: Vec<(u64, u64)> = (out["errors"].as_array().unwrap().iter())
        .map(|e| (e["line"].as_u64().unwrap(), e["col"].as_u64().unwrap()))
        .collect();
    assert_eq!(at, [(2, 10), (6, 1)], "{out}");
    let out = app
        .invoke(
            "asset.check",
            json!({ "data": { "scene": { "Draw": { "mesj": "" } },
                              "entity": [{ "name": "a", "Pant": {} }] } }),
        )
        .unwrap();
    let pointers: Vec<&str> = (out["errors"].as_array().unwrap().iter())
        .map(|e| e["pointer"].as_str().unwrap())
        .collect();
    assert_eq!(pointers, ["/scene/Draw/mesj", "/entity/0/Pant"], "{out}");

    let out = app.invoke("asset.check", json!({ "fix": true })).unwrap();
    assert_eq!(out["fixed"], json!(["level.scene"]));
    assert_eq!(
        read(&root, "level.scene"),
        format!(
            "# The level.\n[scene]\nid = \"q5p7tre7gk\"\nDraw.mesh = \"@crimson.paint#{RED}\" # red\n"
        )
    );
    let out = app.invoke("asset.check", json!({})).unwrap();
    assert_eq!(out["errors"], json!([]));
}

#[test]
fn an_unknown_id_falls_back_to_the_path_hint() {
    let root = project("hint", &[("paint/red.paint", RED_FILE)]);
    let mut app = app(&root);
    let level = load(
        &mut app,
        "[scene]\nDraw = { mesh = \"@paint/red.paint#zzzzzzzzzz\" }\n",
    )
    .unwrap();
    let red = app.registry.get::<Draw>(level).unwrap().mesh.unwrap();
    assert_eq!(app.registry.get::<AssetId>(red).unwrap().to_string(), RED);
    assert_eq!(
        save(&mut app, level),
        format!("[scene]\nDraw = {{ mesh = \"@paint/red.paint#{RED}\" }}\n")
    );

    let err = load(
        &mut app,
        "[scene]\nDraw = { mesh = \"@paint/blue.paint#zzzzzzzzzz\" }\n",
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
            ("notes.txt.import", NOTES),
            ("other.txt", "other"),
        ],
    );
    drop(app(&root));
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::rename(root.join("notes.txt"), root.join("docs/readme.txt")).unwrap();

    let mut app = app(&root);
    assert!(!root.join("notes.txt.import").exists());
    assert_eq!(read(&root, "docs/readme.txt.import"), NOTES);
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
fn an_id_repair_changes_only_the_id_value() {
    let user = format!(
        "[scene]\nid = \"q5p7tre7gk\"\n# Both reds.\nDraw.parts = [\"@a.paint#{RED}\", \"@b.paint#{RED}\"]\n"
    );
    let b = format!(
        "# The second red.\n[paint]\nid = \"{RED}\" # copied\nPaint = {{ tint = [1, 0, 0] }}\n"
    );
    let root = project(
        "duplicate",
        &[
            ("a.paint", RED_FILE),
            ("b.paint", &b),
            ("user.scene", &user),
        ],
    );
    let mut app = app(&root);
    let ids: Vec<(String, String)> = list(&mut app).into_iter().map(|a| (a.0, a.2)).collect();
    assert_eq!(ids[0], ("a.paint".into(), RED.into()));
    let new = &ids[1].1;
    assert_eq!(ids[1].0, "b.paint");
    assert_ne!(new, RED);
    assert_eq!(
        read(&root, "b.paint"),
        b.replace(&format!("\"{RED}\""), &format!("\"{new}\""))
    );
    assert_eq!(
        read(&root, "user.scene"),
        user.replace(&format!("b.paint#{RED}"), &format!("b.paint#{new}"))
    );
}

#[test]
fn reference_cycles_between_files_load() {
    let root = project(
        "cycle",
        &[
            (
                "a.paint",
                "[paint]\nid = \"e4k62kd2pa\"\nDraw.mesh = \"@b.paint#34ymbsdj8c\"\nPaint = {}\n",
            ),
            (
                "b.paint",
                "[paint]\nid = \"34ymbsdj8c\"\nDraw.mesh = \"@a.paint#e4k62kd2pa\"\nPaint = {}\n",
            ),
        ],
    );
    let mut app = app(&root);
    let a = luna_scene::load_asset(&mut app.registry, bits(RED), "").unwrap();
    let b = app.registry.get::<Draw>(a).unwrap().mesh.unwrap();
    assert_eq!(app.registry.get::<Draw>(b).unwrap().mesh, Some(a));
}

#[test]
fn asset_save_with_data_edits_the_file_and_with_text_writes_it_as_given() {
    let root = project("save", &[]);
    let mut app = app(&root);
    let text = "# Up.\n[scene]\nTransform.translation=[0,1,0] # one metre\n";
    let out = app
        .invoke(
            "asset.save",
            json!({ "path": "scenes/up.scene", "text": text }),
        )
        .unwrap();
    let id = out["id"].as_str().unwrap().to_string();
    assert_eq!(out["path"], "scenes/up.scene");
    assert_eq!(
        read(&root, "scenes/up.scene"),
        format!("# Up.\n[scene]\nid = \"{id}\"\nTransform.translation=[0,1,0] # one metre\n"),
        "as given, with the id it got"
    );

    let data =
        json!({ "scene": { "id": "zzzzzzzzzz", "Transform": { "translation": [0, 2, 0] } } });
    let again = app
        .invoke(
            "asset.save",
            json!({ "path": "scenes/up.scene", "data": data }),
        )
        .unwrap();
    assert_eq!(again["id"], id.as_str(), "a file keeps its id");
    assert_eq!(
        read(&root, "scenes/up.scene"),
        format!("# Up.\n[scene]\nid = \"{id}\"\nTransform.translation=[0, 2, 0] # one metre\n"),
        "an edit: the changed value is written again, the rest of the line kept"
    );

    let data =
        json!({ "entity": [{ "name": "lid", "Transform": {} }], "scene": { "Transform": {} } });
    let new = app
        .invoke(
            "asset.save",
            json!({ "path": "scenes/new.scene", "data": data }),
        )
        .unwrap();
    let new_id = new["id"].as_str().unwrap();
    assert_eq!(
        read(&root, "scenes/new.scene"),
        format!(
            "[scene]\nid = \"{new_id}\"\nTransform = {{}}\n\n[[entity]]\nname = \"lid\"\nTransform = {{}}\n"
        ),
        "a new file in the canonical layout, whatever the order the JSON came in"
    );
    assert!(list(&mut app).contains(&("scenes/up.scene".into(), "scene".into(), id)));

    let text = "[scene]\nDraw = { mesj = \"\" }\n\n[[entity]]\nname = \"a\"\nPant = { tint = [1, 0, 0] }\n";
    let err = app
        .invoke("asset.save", json!({ "path": "bad.scene", "text": text }))
        .unwrap_err();
    assert_eq!(err.status(), status::INVALID);
    let lines: Vec<String> = err.to_string().lines().map(str::to_string).collect();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("bad.scene:2:10:") && l.contains("mesh")),
        "{err}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("bad.scene:6:1:") && l.contains("Paint")),
        "{err}"
    );
    assert!(!root.join("bad.scene").exists());
    let err = app
        .invoke("asset.save", json!({ "path": "bad.txt", "data": {} }))
        .unwrap_err();
    assert_eq!(err.status(), status::INVALID);
}

#[test]
fn asset_save_adds_ids_to_path_only_references() {
    let prefab = "[scene]\nid = \"q5p7tre7gk\"\n\n[[entity]]\nname = \"lid\"\n";
    let text = r#"# A scene.
[scene]
Draw.mesh="@paint/red.paint" # material
Draw.parts = [
    "@prefabs/crate.scene", # whole prefab
    "@prefabs/crate.scene:lid", # a single part
]
"#;
    let root = project(
        "save-path-only",
        &[
            ("paint/red.paint", RED_FILE),
            ("prefabs/crate.scene", prefab),
            ("b.scene", text),
        ],
    );
    let mut app = app(&root);
    let saved_text = app
        .invoke("asset.save", json!({ "path": "a.scene", "text": text }))
        .unwrap();
    let data = luna_data::toml::parse(text).unwrap().to_json();
    let saved_data = app
        .invoke("asset.save", json!({ "path": "b.scene", "data": data }))
        .unwrap();

    let references = text
        .replace("@paint/red.paint", "@paint/red.paint#e4k62kd2pa")
        .replace("@prefabs/crate.scene", "@prefabs/crate.scene#q5p7tre7gk");
    for (path, saved) in [("a.scene", saved_text), ("b.scene", saved_data)] {
        let id = saved["id"].as_str().unwrap();
        let expected = references.replace("[scene]\n", &format!("[scene]\nid = \"{id}\"\n"));
        assert_eq!(read(&root, path), expected, "{path}");
    }
}

#[test]
fn asset_save_keeps_path_like_symbols_and_blobs_as_text() {
    component! {
        #[derive(Default)]
        pub struct Legend { #[symbol] pub text: u32 }
    }
    let root = project("save-literal-path", &[("paint/red.paint", RED_FILE)]);
    let mut app = app(&root);
    app.registry.register::<Legend>();
    app.registry.register_blob("game::note");
    let text = r#"[scene]
Legend = { text = "@paint/red.paint" }
note = "@paint/red.paint"
"#;
    let data = luna_data::toml::parse(text).unwrap().to_json();
    let mut got = Vec::new();
    for args in [
        json!({ "path": "text.scene", "text": text }),
        json!({ "path": "data.scene", "data": data }),
    ] {
        app.invoke("asset.save", args.clone()).unwrap();
        let file = app
            .invoke("asset.get", json!({ "path": args["path"] }))
            .unwrap();
        let scene = &file["data"]["scene"];
        got.push([scene["Legend"]["text"].clone(), scene["note"].clone()]);
    }
    assert_eq!(
        got,
        [
            [json!("@paint/red.paint"), json!("@paint/red.paint")],
            [json!("@paint/red.paint"), json!("@paint/red.paint")],
        ]
    );
}

#[test]
fn asset_save_writes_a_description_s_text_as_given_with_the_id_of_its_source() {
    let root = project("save-description", &[]);
    let mut app = app(&root);
    let text = "[import]\nimporter = \"game.text\" # by hand\n";
    let args = json!({ "path": "notes.txt.import", "text": text });
    let id = app.invoke("asset.save", args).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        read(&root, "notes.txt.import"),
        format!("[import]\nid = \"{id}\"\nimporter = \"game.text\" # by hand\n")
    );
    assert_eq!(list(&mut app), [("notes.txt".into(), "import".into(), id)]);

    let data = json!({ "path": "notes.txt.import", "data": { "import": {} } });
    let err = app.invoke("asset.save", data).unwrap_err();
    assert_eq!(err.status(), status::INVALID, "a description takes text");
}

#[test]
fn asset_create_extracts_an_entity_and_rewrites_references_to_it() {
    let root = project("create", &[]);
    let mut app = app(&root);
    let text = r#"[scene]
Draw = { mesh = "&red" }

[[entity]]
name = "red"
Paint = { tint = [1, 0, 0] }

[[entity]]
name = "user"
Draw = { parts = ["&red", ""] }
"#;
    let level = load(&mut app, text).unwrap();
    let red = app.registry.children(level).next().unwrap();
    let out = app
        .invoke(
            "asset.create",
            json!({ "entity": red.to_bits(), "path": "paint/red.paint" }),
        )
        .unwrap();
    let id = out["id"].as_str().unwrap();
    let asset = entity(&out["asset"]);
    assert!(!app.registry.contains(red));
    assert_eq!(app.registry.get::<Draw>(level).unwrap().mesh, Some(asset));
    assert_eq!(
        read(&root, "paint/red.paint"),
        format!("[paint]\nid = \"{id}\"\nPaint = {{ tint = [1, 0, 0] }}\n")
    );
    assert_eq!(
        save(&mut app, level),
        format!(
            "[scene]\nDraw = {{ mesh = \"@paint/red.paint#{id}\" }}\n\n[[entity]]\nname = \"user\"\nDraw = {{ parts = [\"@paint/red.paint#{id}\", \"\"] }}\n"
        )
    );
}

#[test]
fn a_moved_file_s_referrers_get_their_path_hints_refreshed_and_nothing_else_changes() {
    let user = "# The user.\n[scene]\nid = \"q5p7tre7gk\"\nDraw = { mesh = \"@notes.txt#w84e430t70\", parts = [\"&root\", \"@notes.txt#w84e430t70\"] } # both\n";
    let root = project(
        "move",
        &[
            ("notes.txt", "hello"),
            ("notes.txt.import", NOTES),
            ("user.scene", user),
        ],
    );
    let mut app = app(&root);
    for (from, to) in [
        ("user.scene", "bad/user.paint"),
        ("user.scene", "bad/user.scene.toml"),
        ("notes.txt", "bad/notes.scene"),
        ("notes.txt", "bad/notes.docs"),
    ] {
        let err = app
            .invoke("asset.move", json!({ "from": from, "to": to }))
            .unwrap_err();
        assert_eq!(err.status(), status::INVALID, "{from} to {to}: {err}");
    }
    assert!(!root.join("bad").exists());
    assert_eq!(read(&root, "user.scene"), user);
    assert_eq!(read(&root, "notes.txt"), "hello");
    assert_eq!(read(&root, "notes.txt.import"), NOTES);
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
            ["notes.txt.import", "text/notes.txt.import"]
        ])
    );
    assert_eq!(out["rewritten"], json!(["user.scene"]));
    assert_eq!(read(&root, "text/notes.txt"), "hello");
    assert!(root.join("text/notes.txt.import").exists() && !root.join("notes.txt").exists());
    assert_eq!(
        read(&root, "user.scene"),
        user.replace("@notes.txt#", "@text/notes.txt#")
    );
    let err = app
        .invoke(
            "asset.move",
            json!({ "from": "user.scene", "to": "text/notes.txt" }),
        )
        .unwrap_err();
    assert_eq!(err.status(), status::CONFLICT);

    let out = app
        .invoke("asset.remove", json!({ "path": "text/notes.txt" }))
        .unwrap();
    assert_eq!(out["dangling"], json!(["user.scene"]));
    assert!(!root.join("text/notes.txt.import").exists());
}

/// A crate with comments on its kind table, on its entities and on their lines.
const COMMENTED: &str = r#"# A crate.
[scene]
id = "q5p7tre7gk"
Transform = { translation = [1, 0, 0] } # here

# Its lid.
[[entity]]
name = "lid"
Draw = {}

# A label on the lid.
[[entity]]
name = "label"
parent = "lid"
Transform.scale = [0.3, 0.05, 0.3] # flat
# The end.
"#;

#[test]
fn asset_get_locates_scene_entries_in_the_toml_source() {
    let path = "crate.scene";
    let root = project("entry-source-lines", &[(path, COMMENTED)]);
    let mut app = app(&root);
    let asset = app.invoke("asset.get", json!({ "path": path })).unwrap();
    assert_eq!(
        asset["entries"],
        json!([
            { "name_path": "root", "section": "scene", "line": 2, "column": 1 },
            { "name_path": "lid", "section": "entity", "line": 7, "column": 1 },
            { "name_path": "lid/label", "section": "entity", "line": 12, "column": 1 }
        ])
    );
}

#[test]
fn imported_asset_source_positions_point_to_its_description() {
    let root = project(
        "import-entry-path",
        &[("notes.txt", "data"), ("notes.txt.import", NOTES)],
    );
    let mut app = app(&root);
    let asset = app
        .invoke("asset.get", json!({ "id": "w84e430t70" }))
        .unwrap();
    assert_eq!(asset["path"], "notes.txt");
    assert_eq!(asset["source_path"], "notes.txt.import");
    assert_eq!(
        asset["entries"],
        json!([{
            "name_path": "root", "section": "import", "line": 1, "column": 1
        }])
    );
}

#[test]
fn source_positions_use_the_expanded_hierarchy_of_composed_parts() {
    let path = "composition.scene";
    let source = r#"[scene]
id = "q5p7tre7gk"
from = "@base.scene#4nqfxpn5nv"

[[entity]]
name = "group"
[[entity]]
name = "crate"
parent = "group"
from = "@crate.scene#123456789a"
[[entity]]
name = "crate/lid"
[[entity]]
name = "grip"
parent = "crate/lid"
[[entity]]
name = "root/stand"
"#;
    let root = project("composition-source-lines", &[(path, source)]);
    let mut app = app(&root);
    let asset = app.invoke("asset.get", json!({ "path": path })).unwrap();
    let entries = asset["entries"].as_array().unwrap();
    assert_eq!(entries[3]["name_path"], "group/crate/lid");
    assert_eq!(entries[3]["line"], 11);
    assert_eq!(entries[4]["name_path"], "group/crate/lid/grip");
    assert_eq!(entries[5]["name_path"], "stand");
}

/// Loads `crate.scene` of the project at `root` as a new tree.
fn crate_tree(app: &mut App) -> Entity {
    let out = app
        .invoke("scene.load", json!({ "path": "crate.scene" }))
        .unwrap();
    entity(&out["root"])
}

fn save_to(app: &mut App, root: Entity, path: &str) -> Value {
    let args = json!({ "root": root.to_bits(), "path": path });
    app.invoke("scene.save", args).unwrap()
}

#[test]
fn creating_a_scene_never_replaces_another_apps_file() {
    let project = project("save-no-replace", &[]);
    let mut first = app(&project);
    let mut second = app(&project);
    let tree = load(&mut first, COMMENTED).unwrap();
    let other = load(&mut second, &COMMENTED.replace("[1, 0, 0]", "[2, 0, 0]")).unwrap();
    let save = |app: &mut App, root: Entity| {
        app.invoke(
            "scene.save",
            json!({ "root": root.to_bits(), "path": "new.scene", "no_replace": true }),
        )
    };
    save(&mut first, tree).unwrap();
    let original = read(&project, "new.scene");
    assert_eq!(
        save(&mut second, other).unwrap_err().status(),
        status::CONFLICT
    );
    assert_eq!(read(&project, "new.scene"), original);
}

#[test]
fn a_registry_save_refuses_a_disk_edit_until_the_watch_loads_it() {
    let path = "crate.scene";
    let root = project("save-before-watch", &[(path, COMMENTED)]);
    let mut app = app(&root);
    let tree = luna_scene::load_path(&mut app.registry, path).unwrap();
    let edited = COMMENTED.replace("[1, 0, 0]", "[24, 0, 0]");
    std::fs::write(root.join(path), &edited).unwrap();

    let result = app.invoke(
        "scene.save",
        json!({ "root": tree.to_bits(), "path": path }),
    );
    assert_eq!(
        read(&root, path),
        edited,
        "the disk edit must survive the save"
    );
    let error = result.unwrap_err();
    assert_eq!(error.status(), status::CONFLICT);
    let error = error.to_string();
    assert!(error.contains("changed on disk"), "{error}");
    assert!(error.contains("reload"), "{error}");

    let settings = app.registry.find_singleton(ASSETS).unwrap();
    app.registry
        .get_mut::<luna_scene::AssetSettings>(settings)
        .unwrap()
        .watch_ms = 1;
    app.update();
    assert_eq!(
        app.registry
            .get::<luna_scene::Transform>(tree)
            .unwrap()
            .translation,
        [24.0, 0.0, 0.0],
    );
    save_to(&mut app, tree, path);
    let saved = app.invoke("asset.get", json!({ "path": path })).unwrap();
    assert_eq!(
        saved["data"]["scene"]["Transform"]["translation"],
        json!([24, 0, 0]),
    );
}

#[test]
fn a_registry_snapshot_from_before_a_disk_edit_cannot_overwrite_it() {
    let path = "crate.scene";
    let root = project("save-after-snapshot-restore", &[(path, COMMENTED)]);
    let mut app = app(&root);
    let tree = luna_scene::load_path(&mut app.registry, path).unwrap();
    let saved = app.invoke("ecs.snapshot.save", json!({})).unwrap();

    let edited = COMMENTED.replace("[1, 0, 0]", "[24, 0, 0]");
    std::fs::write(root.join(path), &edited).unwrap();
    let settings = app.registry.find_singleton(ASSETS).unwrap();
    app.registry
        .get_mut::<luna_scene::AssetSettings>(settings)
        .unwrap()
        .watch_ms = 1;
    app.update();
    assert_eq!(
        app.registry
            .get::<luna_scene::Transform>(tree)
            .unwrap()
            .translation,
        [24.0, 0.0, 0.0]
    );
    app.invoke("ecs.snapshot.restore", saved).unwrap();
    assert_eq!(
        app.registry
            .get::<luna_scene::Transform>(tree)
            .unwrap()
            .translation,
        [1.0, 0.0, 0.0]
    );

    let result = app.invoke(
        "scene.save",
        json!({ "root": tree.to_bits(), "path": path }),
    );
    assert_eq!(read(&root, path), edited);
    assert_eq!(result.unwrap_err().status(), status::CONFLICT);
}

#[test]
fn a_moved_scene_keeps_its_revision_and_watches_the_new_path() {
    let from = "crate.scene";
    let to = "scenes/moved.scene";
    let root = project("save-after-move", &[(from, COMMENTED)]);
    let mut app = app(&root);
    let tree = luna_scene::load_path(&mut app.registry, from).unwrap();
    app.invoke("asset.move", json!({ "from": from, "to": to }))
        .unwrap();

    let edited = COMMENTED.replace("[1, 0, 0]", "[24, 0, 0]");
    std::fs::write(root.join(to), &edited).unwrap();
    let result = app.invoke("scene.save", json!({ "root": tree.to_bits(), "path": to }));
    assert_eq!(read(&root, to), edited);
    assert_eq!(result.unwrap_err().status(), status::CONFLICT);

    let settings = app.registry.find_singleton(ASSETS).unwrap();
    app.registry
        .get_mut::<luna_scene::AssetSettings>(settings)
        .unwrap()
        .watch_ms = 1;
    app.update();
    assert_eq!(
        app.registry
            .get::<luna_scene::Transform>(tree)
            .unwrap()
            .translation,
        [24.0, 0.0, 0.0]
    );
    save_to(&mut app, tree, to);
}

#[test]
fn a_registry_tree_can_be_saved_again_after_asset_remove() {
    let path = "crate.scene";
    let root = project("save-after-remove", &[(path, COMMENTED)]);
    let mut app = app(&root);
    let tree = crate_tree(&mut app);
    app.invoke("asset.remove", json!({ "path": path })).unwrap();
    assert!(!root.join(path).exists());

    save_to(&mut app, tree, path);
    let saved = app.invoke("asset.get", json!({ "path": path })).unwrap();
    assert_eq!(
        saved["data"]["scene"]["Transform"]["translation"],
        json!([1, 0, 0])
    );
}

#[test]
fn a_scene_opened_by_path_keeps_its_file_revision_after_another_load() {
    let path = "crate.scene";
    let root = project("stale-scene-tree", &[(path, COMMENTED)]);
    let mut app = app(&root);
    let old = crate_tree(&mut app);
    let edited = COMMENTED.replace("[1, 0, 0]", "[24, 0, 0]");
    std::fs::write(root.join(path), &edited).unwrap();
    let fresh = crate_tree(&mut app);

    let result = app.invoke("scene.save", json!({ "root": old.to_bits(), "path": path }));
    assert_eq!(read(&root, path), edited);
    assert_eq!(result.unwrap_err().status(), status::CONFLICT);

    save_to(&mut app, fresh, path);
    assert_eq!(read(&root, path), edited);
}

#[cfg(unix)]
#[test]
fn saving_a_stale_scene_through_a_new_symlink_preserves_the_disk_edit() {
    let path = "crate.scene";
    let alias = "alias.scene";
    let root = project("stale-scene-symlink", &[(path, COMMENTED)]);
    let mut app = app(&root);
    let tree = crate_tree(&mut app);
    let edited = COMMENTED.replace("[1, 0, 0]", "[24, 0, 0]");
    std::fs::write(root.join(path), &edited).unwrap();
    std::os::unix::fs::symlink(path, root.join(alias)).unwrap();

    let saved = app.invoke(
        "scene.save",
        json!({ "root": tree.to_bits(), "path": alias }),
    );
    assert_eq!(read(&root, path), edited);
    assert_eq!(saved.unwrap_err().status(), status::CONFLICT);
    assert!(root.join(alias).is_symlink());

    save_to(&mut app, tree, "copy.scene");
    assert!(root.join("copy.scene").is_file());
    assert_eq!(read(&root, path), edited);
}

#[test]
fn a_stale_expected_hash_refuses_asset_saves_and_a_fresh_hash_allows_them() {
    let path = "crate.scene";
    let root = project("asset-save-with-hash", &[(path, COMMENTED)]);
    let mut app = app(&root);
    luna_scene::load_path(&mut app.registry, path).unwrap();
    let old = app.invoke("asset.get", json!({ "path": path })).unwrap();
    let edited = COMMENTED.replace("[1, 0, 0]", "[24, 0, 0]");
    std::fs::write(root.join(path), &edited).unwrap();

    let old_hash = old["hash"]
        .as_str()
        .expect("asset.get supplies a file hash");
    for form in ["data", "text"] {
        let mut args = json!({ "path": path });
        args[form] = old[form].clone();
        for expected_hash in [None, Some(old_hash)] {
            if let Some(hash) = expected_hash {
                args["expected_hash"] = json!(hash);
            }
            let result = app.invoke("asset.save", args.clone());
            assert_eq!(read(&root, path), edited);
            assert_eq!(result.unwrap_err().status(), status::CONFLICT);
        }
    }

    let current = app.invoke("asset.get", json!({ "path": path })).unwrap();
    assert_ne!(current["hash"], old_hash);
    let updated = edited.replace("[24, 0, 0]", "[51, 0, 0]");
    app.invoke(
        "asset.save",
        json!({ "path": path, "text": updated, "expected_hash": current["hash"] }),
    )
    .unwrap();
    assert_eq!(read(&root, path), updated);
}

#[test]
fn scene_save_checks_the_expected_hash_even_from_a_fresh_tree() {
    let path = "crate.scene";
    let root = project("scene-save-with-hash", &[(path, COMMENTED)]);
    let mut app = app(&root);
    let tree = crate_tree(&mut app);
    let result = app.invoke(
        "scene.save",
        json!({ "root": tree.to_bits(), "path": path, "expected_hash": "00000000000000000000000000000000" }),
    );
    assert_eq!(result.unwrap_err().status(), status::CONFLICT);
    assert_eq!(read(&root, path), COMMENTED);
}

#[test]
fn saving_selected_fields_preserves_untouched_source_and_checks_its_revision() {
    let path = "crate.scene";
    let source = COMMENTED.replace(
        "Transform.scale = [0.3, 0.05, 0.3]",
        "Transform.scale = [1.0, 1.0, 1.0]",
    );
    let project = project("save-selected-fields", &[(path, &source)]);
    let mut app = app(&project);
    let tree = crate_tree(&mut app);
    let label = app.registry.descendants(tree).last().unwrap();
    app.registry
        .get_mut::<luna_scene::Transform>(label)
        .unwrap()
        .scale = [2.0; 3];
    app.registry
        .get_mut::<luna_scene::Transform>(tree)
        .unwrap()
        .translation = [7.0, 0.0, 0.0];
    let args = json!({
        "root": tree.to_bits(),
        "path": path,
        "fields": [{ "entity": tree.to_bits(), "component": "luna-scene::Transform", "field": "translation" }]
    });
    app.invoke("scene.save", args.clone()).unwrap();
    let saved = source.replace("[1, 0, 0]", "[7, 0, 0]");
    assert_eq!(read(&project, path), saved);

    let external = format!("{saved}\n# Written by another tool.\n");
    std::fs::write(project.join(path), &external).unwrap();
    assert_eq!(
        app.invoke("scene.save", args).unwrap_err().status(),
        status::CONFLICT
    );
    assert_eq!(read(&project, path), external);
}

#[test]
fn restoring_a_saved_field_preserves_a_scene_with_an_asset_reference() {
    let path = "crate.scene";
    let source = format!(
        "# A crate.\n[scene]\nid = \"q5p7tre7gk\"\n\
         Transform.translation = [1.0, 0.0, 0.0] # Original spelling.\n\
         Draw.mesh = \"@red.paint#{RED}\"\n"
    );
    let paint_file = format!("[paint]\nid = \"{RED}\"\nPaint = {{ tint = [1, 0, 0] }}\n");
    let project = project(
        "restore-field-with-asset",
        &[(path, &source), ("red.paint", &paint_file)],
    );
    let mut app = app(&project);
    let paint = luna_scene::load_path(&mut app.registry, "red.paint").unwrap();
    let tree = crate_tree(&mut app);
    assert_eq!(app.registry.get::<Draw>(tree).unwrap().mesh, Some(paint));

    let set_translation = |app: &mut App, translation| {
        app.registry
            .get_mut::<luna_scene::Transform>(tree)
            .unwrap()
            .translation = translation;
    };
    let mut args = json!({
        "root": tree.to_bits(),
        "path": path,
        "fields": [{ "entity": tree.to_bits(), "component": "luna-scene::Transform", "field": "translation" }]
    });
    set_translation(&mut app, [7.0, 0.0, 0.0]);
    let saved = app.invoke("scene.save", args.clone()).unwrap();
    assert_eq!(
        read(&project, path),
        source.replace("[1.0, 0.0, 0.0]", "[7, 0, 0]")
    );

    set_translation(&mut app, [1.0, 0.0, 0.0]);
    args["fields"][0]["source"] = saved["sources"][0].clone();
    app.invoke("scene.save", args).unwrap();
    assert_eq!(read(&project, path), source);
}

#[test]
fn a_save_of_an_unchanged_tree_gives_back_the_file_byte_for_byte() {
    let root = project("unchanged", &[("crate.scene", COMMENTED)]);
    let mut app = app(&root);
    let tree = crate_tree(&mut app);
    let out = save_to(&mut app, tree, "crate.scene");
    assert_eq!(out, json!({ "path": "crate.scene", "id": "q5p7tre7gk" }));
    assert_eq!(read(&root, "crate.scene"), COMMENTED);
}

#[test]
fn a_registry_save_keeps_every_comment_on_its_entity_and_line() {
    let root = project("comments", &[("crate.scene", COMMENTED)]);
    let mut app = app(&root);
    let tree = crate_tree(&mut app);
    let w = &mut app.registry;
    w.get_mut::<luna_scene::Transform>(tree)
        .unwrap()
        .translation = [0.0, 0.0, 1.0];
    let lid = w.children(tree).next().unwrap();
    let label = w.children(lid).next().unwrap();
    w.get_mut::<luna_scene::Transform>(label).unwrap().scale = [0.5, 0.05, 0.3];
    // A new entity before the lid moves the lid and its comment down.
    let knob = w.spawn((luna_scene::Transform::IDENTITY,));
    w.attach(knob, tree, Some(lid)).unwrap();
    save_to(&mut app, tree, "crate.scene");
    assert_eq!(
        read(&root, "crate.scene"),
        r#"# A crate.
[scene]
id = "q5p7tre7gk"
Transform = { translation = [0, 0, 1] } # here

[[entity]]
name = "transform_1"
Transform = {}

# Its lid.
[[entity]]
name = "lid"
Draw = {}

# A label on the lid.
[[entity]]
name = "label"
parent = "lid"
Transform.scale = [0.5, 0.05, 0.3] # flat
# The end.
"#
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
        ctx.provide(
            luna_app::ApiDesc::parse(desc).map_err(luna_app::ModuleError::Failed)?,
            |_| status::OK,
        )?;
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
    app.registry.register::<Material>();
    luna_scene::register_kind(&mut app.registry, "material", "luna-scene::Material").unwrap();
    app.add_module(Texts).unwrap();
    let scene = load(
        &mut app,
        "[scene]\n\n[[entity]]\nname = \"lid\"\nTransform = {}\n",
    )
    .unwrap();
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
    let report = luna_app::testing::check_docs(examples, ASSETS).unwrap();
    assert_eq!(report.translations, [], "every entry translated and fresh");
}

#[test]
fn the_assets_singleton_is_served_in_chinese_in_the_app_check_docs_uses() {
    let mut app = examples();
    let got = app
        .invoke("docs.get", json!({ "id": ASSETS, "lang": "zh-CN" }))
        .unwrap();
    let e = &got["entry"];
    assert_eq!(e["lang"], "zh-CN", "{e}");
    assert!(e.get("stale").is_none(), "{e}");
}

#[test]
fn agents_list_read_and_write_the_examples_project() {
    let mut app = examples();
    let assets = list(&mut app);
    let red = "materials/red.material";
    assert!(assets.contains(&(red.into(), "material".into(), RED.into())));
    assert!(assets.contains(&("checker.png".into(), "import".into(), "7n6g68cgg2".into())));
    let got = app.invoke("asset.get", json!({ "id": RED })).unwrap();
    let users = json!([
        "materials/red_glossy.material",
        "models/ship.gltf.import",
        "scenes/warehouse.scene"
    ]);
    assert_eq!(got["referenced_by"], users);
    let out = app
        .invoke(
            "asset.move",
            json!({ "from": red, "to": "paint/red.material" }),
        )
        .unwrap();
    assert_eq!(out["rewritten"], users);
    let warehouse = app
        .invoke("asset.get", json!({ "path": "scenes/warehouse.scene" }))
        .unwrap();
    let text = warehouse["text"].as_str().unwrap();
    assert!(text.contains("@paint/red.material#e4k62kd2pa"), "{text}");
}

#[test]
fn asset_get_can_read_the_bytes_of_a_capture_without_an_import_description() {
    let root = project("raw-capture", &[]);
    let path = "notes/example.png";
    std::fs::create_dir(root.join("notes")).unwrap();
    let png_header = b"\x89PNG\r\n\x1a\n";
    std::fs::write(root.join(path), png_header).unwrap();
    let mut app = app(&root);
    let raw = app
        .invoke("asset.get", json!({ "path": path, "raw": true }))
        .unwrap();
    assert_eq!(raw["path"], path);
    assert_eq!(raw["bytes"], png_header.len());
    assert_eq!(raw["data"]["base64"], "iVBORw0KGgo=");
    assert_eq!(raw["hash"].as_str().unwrap().len(), 32);
}

#[test]
fn asset_get_returns_the_model_and_the_file_text_with_its_comments() {
    let mut app = examples();
    let got = app
        .invoke(
            "asset.get",
            json!({ "path": "materials/red_glossy.material" }),
        )
        .unwrap();
    let text = got["text"].as_str().unwrap();
    assert!(
        text.starts_with("# red.material with a clear coat."),
        "{text}"
    );
    assert_eq!(
        (&got["id"], &got["kind"]),
        (&json!("34ymbsdj8c"), &json!("material"))
    );
    assert_eq!(
        got["data"],
        json!({ "material": { "id": "34ymbsdj8c",
                              "from": "@materials/red.material#e4k62kd2pa",
                              "Material": { "metallic": 0.25, "roughness": 0.15 } } })
    );
    assert_eq!(
        got["references"],
        json!([{ "id": RED, "path": "materials/red.material" }])
    );
    let got = app
        .invoke("asset.get", json!({ "path": "checker.png" }))
        .unwrap();
    assert_eq!(
        got["data"],
        json!({ "import": { "id": "7n6g68cgg2", "importer": "luna.render_import.image" } }),
        "a source's description as the model"
    );
    assert!(
        got["text"]
            .as_str()
            .unwrap()
            .starts_with("# checker.png's import description.")
    );
    assert_eq!(got["kind"], "import");
}
