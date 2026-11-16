//! The schemas of entity files and import descriptions: generated from the component descriptors
//! the Registry and the contract files know, with the field descriptions of the modules'
//! reference docs and their units.

use std::path::{Path, PathBuf};

use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{ComponentDesc, Entity, FieldDesc, FieldHint, ScalarKind, component};
use luna_scene::{AssetsModule, SceneModule};
use serde_json::{Value, json};

component! {
    #[derive(Default)]
    pub struct Body {
        #[values(static = 0, kinematic = 1, dynamic = 2)] pub motion_type: u32,
        #[unit(kg)] pub mass: f32,
        #[unit(m)] pub radius: f32,
        pub shape: Option<Entity>,
        pub sensor: bool,
    }
}

component! {
    #[derive(Default)]
    pub struct Paint {
        #[color(linear)] pub tint: [f32; 4],
        pub raw: [f32; 3],
        pub parts: [Option<Entity>; 2],
        pub layer: i32,
    }
}

component! {
    #[derive(Default)]
    pub struct Timer { #[flags(repeat = 1, paused = 2)] pub flags: u32, pub period: f32 }
}

/// `Body`'s reference doc: a summary, and a description of `mass` but not of `radius`.
const BODY_DOC: &str = "+++
id = \"luna-scene::Body\"
summary = \"A body the tests simulate.\"
+++

## Fields

- `mass`: Mass of a dynamic body.
";

/// Module `game.bodies`: registers `Body`, `Paint` and `Timer`, with `Body`'s reference doc.
struct Bodies;

impl Module for Bodies {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.bodies", "0.1.0")
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        vec![("tests/bodies/docs/component/Body.md", BODY_DOC)]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let w = ctx.registry();
        w.register::<Body>();
        w.register::<Paint>();
        w.register::<Timer>();
        Ok(())
    }
}

/// A component `name` of one `f32` field, `value`.
fn single(name: &str) -> ComponentDesc {
    ComponentDesc {
        name: name.into(),
        size: 4,
        align: 4,
        fields: vec![FieldDesc {
            name: "value".into(),
            offset: 0,
            kind: ScalarKind::F32,
            count: 1,
            hint: FieldHint::None,
        }],
        default: vec![0; 4],
        ..ComponentDesc::default()
    }
}

/// A project root named after `test` holding the contract file of module `game.armor`, which
/// is not loaded: its component `game-armor::Plate`.
fn project(test: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("schemas-{test}"));
    let _ = std::fs::remove_dir_all(&root);
    let contracts = root.join(".luna-cache/contracts");
    std::fs::create_dir_all(&contracts).unwrap();
    let plate = json!({
        "contract": "game.armor",
        "components": [{ "name": "game-armor::Plate", "size": 4, "align": 4, "fields": [
            { "name": "thickness", "kind": "f32", "count": 1, "offset": 0, "default": 0 }
        ] }],
        "build": "script",
    });
    std::fs::write(contracts.join("game.armor.json"), plate.to_string()).unwrap();
    root
}

/// The App of project `test` with `game.bodies`, two components named `Probe` and the data kind
/// `zone`, whose root holds `Timer`.
fn app(test: &str) -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    let root = project(test);
    app.add_module(AssetsModule::new(root.to_str().unwrap()))
        .unwrap();
    app.add_module(Bodies).unwrap();
    app.registry
        .register_dynamic(single("game-a::Probe"))
        .unwrap();
    app.registry
        .register_dynamic(single("game-b::Probe"))
        .unwrap();
    luna_scene::register_kind(&mut app.registry, "zone", "luna-scene::Timer").unwrap();
    app
}

fn schema(app: &App, kind: &str) -> Value {
    let all = luna_scene::schemas(&app.registry);
    let found = all.into_iter().find(|(k, _)| k == kind);
    found
        .unwrap_or_else(|| panic!("no schema of kind {kind}"))
        .1
}

/// The definition `$ref` `r` names in `schema`.
fn definition<'s>(schema: &'s Value, r: &Value) -> &'s Value {
    let name = r["$ref"].as_str().expect("a $ref");
    let name = name
        .strip_prefix("#/definitions/")
        .expect("a $ref into definitions");
    &schema["definitions"][name]
}

/// The schema of component `name` in an `[[entity]]` table of entity-file schema `schema`.
fn component<'s>(schema: &'s Value, name: &str) -> &'s Value {
    let entity = definition(schema, &schema["properties"]["entity"]["items"]);
    definition(schema, &entity["properties"][name])
}

fn matches(pattern: &Value, text: &str) -> bool {
    regex::Regex::new(pattern.as_str().unwrap())
        .unwrap()
        .is_match(text)
}

#[test]
fn a_scene_schema_lists_each_component_s_fields_with_types_lengths_and_names() {
    let app = app("fields");
    let kinds: Vec<String> = (luna_scene::schemas(&app.registry).into_iter())
        .map(|(k, _)| k)
        .collect();
    for kind in ["scene", "zone", "import", "preset", "package", "module"] {
        assert!(kinds.iter().any(|k| k == kind), "{kind} in {kinds:?}");
    }

    let scene = schema(&app, "scene");
    assert_eq!(scene["type"], "object");
    assert_eq!(scene["required"], json!(["scene"]));
    assert_eq!(scene["additionalProperties"], false);
    let entity = definition(&scene, &scene["properties"]["entity"]["items"]);
    assert_eq!(entity["required"], json!(["name"]));
    for key in ["name", "parent", "from", "use", "without", "removed"] {
        assert!(entity["properties"].get(key).is_some(), "{key}: {entity}");
    }
    let root = definition(&scene, &scene["properties"]["scene"]);
    let id = &root["properties"]["id"]["pattern"];
    assert!(matches(id, "4nqfxpn5nv") && !matches(id, "4nqfxpn5n") && !matches(id, "4nqfxpn5nu"));
    // The kind table is the root entity: it holds components too.
    assert_eq!(root["properties"]["Body"], entity["properties"]["Body"]);

    let body = component(&scene, "Body");
    assert_eq!(body["type"], "object");
    assert_eq!(body["additionalProperties"], false);
    let fields = &body["properties"];
    assert_eq!(fields["mass"]["type"], "number");
    assert_eq!(fields["sensor"]["type"], "boolean");
    let shape = &fields["shape"];
    assert_eq!(shape["type"], "string");
    for reference in [
        "&box",
        "&crate/lid",
        "@cube.lvgm#14xjzccnr6",
        "@a.scene.toml",
        "",
    ] {
        assert!(matches(&shape["pattern"], reference), "{reference}");
    }
    for not in ["box", "@a#b", "&"] {
        assert!(!matches(&shape["pattern"], not), "{not}");
    }

    let paint = &component(&scene, "Paint")["properties"];
    let array = |f: &Value, n: u32, items: &str| {
        assert_eq!(f["type"], "array", "{f}");
        assert_eq!(
            (&f["minItems"], &f["maxItems"]),
            (&json!(n), &json!(n)),
            "{f}"
        );
        assert_eq!(f["items"]["type"], items, "{f}");
    };
    array(&paint["tint"], 4, "number");
    array(&paint["raw"], 3, "number");
    array(&paint["parts"], 2, "string");
    assert_eq!(paint["layer"]["type"], "integer");

    let zone = schema(&app, "zone");
    assert_eq!(zone["required"], json!(["zone"]));
    assert!(zone["properties"]["zone"].get("$ref").is_some(), "{zone}");
}

#[test]
fn a_short_and_a_full_component_name_both_have_a_schema_entry() {
    let app = app("names");
    let scene = schema(&app, "scene");
    let entity = definition(&scene, &scene["properties"]["entity"]["items"]);
    let names = &entity["properties"];
    assert_eq!(names["Body"], names["luna-scene::Body"]);
    assert_eq!(
        names["Body"],
        json!({ "$ref": "#/definitions/luna-scene::Body" })
    );
    assert!(names.get("Transform").is_some() && names.get("luna-scene::Transform").is_some());
    // An ambiguous short name names nothing; each full name does.
    assert!(names.get("Probe").is_none(), "{names}");
    assert!(names.get("game-a::Probe").is_some() && names.get("game-b::Probe").is_some());
    // A component only a contract file knows, of a module that is not loaded.
    assert_eq!(names["Plate"], names["game-armor::Plate"]);
    let plate = component(&scene, "Plate");
    assert_eq!(plate["properties"]["thickness"]["type"], "number");
}

#[test]
fn field_descriptions_and_units_are_schema_descriptions() {
    let app = app("descriptions");
    let scene = schema(&app, "scene");
    let body = component(&scene, "Body");
    assert_eq!(body["description"], "A body the tests simulate.");
    let fields = &body["properties"];
    assert_eq!(
        fields["mass"]["description"],
        "Mass of a dynamic body. Unit: kg."
    );
    assert_eq!(fields["radius"]["description"], "Unit: m.");
    assert!(
        fields["sensor"].get("description").is_none(),
        "{}",
        fields["sensor"]
    );
}

#[test]
fn enum_and_flag_fields_list_their_names() {
    let app = app("names-of-values");
    let scene = schema(&app, "scene");
    let motion = &component(&scene, "Body")["properties"]["motion_type"];
    let alternatives = motion["anyOf"].as_array().expect("anyOf");
    assert!(
        alternatives.contains(&json!({ "enum": ["static", "kinematic", "dynamic"] })),
        "{motion}"
    );
    // A number without a name stays a number.
    assert!(
        alternatives.contains(&json!({ "type": "integer" })),
        "{motion}"
    );

    let flags = &component(&scene, "Timer")["properties"]["flags"];
    let alternatives = flags["anyOf"].as_array().expect("anyOf");
    let names = json!({ "type": "array", "items": { "anyOf": [
        { "enum": ["repeat", "paused"] }, { "type": "integer" }
    ] } });
    assert!(alternatives.contains(&names), "{flags}");
}
