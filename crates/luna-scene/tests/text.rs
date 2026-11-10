//! Scene files as text: `scene.load` reads them against the Registry's descriptors and
//! `scene.save` writes them back in canonical form.

use luna_abi::status;
use luna_app::{ApiCall, App, CapError, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{
    ComponentDesc, Entity, FieldDesc, FieldHint, Prefab, Registry, ScalarKind, Symbol, component,
};
use luna_scene::{
    Asset, AssetId, AssetsModule, BlobRef, CodecName, KindName, Name, SceneModule, Transform,
    VALUE_BLOB, assets_api, codec_api,
};
use serde_json::json;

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

/// A project holding `rock.luna`, the asset `ROCK` with its part `lid`.
fn project() -> String {
    static WRITTEN: std::sync::Once = std::sync::Once::new();
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("text-project");
    WRITTEN.call_once(|| {
        std::fs::create_dir_all(&root).unwrap();
        let rock = format!("[scene id={ROCK}]\n\n[entity lid]\n");
        std::fs::write(root.join("rock.luna"), rock).unwrap();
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

fn load(app: &mut App, text: &str) -> Result<Entity, CapError> {
    let root = app.invoke("scene.load", json!({ "scene": text }))?;
    Ok(Entity::from_bits(root["root"].as_u64().unwrap()).unwrap())
}

fn save(app: &mut App, root: Entity) -> String {
    let saved = app
        .invoke("scene.save", json!({ "root": root.to_bits() }))
        .unwrap();
    saved.as_str().unwrap().to_string()
}

fn error(app: &mut App, text: &str) -> String {
    let before = app.registry.entity_count();
    let err = load(app, text).unwrap_err().to_string();
    assert_eq!(app.registry.entity_count(), before, "nothing is spawned");
    err
}

fn name(w: &Registry, e: Entity) -> Option<&str> {
    w.symbol_name(Symbol(w.get::<Name>(e)?.name))
}

#[test]
fn fields_at_their_default_are_left_out_and_read_back_as_the_default() {
    let mut app = app();
    let text = "\
[scene id=4nqfxpn5nv]
Body.mass = 2kg

[entity part]
Body
Transform
";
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
    let text = "\
[scene]
Body.motion_type = static
Body.mass = 5000kg
Paint.tint = #33ff66
Paint.ui = #33ff66
Paint.raw = (0.1, 0.2, 0.3)
Timer.flags = [repeat]

[entity other]
Paint.tint = (0.3, 0.2, 0.1, 0.5)
";
    let root = load(&mut app, text).unwrap();
    let other = app.registry.children(root).next().unwrap();
    let w = &app.registry;
    let body = w.get::<Body>(root).unwrap();
    assert_eq!((body.motion_type, body.mass), (0, 5000.0));
    assert_eq!(w.get::<Timer>(root).unwrap().flags, 1);
    let paint = w.get::<Paint>(root).unwrap();
    // 0x33 and 0x66 are sRGB 0.2 and 0.4, linear 0.0331048 and 0.1328683.
    for (got, want) in paint.tint.iter().zip([0.033_104_8, 1.0, 0.132_868_3, 1.0]) {
        assert!((got - want).abs() < 1e-6, "{:?}", paint.tint);
    }
    assert_eq!(paint.ui, [0.2, 1.0, 0.4]);
    assert_eq!(paint.raw, [0.1, 0.2, 0.3]);
    assert_eq!(w.get::<Paint>(other).unwrap().tint, [0.3, 0.2, 0.1, 0.5]);
    assert_eq!(save(&mut app, root), text);

    let grams = load(&mut app, "[scene]\nBody.mass = 500g\n").unwrap();
    assert_eq!(app.registry.get::<Body>(grams).unwrap().mass, 0.5);
    assert_eq!(save(&mut app, grams), "[scene]\nBody.mass = 0.5kg\n");
    let err = error(&mut app, "[scene]\nBody.mass = 2m\n");
    assert!(err.contains("2:1:") && err.contains("mass"), "{err}");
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
fn short_component_names_resolve_and_an_ambiguous_one_is_an_error_naming_both() {
    let mut app = app();
    app.registry
        .register_dynamic(sized("game.a::Shape"))
        .unwrap();
    app.registry
        .register_dynamic(sized("game.b::Shape"))
        .unwrap();

    let text = "\
[scene]
game.a::Shape.size = 2
Body.mass = 3kg
";
    let root = load(&mut app, text).unwrap();
    assert_eq!(app.registry.get::<Body>(root).unwrap().mass, 3.0);
    let full = load(&mut app, "[scene]\nluna-scene::Body.mass = 3kg\n").unwrap();
    assert_eq!(app.registry.get::<Body>(full).unwrap().mass, 3.0);
    assert_eq!(
        save(&mut app, root),
        text,
        "full names where short ones are not unique"
    );

    let err = error(&mut app, "[scene]\nShape.size = 2\n");
    assert!(
        err.contains("2:1:") && err.contains("game.a::Shape") && err.contains("game.b::Shape"),
        "{err}"
    );
}

#[test]
fn an_unknown_field_is_an_error_with_its_line_and_the_nearest_name() {
    let mut app = app();
    let err = error(&mut app, "[scene]\nBody.mass = 1kg\nBody.mas = 2\n");
    assert!(
        err.contains("3:6:") && err.contains(r#"did you mean "mass"?"#),
        "{err}"
    );
    let err = error(&mut app, "[scene]\n\n[entity a]\nBdy.mass = 2\n");
    assert!(
        err.contains("4:1:") && err.contains(r#"did you mean "Body"?"#),
        "{err}"
    );
    let err = error(&mut app, "[scene]\nBody.motion_type = statik\n");
    assert!(err.contains(r#"did you mean "static"?"#), "{err}");
}

/// The asset `ROCK`, loaded from `rock.luna`, with its part `lid`.
fn rock(app: &mut App) -> (Entity, Entity) {
    let id = luna_format::AssetId::parse(ROCK).unwrap().bits();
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
        "\
[scene]
Draw.mesh = @rock.luna#{ROCK}
Draw.parts = [&part, @rock.luna#{ROCK}:lid]

[entity part]
Body.shape = &root
"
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

    let err = error(&mut app, "[scene]\nDraw.mesh = &nobody\n");
    assert!(err.contains("2:1:") && err.contains("nobody"), "{err}");
}

#[test]
fn an_asset_reference_whose_id_is_unknown_fails_the_load_and_spawns_nothing() {
    let mut app = app();
    rock(&mut app);
    for text in [
        "[scene]\nDraw.mesh = @rock.lvgm#zzzzzzzzzz\n",
        "[scene]\n\n[entity a]\nDraw.mesh = @rock.lvgm#7n6g68cgg2:nope\n",
    ] {
        let err = error(&mut app, text);
        assert!(err.contains("zzzzzzzzzz") || err.contains("nope"), "{err}");
    }
}

/// A module whose blob `game::shape` holds a box's three f32 half extents, written in scene
/// files as `{half_extents = (x, y, z)}`.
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
        let text = std::str::from_utf8(w.blob(e, value).unwrap()).unwrap();
        let Ok(luna_format::Value::Map(fields)) = luna_format::Value::parse_one(text) else {
            return status::INVALID;
        };
        let Some((_, luna_format::Value::Tuple(half))) =
            fields.iter().find(|(k, _)| k == "half_extents")
        else {
            return status::INVALID;
        };
        let bytes: Vec<u8> = half
            .iter()
            .flat_map(|x| (x.number_in("m").unwrap() as f32).to_le_bytes())
            .collect();
        w.set_blob(e, blob, bytes);
    } else {
        let half: Vec<luna_format::Value> = w
            .blob(e, blob)
            .unwrap()
            .chunks(4)
            .map(|c| luna_format::Value::float(f32::from_le_bytes(c.try_into().unwrap())))
            .collect();
        let text = luna_format::Value::Map(vec![(
            "half_extents".into(),
            luna_format::Value::Tuple(half),
        )])
        .to_text();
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
        ctx.provide_api(SHAPE_CODEC, shape_codec)?;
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
fn blobs_go_through_their_codec_as_value_text() {
    let mut app = app();
    app.add_module(Shapes).unwrap();
    let text = "\
[scene]
Prefab

[entity part]
Body.shape = &root
note = \"hello\"
shape = {half_extents = (2, 1, 2)}
sound = base64\"AQID\"
";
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

    let err = error(&mut app, "[scene]\nshape = {radius = 1}\n");
    assert!(err.contains("2:1:") && err.contains("game::shape"), "{err}");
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

    let err = error(&mut app, "[paint]\nBody.mass = 2kg\n");
    assert!(
        err.contains("1:1:") && err.contains("luna-scene::Paint"),
        "{err}"
    );
    let text = "[paint]\nPaint.raw = (1, 2, 3)\n";
    let root = load(&mut app, text).unwrap();
    assert_eq!(save(&mut app, root), text);

    let err = error(&mut app, "[pain]\n");
    assert!(err.contains(r#"did you mean "paint"?"#), "{err}");
}

#[test]
fn names_are_kept_and_generated_names_are_unique() {
    let mut app = app();
    let text = "\
[scene]

[entity lid]
Body

[entity knob parent=lid]
Body
";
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
            "{text}\n[entity transform_1]\nTransform\n\n[entity entity_1]\n\n[entity lid_1]\nBody\n"
        )
    );

    let err = error(&mut app, "[scene]\n\n[entity a]\n\n[entity a]\n");
    assert!(err.contains("5:1:") && err.contains("`a`"), "{err}");
}
