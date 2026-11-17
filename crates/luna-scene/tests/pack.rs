//! The pack: entries by id and path, written index-last and read with bounds checks.

use luna_scene::{Pack, PackEntry, write_pack};

fn entries() -> Vec<PackEntry> {
    let entry = |id, kind: &str, path: &str, data: &[u8]| PackEntry {
        id,
        kind: kind.into(),
        path: path.into(),
        data: data.to_vec(),
    };
    vec![
        entry(7, "scene", "scenes/main.scene.toml", b"main scene"),
        entry(0, "raw", "fonts/LICENSE.txt", b"license"),
        entry(3, "import", "a.png", b"pixels"),
        entry(0, "project", "project.luna", b"[project]\n"),
    ]
}

#[test]
fn a_pack_round_trips_and_finds_assets_by_id_and_path() {
    let bytes = write_pack(entries());
    assert_eq!(&bytes[..8], b"LUNAPACK");
    let pack = Pack::read(bytes).unwrap();
    let main = pack.get(7).unwrap();
    assert_eq!(
        (main.kind, main.path, main.data),
        ("scene", "scenes/main.scene.toml", &b"main scene"[..])
    );
    assert_eq!(pack.get(3).unwrap().data, b"pixels");
    assert!(pack.get(5).is_none());
    assert_eq!(pack.get_path("a.png").unwrap().id, 3);
    let raw = pack.get_path("fonts/LICENSE.txt").unwrap();
    assert_eq!((raw.id, raw.kind, raw.data), (0, "raw", &b"license"[..]));
    assert_eq!(pack.get_path("project.luna").unwrap().data, b"[project]\n");
    assert!(pack.get_path("b.png").is_none());
    let order: Vec<(u64, &str)> = pack.entries().map(|e| (e.id, e.path)).collect();
    assert_eq!(
        order,
        [
            (0, "fonts/LICENSE.txt"),
            (0, "project.luna"),
            (3, "a.png"),
            (7, "scenes/main.scene.toml")
        ],
        "sorted by id, then path"
    );
}

#[test]
fn a_truncated_or_malformed_pack_is_refused() {
    let bytes = write_pack(entries());
    for n in 0..bytes.len() {
        assert!(Pack::read(bytes[..n].to_vec()).is_err(), "cut at {n}");
    }
    let mut bad_magic = bytes.clone();
    bad_magic[0] = b'X';
    assert!(Pack::read(bad_magic).is_err());
    let mut bad_format = bytes.clone();
    bad_format[8] = 2;
    assert!(Pack::read(bad_format).is_err());
    // The trailer names an index offset past the end.
    let mut bad_index = bytes.clone();
    let n = bad_index.len();
    bad_index[n - 8..].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(Pack::read(bad_index).is_err());
    // Every byte of the index and strings flipped in turn: refused, or still in bounds.
    let index = u64::from_le_bytes(bytes[n - 8..].try_into().unwrap()) as usize;
    for i in index..n - 8 {
        let mut b = bytes.clone();
        b[i] ^= 0xff;
        if let Ok(pack) = Pack::read(b) {
            for e in pack.entries() {
                assert!(e.data.len() <= n);
            }
        }
    }
}

#[test]
fn a_mapped_pack_reads_the_same_entries_as_one_in_memory() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let bytes = write_pack(entries());
    let file = dir.join("mapped.lpk");
    std::fs::write(&file, &bytes).unwrap();
    let mapped = Pack::map(&file).unwrap();
    let read = Pack::read(bytes).unwrap();
    let all = |p: &Pack| -> Vec<(u64, String, String, Vec<u8>)> {
        let e = p.entries();
        e.map(|e| (e.id, e.kind.into(), e.path.into(), e.data.into()))
            .collect()
    };
    assert_eq!(all(&mapped), all(&read));
    assert_eq!(mapped.get(3).unwrap().data, b"pixels");
    assert_eq!(
        mapped.get_path("project.luna").unwrap().data,
        b"[project]\n"
    );

    let bad = dir.join("mapped-bad.lpk");
    std::fs::write(&bad, b"LUNAPACK and nothing a pack holds").unwrap();
    assert!(Pack::map(&bad).is_err(), "checked as a read pack is");
    assert!(Pack::map(dir.join("no-such.lpk")).is_err());
}

mod mounts {
    use luna_abi::status;
    use luna_app::App;
    use luna_ecs::{Entity, Prefab};
    use luna_scene::{
        AssetsModule, Mount, Pack, PackEntry, SOURCE_BLOB, SceneModule, Transform, assets_api,
        write_pack,
    };
    use serde_json::json;

    const ID: &str = "2jcsb9g1a3";

    /// An App with `luna.assets` over a root that has no files.
    fn app() -> App {
        let mut app = App::new();
        app.add_module(SceneModule).unwrap();
        let root = concat!(env!("CARGO_TARGET_TMPDIR"), "/no-such-project");
        app.add_module(AssetsModule::new(root)).unwrap();
        app
    }

    /// The binary scene of an asset whose root sits at `x`.
    fn scene_at(x: f32) -> Vec<u8> {
        let mut app = app();
        let scene = json!({ "scene": { "id": ID, "Transform": { "translation": [x, 0, 0] } } });
        let root = app.invoke("scene.load", json!({ "scene": scene })).unwrap();
        let root = Entity::from_bits(root["root"].as_u64().unwrap()).unwrap();
        luna_scene::save(&app.registry, root).unwrap()
    }

    fn pack_at(x: f32) -> Vec<u8> {
        let id = luna_data::AssetId::parse(ID).unwrap().bits();
        write_pack(vec![PackEntry {
            id,
            kind: "scene".into(),
            path: "a.scene.toml".into(),
            data: scene_at(x),
        }])
    }

    /// Mounts `bytes` through `luna.assets.v1` `mount`.
    fn mount(app: &mut App, bytes: Vec<u8>) -> Result<(), i32> {
        let blob = app.registry.register_blob(SOURCE_BLOB);
        let source = app.registry.spawn_empty();
        app.registry.set_blob(source, blob, bytes);
        let api = luna_app::provided_api(&app.registry, assets_api::NAME).unwrap();
        let input = Mount {
            source: Some(source),
        };
        let done = assets_api::mount(&api, &mut app.registry, &input).map(drop);
        app.registry.despawn(source);
        done
    }

    #[test]
    fn a_later_mount_overrides_an_asset_of_an_earlier_one() {
        let mut app = app();
        mount(&mut app, pack_at(1.0)).unwrap();
        mount(&mut app, pack_at(2.0)).unwrap();
        let id = luna_data::AssetId::parse(ID).unwrap().bits();
        let path = luna_scene::asset_path(&app.registry, id);
        assert_eq!(path.as_deref(), Some("a.scene.toml"));
        let asset = luna_scene::load_path(&mut app.registry, "a.scene.toml").unwrap();
        assert_eq!(
            luna_scene::load_asset(&mut app.registry, id, "").unwrap(),
            asset
        );
        assert_eq!(
            luna_scene::find_path(&app.registry, "a.scene.toml"),
            Some(asset)
        );
        let t = app.registry.get::<Transform>(asset).unwrap();
        assert_eq!(t.translation, [2.0, 0.0, 0.0], "the later mount wins");
        assert!(
            app.registry.get::<Prefab>(asset).is_some(),
            "a scene asset is a prefab"
        );
    }

    #[test]
    fn a_truncated_or_malformed_pack_is_refused_before_anything_loads() {
        let mut app = app();
        let good = pack_at(1.0);
        assert!(Pack::read(good.clone()).is_ok());
        let before = app.registry.entity_count();
        let cut = [good[..good.len() - 1].to_vec(), good[..40].to_vec()];
        for bad in cut.into_iter().chain([b"LUNAPACK".to_vec()]) {
            assert_eq!(mount(&mut app, bad), Err(status::INVALID));
        }
        assert_eq!(app.registry.entity_count(), before, "nothing loads");
        let id = luna_data::AssetId::parse(ID).unwrap().bits();
        assert_eq!(luna_scene::asset_path(&app.registry, id), None);
    }
}

/// Cooks the `web` package of a project at a fresh root whose package file is `package`, in an
/// App with `luna.scene` and `luna.assets`; the pack.
fn cook_docs(test: &str, package: &str) -> Pack {
    let (root, mut app) = docs_project(test, package);
    app.invoke("asset.pack", serde_json::json!({ "package": "web" }))
        .unwrap();
    Pack::read(std::fs::read(root.join("out/web.lpk")).unwrap()).unwrap()
}

/// An empty project at a fresh root with `package` as `packages/web.luna`, and an App on it.
fn docs_project(test: &str, package: &str) -> (std::path::PathBuf, luna_app::App) {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("packages")).unwrap();
    std::fs::write(root.join("packages/web.luna"), package).unwrap();
    let mut app = luna_app::App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    let assets = luna_scene::AssetsModule::new(root.to_str().unwrap())
        .with_project("[project]\nname = \"docs\"\n");
    app.add_module(assets).unwrap();
    (root, app)
}

const WEB: &str = "[package web]\nplatform = web\nprofile = release\noutput = \"out/web.lpk\"\n";

#[test]
fn a_package_with_docs_holds_each_enabled_module_s_operations_as_json() {
    let pack = cook_docs("pack-docs", &format!("{WEB}docs = [en]\n"));
    let operations = |module: &str| -> Vec<luna_app::DocEntry> {
        let entry = pack.get_path(&format!("docs/{module}.json")).unwrap();
        assert_eq!(entry.kind, "docs");
        serde_json::from_slice(entry.data).unwrap()
    };
    let ids = |list: &[luna_app::DocEntry]| -> Vec<String> {
        let list = list.iter().filter(|e| e.kind == "operation");
        list.map(|e| e.id.clone()).collect()
    };
    let scene = operations("luna.scene");
    let scene: Vec<_> = scene
        .into_iter()
        .filter(|e| e.kind == "operation")
        .collect();
    assert_eq!(ids(&scene), ["op.scene.save_load"]);
    assert!(!scene[0].steps.is_empty() && scene[0].examples[0].lang == "eval");
    assert_eq!(
        ids(&operations("luna.assets")),
        ["op.assets.edit_files", "op.assets.residency"]
    );
    assert!(ids(&operations("luna.core")).contains(&"op.docs.find".to_string()));

    let pack = cook_docs("pack-no-docs", WEB);
    let docs: Vec<&str> = pack
        .entries()
        .map(|e| e.path)
        .filter(|p| p.starts_with("docs/"))
        .collect();
    assert!(docs.is_empty(), "{docs:?}");
}

#[test]
fn a_package_with_docs_holds_each_module_s_component_and_channel_entries_as_json() {
    let pack = cook_docs("pack-components", &format!("{WEB}docs = [en]\n"));
    let entries = |module: &str| -> Vec<luna_app::DocEntry> {
        let entry = pack.get_path(&format!("docs/{module}.json")).unwrap();
        serde_json::from_slice(entry.data).unwrap()
    };
    let scene = entries("luna.scene");
    let transform = scene.iter().find(|e| e.id == "luna-scene::Transform");
    let transform = transform.expect("the scene's components ship with its operations");
    assert_eq!(transform.kind, "component");
    assert!(transform.summary.starts_with("Position, orientation"));
    let translation = luna_app::DocField {
        name: "translation".into(),
        ty: "f32[3]".into(),
        unit: "m".into(),
        ..Default::default()
    };
    assert_eq!(transform.fields[0], translation, "typed by its descriptor");
    let core = entries("luna.core");
    let kind_of = |id: &str| core.iter().find(|e| e.id == id).map(|e| e.kind.as_str());
    assert_eq!(kind_of("luna-ecs::Hierarchy"), Some("component"));
    assert_eq!(kind_of("luna-app::InvokeResult"), Some("channel"));
    assert_eq!(
        kind_of("docs.get"),
        None,
        "reference entries of .luna files stay out"
    );
}

#[test]
fn cook_ships_the_operations_it_is_handed() {
    let (_, mut app) = docs_project("pack-handed", WEB);
    let op = luna_app::DocEntry {
        id: "op.x".into(),
        kind: "operation".into(),
        summary: "X.".into(),
        ..Default::default()
    };
    let package = luna_scene::Package::from_text(WEB).unwrap();
    let handed = [("game.x".to_string(), vec![op.clone()])];
    let cooked = luna_scene::cook(&mut app.registry, &package, &handed, &[]).unwrap();
    let pack = Pack::read(cooked.pack).unwrap();
    let entry = pack.get_path("docs/game.x.json");
    let list: Option<Vec<luna_app::DocEntry>> =
        entry.map(|e| serde_json::from_slice(e.data).unwrap());
    assert_eq!(list, Some(vec![op]));
}

/// The ids of a translation table's entries, in the order the table writes them.
fn table_ids(file: &str) -> Vec<String> {
    let ids = file
        .lines()
        .filter_map(|l| l.strip_prefix("[\"")?.strip_suffix("\"]"));
    ids.map(String::from).collect()
}

/// The `source` line's value of entry `id` in a translation table.
fn source_in<'a>(file: &'a str, id: &str) -> &'a str {
    let entry = &file[file.find(&format!("[\"{id}\"]")).unwrap()..];
    let line = entry.lines().find_map(|l| l.strip_prefix("source = "));
    line.unwrap().trim_matches('"')
}

#[test]
fn a_package_listing_zh_cn_holds_each_module_s_translations_as_json() {
    let (root, mut app) = docs_project("pack-zh-cn", &format!("{WEB}docs = [en, zh-CN]\n"));
    app.invoke("asset.pack", serde_json::json!({ "package": "web" }))
        .unwrap();
    let pack = Pack::read(std::fs::read(root.join("out/web.lpk")).unwrap()).unwrap();
    let translations = |module: &str| -> (String, serde_json::Value) {
        let entry = pack.get_path(&format!("docs/{module}.zh-CN.json")).unwrap();
        assert_eq!(entry.kind, "docs");
        let text = String::from_utf8(entry.data.to_vec()).unwrap();
        let table = serde_json::from_str(&text).unwrap();
        (text, table)
    };
    let ids = |table: &serde_json::Value| -> Vec<String> {
        table.as_object().unwrap().keys().cloned().collect()
    };

    let file = include_str!("../docs/zh-CN.docs.toml");
    let (text, scene) = translations("luna.scene");
    assert_eq!(ids(&scene), table_ids(file));
    let served = app
        .invoke(
            "docs.get",
            serde_json::json!({ "id": "op.scene.save_load", "lang": "zh-CN" }),
        )
        .unwrap();
    let op = &scene["op.scene.save_load"];
    assert_eq!(op["summary"], served["entry"]["summary"]);
    assert_eq!(op["keywords"], served["entry"]["keywords"]);
    assert!(op["summary"].as_str().unwrap().contains("场景"), "{op}");
    assert_eq!(op["source"], source_in(file, "op.scene.save_load"));
    assert_eq!(op["steps"].as_array().map(Vec::len), Some(3), "{op}");
    assert!(
        text.starts_with(r#"{"luna-scene::AssetId":{"details":"#),
        "keys sorted: {text}"
    );

    let (_, assets) = translations("luna.assets");
    assert_eq!(
        ids(&assets),
        table_ids(include_str!("../docs/assets/zh-CN.docs.toml"))
    );
    let (_, core) = translations("luna.core");
    assert!(ids(&core).contains(&"op.docs.find".to_string()));
    assert!(
        pack.get_path("docs/luna.scene.json").is_some(),
        "the English ships with its translations"
    );
}

#[test]
fn a_package_listing_zh_cn_holds_the_module_s_table_as_json() {
    // The scene's table and transform file, with a field described and translated.
    let docs = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("pack-table-root");
    let dir = docs.join("crates/luna-scene/docs");
    let _ = std::fs::remove_dir_all(&docs);
    std::fs::create_dir_all(dir.join("component")).unwrap();
    let english = "+++\nid = \"luna-scene::Transform\"\nsummary = \"Where an entity is.\"\n+++\n\n\
                   ## Fields\n\n- `translation`: Its position.\n";
    std::fs::write(dir.join("component/Transform.md"), english).unwrap();
    let view = serde_json::json!({
        "summary": "Where an entity is.",
        "fields": { "translation": "Its position." },
    });
    let source = luna_data::json::from_value(&view).unwrap().hash64();
    // The module's table with its `Transform` entry replaced by one for this English.
    let ours = include_str!("../docs/zh-CN.docs.toml");
    let start = ours.find("[\"luna-scene::Transform\"]").unwrap();
    let end = start + ours[start..].find("\n\n").unwrap() + 2;
    let table = format!(
        "{}{}\n[\"luna-scene::Transform\"]\nsummary = \"实体所在的位置。\"\n\
         fields.translation = \"它的位置。\"\nsource = \"{source:016x}\"\n",
        &ours[..start],
        &ours[end..]
    );
    std::fs::write(dir.join("zh-CN.docs.toml"), table).unwrap();
    let (root, mut app) = docs_project("pack-table", &format!("{WEB}docs = [en, zh-CN]\n"));
    app.set_docs_root(Some(docs));
    app.invoke("asset.pack", serde_json::json!({ "package": "web" }))
        .unwrap();
    let pack = Pack::read(std::fs::read(root.join("out/web.lpk")).unwrap()).unwrap();
    let entry = pack.get_path("docs/luna.scene.zh-CN.json").unwrap();
    let scene: serde_json::Value = serde_json::from_slice(entry.data).unwrap();
    assert_eq!(
        scene["luna-scene::Transform"],
        serde_json::json!({
            "summary": "实体所在的位置。",
            "fields": { "translation": "它的位置。" },
            "source": format!("{source:016x}"),
        })
    );
    assert!(scene.get("op.scene.save_load").is_some(), "{scene}");
}

#[test]
fn a_package_listing_only_en_holds_no_translation() {
    let pack = cook_docs("pack-only-en", &format!("{WEB}docs = [en]\n"));
    assert!(pack.get_path("docs/luna.scene.json").is_some());
    let translated: Vec<&str> = pack
        .entries()
        .map(|e| e.path)
        .filter(|p| p.ends_with(".zh-CN.json"))
        .collect();
    assert!(translated.is_empty(), "{translated:?}");
}

#[test]
fn a_docs_language_spelled_otherwise_than_the_docs_spell_it_is_refused() {
    for (listed, canonical) in [
        ("zh-Hans", "zh-CN"),
        ("zh", "zh-CN"),
        ("zh-cn", "zh-CN"),
        ("zh_CN", "zh-CN"),
    ] {
        let text = format!("{WEB}docs = [en, {listed}]\n");
        let refused = luna_scene::Package::from_text(&text).unwrap_err();
        assert!(refused.starts_with("5:1: "), "{refused}");
        assert!(
            refused.contains(&format!("write `{canonical}`")),
            "{refused}"
        );
    }
    let refused = luna_scene::Package::from_text(&format!("{WEB}docs = [EN]\n")).unwrap_err();
    assert!(refused.contains("write `en`"), "{refused}");
    let ok = luna_scene::Package::from_text(&format!("{WEB}docs = [en, zh-CN, fr]\n"));
    assert_eq!(ok.unwrap().docs, ["en", "zh-CN", "fr"]);
}

#[test]
fn packing_a_language_no_enabled_module_is_translated_into_fails() {
    let (_, mut app) = docs_project("pack-fr", &format!("{WEB}docs = [en, fr]\n"));
    let refused = app
        .invoke("asset.pack", serde_json::json!({ "package": "web" }))
        .unwrap_err();
    assert_eq!(refused.status(), luna_abi::status::INVALID, "{refused}");
    let message = refused.message();
    assert!(
        message.contains("docs lists `fr`, but no enabled module's docs are translated into it"),
        "{message}"
    );
}

/// Cooks the `web` package `package` of a project whose file is `project`: the pack and what
/// `asset.pack` returned.
fn cook_project(test: &str, project: &str, package: &str) -> (Pack, serde_json::Value) {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("packages")).unwrap();
    std::fs::write(root.join("packages/web.luna"), package).unwrap();
    let mut app = luna_app::App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    let assets = luna_scene::AssetsModule::new(root.to_str().unwrap()).with_project(project);
    app.add_module(assets).unwrap();
    let out = app.invoke("asset.pack", serde_json::json!({ "package": "web" }));
    let out = out.unwrap_or_else(|e| panic!("{e}"));
    let pack = Pack::read(std::fs::read(root.join("out/web.lpk")).unwrap()).unwrap();
    (pack, out)
}

/// The languages of the Intl data the pack holds.
fn intl_languages(pack: &Pack) -> Vec<String> {
    let entry = pack
        .get_path(luna_scene::INTL_DATA)
        .expect("the pack holds Intl's data");
    assert_eq!(entry.kind, "intl");
    let data = luna_js::intl::Data::from_blob(entry.data.to_vec()).unwrap();
    luna_js::testing::intl_languages(&data).unwrap()
}

const LISTING: &str = "[project]\nname = \"Game\"\nlanguages = [en, zh-CN, fr]\n";

#[test]
fn cook_writes_an_intl_blob_for_the_packages_languages_and_en() {
    let package = format!("{WEB}languages = [en, zh-CN]\n");
    let (pack, _) = cook_project("pack-intl", LISTING, &package);
    assert_eq!(intl_languages(&pack), ["en", "zh"]);
    // Only English listed: English alone.
    let (pack, _) = cook_project("pack-intl-en", LISTING, &format!("{WEB}languages = [en]\n"));
    assert_eq!(intl_languages(&pack), ["en"]);
}

#[test]
fn a_package_without_languages_cooks_the_projects() {
    let project = "[project]\nname = \"Game\"\nlanguages = [en, fr]\n";
    let (pack, _) = cook_project("pack-intl-project", project, WEB);
    assert_eq!(intl_languages(&pack), ["en", "fr"]);
}

#[test]
fn the_cook_report_lists_the_intl_blobs_bytes_per_language() {
    let package = format!("{WEB}languages = [en, zh-CN]\n");
    let (pack, out) = cook_project("pack-intl-report", LISTING, &package);
    let intl = out["intl"].as_array().unwrap();
    let languages: Vec<&str> = intl
        .iter()
        .map(|l| l["language"].as_str().unwrap())
        .collect();
    assert_eq!(languages, ["en", "zh-CN"]);
    let bytes: Vec<u64> = intl.iter().map(|l| l["bytes"].as_u64().unwrap()).collect();
    assert!(bytes.iter().all(|b| *b > 1000), "{bytes:?}");
    let blob = pack.get_path(luna_scene::INTL_DATA).unwrap().data.len() as u64;
    // Each language's own bytes, the root's counted with English's.
    let sum: u64 = bytes.iter().sum();
    assert!(sum.abs_diff(blob) < blob / 50, "{sum} of {blob}");
}
