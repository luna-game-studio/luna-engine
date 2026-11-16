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
    /// The text importer's settings: whether it upper-cases the text.
    #[derive(Default)]
    pub struct Shout { pub upper: bool }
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

/// Imports text: the source's bytes as blob `TEXT` on the asset (upper-cased with
/// `Shout.upper`), and each one-word line as a part named by the word, with `Line` and the word
/// as blob `WORD`. Refuses an empty source.
fn import_text(call: &mut ApiCall) -> i32 {
    let Ok(input) = call.input::<Import>() else {
        return status::INVALID;
    };
    let Some(w) = call.registry.write() else {
        return status::WRONG_PHASE;
    };
    let bytes = blob(w, input.source.unwrap(), SOURCE_BLOB)
        .unwrap()
        .to_vec();
    if bytes.is_empty() {
        return status::INVALID;
    }
    let runs = w.find_singleton(MODULE).unwrap();
    w.get_mut::<Runs>(runs).unwrap().n += 1;
    let asset = input.asset.unwrap();
    let (text, word) = (w.register_blob(TEXT), w.register_blob(WORD));
    let lines = String::from_utf8(bytes.clone()).unwrap();
    let shout = input.settings.and_then(|s| w.get::<Shout>(s));
    let mut bytes = bytes;
    if shout.is_some_and(|s| s.upper) {
        bytes.make_ascii_uppercase();
    }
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
        ctx.provide(
            luna_app::ApiDesc::parse(&table).map_err(ModuleError::Failed)?,
            import_text,
        )?;
        let w = ctx.registry();
        w.register_blob(TEXT);
        w.register_blob(WORD);
        w.register::<Line>();
        w.register::<Shout>();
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
            settings: w.intern(Shout::NAME).0,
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
    with_modules(App::new(), root)
}

/// `app` with the modules of [`app`] loaded.
fn with_modules(mut app: App, root: &Path) -> App {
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

/// Unloads `asset`, which nothing names: the clock passes the idle time and a sweep runs.
fn unload(app: &mut App, asset: Entity) {
    after(app, 11_000);
    assert_eq!(state(app, asset), Asset::UNLOADED);
}

fn point(app: &mut App, at: Entity) -> Entity {
    app.registry.spawn((Pointer { at: Some(at) },))
}

fn stats(app: &mut App) -> Value {
    app.invoke("asset.stats", json!({})).unwrap()
}

#[test]
fn an_unloaded_asset_keeps_the_blobs_code_wrote_on_it() {
    let root = project("written", &[("a.txt", "hello")]);
    let mut app = app(&root);
    let a = load(&mut app, "a.txt");
    let note = app.registry.register_blob("game::note");
    app.registry.set_blob(a, note, b"mine".to_vec());

    unload(&mut app, a);
    assert_eq!(text(&app, a), None);
    assert_eq!(blob(&app.registry, a, "game::note"), Some(&b"mine"[..]));

    assert_eq!(load(&mut app, "a.txt"), a, "the same entity");
    assert_eq!(state(&app, a), Asset::READY);
    assert_eq!(text(&app, a).as_deref(), Some("hello"));
    assert_eq!(blob(&app.registry, a, "game::note"), Some(&b"mine"[..]));
}

#[test]
fn an_asset_a_field_names_is_never_unloaded_even_over_the_budget() {
    // Two MiB with no one-word line: the payload is the text alone.
    let big = "z ".repeat(1 << 20);
    let root = project("budget-held", &[("big.txt", &big)]);
    let mut app = app(&root);
    let a = load(&mut app, "big.txt");
    let pointer = point(&mut app, a);
    settings(&mut app).ram_budget_mb = 1;

    after(&mut app, 11_000);
    after(&mut app, 11_000);
    assert_eq!(state(&app, a), Asset::READY);
    assert_eq!(text(&app, a).map(|t| t.len()), Some(2 << 20));
    let s = stats(&mut app);
    assert_eq!(s["over_budget"], true);
    assert_eq!(s["resident_bytes"], 2 << 20);

    app.registry.despawn(pointer);
    after(&mut app, 1_000);
    assert_eq!(
        state(&app, a),
        Asset::UNLOADED,
        "warm, it goes for the budget"
    );
    let s = stats(&mut app);
    assert_eq!(s["over_budget"], false);
    assert_eq!(
        (s["unloads_budget"].as_u64(), s["unloads_idle"].as_u64()),
        (Some(1), Some(0))
    );
}

#[test]
fn fields_of_prefab_and_disabled_entities_hold_assets() {
    let files = [
        ("a.txt", "a"),
        ("b.txt", "b"),
        ("c.txt", "c"),
        ("d.txt", "d"),
    ];
    let root = project("tagged", &files);
    let mut app = app(&root);
    let [a, b, c, d] = ["a.txt", "b.txt", "c.txt", "d.txt"].map(|p| load(&mut app, p));
    app.registry
        .spawn((Pointer { at: Some(a) }, luna_ecs::Prefab {}));
    app.registry
        .spawn((Pointer { at: Some(b) }, luna_ecs::Disabled {}));
    let both = (luna_ecs::Prefab {}, luna_ecs::Disabled {});
    app.registry
        .spawn((Pointer { at: Some(c) }, both.0, both.1));

    after(&mut app, 11_000);
    after(&mut app, 11_000);
    for held in [a, b, c] {
        assert_eq!(state(&app, held), Asset::READY);
    }
    assert_eq!(state(&app, d), Asset::UNLOADED, "nothing names it");
}

#[test]
fn a_preload_holds_its_asset_until_it_is_despawned() {
    let root = project("preload", &[("a.txt", "a")]);
    let mut app = app(&root);
    let a = load(&mut app, "a.txt");
    let hold = app
        .registry
        .spawn((luna_scene::Preload { asset: Some(a) },));

    after(&mut app, 11_000);
    after(&mut app, 11_000);
    assert_eq!(state(&app, a), Asset::READY);

    app.registry.despawn(hold);
    after(&mut app, 1_000);
    assert_eq!(state(&app, a), Asset::READY, "warm for the idle time");
    after(&mut app, 10_000);
    assert_eq!(state(&app, a), Asset::UNLOADED);
}

component! {
    /// An entity field and an array of two, as a mesh instance's are.
    #[derive(Default)]
    pub struct Draw { pub mesh: Option<Entity>, pub parts: [Option<Entity>; 2] }
}

fn runs(app: &App) -> u32 {
    let s = app.registry.find_singleton(MODULE).unwrap();
    app.registry.get::<Runs>(s).unwrap().n
}

fn in_use(app: &App, asset: Entity) -> bool {
    let r = app.registry.get::<luna_scene::AssetResidency>(asset);
    r.unwrap().in_use
}

#[test]
fn the_mark_over_many_chunks_reaches_every_named_asset() {
    let root = project("many", &[]);
    let mut app = app(&root);
    app.registry.register::<Draw>();
    // Assets made by hand, as a module may make them: the mark sees every entity with `Asset`.
    let kind = app.registry.intern("import").0;
    let asset = |id| {
        let a = Asset {
            kind,
            state: Asset::READY,
            ..Asset::default()
        };
        (AssetId { id }, a)
    };
    let assets: Vec<Entity> = (0..64)
        .map(|i| app.registry.spawn(asset(1000 + i)))
        .collect();
    // Four tables of 10,000 rows, two of them tagged, naming 48 of the assets; the other 16
    // are named by no row. The walk over what is spawned here is the serial one.
    let mut named = std::collections::BTreeSet::new();
    let (prefab, disabled) = (luna_ecs::Prefab {}, luna_ecs::Disabled {});
    for i in 0..40_000 {
        let n = i * 7919 % 48;
        named.insert(n);
        let at = Some(assets[n]);
        let w = &mut app.registry;
        match i % 4 {
            0 => w.spawn((Pointer { at },)),
            1 => w.spawn((
                Draw {
                    mesh: None,
                    parts: [None, at],
                },
                prefab,
            )),
            2 => w.spawn((Pointer { at }, Line { number: 0 })),
            _ => w.spawn((
                Draw {
                    mesh: at,
                    parts: [None, None],
                },
                disabled,
            )),
        };
    }
    let plain = app.registry.spawn_empty();
    let dead = app.registry.spawn_empty();
    app.registry.despawn(dead);
    point(&mut app, plain);
    point(&mut app, dead);

    after(&mut app, 1_000);
    let reached: std::collections::BTreeSet<usize> =
        (0..64).filter(|&i| in_use(&app, assets[i])).collect();
    assert_eq!(reached, named);
    assert_eq!(named.len(), 48);
    assert!(stats(&mut app)["mark_rows"].as_u64().unwrap() >= 40_002);
}

#[test]
fn an_asset_named_only_by_an_unused_asset_is_unloaded_and_by_a_used_one_is_kept() {
    let files = [
        ("t.txt", "t"),
        (
            "t.txt.import.toml",
            "[import]\nid = \"w84e430t70\"\nimporter = \"game.text\"\n",
        ),
        (
            "red.paint.toml",
            "[paint]\nid = \"e4k62kd2pa\"\nPaint = { texture = \"@t.txt#w84e430t70\" }\n",
        ),
    ];
    let root = project("material", &files);
    let mut app = app(&root);
    let red = load(&mut app, "red.paint.toml");
    let t = luna_scene::find_path(&app.registry, "t.txt").unwrap();
    assert_eq!(app.registry.get::<Paint>(red).unwrap().texture, Some(t));
    let instance = point(&mut app, red);

    after(&mut app, 11_000);
    after(&mut app, 11_000);
    assert_eq!(
        state(&app, t),
        Asset::READY,
        "a material in use holds its texture"
    );

    app.registry.despawn(instance);
    after(&mut app, 11_000);
    assert_eq!(state(&app, t), Asset::UNLOADED, "an unused one does not");
    assert_eq!(
        state(&app, red),
        Asset::READY,
        "an entity file stays loaded"
    );
}

#[test]
fn over_the_budget_the_warm_asset_unused_longest_goes_first() {
    let big = "z ".repeat(1 << 20);
    let files = [("a.txt", big.as_str()), ("b.txt", &big), ("c.txt", &big)];
    let root = project("budget-order", &files);
    let mut app = app(&root);
    let [a, b, c] = ["a.txt", "b.txt", "c.txt"].map(|p| load(&mut app, p));
    let [pa, pb, _] = [a, b, c].map(|e| point(&mut app, e));
    after(&mut app, 1_000);
    app.registry.despawn(pa);
    after(&mut app, 1_000);
    app.registry.despawn(pb);
    after(&mut app, 1_000);

    settings(&mut app).ram_budget_mb = 4;
    after(&mut app, 1_000);
    assert_eq!(state(&app, a), Asset::UNLOADED, "unused longest");
    assert_eq!(state(&app, b), Asset::READY, "under the budget again");
    assert_eq!(state(&app, c), Asset::READY, "in use");
    let s = stats(&mut app);
    assert_eq!(s["unloads_budget"], 1);
    assert_eq!(s["resident_bytes"], 4 << 20);
    assert_eq!(s["over_budget"], false);
}

#[test]
fn a_warm_asset_that_comes_back_is_not_read_again() {
    let root = project("warm-hit", &[("a.txt", "a")]);
    let mut app = app(&root);
    let a = load(&mut app, "a.txt");
    let p = point(&mut app, a);
    after(&mut app, 1_000);
    app.registry.despawn(p);
    after(&mut app, 1_000);
    assert!(!in_use(&app, a), "warm");

    point(&mut app, a);
    after(&mut app, 1_000);
    assert!(in_use(&app, a));
    let s = stats(&mut app);
    assert_eq!(
        (s["warm_hits"].as_u64(), s["reloads"].as_u64()),
        (Some(1), Some(0))
    );
    assert_eq!(runs(&app), 1, "imported once");
    assert_eq!(text(&app, a).as_deref(), Some("a"));
}

fn bits(id: &str) -> u64 {
    luna_data::AssetId::parse(id).unwrap().bits()
}

#[test]
fn loading_a_stub_reloads_it_into_the_same_entities() {
    let files = [
        ("a.txt", "hello"),
        (
            "a.txt.import.toml",
            "[import]\nid = \"w84e430t70\"\nimporter = \"game.text\"\n",
        ),
        ("b.txt", "b"),
        // A field that names a part of `a.txt`, from an asset nothing uses.
        (
            "red.paint.toml",
            "[paint]\nid = \"e4k62kd2pa\"\nPaint = { texture = \"@a.txt#w84e430t70:hello\" }\n",
        ),
    ];
    let root = project("reload", &files);
    let mut app = app(&root);
    let red = load(&mut app, "red.paint.toml");
    let a = luna_scene::find_path(&app.registry, "a.txt").unwrap();
    let hello = part(&app, a, "hello");
    let b = load(&mut app, "b.txt");
    after(&mut app, 11_000);
    assert_eq!(
        (state(&app, a), state(&app, b)),
        (Asset::UNLOADED, Asset::UNLOADED)
    );
    assert_eq!(app.registry.get::<Paint>(red).unwrap().texture, Some(hello));

    let api = app.api(assets_api::NAME).unwrap();
    let key = luna_scene::AssetKey {
        id: bits("w84e430t70"),
        path: u32::MAX,
    };
    let found = assets_api::find(&api, &app.registry, &key).unwrap();
    assert_eq!(found.asset, Some(a), "find gives the stub");
    assert_eq!(state(&app, a), Asset::UNLOADED, "and loads nothing");
    let found = assets_api::load(&api, &mut app.registry, &key).unwrap();
    assert_eq!(found.asset, Some(a), "the same entity");
    assert_eq!(state(&app, a), Asset::READY);
    assert_eq!(app.registry.get::<Paint>(red).unwrap().texture, Some(hello));
    assert_eq!(blob(&app.registry, hello, WORD), Some(&b"hello"[..]));

    let path = luna_scene::AssetPath {
        path: app.registry.intern("b.txt").0,
    };
    let found = assets_api::load_path(&api, &mut app.registry, &path).unwrap();
    assert_eq!(found.asset, Some(b));
    assert_eq!(text(&app, b).as_deref(), Some("b"));
    let s = stats(&mut app);
    assert_eq!(
        (s["reloads"].as_u64(), s["reload_bytes"].as_u64()),
        (Some(2), Some(12))
    );
}

#[test]
fn a_scene_or_instance_that_names_stubs_reloads_them_before_it_returns() {
    let files = [
        ("a.txt", "a"),
        (
            "a.txt.import.toml",
            "[import]\nid = \"w84e430t70\"\nimporter = \"game.text\"\n",
        ),
        ("b.txt", "b"),
        (
            "b.txt.import.toml",
            "[import]\nid = \"2jcsb9g1a3\"\nimporter = \"game.text\"\n",
        ),
        (
            "level.scene.toml",
            "[scene]\nid = \"q5p7tre7gk\"\nPointer = { at = \"@a.txt#w84e430t70\" }\n",
        ),
        (
            "crate.scene.toml",
            "[scene]\nid = \"6x7v05xdyj\"\n\n[[entity]]\nname = \"lid\"\nPointer = { at = \"@b.txt#2jcsb9g1a3\" }\n",
        ),
    ];
    let root = project("spawned", &files);
    let mut app = app(&root);
    let a = load(&mut app, "a.txt");
    let prefab = load(&mut app, "crate.scene.toml");
    let b = luna_scene::find_path(&app.registry, "b.txt").unwrap();
    after(&mut app, 11_000);
    assert_eq!(
        (state(&app, a), state(&app, b)),
        (Asset::UNLOADED, Asset::UNLOADED)
    );

    let out = app.invoke("scene.load", json!({ "path": "level.scene.toml" }));
    let level = Entity::from_bits(out.unwrap()["root"].as_u64().unwrap()).unwrap();
    assert_eq!(app.registry.get::<Pointer>(level).unwrap().at, Some(a));
    assert_eq!(
        state(&app, a),
        Asset::READY,
        "loaded again before the call returned"
    );
    assert_eq!(text(&app, a).as_deref(), Some("a"));

    let copy = luna_scene::instantiate(&mut app.registry, prefab, None).unwrap();
    let lid = app.registry.children(copy).next().unwrap();
    assert_eq!(app.registry.get::<Pointer>(lid).unwrap().at, Some(b));
    assert_eq!(
        state(&app, b),
        Asset::READY,
        "loaded again before the call returned"
    );
    assert_eq!(text(&app, b).as_deref(), Some("b"));
}

#[test]
fn a_spawned_tree_reloads_the_stubs_named_by_the_entity_files_it_names() {
    let files = [
        ("t.txt", "t"),
        (
            "t.txt.import.toml",
            "[import]\nid = \"w84e430t70\"\nimporter = \"game.text\"\n",
        ),
        (
            "red.paint.toml",
            "[paint]\nid = \"e4k62kd2pa\"\nPaint = { texture = \"@t.txt#w84e430t70\" }\n",
        ),
        (
            "level.scene.toml",
            "[scene]\nid = \"q5p7tre7gk\"\nPointer = { at = \"@red.paint.toml#e4k62kd2pa\" }\n",
        ),
        (
            "crate.scene.toml",
            "[scene]\nid = \"6x7v05xdyj\"\n\n[[entity]]\nname = \"lid\"\nPointer = { at = \"@red.paint.toml#e4k62kd2pa\" }\n",
        ),
    ];
    let root = project("spawned-through", &files);
    let mut app = app(&root);
    let red = load(&mut app, "red.paint.toml");
    let prefab = load(&mut app, "crate.scene.toml");
    let t = luna_scene::find_path(&app.registry, "t.txt").unwrap();
    after(&mut app, 11_000);
    assert_eq!(state(&app, t), Asset::UNLOADED);
    assert_eq!(
        state(&app, red),
        Asset::READY,
        "an entity file stays loaded"
    );

    let out = app.invoke("scene.load", json!({ "path": "level.scene.toml" }));
    let level = Entity::from_bits(out.unwrap()["root"].as_u64().unwrap()).unwrap();
    assert_eq!(
        state(&app, t),
        Asset::READY,
        "loaded again before the call returned"
    );

    app.registry.despawn(level);
    after(&mut app, 11_000);
    assert_eq!(state(&app, t), Asset::UNLOADED);
    luna_scene::instantiate(&mut app.registry, prefab, None).unwrap();
    assert_eq!(
        state(&app, t),
        Asset::READY,
        "loaded again before the call returned"
    );
}

#[test]
fn a_field_pointed_at_a_stub_reloads_it_at_the_next_sweep() {
    let root = project("pointed", &[("a.txt", "hello")]);
    let mut app = app(&root);
    let a = load(&mut app, "a.txt");
    let hello = part(&app, a, "hello");
    unload(&mut app, a);

    point(&mut app, hello);
    assert_eq!(
        state(&app, a),
        Asset::UNLOADED,
        "a field write loads nothing"
    );
    after(&mut app, 1_000);
    assert_eq!(state(&app, a), Asset::READY);
    assert_eq!(text(&app, a).as_deref(), Some("hello"));
    assert!(in_use(&app, a));
    assert_eq!(stats(&mut app)["reloads"], 1);
}

/// Six MiB of text with no one-word line: the payload is the text alone.
fn six_mib() -> String {
    "z ".repeat(3 << 20)
}

const FIVE: [&str; 5] = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"];

#[test]
fn stubs_pointed_at_in_one_frame_reload_within_reload_mb_a_frame() {
    let big = six_mib();
    let root = project("bounded", &FIVE.map(|p| (p, big.as_str())));
    let mut app = app(&root);
    let mut assets = FIVE.map(|p| load(&mut app, p));
    after(&mut app, 11_000);
    assert!(assets.iter().all(|&a| state(&app, a) == Asset::UNLOADED));
    settings(&mut app).reload_mb = 16;
    for a in assets {
        point(&mut app, a);
    }
    assets.sort();
    let resident = |app: &App| assets.map(|a| state(app, a) == Asset::READY);

    after(&mut app, 1_000);
    assert_eq!(
        resident(&app),
        [true, true, false, false, false],
        "two fit in 16 MiB, lowest entity first"
    );
    let s = stats(&mut app);
    assert_eq!(
        (s["reloads"].as_u64(), s["reloads_deferred"].as_u64()),
        (Some(2), Some(3))
    );
    app.update();
    assert_eq!(
        resident(&app),
        [true, true, true, true, false],
        "the next frame, without a sweep"
    );
    app.update();
    assert_eq!(resident(&app), [true; 5]);
    let s = stats(&mut app);
    assert_eq!(
        (s["reloads"].as_u64(), s["reloads_deferred"].as_u64()),
        (Some(5), Some(3)),
        "each waiting reload counted once"
    );
    assert_eq!(s["reload_bytes"], 5 * (6 << 20));
}

#[test]
fn the_first_waiting_stub_reloads_even_when_it_is_larger_than_reload_mb() {
    let big = six_mib();
    let root = project("bounded-first", &[("a.txt", &big), ("b.txt", "b")]);
    let mut app = app(&root);
    let [a, b] = ["a.txt", "b.txt"].map(|p| load(&mut app, p));
    after(&mut app, 11_000);
    settings(&mut app).reload_mb = 1;
    point(&mut app, a);
    point(&mut app, b);

    after(&mut app, 1_000);
    assert_eq!(
        state(&app, a.min(b)),
        Asset::READY,
        "six MiB, the bound one"
    );
    assert_eq!(state(&app, a.max(b)), Asset::UNLOADED, "the next one waits");
    app.update();
    assert_eq!(state(&app, a.max(b)), Asset::READY);
    assert_eq!(stats(&mut app)["reloads_deferred"], 1);
}

#[test]
fn loads_are_not_bounded() {
    let big = six_mib();
    let ids = [
        "w84e430t70",
        "2jcsb9g1a3",
        "e4k62kd2pa",
        "6x7v05xdyj",
        "4nqfxpn5nv",
    ];
    let mut files: Vec<(String, String)> =
        FIVE.iter().map(|p| (p.to_string(), big.clone())).collect();
    let mut level = "[scene]\nid = \"q5p7tre7gk\"\n".to_string();
    for (p, id) in FIVE.iter().zip(ids) {
        let description = format!("[import]\nid = \"{id}\"\nimporter = \"game.text\"\n");
        files.push((format!("{p}.import.toml"), description));
        level += &format!(
            "\n[[entity]]\nname = \"{}\"\nPointer = {{ at = \"@{p}#{id}\" }}\n",
            &p[..1]
        );
    }
    files.push(("level.scene.toml".into(), level));
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let root = project("loads-unbounded", &files);
    let mut app = app(&root);
    settings(&mut app).reload_mb = 16;
    let assets = FIVE.map(|p| load(&mut app, p));
    after(&mut app, 11_000);
    let resident = |app: &App| assets.map(|a| state(app, a) == Asset::READY);
    assert_eq!(resident(&app), [false; 5]);

    let api = app.api(assets_api::NAME).unwrap();
    for id in ids {
        let key = luna_scene::AssetKey {
            id: bits(id),
            path: u32::MAX,
        };
        assets_api::load(&api, &mut app.registry, &key).unwrap();
    }
    assert_eq!(resident(&app), [true; 5], "each load reloads its stub");

    after(&mut app, 11_000);
    assert_eq!(resident(&app), [false; 5]);
    app.invoke("scene.load", json!({ "path": "level.scene.toml" }))
        .unwrap();
    assert_eq!(
        resident(&app),
        [true; 5],
        "all five before the call returned"
    );
    let s = stats(&mut app);
    assert_eq!(
        (s["reloads"].as_u64(), s["reloads_deferred"].as_u64()),
        (Some(10), Some(0))
    );
}

#[test]
fn a_stub_from_a_mounted_pack_reloads_from_the_pack() {
    // The pack's entry: an import's output, a root with its text and a part with its word.
    let mut w = Registry::new();
    let (text_blob, word_blob) = (w.register_blob(TEXT), w.register_blob(WORD));
    let asset = w.spawn_empty();
    w.set_blob(asset, text_blob, b"hello".to_vec());
    let name = w.intern("hello").0;
    let hello = w.spawn((Name { name },));
    w.set_blob(hello, word_blob, b"hello".to_vec());
    w.attach(hello, asset, None).unwrap();
    let id = bits("w84e430t70");
    let pack = luna_scene::write_pack(vec![luna_scene::PackEntry {
        id,
        kind: "import".into(),
        path: "a.txt".into(),
        data: w.snapshot_tree(asset).unwrap(),
    }]);
    let mut app = App::new();
    app.add_module(ResourceModule::default()).unwrap();
    app.add_module(SceneModule).unwrap();
    let nowhere = concat!(env!("CARGO_TARGET_TMPDIR"), "/residency-no-project");
    let packs = vec![luna_scene::Pack::read(pack).unwrap()];
    app.add_module(AssetsModule::new(nowhere).with_packs(packs))
        .unwrap();

    let a = luna_scene::load_asset(&mut app.registry, id, "").unwrap();
    assert_eq!(text(&app, a).as_deref(), Some("hello"));
    unload(&mut app, a);
    let hello = part(&app, a, "hello");
    assert_eq!(blob(&app.registry, hello, WORD), None);

    assert_eq!(luna_scene::load_asset(&mut app.registry, id, ""), Ok(a));
    assert_eq!(state(&app, a), Asset::READY);
    assert_eq!(text(&app, a).as_deref(), Some("hello"));
    assert_eq!(part(&app, a, "hello"), hello, "into the same entities");
    assert_eq!(blob(&app.registry, hello, WORD), Some(&b"hello"[..]));
    assert_eq!(stats(&mut app)["reloads"], 1);
}

#[test]
fn the_watch_system_does_not_reload_a_changed_stub_and_its_reload_reads_the_change() {
    let root = project("watched", &[("a.txt", "one")]);
    let mut app = app(&root);
    let a = load(&mut app, "a.txt");
    unload(&mut app, a);
    // Another size, so the watch sees the change whatever the file system's time resolution.
    std::fs::write(root.join("a.txt"), "three").unwrap();
    settings(&mut app).watch_ms = 1;
    app.update();
    assert_eq!(
        state(&app, a),
        Asset::UNLOADED,
        "the watch makes nothing resident"
    );
    assert_eq!(runs(&app), 1);

    assert_eq!(load(&mut app, "a.txt"), a);
    assert_eq!(
        text(&app, a).as_deref(),
        Some("three"),
        "the reload reads the change"
    );
    assert_eq!(runs(&app), 2);
}

/// Writes `text` over `file` and gives it the modification time `time`.
fn rewrite(file: &Path, text: &str, time: std::time::SystemTime) {
    std::fs::write(file, text).unwrap();
    let f = std::fs::File::options().write(true).open(file).unwrap();
    f.set_modified(time).unwrap();
}

fn modified(file: &Path) -> std::time::SystemTime {
    std::fs::metadata(file).unwrap().modified().unwrap()
}

#[test]
fn a_development_reload_of_unchanged_files_does_not_read_the_source() {
    let files = [
        ("a.txt", "hello"),
        (
            "a.txt.import.toml",
            "[import]\nid = \"w84e430t70\"\nimporter = \"game.text\"\n\n[[entity]]\nname = \"root/hello\"\nLine.number = 9\n",
        ),
    ];
    let root = project("unchanged", &files);
    let mut app = app(&root);
    let a = load(&mut app, "a.txt");
    unload(&mut app, a);
    // Other bytes of the same size at the same time: only reading the source would tell.
    let source = root.join("a.txt");
    rewrite(&source, "world", modified(&source));

    assert_eq!(load(&mut app, "a.txt"), a);
    assert_eq!(state(&app, a), Asset::READY);
    assert_eq!(text(&app, a).as_deref(), Some("hello"), "the cached output");
    let hello = part(&app, a, "hello");
    assert_eq!(
        app.registry.get::<Line>(hello),
        Some(&Line { number: 9 }),
        "with its entries"
    );
    assert_eq!(runs(&app), 1, "imported once");
    assert_eq!(stats(&mut app)["reloads"], 1);
}

#[test]
fn a_development_reload_after_a_source_changed_imports_it_again() {
    let root = project("changed", &[("a.txt", "hello")]);
    let mut app = app(&root);
    let a = load(&mut app, "a.txt");
    unload(&mut app, a);
    // The same size a second later: the time alone says it changed.
    let source = root.join("a.txt");
    let later = modified(&source) + std::time::Duration::from_secs(1);
    rewrite(&source, "world", later);

    assert_eq!(load(&mut app, "a.txt"), a);
    assert_eq!(text(&app, a).as_deref(), Some("world"));
    assert_eq!(
        part(&app, a, "world"),
        app.registry.children(a).next().unwrap()
    );
    assert_eq!(runs(&app), 2, "imported again");
}

#[test]
fn a_cache_entry_cooked_for_another_platform_is_not_taken_by_the_fast_path() {
    let package = "[package]\nplatform = \"web\"\nprofile = \"release\"\noutput = \"out/web.lpk\"\n\
                   include = [\"@a.txt#w84e430t70\"]\n\n[importer.\"game.text\"]\nShout.upper = true\n";
    let files = [
        ("a.txt", "hello"),
        (
            "a.txt.import.toml",
            "[import]\nid = \"w84e430t70\"\nimporter = \"game.text\"\n",
        ),
        ("packages/web.package.toml", package),
    ];
    let root = project("cooked", &files);
    let mut app = app(&root);
    let a = load(&mut app, "a.txt");
    unload(&mut app, a);
    // The cook imports `a.txt` with the web settings, and their entry replaces the one `a`
    // loaded from; no file of `a` changed.
    app.invoke("asset.pack", json!({ "package": "web" }))
        .unwrap();
    assert_eq!(runs(&app), 2);

    assert_eq!(load(&mut app, "a.txt"), a);
    assert_eq!(text(&app, a).as_deref(), Some("hello"), "this App's output");
    assert_eq!(runs(&app), 3, "imported again");
}

#[test]
fn entity_files_and_failed_imports_are_never_unloaded() {
    let files = [
        (
            "red.paint.toml",
            "[paint]\nid = \"e4k62kd2pa\"\nPaint = {}\n",
        ),
        ("empty.txt", ""),
    ];
    let root = project("kept", &files);
    let mut app = app(&root);
    let red = load(&mut app, "red.paint.toml");
    assert!(luna_scene::load_path(&mut app.registry, "empty.txt").is_err());
    let failed = luna_scene::find_path(&app.registry, "empty.txt").unwrap();
    assert_eq!(state(&app, failed), Asset::FAILED);

    after(&mut app, 11_000);
    after(&mut app, 11_000);
    assert_eq!(state(&app, red), Asset::READY);
    assert!(app.registry.get::<Paint>(red).is_some());
    assert_eq!(state(&app, failed), Asset::FAILED);
    assert_eq!(stats(&mut app)["unloads"], 0);
}

#[test]
fn an_import_whose_source_is_no_file_is_never_unloaded() {
    let root = project("bytes", &[]);
    let mut app = app(&root);
    let out = json!({ "path": "a.txt", "bytes": [104, 105] });
    let out = app.invoke("asset.import", out).unwrap();
    let a = Entity::from_bits(out["asset"].as_u64().unwrap()).unwrap();

    after(&mut app, 11_000);
    after(&mut app, 11_000);
    assert_eq!(state(&app, a), Asset::READY, "nothing could read it back");
    assert_eq!(text(&app, a).as_deref(), Some("hi"));
}

#[test]
fn sweep_ms_0_unloads_nothing() {
    let root = project("off", &[("a.txt", "a")]);
    let mut app = app(&root);
    settings(&mut app).sweep_ms = 0;
    let a = load(&mut app, "a.txt");

    after(&mut app, 11_000);
    after(&mut app, 11_000);
    assert_eq!(state(&app, a), Asset::READY);
    assert_eq!(text(&app, a).as_deref(), Some("a"));
    assert_eq!(stats(&mut app)["mark_rows"], 0, "no mark ran");
}

#[test]
fn a_snapshot_restores_stubs_as_stubs_and_resident_assets_with_their_payload() {
    let root = project("snapshot", &[("a.txt", "a"), ("b.txt", "b")]);
    let mut app = app(&root);
    let [a, b] = ["a.txt", "b.txt"].map(|p| load(&mut app, p));
    point(&mut app, b);
    unload(&mut app, a);
    let saved = app.registry.snapshot(false);

    load(&mut app, "a.txt");
    assert_eq!(state(&app, a), Asset::READY);
    app.registry.restore(&saved).unwrap();
    assert_eq!(state(&app, a), Asset::UNLOADED, "a stub restores as a stub");
    assert_eq!(text(&app, a), None);
    assert_eq!(state(&app, b), Asset::READY);
    assert_eq!(
        text(&app, b).as_deref(),
        Some("b"),
        "a resident asset with its payload"
    );

    assert_eq!(load(&mut app, "a.txt"), a, "it loads again");
    assert_eq!(text(&app, a).as_deref(), Some("a"));
    after(&mut app, 1_000);
    assert!(in_use(&app, b), "the next sweep finds what is in use");
}

#[test]
fn asset_stats_reports_bytes_per_payload_blob_states_and_counters() {
    let files = [
        ("a.txt", "hello"),
        ("b.txt", "hi there"),
        ("c.txt", "c"),
        (
            "red.paint.toml",
            "[paint]\nid = \"e4k62kd2pa\"\nPaint = {}\n",
        ),
    ];
    let root = project("stats", &files);
    let mut app = app(&root);
    let c = load(&mut app, "c.txt");
    unload(&mut app, c);
    // `a` holds its text and a part's word, `b` its text alone.
    let [_, b] = ["a.txt", "b.txt"].map(|p| load(&mut app, p));
    load(&mut app, "red.paint.toml");
    point(&mut app, b);
    after(&mut app, 1_000);

    let s = stats(&mut app);
    let policy = ["ram_budget_mb", "idle_ms", "sweep_ms", "reload_mb"].map(|k| s[k].clone());
    assert_eq!(policy, [json!(1024), json!(10_000), json!(1000), json!(16)]);
    let counts = [
        "resident",
        "resident_bytes",
        "in_use",
        "warm",
        "warm_bytes",
        "unloaded",
    ];
    let counts = counts.map(|k| s[k].as_u64().unwrap());
    assert_eq!(counts, [2, 18, 1, 1, 10, 1]);
    assert_eq!(s["by_blob"], json!({ TEXT: 13, WORD: 5 }));
    assert_eq!(s["over_budget"], false);
    let counters = [
        "unloads",
        "unloads_idle",
        "unloads_budget",
        "reloads",
        "reload_bytes",
        "reloads_deferred",
    ];
    let counters = counters.map(|k| s[k].as_u64().unwrap());
    assert_eq!(counters, [1, 1, 0, 0, 0, 0]);
    assert_eq!(s["warm_hits"], 0);
    assert!(s["mark_rows"].as_u64().unwrap() >= 1);
    assert!(s["mark_ms"].as_f64().unwrap() >= 0.0);
}

#[test]
fn asset_list_reports_ready_warm_unloaded_failed_and_not_loaded() {
    let files = [
        ("ready.txt", "r"),
        ("warm.txt", "w"),
        ("gone.txt", "g"),
        ("bad.txt", ""),
        ("never.txt", "n"),
        (
            "never.txt.import.toml",
            "[import]\nid = \"w84e430t70\"\nimporter = \"game.text\"\n",
        ),
        (
            "red.paint.toml",
            "[paint]\nid = \"e4k62kd2pa\"\nPaint = {}\n",
        ),
    ];
    let root = project("list", &files);
    let mut app = app(&root);
    let gone = load(&mut app, "gone.txt");
    unload(&mut app, gone);
    let ready = load(&mut app, "ready.txt");
    point(&mut app, ready);
    load(&mut app, "warm.txt");
    load(&mut app, "red.paint.toml");
    assert!(luna_scene::load_path(&mut app.registry, "bad.txt").is_err());
    after(&mut app, 1_000);

    let list = app.invoke("asset.list", json!({})).unwrap();
    let got: Vec<(&str, &str, Option<u64>)> = (list.as_array().unwrap().iter())
        .map(|a| {
            let s = |k: &str| a[k].as_str().unwrap();
            (s("path"), s("state"), a["bytes"].as_u64())
        })
        .collect();
    // Each import's text and the part of its one-word line hold a byte each.
    let want = [
        ("bad.txt", "failed", Some(0)),
        ("gone.txt", "unloaded", Some(2)),
        ("never.txt", "not_loaded", None),
        ("ready.txt", "ready", Some(2)),
        ("red.paint.toml", "ready", None),
        ("warm.txt", "warm", Some(2)),
    ];
    assert_eq!(got, want);
}

#[test]
fn the_writer_leaves_out_residency_and_the_payload_record() {
    let root = project("writer", &[("a.txt", "hello")]);
    let mut app = app(&root);
    let a = load(&mut app, "a.txt");
    let record = blob(&app.registry, a, luna_scene::PAYLOAD_BLOB);
    assert_eq!(record, Some(&b"game::text\ngame::word"[..]));
    assert!(app.registry.get::<luna_scene::AssetResidency>(a).is_some());

    let out = app
        .invoke("scene.save", json!({ "root": a.to_bits() }))
        .unwrap();
    let written = out.to_string();
    assert!(written.contains("hello"), "{written}");
    assert!(!written.contains("AssetResidency"), "{written}");
    assert!(!written.contains("payload"), "{written}");

    let copy = luna_scene::instantiate(&mut app.registry, a, None).unwrap();
    assert!(
        app.registry
            .get::<luna_scene::AssetResidency>(copy)
            .is_none()
    );
    assert_eq!(blob(&app.registry, copy, luna_scene::PAYLOAD_BLOB), None);
    assert_eq!(
        text(&app, copy).as_deref(),
        Some("hello"),
        "the copy's own text"
    );
}

/// A blob of 12-byte records, each naming an entity at byte 4, as a module's list of entities
/// may be laid out.
const REFS: &str = "game::refs";

/// The bytes of [`REFS`] naming `targets`.
fn refs(targets: &[Entity]) -> Vec<u8> {
    let record = |t: &Entity| [7u32.to_le_bytes().as_slice(), &t.to_bits().to_le_bytes()].concat();
    targets.iter().flat_map(record).collect()
}

#[test]
fn a_declared_entity_blob_holds_the_assets_its_records_name() {
    let files = [("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")];
    let root = project("entity-blob", &files);
    let app = App::new();
    // Declared before `luna.assets` loads, as a module loaded first declares it.
    let _declared = luna_scene::entity_blob(&app.registry, REFS, 12, 4);
    let mut app = with_modules(app, &root);
    let [a, b, c] = ["a.txt", "b.txt", "c.txt"].map(|p| load(&mut app, p));
    let blob = app.registry.register_blob(REFS);
    let holder = app.registry.spawn_empty();
    app.registry.set_blob(holder, blob, refs(&[a, b]));

    after(&mut app, 11_000);
    after(&mut app, 11_000);
    let states = |app: &App| [a, b, c].map(|e| state(app, e));
    assert_eq!(states(&app), [Asset::READY, Asset::READY, Asset::UNLOADED]);

    app.registry.set_blob(holder, blob, refs(&[a]));
    after(&mut app, 11_000);
    assert_eq!(
        states(&app),
        [Asset::READY, Asset::UNLOADED, Asset::UNLOADED],
        "a record no longer there holds nothing"
    );

    app.registry.despawn(holder);
    after(&mut app, 11_000);
    assert_eq!(state(&app, a), Asset::UNLOADED);
}

#[test]
fn a_declared_holding_blob_keeps_its_asset_in_use() {
    let root = project("holding-blob", &[("a.txt", "hello"), ("b.txt", "b")]);
    let mut app = app(&root);
    let [a, b] = ["a.txt", "b.txt"].map(|p| load(&mut app, p));
    let _declared = luna_scene::holding_blob(&app.registry, "game::pinned");
    let pinned = app.registry.register_blob("game::pinned");
    // Held by any entity of the asset's tree, as code writes it on an asset after it loads.
    let hello = part(&app, a, "hello");
    app.registry.set_blob(hello, pinned, b"yes".to_vec());

    after(&mut app, 11_000);
    after(&mut app, 11_000);
    assert_eq!(state(&app, a), Asset::READY);
    assert_eq!(state(&app, b), Asset::UNLOADED, "nothing holds it");

    app.registry.remove_blob(hello, pinned);
    after(&mut app, 11_000);
    assert_eq!(state(&app, a), Asset::UNLOADED);
}

#[test]
fn a_spawned_tree_reloads_the_stubs_its_declared_blobs_name() {
    let files = [
        ("a.txt", "a"),
        (
            "crate.scene.toml",
            "[scene]\nid = \"6x7v05xdyj\"\n\n[[entity]]\nname = \"lid\"\n",
        ),
    ];
    let root = project("spawned-blob", &files);
    let mut app = app(&root);
    let _declared = luna_scene::entity_blob(&app.registry, REFS, 12, 4);
    let prefab = load(&mut app, "crate.scene.toml");
    let a = load(&mut app, "a.txt");
    // Code names `a` in a blob of the prefab's part; nothing uses the prefab, so `a` goes.
    let lid = app.registry.children(prefab).next().unwrap();
    let blob = app.registry.register_blob(REFS);
    app.registry.set_blob(lid, blob, refs(&[a]));
    after(&mut app, 11_000);
    assert_eq!(state(&app, a), Asset::UNLOADED);

    let copy = luna_scene::instantiate(&mut app.registry, prefab, None).unwrap();
    let copied = app.registry.children(copy).next().unwrap();
    assert_eq!(blob_of(&app, copied), Some(refs(&[a])));
    assert_eq!(
        state(&app, a),
        Asset::READY,
        "loaded again before the call returned"
    );
    assert_eq!(text(&app, a).as_deref(), Some("a"));
}

fn blob_of(app: &App, e: Entity) -> Option<Vec<u8>> {
    blob(&app.registry, e, REFS).map(<[u8]>::to_vec)
}
