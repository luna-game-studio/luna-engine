use luna_abi::status;
use luna_app::{ApiCall, App, CapError, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{BlobId, Entity};
use luna_scene::{
    Asset, AssetId, AssetsModule, Import, ImporterName, SOURCE_BLOB, SceneModule, importer_api,
};
use serde_json::{Value, json};

const TEXT: &str = "game::text";
const TABLE: &str = "game.text.importer.v1";

const TEXT_IMPORTER: &str = r#"{
  "api": { "name": "game.text.importer.v1", "minor": 0 },
  "functions": [
    { "name": "import", "since": 0, "thread": "exclusive",
      "input": { "name": "luna-scene::Import", "size": 16, "align": 8, "fields": [
        { "name": "asset", "offset": 0, "kind": "entity" }, { "name": "source", "offset": 8, "kind": "entity" } ] },
      "output": { "name": "luna-scene::Empty", "size": 0, "align": 1, "fields": [] } }
  ]
}"#;

/// Imports `.txt` files as their upper-cased text in blob `game::text`; refuses empty files.
struct TextImport;

fn import_text(call: &mut ApiCall) -> i32 {
    let Ok(Import {
        asset: Some(asset),
        source: Some(source),
    }) = call.input::<Import>()
    else {
        return status::INVALID;
    };
    let Some(w) = call.world.write() else {
        return status::WRONG_PHASE;
    };
    let bytes = w
        .blob(source, w.blob_id(luna_scene::SOURCE_BLOB).unwrap())
        .unwrap();
    if bytes.is_empty() {
        return status::INVALID;
    }
    let text = bytes.to_ascii_uppercase();
    let blob = w.register_blob(TEXT);
    w.set_blob(asset, blob, text);
    status::OK
}

impl Module for TextImport {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.text_import", "0.1.0")
            .provides_api(TABLE, 0)
            .uses_api(importer_api::NAME, 0)
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide_api(TEXT_IMPORTER, import_text)?;
        ctx.world().register_blob(TEXT);
        let registry = ctx.api(importer_api::NAME)?;
        register(&registry, ctx.world(), 1)
    }
}

fn register(
    registry: &luna_app::Api,
    world: &mut luna_ecs::World,
    version: u32,
) -> Result<(), ModuleError> {
    let name = ImporterName {
        extension: world.intern("txt").0,
        importer: world.intern(TABLE).0,
        version,
    };
    importer_api::register(registry, world, &name)
        .map(|_| ())
        .map_err(|s| ModuleError::Failed(format!("register failed: {s}")))
}

/// An App importing from a fresh directory named after `test`.
fn app(test: &str) -> (App, std::path::PathBuf) {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("assets-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(TextImport).unwrap();
    (app, root)
}

fn import(app: &mut App, path: &str) -> Result<Value, CapError> {
    app.invoke("asset.import", json!({ "path": path }))
}

fn entity(v: &Value) -> Entity {
    Entity::from_bits(v.as_u64().unwrap()).unwrap()
}

fn text(app: &App, asset: Entity) -> &[u8] {
    let blob: BlobId = app.world.blob_id(TEXT).unwrap();
    app.world.blob(asset, blob).unwrap()
}

#[test]
fn an_import_takes_the_id_of_its_description() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("assets-described");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("hello.txt"), "hello").unwrap();
    std::fs::write(root.join("hello.txt.luna"), "[import id=w84e430t70]\n").unwrap();
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(TextImport).unwrap();
    let out = import(&mut app, "hello.txt").unwrap();
    assert_eq!(out["id"], "w84e430t70");
    let asset = entity(&out["asset"]);
    assert_eq!(luna_scene::find_path(&app.world, "hello.txt"), Some(asset));
    assert_eq!(luna_scene::asset_path(&app.world, 830338306630679), None);

    let other = json!({ "path": "hello.txt", "id": "7n6g68cgg2" });
    let err = app.invoke("asset.import", other).unwrap_err();
    assert_eq!(err.status(), status::CONFLICT, "{err}");
    let given = json!({ "path": "bye.txt", "bytes": [98], "id": "7n6g68cgg2" });
    assert_eq!(
        app.invoke("asset.import", given).unwrap()["id"],
        "7n6g68cgg2"
    );
    let id = luna_format::AssetId::parse("7n6g68cgg2").unwrap().bits();
    assert_eq!(
        luna_scene::asset_path(&app.world, id),
        Some("bye.txt".into())
    );
}

#[test]
fn importing_a_file_twice_runs_its_importer_once() {
    let (mut app, root) = app("twice");
    std::fs::write(root.join("hello.txt"), "hello").unwrap();

    let first = import(&mut app, "hello.txt").unwrap();
    let mut writes = app
        .world
        .track_blob_changes(app.world.blob_id(TEXT).unwrap());
    let asset = entity(&first["asset"]);
    assert_eq!(first["cached"], false);
    assert_eq!(text(&app, asset), b"HELLO");
    let a = *app.world.get::<Asset>(asset).unwrap();
    assert_eq!((a.version, a.state), (1, Asset::READY));
    // The top 50 bits of the FNV-1a 128 hash of `hello.txt`.
    let id = AssetId {
        id: 830338306630679,
    };
    assert_eq!(app.world.get::<AssetId>(asset), Some(&id));
    assert_eq!(first["id"], "qk60swys0q");

    assert_eq!(luna_scene::path_asset_id("./hello.txt"), Some(id));
    assert_eq!(
        luna_scene::path_asset_id("../hello.txt"),
        None,
        "outside the root"
    );

    let second = import(&mut app, "./hello.txt").unwrap();
    assert_eq!(second["cached"], true);
    assert_eq!(entity(&second["asset"]), asset);
    let rewritten = app.world.read_changes(&mut writes).unwrap();
    assert!(rewritten.is_empty(), "the importer did not run again");
}

#[test]
fn a_changed_source_is_imported_again_into_the_same_asset() {
    let (mut app, root) = app("changed");
    std::fs::write(root.join("note.txt"), "one").unwrap();
    let asset = entity(&import(&mut app, "note.txt").unwrap()["asset"]);

    std::fs::write(root.join("note.txt"), "two").unwrap();
    let again = import(&mut app, "note.txt").unwrap();
    assert_eq!(again["cached"], false);
    assert_eq!(entity(&again["asset"]), asset);
    assert_eq!(text(&app, asset), b"TWO");
}

#[test]
fn a_newer_importer_version_imports_again() {
    let (mut app, root) = app("version");
    std::fs::write(root.join("note.txt"), "same").unwrap();
    let asset = entity(&import(&mut app, "note.txt").unwrap()["asset"]);

    let registry = app.api(importer_api::NAME).unwrap();
    register(&registry, &mut app.world, 2).unwrap();
    let again = import(&mut app, "note.txt").unwrap();
    assert_eq!(again["cached"], false);
    assert_eq!(entity(&again["asset"]), asset);
    assert_eq!(app.world.get::<Asset>(asset).unwrap().version, 2);
    assert_eq!(import(&mut app, "note.txt").unwrap()["cached"], true);
}

#[test]
fn a_failed_import_marks_the_asset_and_is_retried() {
    let (mut app, root) = app("failed");
    std::fs::write(root.join("empty.txt"), "").unwrap();
    let err = import(&mut app, "empty.txt").unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err}");
    let mut failed = vec![];
    app.world
        .query::<(Entity, &Asset)>()
        .for_each(&mut app.world, |(e, a)| failed.push((e, a.state)));
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].1, Asset::FAILED);

    std::fs::write(root.join("empty.txt"), "full").unwrap();
    let fixed = import(&mut app, "empty.txt").unwrap();
    assert_eq!(entity(&fixed["asset"]), failed[0].0);
    assert_eq!(text(&app, failed[0].0), b"FULL");
}

#[test]
fn imports_need_a_registered_extension_and_a_path_inside_the_root() {
    let (mut app, root) = app("refused");
    std::fs::write(root.join("model.xyz"), "?").unwrap();
    let unknown = import(&mut app, "model.xyz").unwrap_err();
    assert_eq!(unknown.status(), status::NOT_FOUND, "{unknown}");
    assert!(unknown.to_string().contains("txt"), "{unknown}");

    let outside = import(&mut app, "../secret.txt").unwrap_err();
    assert_eq!(outside.status(), status::INVALID, "{outside}");
    let missing = import(&mut app, "missing.txt").unwrap_err();
    assert_eq!(missing.status(), status::NOT_FOUND, "{missing}");
}

#[test]
fn source_bytes_can_be_given_instead_of_read() {
    let (mut app, _) = app("bytes");
    let out = app
        .invoke(
            "asset.import",
            json!({ "path": "inline.txt", "bytes": [104, 105] }),
        )
        .unwrap();
    assert_eq!(text(&app, entity(&out["asset"])), b"HI");
}

#[test]
fn source_bytes_can_be_given_as_a_blob_of_a_source_entity() {
    let (mut app, _) = app("source");
    let blob = app.world.register_blob(SOURCE_BLOB);
    let source = app.world.spawn_empty();
    app.world.set_blob(source, blob, b"hi".to_vec());
    let out = app
        .invoke(
            "asset.import",
            json!({ "path": "held.txt", "source": source.to_bits() }),
        )
        .unwrap();
    assert_eq!(text(&app, entity(&out["asset"])), b"HI");
    assert!(app.world.contains(source), "the caller's entity stays");

    let empty = app.world.spawn_empty();
    let err = app
        .invoke(
            "asset.import",
            json!({ "path": "none.txt", "source": empty.to_bits() }),
        )
        .unwrap_err();
    assert_eq!(err.status(), status::NOT_FOUND, "{err}");
}
