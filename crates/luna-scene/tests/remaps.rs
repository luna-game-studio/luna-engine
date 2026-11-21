//! Assets remapped per language: while a language whose string table names, under `[assets]`,
//! an asset to show in place of another is active, that asset keeps its entity and loads with
//! the other's payload, and a switch writes the remapped assets in use over in place through
//! the residency reload list.

use std::path::{Path, PathBuf};

use luna_abi::status;
use luna_app::{ApiCall, App, Module, ModuleContext, ModuleError, ModuleManifest, StringsFile};
use luna_ecs::{Component, Entity, Registry, component};
use luna_i18n::I18nModule;
use luna_resource::{ResourceModule, advance_clock};
use luna_scene::{
    ASSETS, Asset, AssetId, AssetSettings, AssetsModule, Import, ImporterName, SOURCE_BLOB,
    SceneModule, importer_api,
};
use serde_json::{Value, json};

/// The image importer's payload: the source's bytes.
const PIXELS: &str = "game::pixels";
const TABLE: &str = "game.image.v1";

const TITLE: &str = "7n6g68cgg2";
const TITLE_ZH: &str = "4kq1v0d2xe";
const TITLE_FR: &str = "w84e430t70";

component! {
    /// Names an entity, as a game's component does.
    #[derive(Default)]
    pub struct Pointer { pub at: Option<Entity> }
}

/// Imports an image: the source's bytes as blob `PIXELS` on the asset.
fn import_image(call: &mut ApiCall) -> i32 {
    let Ok(input) = call.input::<Import>() else {
        return status::INVALID;
    };
    let Some(w) = call.registry.write() else {
        return status::WRONG_PHASE;
    };
    let source = w.blob(input.source.unwrap(), w.blob_id(SOURCE_BLOB).unwrap());
    let bytes = source.unwrap().to_vec();
    let pixels = w.register_blob(PIXELS);
    w.set_blob(input.asset.unwrap(), pixels, bytes);
    status::OK
}

/// `.png` files through `game.image`.
struct ImageImporter;

impl Module for ImageImporter {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.image_import", "0.1.0")
            .provides_api(TABLE, 0)
            .uses_api(importer_api::NAME, 0)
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
            import_image,
        )?;
        let w = ctx.registry();
        w.register_blob(PIXELS);
        w.register::<Pointer>();
        let importers = ctx.api(importer_api::NAME)?;
        let w = ctx.registry();
        let name = ImporterName {
            extension: w.intern("png").0,
            importer: w.intern(TABLE).0,
            version: 1,
            settings: u32::MAX,
        };
        importer_api::register(&importers, w, &name)
            .map(drop)
            .map_err(|s| ModuleError::Failed(format!("register failed: {s}")))
    }
}

/// A picture at `path` with id `id` holding `pixels`, and its description.
fn picture(path: &str, id: &str, pixels: &str) -> [(String, String); 2] {
    [
        (path.to_string(), pixels.to_string()),
        (
            format!("{path}.import"),
            format!("[import]\nid = \"{id}\"\nimporter = \"game.image\"\n"),
        ),
    ]
}

const EN: &str = "[menu.start]\ntext = \"Start\"\n";

/// The Chinese table: `textures/<name>.png` shows `textures/<name>.zh-CN.png` for each name.
fn chinese(pairs: &[(&str, &str, &str)]) -> String {
    let mut zh = "[assets]\n".to_string();
    for (name, id, zh_id) in pairs {
        zh += &format!("\"@textures/{name}.png#{id}\" = \"@textures/{name}.zh-CN.png#{zh_id}\"\n");
    }
    zh
}

/// A fresh project named after `test` holding `files`.
fn project(test: &str, files: &[(String, String)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("remaps-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    for (path, text) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    root
}

/// The title picture in English and Chinese, and the tables remapping it.
fn title_project(test: &str) -> PathBuf {
    let mut files: Vec<(String, String)> = [
        picture("textures/title.png", TITLE, "Title"),
        picture("textures/title.zh-CN.png", TITLE_ZH, "标题"),
    ]
    .into_iter()
    .flatten()
    .collect();
    files.push(("strings/en.strings".into(), EN.into()));
    files.push((
        "strings/zh-CN.strings".into(),
        chinese(&[("title", TITLE, TITLE_ZH)]),
    ));
    project(test, &files)
}

/// The modules of `app` but `luna.assets`, which `assets` is.
fn with(assets: AssetsModule) -> App {
    luna_i18n::testing::set_system_languages(&["en-US"]);
    let mut app = App::new();
    app.add_module(ResourceModule::default()).unwrap();
    app.add_module(SceneModule).unwrap();
    app.add_module(assets).unwrap();
    app.add_module(ImageImporter).unwrap();
    app.add_module(I18nModule::default()).unwrap();
    settings(&mut app).watch_ms = 0;
    app
}

/// An App over the project at `root` with the image importer, `luna.i18n` (in English) and the
/// clock of `luna.resource`; the watch is off.
fn app(root: &Path) -> App {
    with(AssetsModule::new(root.to_str().unwrap()))
}

fn settings(app: &mut App) -> &mut AssetSettings {
    let s = app.registry.find_singleton(ASSETS).unwrap();
    app.registry.get_mut::<AssetSettings>(s).unwrap()
}

/// Switches to `tag` and runs a frame.
fn switch(app: &mut App, tag: &str) {
    luna_i18n::set_language(&mut app.registry, tag).unwrap();
    app.update();
}

fn load(app: &mut App, path: &str) -> Entity {
    luna_scene::load_path(&mut app.registry, path).unwrap()
}

fn bits(id: &str) -> u64 {
    luna_data::AssetId::parse(id).unwrap().bits()
}

fn pixels(app: &App, asset: Entity) -> Option<String> {
    let w: &Registry = &app.registry;
    let bytes = w.blob(asset, w.blob_id(PIXELS)?)?;
    Some(String::from_utf8(bytes.to_vec()).unwrap())
}

fn state(app: &App, asset: Entity) -> u32 {
    app.registry.get::<Asset>(asset).unwrap().state
}

fn stats(app: &mut App) -> Value {
    app.invoke("asset.stats", json!({})).unwrap()
}

#[test]
fn a_remapped_texture_loads_with_the_language_s_payload_and_keeps_its_entity() {
    let root = title_project("loads");
    let mut app = app(&root);
    switch(&mut app, "zh-CN");
    let title = load(&mut app, "textures/title.png");
    assert_eq!(pixels(&app, title).as_deref(), Some("标题"));
    assert_eq!(app.registry.get::<AssetId>(title).unwrap().id, bits(TITLE));
    assert_eq!(
        luna_scene::load_asset(&mut app.registry, bits(TITLE), ""),
        Ok(title)
    );
    assert_eq!(
        luna_scene::find(&app.registry, bits(TITLE_ZH)),
        None,
        "the Chinese picture is no asset of its own"
    );

    let holder = app.registry.spawn((Pointer { at: Some(title) },));
    switch(&mut app, "en");
    assert_eq!(pixels(&app, title).as_deref(), Some("Title"));
    assert_eq!(app.registry.get::<AssetId>(title).unwrap().id, bits(TITLE));
    assert_eq!(app.registry.get::<Pointer>(holder).unwrap().at, Some(title));
    assert_eq!(
        luna_scene::find_path(&app.registry, "textures/title.png"),
        Some(title)
    );

    let mut fresh = self::app(&root);
    switch(&mut fresh, "zh-CN");
    std::fs::write(
        root.join("textures/title.zh-CN.png"),
        format!("[png]\nid = \"{TITLE_ZH}\"\nPointer = {{}}\n"),
    )
    .unwrap();
    luna_scene::register_kind(&mut fresh.registry, "png", Pointer::NAME).unwrap();
    let err = luna_scene::load_asset(&mut fresh.registry, bits(TITLE), "").unwrap_err();
    assert!(err.contains("not an import source"), "{err}");
}

/// Six MiB of pixels.
fn six_mib() -> String {
    "z".repeat(6 << 20)
}

/// Three big pictures, each with a small Chinese one, loaded in English and in use.
fn three(test: &str) -> (App, [Entity; 3]) {
    three_of(test, 1, true)
}

/// Three six-MiB pictures loaded in English, each with a Chinese one of its name `zh` times, and
/// whether something names them.
fn three_of(test: &str, zh: usize, used: bool) -> (App, [Entity; 3]) {
    let names = [("a", TITLE, TITLE_ZH), ("b", TITLE_FR, "2jcsb9g1a3")];
    let names = [names[0], names[1], ("c", "e4k62kd2pa", "6x7v05xdyj")];
    let big = six_mib();
    let mut files: Vec<(String, String)> = Vec::new();
    for (name, id, zh_id) in names {
        files.extend(picture(&format!("textures/{name}.png"), id, &big));
        let pixels = name.repeat(zh);
        files.extend(picture(
            &format!("textures/{name}.zh-CN.png"),
            zh_id,
            &pixels,
        ));
    }
    files.push(("strings/en.strings".into(), EN.into()));
    files.push(("strings/zh-CN.strings".into(), chinese(&names)));
    let mut app = app(&project(test, &files));
    let mut assets = names.map(|(name, _, _)| load(&mut app, &format!("textures/{name}.png")));
    for a in assets.iter().filter(|_| used) {
        app.registry.spawn((Pointer { at: Some(*a) },));
    }
    assets.sort();
    (app, assets)
}

#[test]
fn a_switch_reloads_remapped_assets_in_use_within_reload_mb_a_frame() {
    let (mut app, assets) = three("bounded");
    settings(&mut app).reload_mb = 8;
    let chinese = |app: &App| assets.map(|a| pixels(app, a).is_some_and(|p| p.len() == 1));

    switch(&mut app, "zh-CN");
    assert_eq!(
        chinese(&app),
        [true; 3],
        "the Chinese pictures are a byte each: all three fit in one frame"
    );

    switch(&mut app, "en");
    assert_eq!(
        chinese(&app),
        [false, true, true],
        "one of six MiB fits in 8 MiB, lowest entity first"
    );
    app.update();
    assert_eq!(chinese(&app), [false, false, true]);
    app.update();
    assert_eq!(chinese(&app), [false; 3]);
    let s = stats(&mut app);
    assert_eq!(
        (
            s["reloads"].as_u64(),
            s["remap_reloads"].as_u64(),
            s["reloads_deferred"].as_u64()
        ),
        (Some(6), Some(6), Some(2)),
        "each waiting reload counted once"
    );
}

#[test]
fn the_old_payload_stays_until_the_new_one_is_written() {
    let (mut app, assets) = three("old-payload");
    settings(&mut app).reload_mb = 1;
    switch(&mut app, "zh-CN");
    switch(&mut app, "en");
    let [_, b, c] = assets;
    for (later, name) in [(b, "b"), (c, "c")] {
        assert_eq!(state(&app, later), Asset::READY, "never a stub");
        assert_eq!(
            pixels(&app, later).as_deref(),
            Some(name),
            "the Chinese picture"
        );
    }
    let list = app
        .invoke("asset.list", json!({ "under": "textures" }))
        .unwrap();
    let row = |path: &str| list.as_array().unwrap().iter().find(|r| r["path"] == path);
    assert_eq!(row("textures/c.png").unwrap()["state"], "ready");

    app.update();
    assert_eq!(pixels(&app, b).map(|p| p.len()), Some(6 << 20));
    assert_eq!(pixels(&app, c).as_deref(), Some("c"));
    app.update();
    assert_eq!(pixels(&app, c).map(|p| p.len()), Some(6 << 20));
}

#[test]
fn a_stub_reloads_with_the_active_language_s_remap() {
    let mut app = app(&title_project("stub"));
    let title = load(&mut app, "textures/title.png");
    advance_clock(&app.registry, 11_000);
    app.update();
    assert_eq!(state(&app, title), Asset::UNLOADED);

    switch(&mut app, "zh-CN");
    assert_eq!(state(&app, title), Asset::UNLOADED, "nothing uses it");
    assert_eq!(stats(&mut app)["reloads"], 0);

    assert_eq!(load(&mut app, "textures/title.png"), title);
    assert_eq!(pixels(&app, title).as_deref(), Some("标题"));
    let s = stats(&mut app);
    assert_eq!(
        (s["reloads"].as_u64(), s["remap_reloads"].as_u64()),
        (Some(1), Some(0))
    );

    advance_clock(&app.registry, 11_000);
    app.update();
    assert_eq!(
        state(&app, title),
        Asset::UNLOADED,
        "a remapped import unloads too"
    );
    switch(&mut app, "en");
    assert_eq!(load(&mut app, "textures/title.png"), title);
    assert_eq!(pixels(&app, title).as_deref(), Some("Title"));
}

/// An import's pack entry: a root holding `pixels`.
fn entry(id: &str, path: &str, pixels: &str) -> luna_scene::PackEntry {
    let mut w = Registry::new();
    let blob = w.register_blob(PIXELS);
    let root = w.spawn_empty();
    w.set_blob(root, blob, pixels.as_bytes().to_vec());
    luna_scene::PackEntry {
        id: bits(id),
        kind: "import".into(),
        path: path.into(),
        data: w.snapshot_tree(root).unwrap(),
    }
}

fn table(path: &str, json: &str) -> luna_scene::PackEntry {
    luna_scene::PackEntry {
        id: 0,
        kind: "strings".into(),
        path: path.into(),
        data: json.as_bytes().to_vec(),
    }
}

/// A packed game holding the title picture in English and Chinese and the tables remapping it.
fn packed() -> App {
    let zh = format!(
        r#"{{"assets":{{"@textures/title.png#{TITLE}":"@textures/title.zh-CN.png#{TITLE_ZH}"}}}}"#
    );
    let pack = luna_scene::write_pack(vec![
        entry(TITLE, "textures/title.png", "Title"),
        entry(TITLE_ZH, "textures/title.zh-CN.png", "标题"),
        table(
            "strings/en.strings.json",
            r#"{"menu":{"start":{"text":"Start"}}}"#,
        ),
        table("strings/zh-CN.strings.json", &zh),
    ]);
    let nowhere = concat!(env!("CARGO_TARGET_TMPDIR"), "/remaps-no-project");
    let packs = vec![luna_scene::Pack::read(pack).unwrap()];
    with(AssetsModule::new(nowhere).with_packs(packs))
}

#[test]
fn a_remap_from_a_packed_game_reads_the_target_s_pack_entry() {
    let mut app = packed();
    switch(&mut app, "zh-CN");
    let title = luna_scene::load_asset(&mut app.registry, bits(TITLE), "").unwrap();
    assert_eq!(pixels(&app, title).as_deref(), Some("标题"));
    assert_eq!(app.registry.get::<AssetId>(title).unwrap().id, bits(TITLE));
    assert_eq!(state(&app, title), Asset::READY);

    switch(&mut app, "en");
    assert_eq!(pixels(&app, title).as_deref(), Some("Title"));
}

#[test]
fn a_packed_asset_loaded_again_in_english_takes_the_next_switch() {
    let mut app = packed();
    switch(&mut app, "zh-CN");
    let title = luna_scene::load_asset(&mut app.registry, bits(TITLE), "").unwrap();
    assert_eq!(pixels(&app, title).as_deref(), Some("标题"));
    app.registry.despawn(title);

    switch(&mut app, "en");
    let title = luna_scene::load_asset(&mut app.registry, bits(TITLE), "").unwrap();
    assert_eq!(pixels(&app, title).as_deref(), Some("Title"));
    let list = app.invoke("asset.list", json!({})).unwrap();
    let row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["path"] == "textures/title.png");
    assert_eq!(
        row.unwrap().get("remapped_from"),
        None,
        "it shows its own payload"
    );

    switch(&mut app, "zh-CN");
    app.update();
    assert_eq!(pixels(&app, title).as_deref(), Some("标题"));
}

#[test]
fn the_cook_packs_each_listed_language_s_remap_targets() {
    let mut files: Vec<(String, String)> = [
        picture("textures/title.png", TITLE, "Title"),
        picture("textures/title.zh-CN.png", TITLE_ZH, "标题"),
        picture("textures/title.fr.png", TITLE_FR, "Titre"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let fr = format!(
        "[assets]\n\"@textures/title.png#{TITLE}\" = \"@textures/title.fr.png#{TITLE_FR}\"\n"
    );
    files.extend([
        ("strings/en.strings".into(), EN.into()),
        (
            "strings/zh-CN.strings".into(),
            chinese(&[("title", TITLE, TITLE_ZH)]),
        ),
        ("strings/fr.strings".into(), fr),
        (
            "packages/web.package".into(),
            format!(
                "[package]\nplatform = \"web\"\nprofile = \"release\"\noutput = \"out/web.lpk\"\n\
                 languages = [\"en\", \"zh-CN\"]\ninclude = [\"@textures/title.png#{TITLE}\"]\n"
            ),
        ),
    ]);
    let root = project("cook", &files);
    let assets = AssetsModule::new(root.to_str().unwrap()).with_project(
        luna_data::toml::parse(
            "[project]\nname = \"Game\"\nlanguages = [\"en\", \"zh-CN\", \"fr\"]\n",
        )
        .unwrap(),
    );
    let mut app = with(assets);
    app.invoke("asset.pack", json!({ "package": "web" }))
        .unwrap_or_else(|e| panic!("{e}"));
    let pack = luna_scene::Pack::read(std::fs::read(root.join("out/web.lpk")).unwrap()).unwrap();

    let zh = pack
        .get(bits(TITLE_ZH))
        .expect("Chinese is packed, so is its title");
    assert_eq!((zh.kind, zh.path), ("import", "textures/title.zh-CN.png"));
    assert!(pack.get(bits(TITLE)).is_some());
    assert!(
        pack.get(bits(TITLE_FR)).is_none(),
        "French is not packed, nor its title"
    );
}

#[test]
fn asset_list_shows_remapped_from_and_asset_stats_counts_remap_reloads() {
    let mut app = app(&title_project("list"));
    load(&mut app, "textures/title.png");
    let row = |app: &mut App, path: &str| {
        let list = app
            .invoke("asset.list", json!({ "kind": "import" }))
            .unwrap();
        let rows = list.as_array().unwrap();
        rows.iter().find(|r| r["path"] == path).unwrap().clone()
    };
    assert_eq!(
        row(&mut app, "textures/title.png").get("remapped_from"),
        None
    );

    switch(&mut app, "zh-CN");
    let title = row(&mut app, "textures/title.png");
    assert_eq!(title["state"], "warm", "loaded, and nothing names it");
    assert_eq!(title["remapped_from"], "textures/title.zh-CN.png");
    let zh = row(&mut app, "textures/title.zh-CN.png");
    assert_eq!(
        (zh["state"].as_str(), zh.get("remapped_from")),
        (Some("not_loaded"), None)
    );
    let s = stats(&mut app);
    assert_eq!(
        (s["reloads"].as_u64(), s["remap_reloads"].as_u64()),
        (Some(1), Some(1))
    );

    switch(&mut app, "en");
    assert_eq!(
        row(&mut app, "textures/title.png").get("remapped_from"),
        None
    );
    let s = stats(&mut app);
    assert_eq!(
        (s["reloads"].as_u64(), s["remap_reloads"].as_u64()),
        (Some(2), Some(2))
    );
}

#[test]
fn a_change_of_the_remap_target_s_source_reloads_the_remapped_asset() {
    let root = title_project("watch-target");
    let mut app = app(&root);
    switch(&mut app, "zh-CN");
    let title = load(&mut app, "textures/title.png");
    // Another size, so the watch sees the change whatever the file system's time resolution.
    std::fs::write(root.join("textures/title.zh-CN.png"), "新的标题").unwrap();
    settings(&mut app).watch_ms = 1;
    app.update();
    assert_eq!(pixels(&app, title).as_deref(), Some("新的标题"));
}

#[test]
fn a_change_of_its_own_source_while_remapped_shows_with_its_own_language() {
    let root = title_project("watch-own");
    let mut app = app(&root);
    let title = load(&mut app, "textures/title.png");
    switch(&mut app, "zh-CN");
    assert_eq!(pixels(&app, title).as_deref(), Some("标题"));
    std::fs::write(root.join("textures/title.png"), "A new title").unwrap();
    settings(&mut app).watch_ms = 1;
    app.update();
    assert_eq!(
        pixels(&app, title).as_deref(),
        Some("标题"),
        "the remap's payload stays"
    );

    switch(&mut app, "en");
    assert_eq!(pixels(&app, title).as_deref(), Some("A new title"));
}

#[test]
fn an_asset_first_loaded_remapped_unloads_after_the_idle_time() {
    let mut app = app(&title_project("unloads"));
    switch(&mut app, "zh-CN");
    let title = load(&mut app, "textures/title.png");
    advance_clock(&app.registry, 11_000);
    app.update();
    assert_eq!(state(&app, title), Asset::UNLOADED);
    assert_eq!(load(&mut app, "textures/title.png"), title);
    assert_eq!(pixels(&app, title).as_deref(), Some("标题"));
}

#[test]
fn a_switch_leaves_unused_assets_unused_and_never_reloads_a_stub() {
    let (mut app, assets) = three_of("unused", 6 << 20, false);
    settings(&mut app).reload_mb = 1;
    switch(&mut app, "zh-CN");
    advance_clock(&app.registry, 11_000);
    app.update();
    app.update();
    app.update();
    assert_eq!(assets.map(|a| state(&app, a)), [Asset::UNLOADED; 3]);
    let s = stats(&mut app);
    assert_eq!(
        (s["in_use"].as_u64(), s["unloaded"].as_u64()),
        (Some(0), Some(3))
    );
}

#[test]
fn a_switch_back_before_the_list_drains_reloads_only_what_changed() {
    let (mut app, assets) = three_of("back", 6 << 20, true);
    settings(&mut app).reload_mb = 8;
    let first = |app: &App| assets.map(|a| pixels(app, a).unwrap().chars().next().unwrap());
    switch(&mut app, "zh-CN");
    assert_eq!(
        first(&app),
        ['a', 'z', 'z'],
        "one Chinese picture of six MiB a frame"
    );
    switch(&mut app, "en");
    app.update();
    app.update();
    assert_eq!(first(&app), ['z'; 3]);
    let s = stats(&mut app);
    assert_eq!(
        (s["reloads"].as_u64(), s["remap_reloads"].as_u64()),
        (Some(2), Some(2)),
        "the first picture there and back"
    );
}

/// A static module whose compiled-in Chinese table remaps the title.
struct Remapping;

impl Module for Remapping {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.titles", "0.1.0")
    }
    fn load(&mut self, _: &mut ModuleContext) -> Result<(), ModuleError> {
        Ok(())
    }
    fn strings(&self) -> Vec<StringsFile> {
        vec![StringsFile::Embedded(
            "strings/zh-CN.strings",
            r#"{"assets":{"@textures/title.png#7n6g68cgg2":"@textures/title.zh-CN.png#4kq1v0d2xe"}}"#,
        )]
    }
}

/// The title pictures, `zh` as the project's Chinese table, and a package of English and
/// Chinese including the title.
fn cook_project(test: &str, zh: &str) -> PathBuf {
    let mut files: Vec<(String, String)> = [
        picture("textures/title.png", TITLE, "Title"),
        picture("textures/title.zh-CN.png", TITLE_ZH, "标题"),
    ]
    .into_iter()
    .flatten()
    .collect();
    files.extend([
        ("strings/en.strings".into(), EN.into()),
        ("strings/zh-CN.strings".into(), zh.into()),
        (
            "packages/web.package".into(),
            format!(
                "[package]\nplatform = \"web\"\nprofile = \"release\"\noutput = \"out/web.lpk\"\n\
                 languages = [\"en\", \"zh-CN\"]\ninclude = [\"@textures/title.png#{TITLE}\"]\n"
            ),
        ),
    ]);
    project(test, &files)
}

fn cook_app(root: &Path) -> App {
    let assets = AssetsModule::new(root.to_str().unwrap()).with_project(
        luna_data::toml::parse("[project]\nname = \"Game\"\nlanguages = [\"en\", \"zh-CN\"]\n")
            .unwrap(),
    );
    with(assets)
}

#[test]
fn the_cook_packs_the_remap_targets_of_a_static_module_s_tables() {
    let root = cook_project(
        "cook-static",
        "[menu.start]\ntext = \"开始\"\nsource = \"87e8621085cbb69a\"\n",
    );
    let mut app = cook_app(&root);
    app.add_module(Remapping).unwrap();
    app.invoke("asset.pack", json!({ "package": "web" }))
        .unwrap_or_else(|e| panic!("{e}"));
    let pack = luna_scene::Pack::read(std::fs::read(root.join("out/web.lpk")).unwrap()).unwrap();
    assert!(pack.get(bits(TITLE_ZH)).is_some());
}

#[test]
fn the_cook_fails_on_a_remap_target_that_is_no_asset_with_its_position() {
    let pair = |to: &str| format!("[assets]\n\"@textures/title.png#{TITLE}\" = {to}\n");
    let at = "strings/zh-CN.strings:2:36";
    for (to, why) in [
        (
            "3".to_string(),
            format!("{at}: [assets] takes the asset shown instead: \"@path#id\""),
        ),
        (
            "\"@textures/title.zh-CN.png#4nqfxpn5nv\"".to_string(),
            format!("{at}: @textures/title.zh-CN.png#4nqfxpn5nv names no asset of the project"),
        ),
    ] {
        let root = cook_project("cook-nothing", &pair(&to));
        let mut app = cook_app(&root);
        let e = app
            .invoke("asset.pack", json!({ "package": "web" }))
            .unwrap_err();
        assert!(e.to_string().contains(&why), "{e}");
    }
}
