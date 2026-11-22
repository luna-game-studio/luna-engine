//! The import pipeline: descriptions beside sources, importers with settings and dependency
//! scans, the import cache, entries over the importer's output, reimport and the watch system.

use std::path::{Path, PathBuf};

use luna_abi::status;
use luna_app::{ApiCall, App, CapError, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Component, Entity, Registry, Symbol, component};
use luna_scene::{
    ASSETS, Asset, AssetId, AssetSettings, AssetsModule, DEPS_BLOB, Import, ImporterName, KindName,
    Name, SOURCE_BLOB, SceneModule, assets_api, importer_api,
};
use serde_json::{Value, json};

const TEXT: &str = "game::text";
const TABLE: &str = "game.text.v1";
const SHOUT: &str = "game.shout.v1";
const MODULE: &str = "game.text_import";

component! {
    /// The text importer's settings.
    pub struct TextImport { pub upper: bool, pub repeat: u32, pub limit: u32 }
}

impl Default for TextImport {
    fn default() -> Self {
        TextImport {
            upper: false,
            repeat: 1,
            limit: 0,
        }
    }
}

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
    #[derive(Default)]
    pub struct Pointer { pub at: Option<Entity> }
}

fn layout(name: &str) -> String {
    format!(
        r#"{{ "name": "{name}", "size": 24, "align": 8, "fields": [
            {{ "name": "asset", "offset": 0, "kind": "entity" }},
            {{ "name": "source", "offset": 8, "kind": "entity" }},
            {{ "name": "settings", "offset": 16, "kind": "entity" }} ] }}"#
    )
}

fn table(name: &str, scan: bool) -> String {
    let empty = r#"{ "name": "luna-scene::Empty", "size": 0, "align": 1, "fields": [] }"#;
    let import = layout("luna-scene::Import");
    let mut functions = vec![format!(
        r#"{{ "name": "import", "since": 0, "thread": "exclusive", "input": {import}, "output": {empty} }}"#
    )];
    if scan {
        functions.push(format!(
            r#"{{ "name": "scan", "since": 0, "thread": "exclusive", "input": {import}, "output": {empty} }}"#
        ));
    }
    format!(
        r#"{{ "api": {{ "name": "{name}", "minor": 0 }}, "functions": [{}] }}"#,
        functions.join(",")
    )
}

fn blob<'w>(w: &'w Registry, e: Entity, name: &str) -> Option<&'w [u8]> {
    w.blob(e, w.blob_id(name)?)
}

/// Imports text: the source with the text of its dependencies before it (a `file` dependency's
/// bytes, an `asset` dependency's imported text), upper-cased when `upper`, `repeat` times, as
/// blob `game::text`; the settings it got as a component; each one-word line as a part with
/// `Line`. Its scan lists `include <path>` lines as files and `asset <path>` lines as assets.
/// Refuses an empty source.
fn import_text(call: &mut ApiCall) -> i32 {
    let Ok(input) = call.input::<Import>() else {
        return status::INVALID;
    };
    let Some(w) = call.registry.write() else {
        return status::WRONG_PHASE;
    };
    let source = input.source.unwrap();
    let own = blob(w, source, SOURCE_BLOB).unwrap().to_vec();
    let lines = String::from_utf8(own.clone()).unwrap();
    if call.entry == 1 {
        let deps: Vec<String> = lines
            .lines()
            .filter_map(|l| match l.split_once(' ') {
                Some(("include", p)) => Some(format!("file {p}")),
                Some(("asset", p)) => Some(format!("asset {p}")),
                _ => None,
            })
            .collect();
        let id = w.register_blob(DEPS_BLOB);
        w.set_blob(source, id, deps.join("\n").into_bytes());
        return status::OK;
    }
    if own.is_empty() {
        return status::INVALID;
    }
    let runs = w.find_singleton(MODULE).unwrap();
    w.get_mut::<Runs>(runs).unwrap().n += 1;
    let mut text = Vec::new();
    for dep in w.children(source).collect::<Vec<_>>() {
        let held = blob(w, dep, SOURCE_BLOB).or_else(|| blob(w, dep, TEXT));
        text.extend_from_slice(held.unwrap());
    }
    text.extend_from_slice(&own);
    let settings = *w.get::<TextImport>(input.settings.unwrap()).unwrap();
    if settings.upper {
        text.make_ascii_uppercase();
    }
    let asset = input.asset.unwrap();
    let id = w.register_blob(TEXT);
    w.set_blob(asset, id, text.repeat(settings.repeat as usize));
    w.insert(asset, (settings,));
    for (i, word) in lines.lines().enumerate() {
        if word.is_empty() || word.contains(' ') {
            continue;
        }
        let name = w.intern(word).0;
        let part = w.spawn((Name { name }, Line { number: i as u32 }));
        w.attach(part, asset, None).unwrap();
    }
    status::OK
}

/// `.txt` files through `game.text` (with settings and a scan), and `game.shout`, registered
/// later for `.txt` too, which writes `SHOUT`.
struct TextImporter;

impl Module for TextImporter {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(MODULE, "0.1.0")
            .provides_api(TABLE, 0)
            .provides_api(SHOUT, 0)
            .uses_api(importer_api::NAME, 0)
            .uses_api(assets_api::NAME, 0)
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide(
            luna_app::ApiDesc::parse(&table(TABLE, true)).map_err(ModuleError::Failed)?,
            import_text,
        )?;
        ctx.provide(
            luna_app::ApiDesc::parse(&table(SHOUT, false)).map_err(ModuleError::Failed)?,
            |call| {
                let asset = call.input::<Import>().unwrap().asset.unwrap();
                let w = call.registry.write().unwrap();
                let id = w.register_blob(TEXT);
                w.set_blob(asset, id, b"SHOUT".to_vec());
                status::OK
            },
        )?;
        let w = ctx.registry();
        w.register_blob(TEXT);
        w.register::<TextImport>();
        w.register::<Line>();
        w.register::<Runs>();
        w.register::<Pointer>();
        let runs = ctx.singleton();
        ctx.registry().insert(runs, (Runs::default(),));
        let assets = ctx.api(assets_api::NAME)?;
        let w = ctx.registry();
        let kind = KindName {
            kind: w.intern("line").0,
            component: w.intern(Line::NAME).0,
        };
        assets_api::register_kind(&assets, w, &kind).unwrap();
        register(ctx, TABLE, 1, Some(TextImport::NAME))
    }
}

fn register(
    ctx: &mut ModuleContext,
    table: &str,
    version: u32,
    settings: Option<&str>,
) -> Result<(), ModuleError> {
    let importers = ctx.api(importer_api::NAME)?;
    register_in(&importers, ctx.registry(), table, version, settings)
}

fn register_in(
    importers: &luna_app::Api,
    w: &mut Registry,
    table: &str,
    version: u32,
    settings: Option<&str>,
) -> Result<(), ModuleError> {
    let name = ImporterName {
        extension: w.intern("txt").0,
        importer: w.intern(table).0,
        version,
        settings: settings.map_or(u32::MAX, |s| w.intern(s).0),
    };
    importer_api::register(importers, w, &name)
        .map(|_| ())
        .map_err(|s| ModuleError::Failed(format!("register failed: {s}")))
}

/// A fresh project named after `test` holding `files`.
fn project(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("assets-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    write(&root, files);
    root
}

fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
}

/// An App over the project at `root` with the text importers.
fn app(root: &Path) -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(TextImporter).unwrap();
    app
}

fn import(app: &mut App, path: &str) -> Result<Value, CapError> {
    app.invoke("asset.import", json!({ "path": path }))
}

fn entity(v: &Value) -> Entity {
    Entity::from_bits(v.as_u64().unwrap()).unwrap()
}

fn text(app: &App, asset: Entity) -> String {
    String::from_utf8(blob(&app.registry, asset, TEXT).unwrap().to_vec()).unwrap()
}

fn runs(app: &App) -> u32 {
    let s = app.registry.find_singleton(MODULE).unwrap();
    app.registry.get::<Runs>(s).unwrap().n
}

/// The parts below `asset`: name and line number.
fn parts(app: &App, asset: Entity) -> Vec<(String, u32)> {
    let w = &app.registry;
    w.children(asset)
        .map(|c| {
            let name = w.symbol_name(Symbol(w.get::<Name>(c).unwrap().name));
            (name.unwrap().to_string(), w.get::<Line>(c).unwrap().number)
        })
        .collect()
}

fn read(root: &Path, path: &str) -> String {
    std::fs::read_to_string(root.join(path)).unwrap()
}

/// An import description of `game.text` with id `id`, then `rest`.
fn description(id: &str, rest: &str) -> String {
    format!("[import]\nid = \"{id}\"\nimporter = \"game.text\"\n{rest}")
}

/// The settings the asset `path` was imported with.
fn settings_of(app: &mut App, path: &str) -> TextImport {
    let asset = entity(&import(app, path).unwrap()["asset"]);
    *app.registry.get::<TextImport>(asset).unwrap()
}

#[test]
fn a_description_names_the_asset_id_and_importer() {
    let root = project(
        "described",
        &[
            ("hello.txt", "hello"),
            ("hello.txt.import", &description("w84e430t70", "")),
            ("bye.txt", "bye"),
            ("prepared.line", "[line]\nLine = {}\n"),
            ("prepared.line.import", &description("7n6g68cgg2", "")),
        ],
    );
    let mut app = app(&root);
    let importers = app.api(importer_api::NAME).unwrap();
    register_in(&importers, &mut app.registry, SHOUT, 1, None).unwrap();

    let out = import(&mut app, "hello.txt").unwrap();
    assert_eq!(out["id"], "w84e430t70");
    let asset = entity(&out["asset"]);
    assert_eq!(
        text(&app, asset),
        "hello",
        "the importer the description names"
    );
    let importer = app.registry.get::<Asset>(asset).unwrap().importer;
    assert_eq!(app.registry.symbol_name(Symbol(importer)), Some(TABLE));
    assert_eq!(
        luna_scene::find_path(&app.registry, "hello.txt"),
        Some(asset)
    );

    let other = json!({ "path": "hello.txt", "id": "7n6g68cgg2" });
    let err = app.invoke("asset.import", other).unwrap_err();
    assert_eq!(err.status(), status::CONFLICT, "{err}");

    let bye = entity(&import(&mut app, "bye.txt").unwrap()["asset"]);
    assert_eq!(
        text(&app, bye),
        "SHOUT",
        "a new description takes the latest importer"
    );
    assert!(read(&root, "bye.txt.import").contains("importer = \"game.shout\"\n"));

    let none = "[import]\nid = \"w84e430t70\"\nimporter = \"game.none\"\n";
    write(&root, &[("hello.txt.import", none)]);
    let err = import(&mut app, "hello.txt").unwrap_err();
    assert_eq!(err.status(), status::NOT_FOUND, "{err}");
    assert!(err.to_string().contains("game.none"), "{err}");

    let err = app
        .invoke(
            "asset.import",
            json!({ "path": "prepared.line", "bytes": [97], "force": true }),
        )
        .unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err}");
    assert_eq!(
        luna_scene::importer_name(&app.registry, "prepared.line"),
        None
    );
}

#[test]
fn a_missing_description_is_created_with_its_id_and_importer() {
    let root = project("undescribed", &[("notes/a.txt", "a")]);
    let out = import(&mut app(&root), "notes/a.txt").unwrap();
    let id = out["id"].as_str().unwrap();
    assert_eq!(
        read(&root, "notes/a.txt.import"),
        format!("[import]\nid = \"{id}\"\nimporter = \"game.text\"\n")
    );
    let again = import(&mut app(&root), "notes/a.txt").unwrap();
    assert_eq!(again["id"], id, "a new session reads the description");

    let given = json!({ "path": "b.txt", "bytes": [98], "id": "7n6g68cgg2" });
    let mut app = app(&root);
    assert_eq!(
        app.invoke("asset.import", given).unwrap()["id"],
        "7n6g68cgg2"
    );
    assert!(read(&root, "b.txt.import").starts_with("[import]\nid = \"7n6g68cgg2\"\n"));
    let id = luna_data::AssetId::parse("7n6g68cgg2").unwrap().bits();
    assert_eq!(
        luna_scene::asset_path(&app.registry, id),
        Some("b.txt".into())
    );
}

/// An App over the project at `root` with the text importers, the project file `project` and
/// the feature tags `tags` added to the built-in ones.
fn app_with_project(root: &Path, project: &str, tags: &[&str]) -> App {
    let mut app = App::new();
    app.add_tags(tags);
    app.add_module(SceneModule).unwrap();
    let project = luna_data::toml::parse(project).unwrap();
    let assets = AssetsModule::new(root.to_str().unwrap()).with_project(project);
    app.add_module(assets).unwrap();
    app.add_module(TextImporter).unwrap();
    app
}

#[test]
fn import_settings_merge_from_defaults_project_preset_and_description_in_that_order() {
    let root = project(
        "settings-order",
        &[
            ("a.txt", "ab"),
            ("b.txt", "ab"),
            (
                "presets/twice.preset",
                "[preset]\nid = \"6x7v05xdyj\"\nimporter = \"game.text\"\n\
                 TextImport = { repeat = 2, limit = 3 }\n",
            ),
            (
                "a.txt.import",
                &description(
                    "2jcsb9g1a3",
                    "preset = \"@presets/twice.preset#6x7v05xdyj\"\nTextImport.limit = 4\n",
                ),
            ),
            ("b.txt.import", &description("3k4m5n6p7q", "")),
        ],
    );
    let project = "[project]\nname = \"defaults\"\n\n\
                   [importer.\"game.text\"]\nTextImport.upper = true\nTextImport.repeat = 5\n";
    let mut app = app_with_project(&root, project, &[]);
    let expected = TextImport {
        upper: true,
        repeat: 2,
        limit: 4,
    };
    assert_eq!(
        settings_of(&mut app, "a.txt"),
        expected,
        "the project's upper, the preset's repeat, the description's limit"
    );
    let expected = TextImport {
        upper: true,
        repeat: 5,
        limit: 0,
    };
    assert_eq!(
        settings_of(&mut app, "b.txt"),
        expected,
        "the project's over the component's default"
    );
    assert_eq!(
        text(&app, luna_scene::find_path(&app.registry, "a.txt").unwrap()),
        "ABAB"
    );
}

#[test]
fn a_when_web_override_in_a_description_applies_only_with_the_web_tag() {
    let root = project(
        "when-web",
        &[
            ("a.txt", "ab"),
            (
                "a.txt.import",
                &description(
                    "2jcsb9g1a3",
                    "TextImport = { repeat = 2 }\n\n[import.when.web]\nTextImport = { repeat = 3 }\n",
                ),
            ),
        ],
    );
    let native = settings_of(&mut app_with_project(&root, "[project]\n", &[]), "a.txt");
    assert_eq!(native.repeat, 2);
    let web = settings_of(
        &mut app_with_project(&root, "[project]\n", &["web"]),
        "a.txt",
    );
    assert_eq!(web.repeat, 3);
}

#[test]
fn a_preset_s_when_tables_resolve_before_the_description_s() {
    let root = project(
        "when-preset",
        &[
            ("a.txt", "ab"),
            (
                "presets/p.preset",
                "[preset]\nid = \"6x7v05xdyj\"\nimporter = \"game.text\"\nTextImport = { repeat = 2 }\n\n\
                 [preset.when.web]\nTextImport = { repeat = 9, upper = true }\n",
            ),
            (
                "a.txt.import",
                &description(
                    "2jcsb9g1a3",
                    "preset = \"@presets/p.preset#6x7v05xdyj\"\nTextImport = { repeat = 4 }\n",
                ),
            ),
        ],
    );
    let web = settings_of(
        &mut app_with_project(&root, "[project]\n", &["web"]),
        "a.txt",
    );
    let expected = TextImport {
        upper: true,
        repeat: 4,
        limit: 0,
    };
    assert_eq!(
        web, expected,
        "the preset's web override, then the description's repeat over it"
    );
    let native = settings_of(&mut app_with_project(&root, "[project]\n", &[]), "a.txt");
    assert!(!native.upper && native.repeat == 4, "{native:?}");
}

#[test]
fn a_setting_outside_the_settings_component_is_an_error_naming_it() {
    let root = project(
        "outside",
        &[
            ("a.txt", "ab"),
            (
                "a.txt.import",
                &description(
                    "2jcsb9g1a3",
                    "TextImport = { upper = true }\nLine = { number = 1 }\n",
                ),
            ),
        ],
    );
    let err = import(&mut app(&root), "a.txt").unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err}");
    let message = err.to_string();
    assert!(message.contains("a.txt.import:5:1:"), "{message}");
    assert!(
        message.contains("`Line`") && message.contains(TextImport::NAME),
        "{message}"
    );
}

#[test]
fn a_description_s_error_names_its_file_line_and_column() {
    let root = project(
        "description-errors",
        &[
            ("a.txt", "ab"),
            (
                "presets/p.preset",
                "[preset]\nid = \"6x7v05xdyj\"\nimporter = \"game.text\"\nTextImport = { uper = true }\n",
            ),
        ],
    );
    let mut app = app(&root);
    let field = description("2jcsb9g1a3", "TextImport = { loud = 1 }\n");
    write(&root, &[("a.txt.import", &field)]);
    let err = import(&mut app, "a.txt").unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err}");
    assert!(err.to_string().contains("a.txt.import:4:16:"), "{err}");
    assert!(err.to_string().contains("loud"), "{err}");

    let syntax = description("2jcsb9g1a3", "TextImport = { repeat = }\n");
    write(&root, &[("a.txt.import", &syntax)]);
    let err = import(&mut app, "a.txt").unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err}");
    assert!(err.to_string().contains("a.txt.import:4:"), "{err}");

    let preset = description("2jcsb9g1a3", "preset = \"@presets/p.preset#6x7v05xdyj\"\n");
    write(&root, &[("a.txt.import", &preset)]);
    let err = import(&mut app, "a.txt").unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err}");
    assert!(
        err.to_string().contains("presets/p.preset:4:16:"),
        "the preset's own file: {err}"
    );
}

#[test]
fn when_overrides_follow_the_active_tags() {
    let root = project(
        "when-tags",
        &[
            ("a.txt", "ab"),
            (
                "presets/p.preset",
                "[preset]\nid = \"6x7v05xdyj\"\nimporter = \"game.text\"\nTextImport.repeat = 1\n\n\
                 [preset.when.loud]\nTextImport.repeat = 2\n\n\
                 [preset.when.\"loud+native\"]\nTextImport.repeat = 3\n\n\
                 [preset.when.quiet]\nTextImport.repeat = 9\n",
            ),
            (
                "a.txt.import",
                &description(
                    "2jcsb9g1a3",
                    "preset = \"@presets/p.preset#6x7v05xdyj\"\n\n\
                     [import.when.loud]\nTextImport.upper = true\n\n\
                     [import.when.quiet]\nTextImport.upper = false\n",
                ),
            ),
        ],
    );
    let project = "[project]\nname = \"when\"\n\n\
                   [importer.\"game.text\"]\nTextImport.limit = 1\n\n[importer.\"game.text\".when.loud]\nTextImport.limit = 2\n\n\
                   [importer.\"game.text\".when.\"loud+native\"]\nTextImport.limit = 3\n\n[importer.\"game.text\".when.web]\nTextImport.limit = 4\n\n\
                   [singleton.\"game.text_import\"]\nRuns.n = 10\n\n[singleton.\"game.text_import\".when.loud]\nRuns.n = 20\n";
    let mut app = app_with_project(&root, project, &["loud"]);
    assert!(app.tags().iter().any(|t| t == "loud"), "{:?}", app.tags());
    assert!(app.tags().iter().any(|t| t == "native"), "{:?}", app.tags());
    assert_eq!(luna_app::tags(&app.registry), app.tags());
    assert_eq!(runs(&app), 20);
    let a = entity(&import(&mut app, "a.txt").unwrap()["asset"]);
    let expected = TextImport {
        upper: true,
        repeat: 3,
        limit: 3,
    };
    assert_eq!(*app.registry.get::<TextImport>(a).unwrap(), expected);

    let manifest = "[module]\nname = \"game.m\"\nversion = \"0.1.0\"\n\n\
                    [module.when.loud]\nversion = \"0.2.0\"\n\n\
                    [module.when.quiet]\nversion = \"0.3.0\"\n";
    let m = ModuleManifest::from_text(manifest, &app.tags()).unwrap();
    assert_eq!(m.version, "0.2.0");
}

#[test]
fn project_importer_tables_are_the_import_defaults_with_their_when_tables() {
    let root = project(
        "project-importer",
        &[
            ("a.txt", "ab"),
            ("a.txt.import", &description("2jcsb9g1a3", "")),
        ],
    );
    let project = "[project]\nname = \"defaults\"\n\n\
                   [importer.\"game.text\"]\nTextImport = { repeat = 2 }\n\n\
                   [importer.\"game.text\".when.web]\nTextImport = { repeat = 3, upper = true }\n";
    let native = settings_of(&mut app_with_project(&root, project, &[]), "a.txt");
    assert_eq!((native.repeat, native.upper), (2, false));
    let web = settings_of(&mut app_with_project(&root, project, &["web"]), "a.txt");
    assert_eq!((web.repeat, web.upper), (3, true));

    // An error in them names the project file, its line and its column.
    let bad = "[project]\nname = \"bad\"\n\n[importer.\"game.text\"]\nTextImport = { loud = 1 }\n";
    let err = import(&mut app_with_project(&root, bad, &[]), "a.txt").unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err}");
    assert!(err.to_string().contains("luna.project:5:16:"), "{err}");
}

#[test]
fn singleton_tables_reach_the_module_singletons_when_they_load() {
    let root = project("singletons", &[]);
    let project = "[project]\nname = \"singletons\"\n\n\
                   [singleton.\"luna.assets\"]\nAssetSettings.watch_ms = 0\n\n\
                   [singleton.\"game.text_import\"]\nRuns.n = 7\n";
    let mut app = app_with_project(&root, project, &[]);
    let assets = app.registry.find_singleton(ASSETS).unwrap();
    assert_eq!(
        app.registry.get::<AssetSettings>(assets).unwrap().watch_ms,
        0
    );
    assert_eq!(runs(&app), 7);

    // Loading again writes them again.
    let s = app.registry.find_singleton(MODULE).unwrap();
    app.registry.get_mut::<Runs>(s).unwrap().n = 1;
    app.reload_module(MODULE).unwrap();
    assert_eq!(runs(&app), 7);

    // A line naming no field of the component leaves the singleton as it was.
    let bad = "[project]\nname = \"bad\"\n\n[singleton.\"game.text_import\"]\nRuns.m = 7\n";
    let app = app_with_project(&root, bad, &[]);
    assert_eq!(runs(&app), 0);
}

#[test]
fn a_cache_hit_runs_no_importer_and_gives_the_same_entities() {
    let root = project("cache", &[("a.txt", "hello\nbye")]);
    let mut first = app(&root);
    let a = entity(&import(&mut first, "a.txt").unwrap()["asset"]);
    assert_eq!(runs(&first), 1);
    let id = first.registry.get::<AssetId>(a).unwrap().to_string();
    assert!(
        root.join(format!(".luna-cache/imports/{id}.scene"))
            .is_file()
    );

    let mut second = app(&root);
    let out = import(&mut second, "a.txt").unwrap();
    assert_eq!((runs(&second), &out["cached"]), (0, &json!(true)));
    let b = entity(&out["asset"]);
    assert_eq!(text(&second, b), text(&first, a));
    assert_eq!(parts(&second, b), parts(&first, a));
    assert_eq!(
        second.registry.get::<Asset>(b),
        first.registry.get::<Asset>(a)
    );
    assert_eq!(import(&mut second, "a.txt").unwrap()["cached"], true);
    assert_eq!(runs(&second), 0);
}

#[test]
fn an_asset_that_is_current_is_not_imported_again_when_its_cache_entry_is_gone() {
    let root = project("current", &[("a.txt", "hello\nbye")]);
    let mut app = app(&root);
    let a = entity(&import(&mut app, "a.txt").unwrap()["asset"]);
    assert_eq!(runs(&app), 1);
    std::fs::remove_dir_all(root.join(".luna-cache/imports")).unwrap();

    let out = import(&mut app, "a.txt").unwrap();
    assert_eq!((entity(&out["asset"]), &out["cached"]), (a, &json!(true)));
    assert_eq!(runs(&app), 1, "the Registry holds this import already");
    assert!(
        !root.join(".luna-cache/imports").exists(),
        "nothing was imported, so nothing was cached"
    );
}

#[test]
fn changing_the_source_settings_importer_version_or_a_dependency_imports_again_into_the_same_entity()
 {
    let root = project("changes", &[("a.txt", "x\ninclude b.txt"), ("b.txt", "b")]);
    let mut app = app(&root);
    let asset = entity(&import(&mut app, "a.txt").unwrap()["asset"]);
    let again = |app: &mut App, n: u32| {
        let out = import(app, "a.txt").unwrap();
        assert_eq!(entity(&out["asset"]), asset);
        assert_eq!(runs(app), n);
    };
    again(&mut app, 1);
    write(&root, &[("a.txt", "y\ninclude b.txt")]);
    again(&mut app, 2);
    let description = read(&root, "a.txt.import");
    write(
        &root,
        &[(
            "a.txt.import",
            &format!("{description}TextImport.repeat = 2\n"),
        )],
    );
    again(&mut app, 3);
    let importers = app.api(importer_api::NAME).unwrap();
    register_in(
        &importers,
        &mut app.registry,
        TABLE,
        2,
        Some(TextImport::NAME),
    )
    .unwrap();
    again(&mut app, 4);
    assert_eq!(app.registry.get::<Asset>(asset).unwrap().version, 2);
    write(&root, &[("b.txt", "c")]);
    again(&mut app, 5);
    assert_eq!(text(&app, asset), "cy\ninclude b.txtcy\ninclude b.txt");
    again(&mut app, 5);
}

#[test]
fn a_failed_import_is_marked_and_retried() {
    let root = project("failed", &[("empty.txt", "")]);
    let mut app = app(&root);
    let err = import(&mut app, "empty.txt").unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err}");
    let mut failed = vec![];
    app.registry
        .query::<(Entity, &Asset)>()
        .for_each(&mut app.registry, |(e, a)| failed.push((e, a.state)));
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].1, Asset::FAILED);
    let list = app.invoke("asset.list", json!({})).unwrap();
    assert_eq!(list[0]["state"], "failed");
    assert_eq!(
        import(&mut app, "empty.txt").unwrap_err().status(),
        status::INVALID
    );

    std::fs::write(root.join("empty.txt"), "full").unwrap();
    let fixed = import(&mut app, "empty.txt").unwrap();
    assert_eq!(entity(&fixed["asset"]), failed[0].0);
    assert_eq!(text(&app, failed[0].0), "full");
    let state = app.registry.get::<Asset>(failed[0].0).unwrap().state;
    assert_eq!(state, Asset::READY);
}

#[test]
fn a_crash_between_writing_and_renaming_leaves_no_cache_entry() {
    let root = project("crash", &[("a.txt", "a")]);
    let id = import(&mut app(&root), "a.txt").unwrap()["id"].clone();
    let imports = root.join(".luna-cache/imports");
    let entry = imports.join(format!("{}.scene", id.as_str().unwrap()));
    let names = || -> Vec<String> {
        let read = std::fs::read_dir(&imports).unwrap().flatten();
        read.map(|f| f.file_name().to_string_lossy().into_owned())
            .collect()
    };
    assert_eq!(names().len(), 1, "no temporary file stays: {:?}", names());
    // The rename never happened: only the temporary file is there.
    std::fs::rename(&entry, entry.with_extension("scene.4242.0.tmp")).unwrap();

    let mut app = app(&root);
    assert_eq!(import(&mut app, "a.txt").unwrap()["cached"], false);
    assert_eq!(runs(&app), 1, "the temporary file is no cache entry");
    assert!(entry.is_file());
}

/// Imports `a.txt` of the project at `root` in `app`, imports it again after the source
/// changed, and in a new session from the cache, calling `check` on the asset each time.
fn after_every_import(root: &Path, check: impl Fn(&mut App, Entity)) {
    let mut first = app(root);
    let asset = entity(&import(&mut first, "a.txt").unwrap()["asset"]);
    check(&mut first, asset);
    let source = read(root, "a.txt");
    write(root, &[("a.txt", &format!("{source}\nnew"))]);
    let again = entity(&import(&mut first, "a.txt").unwrap()["asset"]);
    assert_eq!(again, asset, "imported again into the same entity");
    assert_eq!(runs(&first), 2);
    check(&mut first, asset);

    let mut second = app(root);
    let cached = entity(&import(&mut second, "a.txt").unwrap()["asset"]);
    assert_eq!(runs(&second), 0, "a cache hit");
    check(&mut second, cached);
}

#[test]
fn an_entry_overrides_a_part_after_every_import() {
    let entry = "\n[[entity]]\nname = \"root/hello\"\nLine = { number = 9 }\n";
    let root = project(
        "entry-override",
        &[
            ("a.txt", "hello\nbye"),
            ("a.txt.import", &description("w84e430t70", entry)),
        ],
    );
    after_every_import(&root, |app, asset| {
        assert_eq!(
            parts(app, asset)[..2],
            [("hello".into(), 9), ("bye".into(), 1)]
        );
    });
}

#[test]
fn a_removed_entry_drops_a_part_after_every_import() {
    let entry = "\n[[entity]]\nname = \"root/bye\"\nremoved = true\n";
    let root = project(
        "entry-removed",
        &[
            ("a.txt", "hello\nbye\nstay"),
            ("a.txt.import", &description("w84e430t70", entry)),
        ],
    );
    after_every_import(&root, |app, asset| {
        let names: Vec<String> = parts(app, asset).into_iter().map(|p| p.0).collect();
        assert!(!names.contains(&"bye".to_string()), "{names:?}");
        assert_eq!(names[..2], ["hello", "stay"]);
    });
}

#[test]
fn an_entry_with_parent_adds_an_entity_under_an_imported_part() {
    let entry = "\n[[entity]]\nname = \"extra\"\nparent = \"root/hello\"\nLine = { number = 5 }\n";
    let root = project(
        "entry-parent",
        &[
            ("a.txt", "hello\nbye"),
            ("a.txt.import", &description("w84e430t70", entry)),
        ],
    );
    after_every_import(&root, |app, asset| {
        let hello = app.registry.children(asset).next().unwrap();
        assert_eq!(parts(app, hello), [("extra".into(), 5)]);
    });
}

#[test]
fn a_use_entry_replaces_a_part_and_references_to_the_part_reach_the_asset() {
    let extracted = "# Tuned by hand.\n[line]\nid = \"shjzn0f7en\"\nLine = { number = 42 }\n";
    let entry = "\n[[entity]]\nname = \"root/hello\"\nuse = \"@lines/hello.line#shjzn0f7en\"\n";
    let root = project(
        "use",
        &[
            ("a.txt", "hello\nbye"),
            ("a.txt.import", &description("w84e430t70", entry)),
            ("lines/hello.line", extracted),
        ],
    );
    let mut app = app(&root);
    let asset = entity(&import(&mut app, "a.txt").unwrap()["asset"]);
    assert_eq!(parts(&app, asset), [("bye".into(), 1)]);
    let scene = json!({ "scene": {},
                        "entity": [{ "name": "p", "Pointer": { "at": "@a.txt#w84e430t70:hello" } }] });
    let out = app.invoke("scene.load", json!({ "scene": scene })).unwrap();
    let p = app.registry.children(entity(&out["root"])).next().unwrap();
    let at = app.registry.get::<Pointer>(p).unwrap().at.unwrap();
    assert_eq!(app.registry.get::<Line>(at).unwrap().number, 42);
    assert_eq!(
        luna_scene::find_path(&app.registry, "lines/hello.line"),
        Some(at)
    );

    let forced = json!({ "path": "a.txt", "force": true });
    assert_eq!(app.invoke("asset.import", forced).unwrap()["cached"], false);
    assert_eq!(runs(&app), 2);
    assert_eq!(parts(&app, asset), [("bye".into(), 1)]);
    assert_eq!(read(&root, "lines/hello.line"), extracted);
}

#[test]
fn when_tables_in_an_entry_are_refused() {
    let entry = "\n[[entity]]\nname = \"root/hello\"\nLine = { number = 9 }\n\n\
                 [entity.when.web]\nLine = { number = 3 }\n";
    let root = project(
        "entry-when",
        &[
            ("a.txt", "hello\nbye"),
            ("a.txt.import", &description("w84e430t70", entry)),
        ],
    );
    let err = import(&mut app(&root), "a.txt").unwrap_err();
    assert_eq!(err.status(), status::INVALID, "{err}");
    let message = err.to_string();
    assert!(message.contains("a.txt.import:9:"), "{message}");
    assert!(message.contains("`when`"), "{message}");
}

#[test]
fn a_comment_or_layout_change_in_a_description_does_not_reimport() {
    let plain = description(
        "w84e430t70",
        "TextImport = { repeat = 2, upper = true }\n\n[[entity]]\nname = \"root/hello\"\nLine = { number = 9 }\n",
    );
    let root = project(
        "comment",
        &[("a.txt", "hello\nbye"), ("a.txt.import", &plain)],
    );
    let mut app = app(&root);
    let asset = entity(&import(&mut app, "a.txt").unwrap()["asset"]);
    let key = app.registry.get::<Asset>(asset).unwrap().key;

    let commented = "# The greeting, imported twice.\n[import]\nimporter = \"game.text\" # the text importer\n\
                     id = \"w84e430t70\"\nTextImport.upper = true\nTextImport.repeat = 2\n\n\
                     # The first line, renumbered.\n[[entity]]\nLine.number = 9\nname = \"root/hello\"\n";
    write(&root, &[("a.txt.import", commented)]);
    let out = import(&mut app, "a.txt").unwrap();
    assert_eq!(out["cached"], true, "{out}");
    assert_eq!(runs(&app), 1, "nothing was imported again");
    assert_eq!(app.registry.get::<Asset>(asset).unwrap().key, key);

    let changed = commented.replace("Line.number = 9", "Line.number = 8");
    write(&root, &[("a.txt.import", &changed)]);
    import(&mut app, "a.txt").unwrap();
    assert_ne!(
        app.registry.get::<Asset>(asset).unwrap().key,
        key,
        "an entry's value is part of the asset's key"
    );
    assert_eq!(parts(&app, asset)[0], ("hello".into(), 8));
}

#[test]
fn extraction_appends_a_use_entry_and_leaves_the_rest_of_the_file_byte_for_byte() {
    let body = "# The greeting.\n[import]\nid = \"w84e430t70\" # kept\nimporter = \"game.text\"\n\
                TextImport.repeat = 1 # once\n\n# The first line.\n[[entity]]\nname = \"root/hello\"\n\
                Line = { number = 9 }\n";
    let before = format!("{body}# The end.\n");
    let root = project(
        "extract",
        &[("a.txt", "hello\nbye"), ("a.txt.import", &before)],
    );
    let mut app = app(&root);
    let asset = entity(&import(&mut app, "a.txt").unwrap()["asset"]);
    let bye = app.registry.children(asset).nth(1).unwrap();
    let args = json!({ "entity": bye.to_bits(), "path": "lines/bye.line" });
    let made = app.invoke("asset.create", args).unwrap();
    let id = made["id"].as_str().unwrap();
    assert_eq!(
        read(&root, "a.txt.import"),
        format!(
            "{body}\n[[entity]]\nname = \"root/bye\"\nuse = \"@lines/bye.line#{id}\"\n# The end.\n"
        ),
        "the file's last comment stays last"
    );
    let extracted = entity(&made["asset"]);
    assert_eq!(app.registry.get::<Line>(extracted).unwrap().number, 1);

    let mut second = crate::app(&root);
    let asset = entity(&import(&mut second, "a.txt").unwrap()["asset"]);
    assert_eq!(
        parts(&second, asset),
        [("hello".into(), 9)],
        "the file replaces the part at every import"
    );
}

#[test]
fn scan_dependencies_reach_the_importer_and_asset_dependencies_import_first() {
    let root = project(
        "deps",
        &[
            ("main.txt", "include parts/p.txt\nasset other.txt\nmain"),
            ("parts/p.txt", "p"),
            ("other.txt", "o"),
            (
                "other.txt.import",
                &description("7n6g68cgg2", "TextImport.upper = true\n"),
            ),
        ],
    );
    let mut app = app(&root);
    let main = entity(&import(&mut app, "main.txt").unwrap()["asset"]);
    assert_eq!(
        text(&app, main),
        "pO".to_string() + "include parts/p.txt\nasset other.txt\nmain"
    );
    let other = luna_scene::find_path(&app.registry, "other.txt").expect("imported first");
    assert_eq!(text(&app, other), "O");
    assert_eq!(
        app.registry.parent(other),
        None,
        "handed back after the import"
    );
}

#[test]
fn an_asset_dependency_cycle_is_an_error_naming_its_files() {
    let root = project(
        "deps-cycle",
        &[
            ("a.txt", "asset b.txt\na"),
            ("b.txt", "asset c.txt\nb"),
            ("c.txt", "asset a.txt\nc"),
        ],
    );
    let mut app = app(&root);
    let err = import(&mut app, "a.txt").unwrap_err();
    assert!(matches!(err, CapError::InvalidArgs(_)), "{err}");
    let message = err.to_string();
    assert!(
        message.contains("a.txt -> b.txt -> c.txt -> a.txt"),
        "{message}"
    );
    std::fs::write(root.join("c.txt"), "c").unwrap();
    let a = entity(&import(&mut app, "a.txt").unwrap()["asset"]);
    assert_eq!(
        text(&app, a),
        "c".to_string() + "asset c.txt\nb" + "asset b.txt\na"
    );
}

#[test]
fn a_changed_source_is_reimported_by_the_watch_system() {
    let root = project(
        "watch",
        &[
            ("a.txt", "one"),
            (
                "lines/l.line",
                "[line]\nid = \"e4k62kd2pa\"\nLine = { number = 1 }\n",
            ),
        ],
    );
    let mut app = app(&root);
    let s = app.registry.find_singleton(ASSETS).unwrap();
    let default = if cfg!(debug_assertions) { 500 } else { 0 };
    assert_eq!(
        app.registry.get::<AssetSettings>(s).unwrap().watch_ms,
        default
    );
    app.registry.get_mut::<AssetSettings>(s).unwrap().watch_ms = 1;
    let asset = entity(&import(&mut app, "a.txt").unwrap()["asset"]);
    let line = luna_scene::load_path(&mut app.registry, "lines/l.line").unwrap();
    app.update();

    write(
        &root,
        &[
            ("a.txt", "three"),
            (
                "lines/l.line",
                "[line]\nid = \"e4k62kd2pa\"\nLine = { number = 22 }\n",
            ),
        ],
    );
    std::thread::sleep(std::time::Duration::from_millis(5));
    app.update();
    assert_eq!(text(&app, asset), "three");
    assert_eq!(
        app.registry.get::<Line>(line).unwrap().number,
        22,
        "read again in place"
    );
    assert_eq!(runs(&app), 2);
    app.update();
    assert_eq!(runs(&app), 2, "nothing changed since");
}

#[test]
fn an_import_description_save_refuses_an_external_edit_until_the_watch_reads_it() {
    let source = "a.txt";
    let path = "a.txt.import";
    let original = description("w84e430t70", "");
    let root = project(
        "save-import-description",
        &[(source, "hello"), (path, &original)],
    );
    let mut app = app(&root);
    import(&mut app, source).unwrap();

    let edited = format!("# A comment added outside the engine.\n{original}");
    write(&root, &[(path, &edited)]);
    let result = app.invoke("asset.save", json!({ "path": path, "text": original }));
    assert_eq!(std::fs::read_to_string(root.join(path)).unwrap(), edited);
    assert_eq!(result.unwrap_err().status(), status::CONFLICT);

    let assets = app.registry.find_singleton(ASSETS).unwrap();
    app.registry
        .get_mut::<AssetSettings>(assets)
        .unwrap()
        .watch_ms = 1;
    app.update();
    app.invoke("asset.save", json!({ "path": path, "text": edited }))
        .unwrap();
    assert_eq!(std::fs::read_to_string(root.join(path)).unwrap(), edited);
    assert_eq!(
        runs(&app),
        1,
        "the comment left the imported asset up to date"
    );
}

/// What the watch system costs the frame while it is off. Gated in release builds:
/// `taskset -c 0-11 cargo test --release -p luna-scene --test assets -- --ignored --nocapture`.
#[test]
#[ignore = "timing gate; run in release"]
#[allow(clippy::disallowed_methods)] // a timing gate reads the wall clock
fn the_watch_system_costs_nothing_when_off() {
    const FRAMES: u32 = 100_000;
    let frame_ns = |app: &mut App| {
        (0..7)
            .map(|_| {
                let start = std::time::Instant::now();
                for _ in 0..FRAMES {
                    app.update();
                }
                start.elapsed().as_secs_f64() * 1e9 / f64::from(FRAMES)
            })
            .fold(f64::MAX, f64::min)
    };
    let root = project("watch-cost", &[("a.txt", "a")]);
    let mut bare = App::new();
    bare.add_module(SceneModule).unwrap();
    let mut watching = app(&root);
    import(&mut watching, "a.txt").unwrap();
    let s = watching.registry.find_singleton(ASSETS).unwrap();
    let settings = watching.registry.get_mut::<AssetSettings>(s).unwrap();
    // The residency system's settled frame is its own cost; this measures the watch.
    (settings.watch_ms, settings.sweep_ms) = (0, 0);
    let (base, with) = (frame_ns(&mut bare), frame_ns(&mut watching));
    println!(
        "luna.assets.watch off: {base:.0} ns per frame without luna.assets, {with:.0} ns with it ({:.0} ns more)",
        with - base
    );
    if !cfg!(debug_assertions) {
        assert!(
            with - base <= 100.0,
            "the watch costs {:.0} ns per frame",
            with - base
        );
    }
}

#[test]
fn imports_need_a_registered_extension_and_a_path_inside_the_root() {
    let root = project("refused", &[("model.xyz", "?")]);
    let mut app = app(&root);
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
    let root = project("bytes", &[]);
    let without_files = root.join("without-files");
    for root in [&root, &without_files] {
        let mut app = app(root);
        let out = app
            .invoke(
                "asset.import",
                json!({ "path": "inline.txt", "bytes": [104, 105] }),
            )
            .unwrap();
        let asset = entity(&out["asset"]);
        assert_eq!(text(&app, asset), "hi");
        assert_eq!(
            luna_scene::register_kind(&mut app.registry, "txt", Line::NAME),
            Err(status::CONFLICT),
        );
        assert_eq!(
            luna_scene::load_path(&mut app.registry, "inline.txt"),
            Ok(asset)
        );

        app.registry.despawn(asset);
        luna_scene::register_kind(&mut app.registry, "txt", Line::NAME).unwrap();
        assert_eq!(luna_scene::importer_name(&app.registry, "inline.txt"), None);
        if root == &without_files {
            assert_eq!(app.invoke("asset.list", json!({})).unwrap(), json!([]));
        }
    }
}

#[test]
fn source_bytes_can_be_given_as_a_blob_of_a_source_entity() {
    let root = project("source", &[]);
    let mut app = app(&root);
    let blob = app.registry.register_blob(SOURCE_BLOB);
    let source = app.registry.spawn_empty();
    app.registry.set_blob(source, blob, b"hi".to_vec());
    let out = app
        .invoke(
            "asset.import",
            json!({ "path": "held.txt", "source": source.to_bits() }),
        )
        .unwrap();
    assert_eq!(text(&app, entity(&out["asset"])), "hi");
    assert!(app.registry.contains(source), "the caller's entity stays");

    let empty = app.registry.spawn_empty();
    let err = app
        .invoke(
            "asset.import",
            json!({ "path": "none.txt", "source": empty.to_bits() }),
        )
        .unwrap_err();
    assert_eq!(err.status(), status::NOT_FOUND, "{err}");
}

/// A project whose main scene references a text import and a `line` data file, with files no
/// reference reaches, a preset, a script module, and the package `web`.
fn cooking_project(test: &str, package: &str) -> PathBuf {
    project(
        test,
        &[
            (
                "scenes/main.scene",
                "[scene]\nid = \"4nqfxpn5nv\"\n\n[[entity]]\nname = \"holder\"\n\
                 Pointer = { at = \"@a.txt#2jcsb9g1a3\" }\n\n[[entity]]\nname = \"other\"\n\
                 Pointer = { at = \"@lines/one.line#5k6m7n8p9q\" }\n",
            ),
            ("a.txt", "hello\nword"),
            (
                "a.txt.import",
                &description(
                    "2jcsb9g1a3",
                    "preset = \"@presets/loud.preset#6x7v05xdyj\"\n\n\
                     [import.when.release]\nTextImport = { limit = 7 }\n",
                ),
            ),
            (
                "presets/loud.preset",
                "[preset]\nid = \"6x7v05xdyj\"\nimporter = \"game.text\"\nTextImport = { upper = true }\n",
            ),
            ("b.txt", "unused"),
            ("b.txt.import", &description("3k4m5n6p7q", "")),
            (
                "lines/one.line",
                "[line]\nid = \"5k6m7n8p9q\"\nLine = { number = 1 }\n",
            ),
            (
                "lines/two.line",
                "[line]\nid = \"8r9s0t1v2w\"\nLine = { number = 2 }\n",
            ),
            (
                "lines/hidden.line",
                "[line]\nid = \"9x0y1z2a3b\"\nLine = { number = 3 }\n",
            ),
            ("docs/readme.md", "read me"),
            ("docs/hidden.md", "hidden"),
            (
                "modules/m/luna.module",
                "[module]\nname = \"m\"\nversion = \"0.1.0\"\nscript = \"m.js\"\n",
            ),
            ("modules/m/m.js", "export function load() {}\n"),
            ("modules/m/m.ts", "export function load(): void {}\n"),
            ("modules/m/m.d.ts", "export function load(): void;\n"),
            ("modules/m/docs/m.md", "+++\nid = \"op.m.m\"\n+++\n"),
            ("packages/web.package", package),
        ],
    )
}

const COOKING: &str = "[project]\nname = \"cook\"\nmain_scene = \"@scenes/main.scene#4nqfxpn5nv\"\n\
                       module_dirs = [\"modules\"]\n\n\
                       [importer.\"game.text\"]\nTextImport.repeat = 2\n\n\
                       [importer.\"game.text\".when.web]\nTextImport.repeat = 3\n";

const WEB: &str =
    "[package]\nplatform = \"web\"\nprofile = \"release\"\noutput = \"out/web.lpk\"\n";

/// Cooks package `web` of the project at `root` through `asset.pack`: the pack and the sources
/// whose importer ran.
fn cook(app: &mut App, root: &Path) -> (luna_scene::Pack, Vec<String>) {
    let out = app
        .invoke("asset.pack", json!({ "package": "web" }))
        .unwrap();
    let bytes = std::fs::read(root.join("out/web.lpk")).unwrap();
    let pack = luna_scene::Pack::read(bytes).unwrap();
    assert_eq!(out["entries"], pack.entries().count());
    let imported = out["imported"].as_array().unwrap().iter();
    (pack, imported.map(|p| p.as_str().unwrap().into()).collect())
}

fn id(text: &str) -> u64 {
    luna_data::AssetId::parse(text).unwrap().bits()
}

#[test]
fn a_tooling_module_stays_out_of_the_packed_project_and_its_assets() {
    let root = cooking_project("cook-tooling", WEB);
    let dir = root.join("tools/lint");
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = "[module]\nname = \"game.lint\"\nversion = \"0.1.0\"\n\
                    script = \"lint.js\"\ntooling = true\n";
    std::fs::write(dir.join("luna.module"), manifest).unwrap();
    std::fs::write(dir.join("lint.js"), "export function load() {}\n").unwrap();
    let config = format!("{COOKING}\n[module.when.web.\"game.lint\"]\npath = \"tools/lint\"\n");
    let mut app = app_with_project(&root, &config, &[]);
    let (pack, _) = cook(&mut app, &root);
    assert!(pack.get_path("tools/lint/module.json").is_none());
    assert!(pack.get_path("tools/lint/lint.js").is_none());
    let project =
        serde_json::from_slice::<Value>(pack.get_path("luna.json").unwrap().data).unwrap();
    assert!(project["module"]["when"]["web"]["game.lint"].is_null());

    let path = root.join("modules/m/luna.module");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, text + "\n[requires]\n\"game.lint\" = \"*\"\n").unwrap();
    let mut app = app_with_project(&root, &config, &[]);
    let error = app
        .invoke("asset.pack", json!({ "package": "web" }))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("`m`") && error.contains("`game.lint`"),
        "{error}"
    );
}

#[test]
fn a_shipping_module_needs_a_compatible_api_provider_in_the_package() {
    let package = format!("{WEB}exclude_paths = [\"modules/excluded/**\"]\n");
    let root = cooking_project("cook-api-provider", &package);
    let old = "[module]\nname = \"game.api\"\nversion = \"0.1.0\"\nscript = \"api.js\"\n\
               provides.apis = { \"game.api.v1\" = 1 }\n";
    write(
        &root,
        &[
            (
                "modules/m/luna.module",
                "[module]\nname = \"m\"\nversion = \"0.1.0\"\nscript = \"m.js\"\n\
                 uses.apis = { \"game.api.v1\" = 2, \"luna.assets.v1\" = 2 }\n",
            ),
            (
                "modules/tool/luna.module",
                "[module]\nname = \"game.tool\"\nversion = \"0.1.0\"\nscript = \"tool.js\"\n\
                 tooling = true\nprovides.apis = { \"game.api.v1\" = 2, \"luna.assets.v1\" = 2 }\n",
            ),
            (
                "modules/excluded/luna.module",
                "[module]\nname = \"game.excluded\"\nversion = \"0.1.0\"\nscript = \"api.js\"\n\
                 provides.apis = { \"game.api.v1\" = 2 }\n",
            ),
            ("modules/api/luna.module", old),
            ("modules/api/api.js", "export function load() {}\n"),
        ],
    );
    let mut app = app_with_project(&root, COOKING, &[]);
    let error = app
        .invoke("asset.pack", json!({ "package": "web" }))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("`m`") && error.contains("`game.api.v1`") && error.contains("`game.tool`"),
        "{error}"
    );

    let matching = format!("{old}\n[module.when.web]\nprovides.apis = {{ \"game.api.v1\" = 3 }}\n");
    write(&root, &[("modules/api/luna.module", &matching)]);
    let mut app = app_with_project(&root, COOKING, &[]);
    let (pack, _) = cook(&mut app, &root);
    assert!(pack.get_path("modules/api/module.json").is_some());
    assert!(pack.get_path("modules/tool/module.json").is_none());
    assert!(pack.get_path("modules/excluded/module.json").is_none());
}

#[test]
fn an_excluded_draft_manifest_does_not_block_cooking() {
    let package = format!("{WEB}exclude_paths = [\"modules/draft/**\"]\n");
    let root = cooking_project("cook-excluded-draft", &package);
    write(
        &root,
        &[("modules/draft/luna.module", "[module]\nscript =\n")],
    );
    let mut app = app_with_project(&root, COOKING, &["development"]);
    let tags = app.tags();
    let (pack, _) = cook(&mut app, &root);
    assert_eq!(app.tags(), tags);
    assert!(pack.get_path("modules/m/module.json").is_some());
    assert!(pack.get_path("modules/draft/module.json").is_none());
}

#[test]
fn cooking_collects_the_main_scene_and_everything_it_references() {
    let root = cooking_project("cook-closure", WEB);
    write(
        &root,
        &[("lines/one.line.import", &description("w84e430t70", ""))],
    );
    let mut app = app_with_project(&root, COOKING, &[]);
    let (pack, imported) = cook(&mut app, &root);
    let kinds: Vec<(&str, &str)> = pack.entries().map(|e| (e.path, e.kind)).collect();
    assert_eq!(
        kinds,
        [
            ("luna.json", "project"),
            ("modules/m/m.js", "raw"),
            ("modules/m/module.json", "module"),
            ("a.txt", "import"),
            ("scenes/main.scene", "scene"),
            ("lines/one.line", "line"),
        ],
        "the main scene, what it references, the project and its module; no docs"
    );
    assert_eq!(pack.get(id("2jcsb9g1a3")).unwrap().path, "a.txt");
    assert_eq!(imported, ["a.txt"]);
    let project = std::str::from_utf8(pack.get_path("luna.json").unwrap().data).unwrap();
    assert_eq!(
        project,
        r#"{"project":{"main_scene":"@scenes/main.scene#4nqfxpn5nv","module_dirs":["modules"],"name":"cook"}}"#
    );

    let mut again = app_with_project(&root, COOKING, &[]);
    let (_, imported) = cook(&mut again, &root);
    assert!(
        imported.is_empty(),
        "an unchanged project imports nothing: {imported:?}"
    );
}

#[test]
fn include_paths_add_raw_files_and_exclude_paths_win() {
    let package = format!(
        "{WEB}include = [\"@lines/two.line#8r9s0t1v2w\"]\n\
         include_paths = [\"docs/**\", \"lines/*.line\"]\n\
         exclude_paths = [\"**/hidden*\", \"a.txt\"]\ndocs = [\"en\"]\n"
    );
    let root = cooking_project("cook-paths", &package);
    let mut app = app_with_project(&root, COOKING, &[]);
    let (pack, imported) = cook(&mut app, &root);
    let readme = pack.get_path("docs/readme.md").unwrap();
    assert_eq!((readme.kind, readme.data), ("raw", &b"read me"[..]));
    assert_eq!(pack.get(id("8r9s0t1v2w")).unwrap().path, "lines/two.line");
    assert!(
        pack.get_path("modules/m/docs/m.md").is_none(),
        "a module's doc files never ship: its entries are docs/<module>.json"
    );
    for gone in ["docs/hidden.md", "lines/hidden.line", "a.txt"] {
        assert!(pack.get_path(gone).is_none(), "{gone} is excluded");
    }
    assert!(imported.is_empty(), "{imported:?}");
}

#[test]
fn sources_descriptions_and_settings_are_not_in_the_pack() {
    let root = cooking_project("cook-sources", WEB);
    let mut app = app_with_project(&root, COOKING, &[]);
    let (pack, _) = cook(&mut app, &root);
    for e in pack.entries() {
        let p = e.path;
        let described = p.ends_with(".import") || p.starts_with("presets/");
        assert!(!described && !p.starts_with("packages/"), "{p}");
    }
    let bytes = std::fs::read(root.join("out/web.lpk")).unwrap();
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(!has(b"hello\nword"), "the source");
    assert!(has(b"HELLO\nWORD"), "the import");
    assert!(!has(b"upper = true"), "the preset");
    assert!(!has(b"limit = 7"), "the description");
    assert!(!has(b"\"importer\""), "the project's importer defaults");
}

/// An App with the text importers and `pack` mounted, over a root without files.
fn packed_app(pack: luna_scene::Pack) -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    let nowhere = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-such-project");
    let assets = AssetsModule::new(nowhere.to_str().unwrap()).with_packs(vec![pack]);
    app.add_module(assets).unwrap();
    app.add_module(TextImporter).unwrap();
    app
}

#[test]
fn a_package_s_importer_tables_replace_the_project_s() {
    let package = format!(
        "{WEB}\n[importer.\"game.text\"]\nTextImport.repeat = 4\n\n\
         [importer.\"game.text\".when.debug]\nTextImport.repeat = 5\n"
    );
    let root = cooking_project("cook-tags", &package);
    let mut app = app_with_project(&root, COOKING, &[]);
    let dev = entity(&import(&mut app, "a.txt").unwrap()["asset"]);
    let before = app.tags();
    let (pack, _) = cook(&mut app, &root);
    assert_eq!(app.tags(), before, "the App's tags come back");
    assert_eq!(
        text(&app, dev),
        "HELLO\nWORD".repeat(2),
        "the loaded asset is untouched"
    );

    let mut packed = packed_app(pack);
    let a = luna_scene::load_asset(&mut packed.registry, id("2jcsb9g1a3"), "").unwrap();
    // The package's defaults replace the project's (2, or 3 for `web`), its `when.debug` is
    // off in a release build, and the description's `when.release` is on.
    let settings = TextImport {
        upper: true,
        repeat: 4,
        limit: 7,
    };
    assert_eq!(*packed.registry.get::<TextImport>(a).unwrap(), settings);
    assert_eq!(text(&packed, a), "HELLO\nWORD".repeat(4));
}

#[test]
fn a_packaged_scene_loads_into_the_same_registry_as_its_text() {
    // The same settings as the project's for `web` and `release`, which this App adds.
    let package = format!("{WEB}\n[importer.\"game.text\"]\nTextImport.repeat = 3\n");
    let root = cooking_project("cook-same", &package);
    let mut app = app_with_project(&root, COOKING, &["web", "release"]);
    let (pack, _) = cook(&mut app, &root);
    let saved = |app: &mut App| {
        let out = app.invoke("scene.load", json!({ "path": "scenes/main.scene" }));
        let root = out.unwrap()["root"].clone();
        app.invoke("scene.save", json!({ "root": root })).unwrap()
    };
    let from_text = saved(&mut app);
    let mut packed = packed_app(pack);
    assert_eq!(saved(&mut packed), from_text);
    let a = |app: &mut App| {
        let e = luna_scene::load_asset(&mut app.registry, id("2jcsb9g1a3"), "").unwrap();
        (text(app, e), parts(app, e))
    };
    assert_eq!(a(&mut packed), a(&mut app));
}

#[test]
fn schemas_are_rewritten_with_the_contract_files_when_a_module_loads() {
    let root = project("schemas-follow", &[]);
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.update();
    let schemas = root.join(".luna-cache/schemas");
    let read = |kind: &str| std::fs::read_to_string(schemas.join(format!("{kind}.schema.json")));
    let scene = read("scene").expect("the scene schema is written");
    assert!(scene.contains("\"luna-scene::Transform\""), "{scene}");
    assert!(!scene.contains("game-text-import"), "{scene}");
    assert!(
        read("line").is_err(),
        "no module registered the kind `line` yet"
    );
    assert!(!read("import").unwrap().contains("TextImport"));

    app.add_module(TextImporter).unwrap();
    app.update();
    assert!(
        root.join(format!(".luna-cache/contracts/{MODULE}.json"))
            .is_file()
    );
    let line: Value = serde_json::from_str(&read("line").unwrap()).unwrap();
    assert_eq!(line["required"], json!(["line"]));
    assert!(
        read("scene")
            .unwrap()
            .contains(&format!("\"{}\"", Line::NAME))
    );
    let import: Value = serde_json::from_str(&read("import").unwrap()).unwrap();
    let head = &import["definitions"]["root"]["properties"];
    assert!(head.get("TextImport").is_some(), "{import}");
    assert!(head.get(TextImport::NAME).is_some(), "{import}");
}

#[test]
fn scene_load_asset_save_and_asset_check_declare_the_structural_entity_schema() {
    let root = project("structural", &[]);
    let app = app(&root);
    let structural = luna_scene::entity_file_schema();
    let entity = &structural["additionalProperties"];
    assert_eq!(
        structural["properties"]["entity"]["items"]["required"],
        json!(["name"])
    );
    assert_eq!(
        entity["type"], "object",
        "the kind table is the root: {structural}"
    );
    let reference = &structural["properties"]["entity"]["items"]["properties"]["from"];
    assert!(reference["pattern"].is_string(), "{reference}");
    let input = |id: &str| app.capabilities().get(id).unwrap().input_schema.clone();
    let scene = &input("scene.load")["properties"]["scene"];
    let forms = scene["anyOf"].as_array().expect("an entity file or bytes");
    assert!(forms.contains(&structural), "{scene}");
    assert!(forms.contains(&json!({ "type": "array", "items": { "type": "integer" } })));
    assert_eq!(input("asset.save")["properties"]["data"], structural);
    assert_eq!(input("asset.check")["properties"]["data"], structural);
}
