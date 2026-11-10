//! The `luna.scene` API tables and capabilities over scenes and prefabs.

use luna_abi::status;
use luna_app::{
    ApiCall, App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError,
    api_facade, set_state_blob,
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
    /// Input of `luna.scene.codec.v2` `register`: symbols naming a blob and its codec's table.
    #[derive(Default)]
    pub struct CodecName { pub blob: u32, pub codec: u32 }
}

api_facade! {
    /// Typed calls into `luna.scene.v1`.
    pub mod scene_api = "luna.scene.v1" {
        0 => fn instantiate(Instantiate) -> Root;
        1 => fn load(Load) -> Root;
        2 => fn save(Save) -> Empty;
    }
}

api_facade! {
    /// Typed calls into `luna.scene.codec.v2`.
    pub mod codec_api = "luna.scene.codec.v2" {
        0 => fn register(CodecName) -> Empty;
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
    ctx.provide_api(include_str!("../api/luna.scene.v1.luna"), scene_entry)?;
    ctx.provide_api(
        include_str!("../api/luna.scene.codec.v2.luna"),
        register_codec,
    )?;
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
const EXAMPLE_SCENE: &str =
    "[scene]\nTransform.translation = (0, 1, 0)\n\n[entity lid]\nVisibility\n";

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
            summary: "Spawns a scene from its text, its binary form or a project file and returns its root.".into(),
            description: "`scene` is an entity file as text: the header section `[scene]` (or \
                          `[scene id=7n6g68cgg2]`, or a data kind's header) is the root, and \
                          `[entity name parent=…]` sections are the other entities, children of \
                          the root unless `parent` names another. Lines set component fields \
                          (`RigidBody.mass = 5kg`, short or full component names, missing fields \
                          at their default), add a component with its defaults (`Camera`), or set \
                          a blob (`shape = {kind = box, half_extents = (1, 1, 1)}` through its \
                          codec, a string, or `base64\"…\"`). Entity fields take `&name` (an \
                          entity of the file, `&root` for the root), `@path#id` or \
                          `@path#id:part/path` (an asset by its `luna-scene::AssetId`, loaded \
                          from the project by `luna.assets` when it is not in the Registry yet; an \
                          id the project does not know falls back to the path), or `none`. Every \
                          entity gets `luna-scene::Name`. `[entity name from=@path#id]` (or \
                          `@path#id:part`) copies that asset, loaded first as above, as an \
                          instance with `luna-scene::PrefabInstance`, and the section's lines \
                          write to the copy; `[entity name/part/path]` writes to a copied entity \
                          by its names (`&name/part` references one), `-Component` or `-blob` \
                          removes from a copied entity, `[remove name/part]` drops one with its \
                          subtree, `use=@path#id` on a part's section replaces the part by that \
                          asset, and `from=` on the header makes the file a variant whose parts \
                          are `root/part`. Or `scene` is a binary scene as a byte array, or \
                          `path` names an entity file of the project or of a mounted pack \
                          (`luna.assets`), which \
                          loads as a new tree each time. The root is attached under \
                          `parent` when given. When the root carries `luna-ecs::Prefab`, every \
                          loaded entity does, so queries skip them until `luna.scene.v1` \
                          `instantiate` copies them. INVALID lists every error of the text with \
                          its line and column."
                .into(),
            keywords: ["scene", "prefab", "level", "load", "spawn", "text", "luna", "file"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "scene": { "type": ["string", "array"] },
                    "path": { "type": "string" },
                    "parent": entity_prop,
                },
            }),
            output_schema: Some(
                json!({ "type": "object", "properties": { "root": { "type": "integer" } } }),
            ),
            examples: vec![Example::new(
                json!({ "scene": EXAMPLE_SCENE }),
                "a crate with a lid",
            )],
            ..CapabilityDesc::new("scene.load", Effects::Mutating)
        },
        move |app, args| {
            let parent = entity(&args, "parent")?;
            let mut binary = None;
            let text = match (&args["scene"], &args["path"]) {
                (Value::Null, Value::String(path)) => {
                    let db = project(app)?;
                    let path = crate::database::normalize(path)?;
                    let mounted = crate::database::lock(&db).mounted_path(&path);
                    let bytes = match mounted {
                        // A packed asset is its binary scene.
                        Some((id, scene)) if id != 0 => {
                            binary = Some(scene);
                            Vec::new()
                        }
                        Some((_, bytes)) => bytes,
                        None => {
                            let root = crate::database::lock(&db).root.clone();
                            crate::database::read(&root, &path)?
                        }
                    };
                    Some((String::from_utf8_lossy(&bytes).into_owned(), path))
                }
                (Value::String(text), Value::Null) => Some((text.clone(), String::new())),
                (Value::Array(_), Value::Null) => None,
                _ => {
                    return Err(CapError::InvalidArgs(
                        "give `scene` (text or a byte array) or `path`".into(),
                    ));
                }
            };
            let bytes = match (binary, text) {
                (Some(scene), _) => scene,
                (None, Some((text, path))) => {
                    let at = |e: &luna_format::Error| match path.as_str() {
                        "" => e.to_string(),
                        p => format!("{p}:{e}"),
                    };
                    let doc =
                        luna_format::parse(&text).map_err(|e| CapError::InvalidArgs(at(&e)))?;
                    crate::database::read_doc(&mut app.registry, &doc).map_err(|errors| {
                        let lines: Vec<String> = errors.iter().map(at).collect();
                        CapError::InvalidArgs(lines.join("\n"))
                    })?
                }
                (None, None) => args["scene"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|b| b.as_u64().filter(|&b| b < 256).map(|b| b as u8))
                    .collect::<Option<Vec<u8>>>()
                    .ok_or_else(|| {
                        CapError::InvalidArgs("a binary scene is a byte array".into())
                    })?,
            };
            let root = scene::load(&mut app.registry, &bytes, parent)?;
            Ok(json!({ "root": root.to_bits() }))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            title: "Save scene".into(),
            summary: "Writes an entity and its descendants as a scene, or into a project file."
                .into(),
            description: "Returns the tree of `root` as entity-file text in canonical form (the \
                          form `scene.load` reads): entities in pre-order under their \
                          `luna-scene::Name`s or generated unique names, fields at their default, \
                          outputs, `Hierarchy` and `Name` left out, references outside the tree \
                          as `@path#id` when they point at an asset or a named part of one (the \
                          path where the project has the asset now), else left out. An instance \
                          of an asset is written as `from=` and what differs from the asset: part \
                          sections, `-Component`, `[remove]` for missing parts and `parent=` for \
                          added entities. With `binary`, the binary form as a byte array, which \
                          also keeps outputs. With `path`, writes the text to that `.luna` file \
                          of the project (`luna.assets`) instead and returns `{path, id}`: a file \
                          that exists keeps its id and the comments of its sections and lines \
                          that are still there; a new file gets the root's `luna-scene::AssetId` \
                          unless another file has it, else a new id. NOT_FOUND for a missing \
                          entity; FAILED in the browser, which has no project files."
                .into(),
            keywords: ["scene", "prefab", "save", "export", "text", "luna", "file"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "root": entity_prop,
                    "path": { "type": "string" },
                    "binary": { "type": "boolean" },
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
            if args["binary"].as_bool() == Some(true) {
                return Ok(json!(scene::save(&app.registry, root)?));
            }
            if !app.registry.contains(root) {
                return Err(luna_ecs::EcsError::DeadEntity(root).into());
            }
            let doc = write_scene(&app.registry, root, &codecs(&app.registry))
                .map_err(CapError::Failed)?;
            match &args["path"] {
                Value::String(path) => {
                    let db = project(app)?;
                    let (path, id) = crate::database::save(&app.registry, &db, path, doc, true)?;
                    Ok(json!({ "path": path, "id": id.map(|id| AssetId { id }.to_string()) }))
                }
                _ => Ok(json!(luna_format::write(&doc))),
            }
        },
    )
}
