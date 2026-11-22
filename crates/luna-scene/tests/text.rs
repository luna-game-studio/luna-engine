//! Entity files: `scene.load` reads them as JSON objects against the Registry's descriptors,
//! the reader reads their TOML with every error at its line and column, and `scene.save` writes
//! the tree back in the canonical order.

use luna_abi::status;
use luna_app::{ApiCall, App, CapError, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_data::toml::{self as luna_toml, Width};
use luna_data::{Item, json};
use luna_ecs::{
    ComponentDesc, Entity, FieldDesc, FieldHint, Prefab, Registry, ScalarKind, Symbol, component,
};
use luna_scene::{
    Asset, AssetId, AssetsModule, BlobRef, CodecName, KindName, Name, SceneModule, Transform,
    VALUE_BLOB, assets_api, codec_api,
};
use serde_json::{Value, json};

component! {
    pub struct Body {
        #[values(static = 0, kinematic = 1, dynamic = 2)] pub motion_type: u32,
        #[unit(kg)] pub mass: f32,
        pub shape: Option<Entity>,
        pub sensor: bool,
    }
}

impl Default for Body {
    fn default() -> Self {
        Body {
            motion_type: 2,
            mass: 1.0,
            shape: None,
            sensor: false,
        }
    }
}

component! {
    #[derive(Default)]
    pub struct Paint {
        #[color(linear)] pub tint: [f32; 4],
        #[color(srgb)] pub ui: [f32; 3],
        pub raw: [f32; 3],
    }
}

component! {
    #[derive(Default)]
    pub struct Timer { #[flags(repeat = 1, paused = 2)] pub flags: u32, pub period: f32 }
}

component! {
    #[derive(Default)]
    pub struct Draw { pub mesh: Option<Entity>, pub parts: [Option<Entity>; 2] }
}

const ROCK: &str = "7n6g68cgg2";

/// A project holding `rock.scene`, the asset `ROCK` with its part `lid`, and `field.scene`.
fn project() -> String {
    static WRITTEN: std::sync::Once = std::sync::Once::new();
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("text-project");
    WRITTEN.call_once(|| {
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let rock = format!("[scene]\nid = \"{ROCK}\"\n\n[[entity]]\nname = \"lid\"\n");
        std::fs::write(root.join("rock.scene"), rock).unwrap();
        std::fs::write(root.join("field.scene"), FIELD).unwrap();
    });
    root.to_str().unwrap().to_string()
}

fn app() -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(AssetsModule::new(project())).unwrap();
    app.registry.register::<Body>();
    app.registry.register::<Paint>();
    app.registry.register::<Timer>();
    app.registry.register::<Draw>();
    app.registry.register::<Transform>();
    app
}

/// TOML text as the JSON `scene.load` takes.
fn as_json(text: &str) -> Value {
    luna_toml::parse(text).unwrap().to_json()
}

fn load_json(app: &mut App, scene: Value) -> Result<Entity, CapError> {
    let root = app.invoke("scene.load", json!({ "scene": scene }))?;
    Ok(Entity::from_bits(root["root"].as_u64().unwrap()).unwrap())
}

fn load(app: &mut App, text: &str) -> Result<Entity, CapError> {
    load_json(app, as_json(text))
}

/// The tree of `root` as new TOML text, from the model `scene.save` sends.
fn save(app: &mut App, root: Entity) -> String {
    let saved = app
        .invoke("scene.save", json!({ "root": root.to_bits() }))
        .unwrap();
    let w = &app.registry;
    let model = luna_scene::write_scene(w, root, &luna_scene::codecs(w)).unwrap();
    assert_eq!(
        json::from_value(&saved).unwrap(),
        Item::new(luna_data::Value::Table(model.clone())),
        "scene.save sends the model"
    );
    luna_toml::write(&model, Width::F32)
}

/// The errors of reading TOML `text` as an entity file, each as `line:col: message`, one per
/// line; nothing is spawned.
fn error(app: &mut App, text: &str) -> String {
    let before = app.registry.entity_count();
    let file = luna_toml::parse(text).unwrap();
    let w = &app.registry;
    let codecs = luna_scene::codecs(w);
    let read = luna_scene::read_scene(w, &file, &codecs, &|id| luna_scene::find(w, id));
    let errors = read.expect_err("the file has errors");
    assert_eq!(app.registry.entity_count(), before, "nothing is spawned");
    let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
    lines.join("\n")
}

fn name(w: &Registry, e: Entity) -> Option<&str> {
    w.symbol_name(Symbol(w.get::<Name>(e)?.name))
}

#[test]
fn fields_at_their_default_are_left_out_and_read_back_as_the_default() {
    let mut app = app();
    let text = r#"[scene]
id = "4nqfxpn5nv"
Body = { mass = 2 }

[[entity]]
name = "part"
Body = {}
Transform = {}
"#;
    let root = load(&mut app, text).unwrap();
    let part = app.registry.children(root).next().unwrap();
    let w = &app.registry;
    assert_eq!(w.get::<AssetId>(root).unwrap().to_string(), "4nqfxpn5nv");
    assert_eq!(
        *w.get::<Body>(root).unwrap(),
        Body {
            mass: 2.0,
            ..Body::default()
        }
    );
    assert_eq!(*w.get::<Body>(part).unwrap(), Body::default());
    assert_eq!(*w.get::<Transform>(part).unwrap(), Transform::IDENTITY);
    assert_eq!(save(&mut app, root), text);
}

#[test]
fn enum_flag_unit_and_colour_fields_round_trip() {
    let mut app = app();
    let text = r#"[scene]
Body = { motion_type = "static", mass = 5000 }
Paint = { tint = [0.25, 1, 0.5, 1], ui = [0.2, 1, 0.4], raw = [0.1, 0.2, 0.3] }
Timer = { flags = ["repeat"] }

[[entity]]
name = "other"
Paint = { tint = [0.3, 0.2, 0.1, 0.5] }
"#;
    let root = load(&mut app, text).unwrap();
    let other = app.registry.children(root).next().unwrap();
    let w = &app.registry;
    let body = w.get::<Body>(root).unwrap();
    assert_eq!((body.motion_type, body.mass), (0, 5000.0));
    assert_eq!(w.get::<Timer>(root).unwrap().flags, 1);
    let paint = w.get::<Paint>(root).unwrap();
    assert_eq!(
        paint.tint,
        [0.25, 1.0, 0.5, 1.0],
        "a colour in the field's own space"
    );
    assert_eq!(paint.ui, [0.2, 1.0, 0.4]);
    assert_eq!(paint.raw, [0.1, 0.2, 0.3]);
    assert_eq!(w.get::<Paint>(other).unwrap().tint, [0.3, 0.2, 0.1, 0.5]);
    assert_eq!(save(&mut app, root), text);
}

/// The demo-like scene of the project, `field.scene`.
const FIELD: &str = r#"# Two balls on a slab.
[scene]
id = "4nqfxpn5nv"
Draw = { mesh = "&slab" }

[[entity]]
name = "slab"
Body = { motion_type = "static", mass = 0.5 }
Transform = { translation = [0, -0.5, 0], scale = [40, 0.5, 40] }

[[entity]]
name = "ball"
parent = "slab"
Body = { shape = "&slab" }
Paint.tint = [0.85, 0.2, 0.15, 1]
Paint.raw = [1, 2, 3]
Timer = { flags = ["repeat", "paused"], period = 0.25 }
"#;

#[test]
fn a_scene_file_reads_into_the_same_tree_as_its_json_form() {
    let mut app = app();
    project();
    let from_file = app
        .invoke("scene.load", json!({ "path": "field.scene" }))
        .unwrap();
    let from_file = Entity::from_bits(from_file["root"].as_u64().unwrap()).unwrap();
    let sent = json!({
        "scene": { "id": "4nqfxpn5nv", "Draw": { "mesh": "&slab" } },
        "entity": [
            { "name": "slab", "Body": { "motion_type": "static", "mass": 0.5 },
              "Transform": { "translation": [0, -0.5, 0], "scale": [40, 0.5, 40] } },
            { "name": "ball", "parent": "slab", "Body": { "shape": "&slab" },
              "Paint": { "tint": [0.85, 0.2, 0.15, 1], "raw": [1, 2, 3] },
              "Timer": { "flags": ["repeat", "paused"], "period": 0.25 } },
        ],
    });
    let from_json = load_json(&mut app, sent.clone()).unwrap();
    assert_eq!(
        luna_scene::save(&app.registry, from_file).unwrap(),
        luna_scene::save(&app.registry, from_json).unwrap(),
        "the file's save revision does not become part of the binary scene",
    );
    for root in [from_file, from_json] {
        let w = &app.registry;
        let slab = w.children(root).next().unwrap();
        let ball = w.children(slab).next().unwrap();
        assert_eq!(w.get::<Draw>(root).unwrap().mesh, Some(slab));
        assert_eq!(w.get::<Body>(ball).unwrap().shape, Some(slab));
        assert_eq!(w.get::<Timer>(ball).unwrap().flags, 3);
        assert_eq!(name(w, ball), Some("ball"));
    }
    let canonical = r#"[scene]
id = "4nqfxpn5nv"
Draw = { mesh = "&slab" }

[[entity]]
name = "slab"
Body = { motion_type = "static", mass = 0.5 }
Transform = { translation = [0, -0.5, 0], scale = [40, 0.5, 40] }

[[entity]]
name = "ball"
parent = "slab"
Body = { shape = "&slab" }
Paint = { tint = [0.85, 0.2, 0.15, 1], raw = [1, 2, 3] }
Timer = { flags = ["repeat", "paused"], period = 0.25 }
"#;
    assert_eq!(save(&mut app, from_file), canonical);
    assert_eq!(save(&mut app, from_json), canonical);
}

#[test]
fn a_component_as_an_inline_table_and_as_dotted_lines_reads_the_same() {
    let app = app();
    let inline =
        "[scene]\nBody = { motion_type = \"static\", mass = 2 }\nPaint = { raw = [1, 2, 3] }\n";
    let dotted = "[scene]\nBody.motion_type = \"static\"\nBody.mass = 2\nPaint.raw = [1, 2, 3]\n";
    let read = |text: &str| {
        let file = luna_toml::parse(text).unwrap();
        luna_scene::read_scene(&app.registry, &file, &Default::default(), &|_| None).unwrap()
    };
    assert_eq!(read(inline), read(dotted));
}

/// A component `name` with one f32 field `size`.
fn sized(name: &str) -> ComponentDesc {
    ComponentDesc {
        name: name.into(),
        size: 4,
        align: 4,
        fields: vec![FieldDesc {
            name: "size".into(),
            offset: 0,
            kind: ScalarKind::F32,
            count: 1,
            hint: FieldHint::None,
        }],
        ..ComponentDesc::default()
    }
}

#[test]
fn a_short_component_name_resolves_and_an_ambiguous_one_names_every_candidate() {
    let mut app = app();
    app.registry
        .register_dynamic(sized("game.a::Shape"))
        .unwrap();
    app.registry
        .register_dynamic(sized("game.b::Shape"))
        .unwrap();

    let text = "[scene]\n\"game.a::Shape\" = { size = 2 }\nBody = { mass = 3 }\n";
    let root = load(&mut app, text).unwrap();
    assert_eq!(app.registry.get::<Body>(root).unwrap().mass, 3.0);
    let full = load(&mut app, "[scene]\n\"luna-scene::Body\" = { mass = 3 }\n").unwrap();
    assert_eq!(app.registry.get::<Body>(full).unwrap().mass, 3.0);
    assert_eq!(
        save(&mut app, root),
        text,
        "full names where short ones are not unique"
    );

    let err = error(&mut app, "[scene]\nShape = { size = 2 }\n");
    assert!(
        err.contains("2:1:") && err.contains("game.a::Shape") && err.contains("game.b::Shape"),
        "{err}"
    );
}

#[test]
fn an_unknown_field_is_an_error_with_its_line_and_the_nearest_name() {
    let mut app = app();
    let err = error(&mut app, "[scene]\nBody = { mass = 1, mas = 2 }\n");
    assert!(
        err.contains("2:20:") && err.contains(r#"did you mean "mass"?"#),
        "{err}"
    );
    let err = error(
        &mut app,
        "[scene]\n\n[[entity]]\nname = \"a\"\nBdy = { mass = 2 }\n",
    );
    assert!(
        err.contains("5:1:") && err.contains(r#"did you mean "Body"?"#),
        "{err}"
    );
}

#[test]
fn an_enum_or_flag_name_that_is_not_declared_names_the_declared_ones() {
    let mut app = app();
    let err = error(&mut app, "[scene]\nBody = { motion_type = \"statik\" }\n");
    assert!(
        err.contains("2:24:") && err.contains("static, kinematic, dynamic"),
        "{err}"
    );
    let err = error(&mut app, "[scene]\nTimer.flags = [\"repeat\", \"pausd\"]\n");
    assert!(
        err.contains("2:26:") && err.contains("\"pausd\"") && err.contains("repeat, paused"),
        "the element's own position: {err}"
    );
}

#[test]
fn a_unit_suffix_is_refused_with_the_number_to_write() {
    let mut app = app();
    let err = error(&mut app, "[scene]\nBody = { mass = \"20kg\" }\n");
    assert!(
        err.contains("2:17:") && err.contains("Body.mass is a number in kg: write mass = 20"),
        "{err}"
    );
    let err = error(&mut app, "[scene]\nBody = { mass = \"500g\" }\n");
    assert!(
        err.contains("write mass = 0.5"),
        "converted to the field's unit: {err}"
    );
    let err = error(&mut app, "[scene]\nBody = { mass = \"2m\" }\n");
    assert!(err.contains("in kg") && err.contains("length"), "{err}");
}

#[test]
fn a_hex_colour_is_refused_with_its_array_in_the_field_s_space() {
    let mut app = app();
    let err = error(&mut app, "[scene]\nPaint = { tint = \"#d93326\" }\n");
    assert!(
        err.contains("2:18:")
            && err.contains("Paint.tint is a linear colour [r, g, b, a]")
            && err.contains("#d93326 is [0.69387174, 0.033104766, 0.019382361, 1]"),
        "{err}"
    );
    let err = error(&mut app, "[scene]\nPaint = { ui = \"#336699\" }\n");
    assert!(
        err.contains("an sRGB colour [r, g, b]") && err.contains("[0.2, 0.4, 0.6]"),
        "{err}"
    );
}

#[test]
fn an_f32_field_reads_the_nearest_f32_of_its_text() {
    let mut app = app();
    // Just above the midpoint between 1 and the next f32: rounded once it is the next f32,
    // through an f64 it is the midpoint and then 1.
    let text = "1.00000005960464477539062500001";
    assert_eq!(text.parse::<f32>().unwrap(), 1.000_000_1);
    assert_eq!(text.parse::<f64>().unwrap() as f32, 1.0);
    let file = luna_toml::parse(&format!("[scene]\nBody = {{ mass = {text} }}\n")).unwrap();
    let w = &app.registry;
    let scene = luna_scene::read_scene(w, &file, &Default::default(), &|_| None).unwrap();
    let root = luna_scene::load(&mut app.registry, &scene, None).unwrap();
    assert_eq!(app.registry.get::<Body>(root).unwrap().mass, 1.000_000_1);
}

#[test]
fn every_error_of_a_file_is_reported_with_its_line_and_column() {
    let mut app = app();
    let text = r#"[scene]
Body = { mass = "heavy", motion_type = "statik" }
Paint = { raw = [1, "two", 3] }

[[entity]]
name = "a"
Bdy = {}
Draw = { mesh = "&nobody" }
"#;
    let err = error(&mut app, text);
    let lines: Vec<&str> = err.lines().collect();
    for at in ["2:17:", "2:40:", "3:21:", "7:1:", "8:17:"] {
        assert!(lines.iter().any(|l| l.starts_with(at)), "{at} in:\n{err}");
    }
    assert_eq!(lines.len(), 5, "{err}");
}

#[test]
fn entity_names_with_spaces_are_read_and_names_with_slash_colon_or_hash_are_refused() {
    let mut app = app();
    let text = r#"[scene]
Draw = { mesh = "&Left Door" }

[[entity]]
name = "Left Door"
Body = {}
"#;
    let root = load(&mut app, text).unwrap();
    let door = app.registry.children(root).next().unwrap();
    assert_eq!(name(&app.registry, door), Some("Left Door"));
    assert_eq!(app.registry.get::<Draw>(root).unwrap().mesh, Some(door));
    assert_eq!(save(&mut app, root), text, "the name is kept");
    for bad in ["a:b", "a#b", "&a", "@a"] {
        let text = format!("[scene]\n\n[[entity]]\nname = \"{bad}\"\n");
        let err = error(&mut app, &text);
        assert!(
            err.contains("4:8:") && err.contains("no name"),
            "{bad}: {err}"
        );
    }
}

#[test]
fn a_parent_written_after_its_child_is_an_error_saying_to_write_it_first() {
    let mut app = app();
    let text =
        "[scene]\n\n[[entity]]\nname = \"knob\"\nparent = \"lid\"\n\n[[entity]]\nname = \"lid\"\n";
    let err = error(&mut app, text);
    assert!(
        err.contains("5:1:")
            && err
                .contains("parent = \"lid\" names an entity written later; write the parent first"),
        "{err}"
    );
}

/// The asset `ROCK`, loaded from `rock.scene`, with its part `lid`.
fn rock(app: &mut App) -> (Entity, Entity) {
    let id = luna_data::AssetId::parse(ROCK).unwrap().bits();
    let rock = luna_scene::load_asset(&mut app.registry, id, "").unwrap();
    assert!(app.registry.get::<Asset>(rock).is_some());
    let lid = app.registry.children(rock).next().unwrap();
    (rock, lid)
}

#[test]
fn local_references_and_asset_references_resolve() {
    let mut app = app();
    let (rock, lid) = rock(&mut app);
    let text = format!(
        r#"[scene]
Draw = {{ mesh = "@rock.scene#{ROCK}", parts = ["&part", "@rock.scene#{ROCK}:lid"] }}

[[entity]]
name = "part"
Body = {{ shape = "&root" }}
"#
    );
    let root = load(&mut app, &text).unwrap();
    let part = app.registry.children(root).next().unwrap();
    let draw = *app.registry.get::<Draw>(root).unwrap();
    assert_eq!(draw.mesh, Some(rock));
    assert_eq!(draw.parts, [Some(part), Some(lid)]);
    assert_eq!(app.registry.get::<Body>(part).unwrap().shape, Some(root));
    assert_eq!(
        app.registry.blobs_of(root).count(),
        0,
        "no trace of the ids"
    );
    assert_eq!(save(&mut app, root), text);

    let err = error(&mut app, "[scene]\nDraw = { mesh = \"&nobody\" }\n");
    assert!(err.contains("2:17:") && err.contains("nobody"), "{err}");
}

#[test]
fn an_asset_reference_whose_id_is_unknown_fails_the_load_and_spawns_nothing() {
    let mut app = app();
    rock(&mut app);
    for scene in [
        json!({ "scene": { "Draw": { "mesh": "@rock.lvgm#zzzzzzzzzz" } } }),
        json!({ "scene": {}, "entity": [{ "name": "a", "Draw": { "mesh": "@rock.lvgm#7n6g68cgg2:nope" } }] }),
    ] {
        let before = app.registry.entity_count();
        let err = load_json(&mut app, scene).unwrap_err().to_string();
        assert!(err.contains("zzzzzzzzzz") || err.contains("nope"), "{err}");
        assert_eq!(app.registry.entity_count(), before, "nothing is spawned");
    }
}

#[test]
fn scene_load_takes_an_entity_file_as_a_json_object_and_reports_json_pointers() {
    let mut app = app();
    let scene = json!({
        "scene": { "Body": { "mass": 2 } },
        "entity": [
            { "name": "a", "Body": { "motion_type": "statik" } },
            { "name": "b", "Draw": { "parts": ["&a", "&nobody"] } },
        ],
    });
    let err = load_json(&mut app, scene).unwrap_err().to_string();
    assert!(err.contains("/entity/0/Body/motion_type: "), "{err}");
    assert!(err.contains("/entity/1/Draw/parts/1: "), "{err}");
    let err = app
        .invoke(
            "scene.load",
            json!({ "scene": { "scene": { "Body": null } } }),
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("/scene/Body: there is no null"), "{err}");
    let err = app
        .invoke("scene.load", json!({ "scene": "[scene]\n" }))
        .unwrap_err();
    assert!(
        matches!(err, CapError::InvalidArgs(_)),
        "text is not taken: {err}"
    );
}

/// A module whose blob `game::shape` holds a box's three f32 half extents, written in entity
/// files as `{ half_extents = [x, y, z] }`.
struct Shapes;

const SHAPE: &str = "game::shape";

const SHAPE_CODEC: &str = r#"{
  "api": { "name": "game.shapes.codec.v1", "minor": 0 },
  "functions": [
    { "name": "decode", "since": 0, "thread": "exclusive",
      "input": { "name": "luna-scene::BlobRef", "size": 16, "align": 8, "fields": [
        { "name": "entity", "offset": 0, "kind": "entity" }, { "name": "blob", "offset": 8, "kind": "u32" } ] },
      "output": { "name": "luna-scene::Empty", "size": 0, "align": 1, "fields": [] } },
    { "name": "encode", "since": 0, "thread": "exclusive",
      "input": { "name": "luna-scene::BlobRef", "size": 16, "align": 8, "fields": [
        { "name": "entity", "offset": 0, "kind": "entity" }, { "name": "blob", "offset": 8, "kind": "u32" } ] },
      "output": { "name": "luna-scene::Empty", "size": 0, "align": 1, "fields": [] } }
  ]
}"#;

fn shape_codec(call: &mut ApiCall) -> i32 {
    let Ok(r) = call.input::<BlobRef>() else {
        return status::INVALID;
    };
    let entry = call.entry;
    let Some(w) = call.registry.write() else {
        return status::WRONG_PHASE;
    };
    let (e, blob, value) = (
        r.entity.unwrap(),
        luna_ecs::BlobId(r.blob),
        w.register_blob(VALUE_BLOB),
    );
    if entry == luna_scene::DECODE {
        let v: Value = serde_json::from_slice(w.blob(e, value).unwrap()).unwrap();
        let Some(half) = v["half_extents"].as_array() else {
            return status::INVALID;
        };
        let bytes: Vec<u8> = half
            .iter()
            .flat_map(|x| (x.as_f64().unwrap() as f32).to_le_bytes())
            .collect();
        w.set_blob(e, blob, bytes);
    } else {
        let half: Vec<f32> = w
            .blob(e, blob)
            .unwrap()
            .chunks(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let text = json!({ "half_extents": half }).to_string();
        w.set_blob(e, value, text.into_bytes());
    }
    status::OK
}

impl Module for Shapes {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.shapes", "0.1.0")
            .provides_api("game.shapes.codec.v1", 0)
            .uses_api(codec_api::NAME, 0)
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide(
            luna_app::ApiDesc::parse(SHAPE_CODEC).map_err(ModuleError::Failed)?,
            shape_codec,
        )?;
        ctx.registry().register_blob(SHAPE);
        ctx.registry().register_blob("game::note");
        ctx.registry().register_blob("game::sound");
        let codecs = ctx.api(codec_api::NAME)?;
        let registry = ctx.registry();
        let name = CodecName {
            blob: registry.intern(SHAPE).0,
            codec: registry.intern("game.shapes.codec.v1").0,
        };
        codec_api::register(&codecs, registry, &name)
            .map_err(|s| ModuleError::Failed(format!("register failed: {s}")))?;
        Ok(())
    }
}

#[test]
fn blobs_go_through_their_codec_as_json() {
    let mut app = app();
    app.add_module(Shapes).unwrap();
    let text = r#"[scene]
Prefab = {}

[[entity]]
name = "part"
Body = { shape = "&root" }
note = "hello"
shape = { half_extents = [2, 1, 2] }
sound = { base64 = "AQID" }
"#;
    let root = load(&mut app, text).unwrap();
    let part = app.registry.children(root).next().unwrap();
    let w = &app.registry;
    let half: Vec<u8> = [2.0f32, 1.0, 2.0]
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    assert_eq!(w.blob(part, w.blob_id(SHAPE).unwrap()), Some(&half[..]));
    let sound = w.blob_id("game::sound").unwrap();
    assert_eq!(w.blob(part, sound), Some(&[1u8, 2, 3][..]));
    assert_eq!(
        w.blob(part, w.blob_id("game::note").unwrap()),
        Some(&b"hello"[..])
    );
    assert!(
        w.get::<Prefab>(part).is_some(),
        "a prefab's parts are tagged"
    );
    assert_eq!(save(&mut app, root), text);

    let err = error(&mut app, "[scene]\nshape = { radius = 1 }\n");
    assert!(err.contains("2:1:") && err.contains("game::shape"), "{err}");
}

#[test]
fn a_blob_named_like_a_structural_key_is_refused_when_registered() {
    for key in ["name", "from", "without", "removed", "use", "when"] {
        let name = format!("game::{key}");
        let refused = std::panic::catch_unwind(|| Registry::new().register_blob(&name));
        let message = refused.expect_err("refused");
        let message = message.downcast_ref::<String>().unwrap();
        assert!(
            message.contains(&format!("`{name}`")) && message.contains("key of entity files"),
            "{message}"
        );
    }
    Registry::new().register_blob("game::names");
}

#[test]
fn a_data_kind_file_whose_root_lacks_the_kind_component_is_refused() {
    let mut app = app();
    let api = app.api(assets_api::NAME).unwrap();
    let kind = KindName {
        kind: app.registry.intern("paint").0,
        component: app.registry.intern("luna-scene::Paint").0,
    };
    assets_api::register_kind(&api, &mut app.registry, &kind).unwrap();

    let err = error(&mut app, "[paint]\nBody = { mass = 2 }\n");
    assert!(
        err.contains("1:2:") && err.contains("luna-scene::Paint"),
        "{err}"
    );
    let text = "[paint]\nPaint = { raw = [1, 2, 3] }\n";
    let root = load(&mut app, text).unwrap();
    assert_eq!(save(&mut app, root), text);

    let err = error(&mut app, "[pain]\n");
    assert!(err.contains(r#"did you mean "paint"?"#), "{err}");
}

#[test]
fn names_are_kept_and_generated_names_are_unique() {
    let mut app = app();
    let text = r#"[scene]

[[entity]]
name = "lid"
Body = {}

[[entity]]
name = "knob"
parent = "lid"
Body = {}
"#;
    let root = load(&mut app, text).unwrap();
    let lid = app.registry.children(root).next().unwrap();
    let knob = app.registry.children(lid).next().unwrap();
    assert_eq!(name(&app.registry, root), Some("root"));
    assert_eq!(name(&app.registry, lid), Some("lid"));
    assert_eq!(name(&app.registry, knob), Some("knob"));

    let w = &mut app.registry;
    let lit = w.spawn((Transform::IDENTITY,));
    let empty = w.spawn_empty();
    let lid_name = w.intern("lid").0;
    let twin = w.spawn((Name { name: lid_name }, Body::default()));
    for e in [lit, empty, twin] {
        w.attach(e, root, None).unwrap();
    }
    let saved = save(&mut app, root);
    assert_eq!(
        saved,
        format!(
            "{text}\n[[entity]]\nname = \"transform_1\"\nTransform = {{}}\n\n[[entity]]\nname = \"entity_1\"\n\n[[entity]]\nname = \"lid_1\"\nBody = {{}}\n"
        )
    );

    let err = error(
        &mut app,
        "[scene]\n\n[[entity]]\nname = \"a\"\n\n[[entity]]\nname = \"a\"\n",
    );
    assert!(
        err.contains("7:8:") && err.contains("`a` is written twice: at 4:8 and 7:8"),
        "{err}"
    );
}
