//! Residency: an import nothing uses becomes a stub after the idle time, or sooner under the RAM
//! budget, and comes back when something loads it or points a field at it. The tests move the
//! clock of `luna.resource` and never sleep.

use std::path::{Path, PathBuf};

use luna_abi::status;
use luna_app::{ApiCall, App, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Component, Entity, Registry, Symbol, component};
use luna_resource::{ResourceModule, advance_clock};
use luna_scene::{
    ASSETS, Asset, AssetId, AssetSettings, AssetsModule, Import, ImporterName, KindName, Name,
    SOURCE_BLOB, SceneModule, assets_api, importer_api,
};
use serde_json::{Value, json};

/// The text importer's payload on the asset: the source's bytes.
const TEXT: &str = "game::text";
/// The text importer's payload on each part: its word.
const WORD: &str = "game::word";
const TABLE: &str = "game.text.v1";
const MODULE: &str = "game.text_import";

component! {
    /// A part the text importer makes of each one-word line: its line number.
    #[derive(Default)]
    pub struct Line { pub number: u32 }
}

component! {
    /// How often the text importer ran, on its module's singleton.
    #[derive(Default)]
    pub struct Runs { pub n: u32 }
}

component! {
    /// Names an entity, as a game's component does.
    #[derive(Default)]
    pub struct Pointer { pub at: Option<Entity> }
}

component! {
    /// The root of a `paint` file: the texture it names.
    #[derive(Default)]
    pub struct Paint { pub texture: Option<Entity> }
}

fn blob<'w>(w: &'w Registry, e: Entity, name: &str) -> Option<&'w [u8]> {
    w.blob(e, w.blob_id(name)?)
}

/// Imports text: the source's bytes as blob `TEXT` on the asset, and each one-word line as a
/// part named by the word, with `Line` and the word as blob `WORD`. Refuses an empty source.
fn import_text(call: &mut ApiCall) -> i32 {
    let Ok(input) = call.input::<Import>() else {
        return status::INVALID;
    };
    let Some(w) = call.registry.write() else {
        return status::WRONG_PHASE;
    };
    let bytes = blob(w, input.source.unwrap(), SOURCE_BLOB).unwrap().to_vec();
    if bytes.is_empty() {
        return status::INVALID;
    }
    let runs = w.find_singleton(MODULE).unwrap();
    w.get_mut::<Runs>(runs).unwrap().n += 1;
    let asset = input.asset.unwrap();
    let (text, word) = (w.register_blob(TEXT), w.register_blob(WORD));
    let lines = String::from_utf8(bytes.clone()).unwrap();
    w.set_blob(asset, text, bytes);
    for (i, l) in lines.lines().enumerate() {
        if l.is_empty() || l.contains(' ') {
            continue;
        }
        let name = w.intern(l).0;
        let part = w.spawn((Name { name }, Line { number: i as u32 }));
        w.set_blob(part, word, l.as_bytes().to_vec());
        w.attach(part, asset, None).unwrap();
    }
    status::OK
}

/// `.txt` files through `game.text`, and `paint` the data kind of `Paint`.
struct TextImporter;

impl Module for TextImporter {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(MODULE, "0.1.0")
            .provides_api(TABLE, 0)
            .uses_api(importer_api::NAME, 0)
            .uses_api(assets_api::NAME, 0)
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let layout = r#"{ "name": "luna-scene::Import", "size": 24, "align": 8, "fields": [
            { "name": "asset", "offset": 0, "kind": "entity" },
            { "name": "source", "offset": 8, "kind": "entity" },
            { "name": "settings", "offset": 16, "kind": "entity" } ] }"#;
        let empty = r#"{ "name": "luna-scene::Empty", "size": 0, "align": 1, "fields": [] }"#;
        let table = format!(
            r#"{{ "api": {{ "name": "{TABLE}", "minor": 0 }}, "functions": [
                {{ "name": "import", "since": 0, "thread": "exclusive", "input": {layout}, "output": {empty} }} ] }}"#
        );
        ctx.provide_api(&table, import_text)?;
        let w = ctx.registry();
        w.register_blob(TEXT);
        w.register_blob(WORD);
        w.register::<Line>();
        w.register::<Runs>();
        w.register::<Pointer>();
        w.register::<Paint>();
        let runs = ctx.singleton();
        ctx.registry().insert(runs, (Runs::default(),));
        let assets = ctx.api(assets_api::NAME)?;
        let w = ctx.registry();
        let kind = KindName {
            kind: w.intern("paint").0,
            component: w.intern(Paint::NAME).0,
        };
        assets_api::register_kind(&assets, w, &kind).unwrap();
        let importers = ctx.api(importer_api::NAME)?;
        let w = ctx.registry();
        let name = ImporterName {
            extension: w.intern("txt").0,
            importer: w.intern(TABLE).0,
            version: 1,
            settings: u32::MAX,
        };
        importer_api::register(&importers, w, &name)
            .map(drop)
            .map_err(|s| ModuleError::Failed(format!("register failed: {s}")))
    }
}

/// A fresh project named after `test` holding `files`.
fn project(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("residency-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    for (path, text) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    root
}

/// An App over the project at `root` with the text importer and the clock of `luna.resource`;
/// the watch system is off, so files change only where a test says so.
fn app(root: &Path) -> App {
    let mut app = App::new();
    app.add_module(ResourceModule::default()).unwrap();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(TextImporter).unwrap();
    settings(&mut app).watch_ms = 0;
    app
}

fn settings(app: &mut App) -> &mut AssetSettings {
    let s = app.registry.find_singleton(ASSETS).unwrap();
    app.registry.get_mut::<AssetSettings>(s).unwrap()
}

/// Moves the clock `ms` ahead and runs a frame, which sweeps once `sweep_ms` (1000) passed since
/// the last sweep.
fn after(app: &mut App, ms: u64) {
    advance_clock(&app.registry, ms);
    app.update();
}

fn load(app: &mut App, path: &str) -> Entity {
    luna_scene::load_path(&mut app.registry, path).unwrap()
}

fn state(app: &App, asset: Entity) -> u32 {
    app.registry.get::<Asset>(asset).unwrap().state
}

fn text(app: &App, asset: Entity) -> Option<String> {
    blob(&app.registry, asset, TEXT).map(|b| String::from_utf8(b.to_vec()).unwrap())
}

/// The part of `asset` named `name`.
fn part(app: &App, asset: Entity, name: &str) -> Entity {
    let w = &app.registry;
    let named = |&c: &Entity| {
        let n = w.get::<Name>(c).map(|n| n.name);
        n.and_then(|n| w.symbol_name(Symbol(n))) == Some(name)
    };
    w.children(asset).find(named).unwrap()
}

#[test]
fn an_import_nothing_names_becomes_a_stub_after_the_idle_time() {
    let root = project("idle", &[("a.txt", "hello\nfine day")]);
    let mut app = app(&root);
    let a = load(&mut app, "a.txt");
    let hello = part(&app, a, "hello");
    let id = *app.registry.get::<AssetId>(a).unwrap();

    after(&mut app, 9_000);
    assert_eq!(state(&app, a), Asset::READY, "before the idle time");
    assert_eq!(text(&app, a).as_deref(), Some("hello\nfine day"));

    after(&mut app, 1_000);
    assert_eq!(state(&app, a), Asset::UNLOADED);
    assert_eq!(text(&app, a), None, "the payload goes");
    assert_eq!(
        blob(&app.registry, hello, WORD),
        None,
        "from every entity of the tree"
    );
    assert_eq!(app.registry.get::<AssetId>(a), Some(&id));
    assert_eq!(app.registry.get::<Line>(hello), Some(&Line { number: 0 }));
    assert_eq!(part(&app, a, "hello"), hello, "the parts keep their names");
    assert_eq!(
        luna_scene::find_path(&app.registry, "a.txt"),
        Some(a),
        "the stub is still the asset"
    );
}
