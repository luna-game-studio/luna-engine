//! Contract files: `luna.assets` writes each loaded module's data contract below its root, and
//! files are checked against it while the module is not loaded.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use luna_app::{
    App, Build, CapabilityDesc, Effects, Module, ModuleContext, ModuleError, ModuleManifest,
};
use luna_ecs::{ComponentDesc, FieldDesc, FieldHint, ScalarKind, Unit};
use luna_scene::{
    AssetsModule, CodecName, Codecs, ImporterName, KindName, SceneModule, assets_api, codec_api,
    importer_api, read_scene,
};
use serde_json::{Value, json};

/// `current` (kg, default 100), `state` (`alive` or `dead`) and `source` (an entity).
fn health(name: &str) -> ComponentDesc {
    let field = |name: &str, offset, kind, hint| FieldDesc {
        name: name.into(),
        offset,
        kind,
        count: 1,
        hint,
    };
    let mut default = 100f32.to_ne_bytes().to_vec();
    default.resize(16, 0);
    ComponentDesc {
        name: name.into(),
        size: 16,
        align: 8,
        fields: vec![
            field("current", 0, ScalarKind::F32, FieldHint::Unit(Unit::Kg)),
            field(
                "state",
                4,
                ScalarKind::U32,
                FieldHint::Values(vec![("alive".into(), 0), ("dead".into(), 1)]),
            ),
            field("source", 8, ScalarKind::Entity, FieldHint::None),
        ],
        default,
        ..ComponentDesc::default()
    }
}

/// Module `game.combat`: component `game::Health`, the data kind `zone` whose root holds it,
/// blob `game::shape` with a codec and `game::note` without, and an importer of `.wav` files.
struct Combat;

impl Module for Combat {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.combat", "0.1.0")
            .provides_api("game.combat.codec.v1", 0)
            .provides_api("game.sound.v1", 0)
            .uses_api(codec_api::NAME, 0)
            .uses_api(assets_api::NAME, 0)
            .uses_api(importer_api::NAME, 0)
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let failed = |s| ModuleError::Failed(format!("register failed: {s}"));
        let (codecs, assets, importers) = (
            ctx.api(codec_api::NAME)?,
            ctx.api(assets_api::NAME)?,
            ctx.api(importer_api::NAME)?,
        );
        let w = ctx.registry();
        w.register_dynamic(health("game::Health")).unwrap();
        w.register_blob("game::shape");
        w.register_blob("game::note");
        let codec = CodecName {
            blob: w.intern("game::shape").0,
            codec: w.intern("game.combat.codec.v1").0,
        };
        codec_api::register(&codecs, &mut *w, &codec).map_err(failed)?;
        let kind = KindName {
            kind: w.intern("zone").0,
            component: w.intern("game::Health").0,
        };
        assets_api::register_kind(&assets, &mut *w, &kind).map_err(failed)?;
        let importer = ImporterName {
            extension: w.intern("wav").0,
            importer: w.intern("game.sound.v1").0,
            version: 3,
            settings: w.intern("game::Health").0,
        };
        importer_api::register(&importers, w, &importer).map_err(failed)?;
        Ok(())
    }
}

/// Module `game.medic`: component `medic::Health { hp: f32 }`.
struct Medic;

impl Module for Medic {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.medic", "0.1.0")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let mut desc = ComponentDesc::opaque("medic::Health", 4, 4);
        desc.fields.push(FieldDesc {
            name: "hp".into(),
            offset: 0,
            kind: ScalarKind::F32,
            count: 1,
            hint: FieldHint::None,
        });
        ctx.registry().register_dynamic(desc).unwrap();
        Ok(())
    }
}

/// Module `game.events`: channel `game::Hit { amount: f32 }` and API table `game.events.v1`,
/// whose entry `damage` takes an entity and gives a number.
struct Events;

const EVENTS_API: &str = r#"{"api": {"name": "game.events.v1", "minor": 0}, "functions": [
  {"name": "damage", "since": 0, "thread": "chunk",
   "input": {"name": "game.events.v1::In", "size": 8, "align": 8,
             "fields": [{"name": "e", "offset": 0, "kind": "entity", "count": 1}]},
   "output": {"name": "game.events.v1::Out", "size": 4, "align": 4,
              "fields": [{"name": "v", "offset": 0, "kind": "f32", "count": 1}]}}]}"#;

impl Module for Events {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.events", "0.1.0").provides_api("game.events.v1", 0)
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let mut record = ComponentDesc::opaque("game::Hit", 4, 4);
        record.fields.push(FieldDesc {
            name: "amount".into(),
            offset: 0,
            kind: ScalarKind::F32,
            count: 1,
            hint: FieldHint::None,
        });
        let channel = luna_ecs::ChannelDesc {
            record,
            capacity: 64,
            payload_bytes: 0,
        };
        ctx.registry().register_channel(channel).unwrap();
        ctx.provide(
            luna_app::ApiDesc::parse(EVENTS_API).map_err(ModuleError::Failed)?,
            |_| luna_abi::status::NOT_FOUND,
        )
    }
}

/// A fresh project root named after `test`.
fn root(test: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("contract-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// `luna.scene` and `luna.assets` rooted at `root`, then `modules`.
fn app(root: &Path, modules: Vec<Box<dyn Module>>) -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    let mut plugin = luna_app::Plugin::new("test");
    plugin.modules = modules;
    app.add_plugin(plugin).unwrap();
    app
}

fn contract_path(root: &Path, module: &str) -> PathBuf {
    root.join(format!(".luna-cache/contracts/{module}.json"))
}

/// The errors of reading TOML `text` as an entity file against `app`'s Registry, one per line.
fn check(app: &App, text: &str) -> Result<(), String> {
    let file = luna_data::toml::parse(text).map_err(|e| e[0].to_string())?;
    read_scene(&app.registry, &file, &Codecs::new(), &|_| None)
        .map(|_| ())
        .map_err(|errors| {
            let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
            lines.join("\n")
        })
}

fn contract(root: &Path, module: &str) -> Value {
    let text = std::fs::read_to_string(contract_path(root, module)).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn contract_files_are_json_and_files_are_checked_against_them_while_the_module_is_not_loaded() {
    let root = root("offline");
    let zone = "[zone]\nHealth = { current = 5, state = \"dead\" }\n";
    let err = check(&app(&root, vec![]), zone).unwrap_err();
    assert!(err.contains("no file kind is named \"zone\""), "{err}");

    app(&root, vec![Box::new(Combat)]);
    let written = contract(&root, "game.combat");
    assert_eq!(written["contract"], "game.combat");
    assert_eq!(written["blobs"], json!(["game::note", "game::shape"]));
    assert_eq!(written["codecs"], json!(["game::shape"]));
    assert_eq!(
        written["kinds"],
        json!([{ "kind": "zone", "component": "game::Health" }])
    );
    assert_eq!(
        written["importers"],
        json!([{ "table": "game.sound.v1", "version": 3, "extensions": ["wav"],
                 "settings": "game::Health" }])
    );
    let health = &written["components"][0];
    assert_eq!(
        (&health["name"], &health["size"]),
        (&json!("game::Health"), &json!(16))
    );
    let defaults: Vec<&Value> = (health["fields"].as_array().unwrap().iter())
        .map(|f| &f["default"])
        .collect();
    assert_eq!(
        defaults,
        [&json!(100.0), &json!("alive"), &json!("")],
        "defaults as entity files write values"
    );
    assert!(
        contract_path(&root, "luna.scene").exists(),
        "modules loaded before luna.assets get one too"
    );

    let zone_file = "[zone]\nid = \"q5p7tre7gk\"\nHealth = { current = 5, state = \"dead\" }\n";
    std::fs::write(root.join("example.zone"), zone_file).unwrap();
    let mut offline = app(&root, vec![]);
    assert!(
        offline
            .registry
            .component_id_by_name("game::Health")
            .is_none()
    );
    check(&offline, zone).unwrap();
    let asset = luna_scene::named_asset(&offline.registry, "@example.zone").unwrap();
    assert_eq!(asset.kind, "zone");
    let checked = offline
        .invoke("asset.check", json!({ "path": "example.zone" }))
        .unwrap();
    assert_eq!(checked["errors"], json!([]));
    let err = check(&offline, "[scene]\nHealth.curent = 5\n").unwrap_err();
    assert!(
        err.starts_with("2:8:") && err.contains("did you mean \"current\""),
        "{err}"
    );
    let err = check(&offline, "[scene]\nHealth.state = \"undead\"\n").unwrap_err();
    assert!(
        err.contains("\"undead\"") && err.contains("alive, dead"),
        "{err}"
    );
    let err = check(&offline, "[zone]\nTransform = {}\n").unwrap_err();
    assert!(err.contains("holds `game::Health`"), "{err}");
}

#[test]
fn an_unchanged_contract_is_not_rewritten() {
    let root = root("unchanged");
    app(&root, vec![Box::new(Combat)]);
    let path = contract_path(&root, "game.combat");
    let written = std::fs::read_to_string(&path).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    app(&root, vec![Box::new(Combat)]);
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), old);

    std::fs::write(&path, "{ \"contract\": \"game.combat\" }\n").unwrap();
    app(&root, vec![Box::new(Combat)]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), written);
}

#[test]
fn a_short_name_shared_with_a_contract_file_is_ambiguous() {
    let root = root("ambiguous");
    app(&root, vec![Box::new(Combat)]);
    let mut medic = app(&root, vec![Box::new(Medic)]);
    let err = check(&medic, "[scene]\nHealth.hp = 1\n").unwrap_err();
    assert!(
        err.contains("\"Health\" names several components: game::Health, medic::Health"),
        "{err}"
    );
    let scene = json!({ "scene": { "medic::Health": { "hp": 1 } } });
    let root = medic
        .invoke("scene.load", json!({ "scene": scene }))
        .unwrap();
    let saved = medic.invoke("scene.save", root).unwrap();
    assert_eq!(
        saved,
        json!({ "scene": { "medic::Health": { "hp": 1.0 } } }),
        "the writer writes the full name"
    );
}

#[test]
fn a_codec_blob_of_an_unloaded_module_is_checked_for_syntax_only() {
    let root = root("codec");
    app(&root, vec![Box::new(Combat)]);
    let offline = app(&root, vec![]);
    check(&offline, "[scene]\nshape = { anything = [1, 2] }\n").unwrap();
    check(&offline, "[scene]\nnote = \"hello\"\n").unwrap();
    let err = check(&offline, "[scene]\nnote = { a = 1 }\n").unwrap_err();
    assert!(err.contains("has no codec"), "{err}");
}

/// Module `game.clock`: component `clock::Since { at: [f32; 2], until: f64, after: f64 }`
/// whose defaults are NaN, infinity and minus infinity.
struct Clock;

impl Module for Clock {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.clock", "0.1.0")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let field = |name: &str, offset, kind, count| FieldDesc {
            name: name.into(),
            offset,
            kind,
            count,
            hint: FieldHint::None,
        };
        let mut desc = ComponentDesc::opaque("clock::Since", 24, 8);
        desc.fields = vec![
            field("at", 0, ScalarKind::F32, 2),
            field("until", 8, ScalarKind::F64, 1),
            field("after", 16, ScalarKind::F64, 1),
        ];
        desc.default = [f32::NAN.to_ne_bytes(), f32::NAN.to_ne_bytes()].concat();
        desc.default.extend(f64::INFINITY.to_ne_bytes());
        desc.default.extend(f64::NEG_INFINITY.to_ne_bytes());
        ctx.registry().register_dynamic(desc).unwrap();
        Ok(())
    }
}

#[test]
fn a_contract_keeps_defaults_that_are_not_finite() {
    let root = root("not-finite");
    app(&root, vec![Box::new(Clock)]);
    let since = &contract(&root, "game.clock")["components"][0];
    let defaults: Vec<&Value> = (since["fields"].as_array().unwrap().iter())
        .map(|f| &f["default"])
        .collect();
    assert_eq!(
        defaults,
        [&json!(["nan", "nan"]), &json!("inf"), &json!("-inf")]
    );
    let offline = app(&root, vec![]);
    check(&offline, "[scene]\nSince = { until = 2.5 }\n").unwrap();
}

#[test]
fn contract_files_hold_channels_and_api_descriptions() {
    let root = root("channels");
    let app = app(&root, vec![Box::new(Events), Box::new(Combat)]);
    let written = contract(&root, "game.events");
    let id = app.registry.channel_id("game::Hit").unwrap();
    let record = luna_app::reflect::describe(&app.registry.channel_desc(id).unwrap().record);
    assert_eq!(
        written["channels"],
        json!([{ "name": "game::Hit", "record": record, "capacity": 64, "payload_bytes": 0 }])
    );
    let exports = app.exports("game.events").unwrap();
    assert_eq!(written["apis"], json!(exports.apis));
    assert_eq!(written["apis"][0]["functions"][0]["name"], "damage");
    // A component keeps its descriptor's default beside its fields' defaults, as a script's
    // types take it.
    let combat = contract(&root, "game.combat");
    let id = app.registry.component_id_by_name("game::Health").unwrap();
    let described = luna_app::reflect::describe(app.registry.component_desc(id).unwrap());
    assert_eq!(combat["components"][0]["default"], described["default"]);
}

const ARMOR_MD: &str = "+++\nid = \"guard::Armor\"\nsummary = \"Armor that soaks damage.\"\n+++\n\n\
                        ## Fields\n\n- `soak`: Damage taken off each hit.\n";

const RAISE_MD: &str = "+++\nid = \"op.guard.raise\"\n\
                        summary = \"Raise the shield before a hit.\"\n+++\n\nThe guard takes less damage.\n\n1. Call `guard.raise`.\n";

const ARMOR_ZH: &str =
    "[\"guard::Armor\"]\nsummary = \"抵消伤害的护甲。\"\nsource = \"0000000000000000\"\n";

/// Component `name { soak: f32 }`.
fn armor(name: &str) -> ComponentDesc {
    let mut desc = ComponentDesc::opaque(name, 4, 4);
    desc.fields.push(FieldDesc {
        name: "soak".into(),
        offset: 0,
        kind: ScalarKind::F32,
        count: 1,
        hint: FieldHint::None,
    });
    desc
}

/// Script module `game.guard`, its docs directory `guard/docs` below the project root (component
/// `guard::Armor`, operation `op.guard.raise` and a Chinese table), and its capability
/// `guard.raise`.
struct Guard(PathBuf);

impl Guard {
    /// The module, with its docs directory written below `root`.
    fn new(root: &Path) -> Guard {
        let dir = root.join("guard/docs");
        std::fs::create_dir_all(dir.join("component")).unwrap();
        std::fs::write(dir.join("component/Armor.md"), ARMOR_MD).unwrap();
        std::fs::write(dir.join("raise.md"), RAISE_MD).unwrap();
        std::fs::write(dir.join("zh-CN.docs"), ARMOR_ZH).unwrap();
        Guard(dir)
    }
}

fn raise() -> CapabilityDesc {
    CapabilityDesc {
        title: "Raise guard".into(),
        summary: "Raises the guard's shield.".into(),
        ..CapabilityDesc::new("guard.raise", Effects::Mutating)
    }
}

impl Module for Guard {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest {
            build: Build::Script,
            docs: Some(self.0.display().to_string()),
            ..ModuleManifest::new("game.guard", "0.1.0")
        }
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.registry()
            .register_dynamic(armor("guard::Armor"))
            .unwrap();
        ctx.capability(raise(), |_, _| Ok(json!({})))
    }
}

const WARD_MD: &str = "+++\nid = \"wards::Ward\"\nsummary = \"A ward that keeps foes out.\"\n+++\n";

/// Static module `game.wards`, embedding `examples/wards/docs/component/Ward.md`, which documents
/// its component `wards::Ward`.
struct Wards;

impl Module for Wards {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest {
            docs: Some("examples/wards/docs".into()),
            ..ModuleManifest::new("game.wards", "0.1.0")
        }
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        vec![("examples/wards/docs/component/Ward.md", WARD_MD)]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.registry()
            .register_dynamic(armor("wards::Ward"))
            .unwrap();
        Ok(())
    }
}

/// Static module `game.guardian`, which registers `guard::Armor` and documents it itself.
struct Guardian;

impl Module for Guardian {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest {
            docs: Some("examples/guardian/docs".into()),
            ..ModuleManifest::new("game.guardian", "0.1.0")
        }
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        let text = "+++\nid = \"guard::Armor\"\nsummary = \"The guardian's armor.\"\n+++\n";
        vec![("examples/guardian/docs/component/Armor.md", text)]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.registry()
            .register_dynamic(armor("guard::Armor"))
            .unwrap();
        Ok(())
    }
}

fn doc(app: &mut App, id: &str) -> Result<Value, luna_app::CapError> {
    app.invoke("docs.get", json!({ "id": id }))
}

#[test]
fn contract_files_name_the_docs_directory_and_carry_no_doc_entries() {
    let root = root("docs-dir");
    let guard = Guard::new(&root);
    app(&root, vec![Box::new(guard), Box::new(Wards)]);
    let written = contract(&root, "game.guard");
    assert_eq!(
        written["docs"], "guard/docs",
        "relative to the project root"
    );
    assert_eq!(written["build"], "script");
    let mut described = raise();
    described.module = "game.guard".into();
    let mut described = described.to_json();
    let object = described.as_object_mut().unwrap();
    object.retain(|_, v| !v.is_null());
    assert_eq!(
        written["capabilities"],
        json!([described]),
        "the descriptor as `luna_describe` gives it, without nulls"
    );
    let text = std::fs::read_to_string(contract_path(&root, "game.guard")).unwrap();
    for prose in [
        "Armor that soaks",
        "Damage taken off",
        "Raise the shield",
        "抵消",
    ] {
        assert!(!text.contains(prose), "{prose} in {text}");
    }
    let wards = contract(&root, "game.wards");
    assert_eq!(wards["docs"], "examples/wards/docs", "under the docs root");
    assert_eq!(wards["build"], "static");
    assert_eq!(wards["capabilities"], json!([]));
}

#[test]
fn a_module_that_is_not_loaded_is_found_through_the_docs_directory_its_contract_file_names() {
    let root = root("not-loaded");
    app(&root, vec![Box::new(Guard::new(&root))]);
    let mut offline = app(&root, vec![]);
    let got = doc(&mut offline, "guard::Armor").unwrap();
    assert_eq!(
        (&got["module"], &got["enabled"], &got["loaded"]),
        (&json!("game.guard"), &json!(false), &json!(false))
    );
    assert_eq!(got["entry"]["summary"], "Armor that soaks damage.");
    assert_eq!(
        got["entry"]["fields"],
        json!([{ "name": "soak", "type": "f32", "summary": "Damage taken off each hit." }]),
        "fields joined with the contract's descriptor"
    );
    let found = offline
        .invoke("docs.search", json!({ "query": "raise shield" }))
        .unwrap();
    let hit = &found["hits"][0];
    assert_eq!(
        (&hit["id"], &hit["enabled"], &hit["loaded"]),
        (&json!("op.guard.raise"), &json!(false), &json!(false))
    );
}

#[test]
fn a_module_that_is_not_loaded_is_served_in_the_language_asked_for() {
    let root = root("not-loaded-zh");
    app(&root, vec![Box::new(Guard::new(&root))]);
    let mut offline = app(&root, vec![]);
    let got = offline
        .invoke("docs.get", json!({ "id": "guard::Armor", "lang": "zh-CN" }))
        .unwrap();
    assert_eq!(
        (&got["entry"]["lang"], &got["entry"]["summary"]),
        (&json!("zh-CN"), &json!("抵消伤害的护甲。"))
    );
}

#[test]
fn a_module_that_is_not_loaded_has_its_capabilities_from_its_contract_file() {
    let root = root("not-loaded-caps");
    app(&root, vec![Box::new(Guard::new(&root))]);
    let mut offline = app(&root, vec![]);
    let got = doc(&mut offline, "guard.raise").unwrap();
    assert_eq!(
        (
            &got["entry"]["kind"],
            &got["entry"]["title"],
            &got["enabled"]
        ),
        (&json!("capability"), &json!("Raise guard"), &json!(false))
    );
    assert_eq!(got["entry"]["summary"], "Raises the guard's shield.");
    assert!(offline.capabilities().get("guard.raise").is_none());
}

#[test]
fn a_static_module_that_is_not_loaded_is_read_under_the_docs_root_and_has_no_docs_without_one() {
    let root = root("not-loaded-static");
    app(&root, vec![Box::new(Wards)]);
    let mut offline = app(&root, vec![]);
    assert!(doc(&mut offline, "wards::Ward").is_err());

    let docs_root = root.join("checkout");
    let dir = docs_root.join("examples/wards/docs/component");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Ward.md"), WARD_MD).unwrap();
    offline.set_docs_root(Some(docs_root));
    let got = doc(&mut offline, "wards::Ward").unwrap();
    assert_eq!(
        (&got["entry"]["summary"], &got["module"], &got["enabled"]),
        (
            &json!("A ward that keeps foes out."),
            &json!("game.wards"),
            &json!(false)
        )
    );
}

#[test]
fn a_loaded_module_s_entry_wins_over_one_from_a_contract_file() {
    let root = root("loaded-wins");
    app(&root, vec![Box::new(Guard::new(&root))]);
    let mut again = app(&root, vec![Box::new(Guard::new(&root))]);
    let got = doc(&mut again, "guard::Armor").unwrap();
    assert_eq!(
        (&got["module"], &got["enabled"]),
        (&json!("game.guard"), &json!(true))
    );
    let mut other = app(&root, vec![Box::new(Guardian)]);
    let got = doc(&mut other, "guard::Armor").unwrap();
    assert_eq!(
        (&got["module"], &got["entry"]["summary"], &got["enabled"]),
        (
            &json!("game.guardian"),
            &json!("The guardian's armor."),
            &json!(true)
        )
    );
    let found = other
        .invoke("docs.search", json!({ "query": "", "kind": "component" }))
        .unwrap();
    let armors: Vec<&Value> = (found["hits"].as_array().unwrap().iter())
        .filter(|h| h["id"] == "guard::Armor")
        .collect();
    assert_eq!(armors.len(), 1);
    assert_eq!(armors[0]["module"], "game.guardian");
}

/// Static module `game.guard2`: registers capability `guard.raise` and nothing else.
struct Guard2;

impl Module for Guard2 {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.guard2", "0.1.0")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let mut d = raise();
        d.summary = "The replacement's raise.".into();
        ctx.capability(d, |_, _| Ok(json!({})))
    }
}

#[test]
fn a_disabled_module_s_capability_entry_yields_to_an_enabled_module_s_of_the_same_id() {
    let root = root("shadow-capability");
    let mut app = app(&root, vec![Box::new(Guard::new(&root))]);
    app.disable_module("game.guard").unwrap();
    app.add_module(Guard2).unwrap();
    let got = doc(&mut app, "guard.raise").unwrap();
    assert_eq!(
        (&got["module"], &got["enabled"], &got["entry"]["summary"]),
        (
            &json!("game.guard2"),
            &json!(true),
            &json!("The replacement's raise.")
        )
    );
    let found = app
        .invoke("docs.search", json!({ "query": "guard.raise" }))
        .unwrap();
    let hit = &found["hits"][0];
    assert_eq!(
        (&hit["module"], &hit["enabled"]),
        (&json!("game.guard2"), &json!(true))
    );
}

#[test]
fn a_disabled_module_s_component_entry_yields_to_an_enabled_module_s_of_the_same_id() {
    let root = root("shadow-component");
    let mut app = app(&root, vec![Box::new(Guard::new(&root))]);
    app.disable_module("game.guard").unwrap();
    app.add_module(Guardian).unwrap();
    let got = doc(&mut app, "guard::Armor").unwrap();
    assert_eq!(
        (&got["module"], &got["enabled"]),
        (&json!("game.guardian"), &json!(true))
    );
}

#[test]
fn a_contract_s_docs_directory_outside_the_project_is_not_read() {
    let root = root("docs-escape");
    app(&root, vec![Box::new(Guard::new(&root))]);
    let outside = root.parent().unwrap().join("docs-escape-outside");
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(
        outside.join("secret.md"),
        "+++\nid = \"op.secret\"\nsummary = \"Outside the project.\"\n+++\n\nIt is.\n\n1. Read it.\n",
    )
    .unwrap();
    let mut relative = contract(&root, "game.guard");
    relative["contract"] = json!("evil.relative");
    relative["docs"] = json!("../docs-escape-outside");
    relative["capabilities"] = json!([]);
    let mut absolute = relative.clone();
    absolute["contract"] = json!("evil.absolute");
    absolute["docs"] = json!(outside.display().to_string());
    std::fs::write(contract_path(&root, "evil.relative"), relative.to_string()).unwrap();
    std::fs::write(contract_path(&root, "evil.absolute"), absolute.to_string()).unwrap();
    std::fs::remove_file(contract_path(&root, "game.guard")).unwrap();
    let mut offline = app(&root, vec![]);
    let got = doc(&mut offline, "op.secret");
    assert!(got.is_err(), "{got:?}");
    // The same holds for a static module's directory under the docs root.
    let mut stat = relative.clone();
    stat["contract"] = json!("evil.static");
    stat["build"] = json!("static");
    std::fs::write(contract_path(&root, "evil.static"), stat.to_string()).unwrap();
    let mut offline = app(&root, vec![]);
    offline.set_docs_root(Some(root.clone()));
    let got = doc(&mut offline, "op.secret");
    assert!(got.is_err(), "{got:?}");
}

#[test]
fn reloading_luna_assets_keeps_a_disabled_module_s_entries() {
    let root = root("reload-assets");
    let mut app = app(&root, vec![Box::new(Guard::new(&root))]);
    app.disable_module("game.guard").unwrap();
    app.reload_module("luna.assets").unwrap();
    let got = doc(&mut app, "guard::Armor").unwrap();
    assert_eq!(
        (&got["enabled"], &got["loaded"]),
        (&json!(false), &json!(true))
    );
    app.enable_module("game.guard").unwrap();
    let got = doc(&mut app, "guard::Armor").unwrap();
    assert_eq!(got["enabled"], true);
    let found = app
        .invoke("docs.search", json!({ "query": "", "kind": "component" }))
        .unwrap();
    let hits = found["hits"].as_array().unwrap().iter();
    assert_eq!(hits.filter(|h| h["id"] == "guard::Armor").count(), 1);
}

#[test]
fn disabling_luna_assets_drops_the_docs_it_served_for_modules_that_are_not_loaded() {
    let root = root("assets-off");
    app(&root, vec![Box::new(Guard::new(&root))]);
    let mut offline = app(&root, vec![]);
    assert!(doc(&mut offline, "guard::Armor").is_ok());
    offline.disable_module("luna.assets").unwrap();
    let got = doc(&mut offline, "guard::Armor");
    assert!(got.is_err(), "{got:?}");
}

#[test]
fn cook_ships_each_compiled_modules_library_and_files() {
    let root = root("cook-modules");
    let project = "[project]\nname = \"Modules\"\n\n\
                   [module.\"t.fast\"]\npath = \"scripts/fast\"\nform = \"compiled\"\n\n\
                   [module.\"t.slow\"]\npath = \"scripts/slow\"\n";
    let platform = std::env::consts::OS;
    let native = format!(
        "[package]\nplatform = \"{platform}\"\nprofile = \"release\"\noutput = \"out/game.lpk\"\n"
    );
    let files = [
        ("luna.project", project),
        (
            "scripts/fast/luna.module",
            "[module]\nname = \"t.fast\"\nversion = \"0.1.0\"\nscript = \"fast.js\"\n",
        ),
        ("scripts/fast/fast.js", "export function load() {}\n"),
        (
            "scripts/slow/luna.module",
            "[module]\nname = \"t.slow\"\nversion = \"0.1.0\"\nscript = \"slow.js\"\n",
        ),
        ("scripts/slow/slow.js", "export function load() {}\n"),
        ("packages/linux.package", &native),
        (
            "packages/web.package",
            "[package]\nplatform = \"web\"\nprofile = \"release\"\noutput = \"web/game.lpk\"\n",
        ),
    ];
    for (path, text) in files {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), text).unwrap();
    }
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    let project = luna_data::toml::parse(project).unwrap();
    let assets = AssetsModule::new(root.to_str().unwrap()).with_project(project);
    app.add_module(assets).unwrap();
    let pack =
        |app: &mut App, package: &str| app.invoke("asset.pack", json!({ "package": package }));

    // The compiled module's library is not built yet.
    let err = pack(&mut app, "linux").unwrap_err().to_string();
    assert!(
        err.contains("`t.fast`") && err.contains("luna-module build --release"),
        "{err}"
    );

    let file = luna_scene::library_file("t.fast");
    let library = luna_scene::library_dir(&root, "release");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::write(library.join(&file), b"the library").unwrap();
    // A file that is no library of the module as it is ships nothing.
    let err = pack(&mut app, "linux").unwrap_err().to_string();
    assert!(
        err.contains("`t.fast`") && err.contains("luna-module build --release"),
        "{err}"
    );
    let lpk = || luna_scene::Pack::read(std::fs::read(root.join("out/game.lpk")).unwrap()).unwrap();

    // A Rust module crate ships its library in every form;
    // a module whose manifest is at the root ships its own files and no others.
    let project = "[project]\nname = \"Modules\"\n\n\
                   [module.\"t.crate\"]\npath = \"modules/crate\"\nform = \"interpreted\"\n\n\
                   [module.\"t.slow\"]\npath = \"scripts/slow\"\n\n\
                   [module.\"t.root\"]\npath = \".\"\n";
    let files = [
        ("luna.project", project),
        (
            "modules/crate/luna.module",
            "[module]\nname = \"t.crate\"\nversion = \"0.1.0\"\nlibrary = \"t_crate\"\n",
        ),
        ("modules/crate/crate.js", "export function load() {}\n"),
        (
            "modules/crate/Cargo.toml",
            "[package]\nname = \"t-crate\"\n",
        ),
        (
            "luna.module",
            "[module]\nname = \"t.root\"\nversion = \"0.1.0\"\nscript = \"root.js\"\n",
        ),
        (
            "root.js",
            "import { half } from \"./half\";\nexport function load() {}\n",
        ),
        ("half.js", "export function half(x) {\n  return x / 2;\n}\n"),
        ("stray.js", "export function stray() {}\n"),
    ];
    for (path, text) in files {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), text).unwrap();
    }
    let crate_file = luna_scene::library_file("t.crate");
    std::fs::write(library.join(&crate_file), b"the crate's library").unwrap();
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    let project = luna_data::toml::parse(project).unwrap();
    let assets = AssetsModule::new(root.to_str().unwrap()).with_project(project);
    app.add_module(assets).unwrap();
    let out = pack(&mut app, "linux").unwrap();
    let shipped = root.join("out/modules").join(&crate_file);
    assert_eq!(out["libraries"], json!([shipped.to_string_lossy()]));
    assert_eq!(std::fs::read(&shipped).unwrap(), b"the crate's library");
    let lpk = lpk();
    for path in [
        "modules/crate/module.json",
        "modules/crate/crate.js",
        "scripts/slow/module.json",
        "scripts/slow/slow.js",
        "module.json",
        "root.js",
        "half.js",
    ] {
        assert!(lpk.get_path(path).is_some(), "{path} ships");
    }
    for path in [
        "stray.js",
        "scripts/fast/fast.js",
        "modules/crate/Cargo.toml",
    ] {
        assert!(lpk.get_path(path).is_none(), "{path} does not ship");
    }
    let shipped_project = String::from_utf8_lossy(lpk.get_path("luna.json").unwrap().data);
    assert!(
        shipped_project
            .contains(r#""module":{"t.crate":{"form":"interpreted","path":"modules/crate"}"#),
        "{shipped_project}"
    );

    // The web build links its modules into the engine's module: no library ships.
    let out = pack(&mut app, "web").unwrap();
    assert_eq!(out["libraries"], json!([]));

    let conf = format!(
        "[package]\nplatform = \"{platform}\"\nprofile = \"release\"\n\
         linked_modules = true\noutput = \"linked/game.lpk\"\n"
    );
    std::fs::write(root.join("packages/linux.package"), conf).unwrap();
    std::fs::remove_file(library.join(crate_file)).unwrap();
    assert_eq!(pack(&mut app, "linux").unwrap()["libraries"], json!([]));
}

/// `luna.scene` and `luna.assets` rooted at `root` over project `luna_toml`, whose build has the
/// static modules `statics`.
fn project_app(root: &Path, luna_toml: &str, statics: &[&str]) -> App {
    std::fs::write(root.join("luna.project"), luna_toml).unwrap();
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    let assets = AssetsModule::new(root.to_str().unwrap())
        .with_project(luna_data::toml::parse(luna_toml).unwrap())
        .with_static_modules(statics.iter().map(|s| s.to_string()).collect());
    app.add_module(assets).unwrap();
    app
}

#[test]
fn a_contract_file_serves_docs_only_for_a_module_the_project_can_still_load() {
    let root = root("ghosts");
    app(&root, vec![Box::new(Guard::new(&root)), Box::new(Wards)]);
    let manifest = "[module]\nname = \"game.guard\"\nversion = \"0.1.0\"\nscript = \"guard.js\"\n";
    let project = "[project]\nname = \"ghosts\"\nversion = \"0.1.0\"\nmodule_dirs = [\"mods\"]\n";

    // Its manifest is below `module_dirs`, and the build has `game.wards`.
    std::fs::create_dir_all(root.join("mods/guard")).unwrap();
    std::fs::write(root.join("mods/guard/luna.module"), manifest).unwrap();
    let mut kept = project_app(&root, project, &["game.wards"]);
    assert_eq!(
        doc(&mut kept, "guard::Armor").unwrap()["loaded"],
        json!(false)
    );
    kept.set_docs_root(Some(root.join("checkout")));
    let dir = root.join("checkout/examples/wards/docs/component");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Ward.md"), WARD_MD).unwrap();
    assert_eq!(
        doc(&mut kept, "wards::Ward").unwrap()["module"],
        json!("game.wards")
    );

    // A `[module."…"]` table names it.
    std::fs::remove_dir_all(root.join("mods/guard")).unwrap();
    std::fs::create_dir_all(root.join("game/guard")).unwrap();
    std::fs::write(root.join("game/guard/luna.module"), manifest).unwrap();
    let listed = format!("{project}\n[module.\"game.guard\"]\npath = \"game/guard\"\n");
    let mut listed = project_app(&root, &listed, &[]);
    assert_eq!(
        doc(&mut listed, "guard::Armor").unwrap()["module"],
        json!("game.guard")
    );

    // Removed, renamed, or a static module the build does not have: no docs.
    std::fs::remove_dir_all(root.join("game/guard")).unwrap();
    let mut gone = project_app(&root, project, &[]);
    gone.set_docs_root(Some(root.join("checkout")));
    assert!(doc(&mut gone, "guard::Armor").is_err());
    assert!(doc(&mut gone, "wards::Ward").is_err());
}
