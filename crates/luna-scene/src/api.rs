//! The `luna.scene` API tables and capabilities over scenes and prefabs.

use luna_abi::status;
use luna_app::{
    ApiCall, App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError,
    set_state_blob,
};
use luna_ecs::{Entity, Registry, Symbol, component};
use serde_json::{Value, json};

use crate::SCENE;
use crate::contract::{self, CODECS_BLOB};
use crate::scene::{self, AssetId, Codecs, Name, PrefabInstance, VALUE_BLOB};
use crate::text::write_scene;

/// The blob in which the `load` and `save` entries of `luna.scene.v1` keep a binary scene.
pub const SCENE_BLOB: &str = "luna-scene::scene";

component! {
    /// Input of `luna.scene.v1` `instantiate`.
    #[derive(Default)]
    pub struct Instantiate { pub prefab: Option<Entity>, pub parent: Option<Entity> }
}

component! {
    /// Input of `luna.scene.v1` `load`: `source` holds the scene in blob [`SCENE_BLOB`].
    #[derive(Default)]
    pub struct Load { pub source: Option<Entity>, pub parent: Option<Entity> }
}

component! {
    /// Input of `luna.scene.v1` `save`: the scene goes into blob [`SCENE_BLOB`] of `target`.
    #[derive(Default)]
    pub struct Save { pub root: Option<Entity>, pub target: Option<Entity> }
}

component! {
    /// The root a scene entry spawned.
    #[derive(Default)]
    pub struct Root { pub root: Option<Entity> }
}

component! {
    /// The output of entries that return nothing.
    #[derive(Default)]
    pub struct Empty {}
}

component! {
    /// Input of `luna.scene.codec.v3` `register`: symbols naming a blob and its codec's table.
    #[derive(Default)]
    pub struct CodecName { pub blob: u32, pub codec: u32 }
}

luna_app::api! {
    /// Typed calls into `luna.scene.v1`.
    pub mod scene_api = "luna.scene.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn instantiate(Instantiate) -> Root;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn load(Load) -> Root;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn save(Save) -> Empty;
    }
}

luna_app::api! {
    /// Typed calls into `luna.scene.codec.v3`.
    pub mod codec_api = "luna.scene.codec.v3", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn register(CodecName) -> Empty;
    }
}

pub(crate) fn provide(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let registry = ctx.registry();
    registry.register::<AssetId>();
    registry.register::<Name>();
    registry.register::<PrefabInstance>();
    registry.register_blob(SCENE_BLOB);
    registry.register_blob(VALUE_BLOB);
    registry.register_blob(CODECS_BLOB);
    // Made here: the first codec registered in another module's load would make it that module's.
    ctx.singleton();
    ctx.provide(scene_api::table(), scene_entry)?;
    ctx.provide(codec_api::table(), register_codec)?;
    capabilities(ctx)
}

fn scene_entry(call: &mut ApiCall) -> i32 {
    let entry = call.entry;
    let input = match entry {
        0 => call.input::<Instantiate>().map(|i| (i.prefab, i.parent)),
        1 => call.input::<Load>().map(|i| (i.source, i.parent)),
        _ => call.input::<Save>().map(|i| (i.root, i.target)),
    };
    let (Ok((Some(a), b)), Some(w)) = (input, call.registry.write()) else {
        return status::INVALID;
    };
    let blob = w.register_blob(SCENE_BLOB);
    let root = match entry {
        0 => scene::instantiate(w, a, b),
        1 => match w.blob(a, blob).map(<[u8]>::to_vec) {
            Some(bytes) => scene::load(w, &bytes, b),
            None => return status::NOT_FOUND,
        },
        _ => {
            let saved = match (scene::save(w, a), b) {
                (Ok(bytes), Some(t)) => w.set_blob(t, blob, bytes),
                _ => false,
            };
            return if saved { status::OK } else { status::NOT_FOUND };
        }
    };
    match root {
        Ok(root) => call.output(&Root { root: Some(root) }),
        Err(e) => CapError::from(e).status(),
    }
}

/// Adds a codec to blob [`CODECS_BLOB`] of the module's singleton, replacing one for the same
/// blob.
fn register_codec(call: &mut ApiCall) -> i32 {
    let Ok(n) = call.input::<CodecName>() else {
        return status::INVALID;
    };
    let Some(w) = call.registry.write() else {
        return status::WRONG_PHASE;
    };
    let (Some(blob), Some(codec)) = (
        w.symbol_name(Symbol(n.blob)),
        w.symbol_name(Symbol(n.codec)),
    ) else {
        return status::NOT_FOUND;
    };
    let line = format!("{blob} {codec}");
    let mut lines: Vec<String> = contract::codecs(w)
        .into_iter()
        .filter(|c| c.0 != blob)
        .map(|(b, c)| format!("{b} {c}"))
        .collect();
    lines.push(line);
    set_state_blob(w, SCENE, CODECS_BLOB, lines.join("\n").into_bytes());
    status::OK
}

/// The codecs registered with `registry`'s `luna.scene` whose tables are provided now.
pub fn codecs(registry: &Registry) -> Codecs {
    contract::codecs(registry)
        .into_iter()
        .filter_map(|(blob, api)| Some((blob, luna_app::provided_api(registry, &api)?)))
        .collect()
}

fn entity(args: &Value, key: &str) -> Result<Option<Entity>, CapError> {
    match &args[key] {
        Value::Null => Ok(None),
        v => v
            .as_u64()
            .and_then(Entity::from_bits)
            .map(Some)
            .ok_or_else(|| CapError::InvalidArgs(format!("`{key}` must be an entity id, got {v}"))),
    }
}

fn required(args: &Value, key: &str) -> Result<Entity, CapError> {
    entity(args, key)?.ok_or_else(|| CapError::InvalidArgs(format!("`{key}` is required")))
}

/// Shown in the capability examples: a crate with a lid.
fn example_scene() -> Value {
    json!({
        "scene": { "Transform": { "translation": [0, 1, 0] } },
        "entity": [{ "name": "lid", "Visibility": {} }],
    })
}

/// The project of `luna.assets`, which the path forms need.
fn project(app: &App) -> Result<crate::database::Shared, CapError> {
    crate::database::get(&app.registry).ok_or_else(|| {
        CapError::Failed("`path` needs `luna.assets`, which knows the project's files".into())
    })
}

fn capabilities(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let entity_prop = json!({ "type": "integer", "minimum": 1 });
    ctx.capability(
        CapabilityDesc {
            title: "Load scene".into(),
            summary: "Spawns a scene from an entity file as JSON, its binary form or a project file and returns its root.".into(),
            description: "`scene` is an entity file as a JSON object: its kind table (`scene`, or \
                          a data kind's) is the root and `entity` an array of the other entities \
                          in pre-order, each with a `name` and, unless `parent` names another, a \
                          child of the root. Components are keys whose part after `::` starts \
                          upper case (`docs.get` describes their fields), blobs the other keys. \
                          References are strings: `\"&name\"` an entity of the file \
                          (`\"&root\"` the root), `\"@path#id\"` or `\"@path#id:part\"` an asset \
                          of the project (loaded by `luna.assets` when it is not in the Registry \
                          yet), `\"@path\"` the asset at that path, and `\"\"` none. \
                          Composition: `from` on an entity copies that asset as an instance \
                          (on the kind table, the file is a variant whose parts are `root/<part>`); \
                          an entity named by a path (`crate/lid`) changes that part of an \
                          instance, `without` takes components or blobs off a copy, \
                          `removed: true` drops a part and `use` replaces one by an asset. Or \
                          `scene` is a binary scene as a byte array, or `path` names an entity \
                          file of the project or of a mounted pack (`luna.assets`), which loads \
                          as a new tree each time. The root is attached under `parent` when \
                          given; when it carries `luna-ecs::Prefab`, every loaded entity does. \
                          INVALID lists every error, at its JSON Pointer (`/entity/3/RigidBody/shape`) \
                          or, for a file, its line and column."
                .into(),
            keywords: ["scene", "prefab", "level", "load", "spawn", "entity", "toml", "file"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "scene": { "anyOf": [
                        crate::schema::entity_file_schema(),
                        { "type": "array", "items": { "type": "integer" } },
                    ] },
                    "path": { "type": "string" },
                    "parent": entity_prop,
                },
            }),
            output_schema: Some(
                json!({ "type": "object", "properties": { "root": { "type": "integer" } } }),
            ),
            examples: vec![Example::new(
                json!({ "scene": example_scene() }),
                "a crate with a lid",
            )],
            ..CapabilityDesc::new("scene.load", Effects::Mutating)
        },
        move |app, args| {
            let parent = entity(&args, "parent")?;
            let mut file_revision = None;
            let bytes = match (&args["scene"], &args["path"]) {
                (Value::Null, Value::String(path)) => {
                    let db = project(app)?;
                    let path = crate::database::normalize(path)?;
                    let mounted = crate::database::lock(&db).mounted_path(&path);
                    match mounted {
                        // A packed asset is its binary scene.
                        Some((id, scene)) if id != 0 => scene,
                        found => {
                            let bytes = match found {
                                Some((_, bytes)) => bytes,
                                None => {
                                    let root = crate::database::lock(&db).root.clone();
                                    let stat = crate::database::stat_of(&root, &path);
                                    let bytes = crate::database::read(&root, &path)?;
                                    let hash = crate::index::fnv1a_128(&bytes);
                                    file_revision = Some((db, path.clone(), hash, stat));
                                    bytes
                                }
                            };
                            let text = String::from_utf8_lossy(&bytes);
                            let (_, file) = crate::database::read_entity_file(&path, &text)
                                .map_err(CapError::InvalidArgs)?;
                            read(app, &file, &format!("{path}:"))?
                        }
                    }
                }
                (Value::Object(_), Value::Null) => {
                    let file = luna_data::json::from_value(&args["scene"])
                        .map_err(|e| invalid(&e, ""))?;
                    read(app, &file, "")?
                }
                (Value::Array(bytes), Value::Null) => bytes
                    .iter()
                    .map(|b| b.as_u64().filter(|&b| b < 256).map(|b| b as u8))
                    .collect::<Option<Vec<u8>>>()
                    .ok_or_else(|| {
                        CapError::InvalidArgs("a binary scene is a byte array".into())
                    })?,
                _ => {
                    return Err(CapError::InvalidArgs(
                        "give `scene` (an entity file as a JSON object, or a binary scene as a byte array) or `path`".into(),
                    ));
                }
            };
            let root = scene::load(&mut app.registry, &bytes, parent)?;
            if let Some((db, path, hash, stat)) = file_revision {
                crate::database::lock(&db).remember_scene(&mut app.registry, &path, root, hash, stat);
            }
            Ok(json!({ "root": root.to_bits() }))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            title: "Save scene".into(),
            summary:
                "Writes an entity and its descendants as an entity file, or into a project file."
                    .into(),
            description: "Returns the tree of `root` as an entity file in JSON (the form \
                          `scene.load` takes): entities in pre-order under their \
                          `luna-scene::Name`s or generated unique names, fields at their default, \
                          outputs, `Hierarchy` and `Name` left out, references outside the tree \
                          as `@path#id` when they point at an asset or a named part of one (the \
                          path where the project has the asset now), else left out. An instance \
                          of an asset is written as `from` and what differs from the asset: \
                          entries for its parts, `without`, `removed` for missing parts and \
                          `parent` for added entities. With `binary`, the binary form as a byte \
                          array, which also keeps outputs. With `path`, writes the tree to that \
                          `<name>.scene` (or a data kind's `<name>.<kind>`) of the \
                          project (`luna.assets`) instead and returns `{path, id}`: a file that \
                          exists is edited, so it keeps its id, its comments and the layout of \
                          what did not change; a new file gets the root's `luna-scene::AssetId` \
                          unless another file has it, else a new id. With `path` and `fields`, \
                          edits only the named fields of an existing file from the live tree. \
                          Give each as `{entity, component, field}` with its full component name. \
                          Includes `sources` in the same order as the requested fields. Each \
                          item gives the prior and written TOML value as `before` and `after` \
                          (null means absent), and `had_component` and `had_entry` tell whether \
                          the containing component and entity were present. Pass that item as \
                          a field's `source` to put back its prior text or absence. The written \
                          value must still match `after`. \
                          NOT_FOUND for a missing \
                          entity; FAILED in the browser, which has no project files. A file save \
                          checks the version loaded or last saved for the tree when known. Pass \
                          `expected_hash` with the `hash` from `asset.get` to require that version \
                          as well. With a full save to a `path`, `no_replace` requires a new file. \
                          CONFLICT says the file changed on disk or already exists. Load a fresh tree with \
                          `scene.load` or wait for `luna.assets.watch` to reload a watched asset, \
                          then reapply your changes and use a fresh hash if you supplied one."
                .into(),
            keywords: [
                "scene", "prefab", "save", "export", "entity", "toml", "file",
            ]
            .map(String::from)
            .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "root": entity_prop,
                    "path": { "type": "string" },
                    "binary": { "type": "boolean" },
                    "expected_hash": { "type": "string", "pattern": crate::database::FILE_HASH_PATTERN },
                    "no_replace": { "type": "boolean", "description": "Require a new file for this path" },
                    "fields": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "entity": entity_prop,
                                "component": { "type": "string" },
                                "field": { "type": "string" },
                                "source": {
                                    "type": "object",
                                    "properties": {
                                        "before": { "type": ["string", "null"] },
                                        "after": { "type": ["string", "null"] },
                                        "had_component": { "type": "boolean" },
                                        "had_entry": { "type": "boolean" },
                                    },
                                    "required": ["before", "after", "had_component", "had_entry"],
                                },
                            },
                            "required": ["entity", "component", "field"],
                        },
                    },
                },
                "required": ["root"],
            }),
            idempotent: true,
            examples: vec![Example::new(
                json!({ "root": 4294967296u64 }),
                "save entity 0 and its subtree",
            )],
            ..CapabilityDesc::new("scene.save", Effects::ReadOnly)
        },
        move |app, args| {
            let root = required(&args, "root")?;
            let binary = args["binary"].as_bool() == Some(true);
            let expected_hash = crate::database::expected_hash(&args["expected_hash"])?;
            let no_replace = match &args["no_replace"] {
                Value::Null => false,
                Value::Bool(value) => *value,
                _ => return Err(CapError::InvalidArgs("`no_replace` must be a boolean".into())),
            };
            if expected_hash.is_some() && (binary || !args["path"].is_string()) {
                return Err(CapError::InvalidArgs(
                    "`expected_hash` needs a save to `path`".into(),
                ));
            }
            if no_replace && (binary || !args["path"].is_string() || args.get("fields").is_some() || expected_hash.is_some()) {
                return Err(CapError::InvalidArgs(
                    "`no_replace` needs a full save to `path` without `expected_hash`".into(),
                ));
            }
            if let Some(selected) = args.get("fields") {
                let path = args["path"]
                    .as_str()
                    .filter(|_| !binary)
                    .ok_or_else(|| CapError::InvalidArgs("`fields` needs a save to `path`".into()))?;
                let selected = selected.as_array().filter(|items| !items.is_empty())
                    .ok_or_else(|| CapError::InvalidArgs("`fields` must be a non-empty array".into()))?;
                let mut fields = Vec::with_capacity(selected.len());
                let mut restore = Vec::with_capacity(selected.len());
                for field in selected {
                    let entity = required(field, "entity")?;
                    let (Some(component), Some(name)) =
                        (field["component"].as_str(), field["field"].as_str())
                    else {
                        return Err(CapError::InvalidArgs("give each field a component and field name".into()));
                    };
                    fields.push((entity, component, name));
                    restore.push(field.get("source").map(|v| {
                        serde_json::from_value(v.clone())
                            .map_err(|e| CapError::InvalidArgs(format!("field source: {e}")))
                    }).transpose()?);
                }
                let db = project(app)?;
                let (path, id, sources) = crate::database::save_fields(
                    app, &db, path, root, expected_hash, crate::database::FieldsToSave { fields, restore },
                )?;
                return Ok(json!({ "path": path, "id": AssetId { id }.to_string(), "sources": sources }));
            }
            if binary {
                return Ok(json!(scene::save(&app.registry, root)?));
            }
            if !app.registry.contains(root) {
                return Err(luna_ecs::EcsError::DeadEntity(root).into());
            }
            let file = write_scene(&app.registry, root, &codecs(&app.registry))
                .map_err(CapError::Failed)?;
            let file = luna_data::Item::new(luna_data::Value::Table(file));
            match &args["path"] {
                Value::String(path) => {
                    let db = project(app)?;
                    let (path, id) = crate::database::save_entity(
                        app, &db, path, file, Some(root), expected_hash, no_replace,
                    )?;
                    Ok(json!({ "path": path, "id": AssetId { id }.to_string() }))
                }
                _ => Ok(file.to_json()),
            }
        },
    )
}

/// INVALID listing every diagnostic, each after `prefix` (a file's `path:`).
fn invalid(errors: &[luna_data::Diagnostic], prefix: &str) -> CapError {
    let lines: Vec<String> = errors.iter().map(|e| format!("{prefix}{e}")).collect();
    CapError::InvalidArgs(lines.join("\n"))
}

/// The binary scene of entity file `file`, every error after `prefix`.
fn read(app: &mut App, file: &luna_data::Item, prefix: &str) -> Result<Vec<u8>, CapError> {
    crate::database::read_doc(&mut app.registry, file).map_err(|e| invalid(&e, prefix))
}
