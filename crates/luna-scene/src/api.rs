//! The `luna.scene` API tables and capabilities over scenes and prefabs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use luna_abi::status;
use luna_app::{
    ApiCall, App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError,
    api_facade,
};
use luna_ecs::{Entity, Symbol, component};
use serde_json::{Value, json};

use crate::scene::{self, Codecs, Guid, JSON_BLOB, PrefabInstance};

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
    /// Input of `luna.scene.codec.v1` `register`: symbols naming a blob and its codec's table.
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
    /// Typed calls into `luna.scene.codec.v1`.
    pub mod codec_api = "luna.scene.codec.v1" {
        0 => fn register(CodecName) -> Empty;
    }
}

/// Blob name to the name of its codec's API table.
type Registry = Arc<Mutex<HashMap<String, String>>>;

pub(crate) fn provide(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let world = ctx.world();
    world.register::<Guid>();
    world.register::<PrefabInstance>();
    world.register_blob(SCENE_BLOB);
    world.register_blob(JSON_BLOB);
    ctx.provide_api(include_str!("../api/luna.scene.v1.json"), scene_entry)?;
    let registry = Registry::default();
    let r = registry.clone();
    ctx.provide_api(
        include_str!("../api/luna.scene.codec.v1.json"),
        move |call| register_codec(&r, call),
    )?;
    capabilities(ctx, registry)
}

fn scene_entry(call: &mut ApiCall) -> i32 {
    let entry = call.entry;
    let input = match entry {
        0 => call.input::<Instantiate>().map(|i| (i.prefab, i.parent)),
        1 => call.input::<Load>().map(|i| (i.source, i.parent)),
        _ => call.input::<Save>().map(|i| (i.root, i.target)),
    };
    let (Ok((Some(a), b)), Some(w)) = (input, call.world.write()) else {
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

fn register_codec(registry: &Registry, call: &mut ApiCall) -> i32 {
    let Ok(n) = call.input::<CodecName>() else {
        return status::INVALID;
    };
    let w = call.world.read();
    let (Some(blob), Some(codec)) = (
        w.symbol_name(Symbol(n.blob)),
        w.symbol_name(Symbol(n.codec)),
    ) else {
        return status::NOT_FOUND;
    };
    let mut r = registry.lock().unwrap_or_else(PoisonError::into_inner);
    r.insert(blob.to_string(), codec.to_string());
    status::OK
}

/// The registered codecs whose tables are provided now.
fn codecs(app: &App, registry: &Registry) -> Codecs {
    let r = registry.lock().unwrap_or_else(PoisonError::into_inner);
    r.iter()
        .filter_map(|(blob, api)| Some((blob.clone(), app.api(api)?)))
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
    json!({ "entities": [
        { "id": 1, "components": { "luna-scene::Transform": { "translation": [0.0, 1.0, 0.0] } } },
        { "id": 2, "parent": 1, "components": { "luna-scene::Visibility": { "visible": true } } }
    ] })
}

fn capabilities(ctx: &mut ModuleContext, registry: Registry) -> Result<(), ModuleError> {
    let entity_prop = json!({ "type": "integer", "minimum": 1 });
    let r = registry.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Load scene".into(),
            summary: "Spawns a scene from its JSON or binary form and returns its root.".into(),
            description: "`scene` is a JSON scene `{entities: [{id, parent?, components?, blobs?}]}` \
                          (scene-local ids from 1, components and fields by name, entity fields as \
                          scene-local ids or null, blobs as byte arrays, strings or the JSON value the \
                          blob's codec reads) or a binary scene as a byte array. Exactly one entity has \
                          no parent; its copy is attached under `parent` when given. When the root carries \
                          `luna-ecs::Prefab`, every loaded entity does, so queries skip them until \
                          `scene.instantiate` copies them."
                .into(),
            keywords: ["scene", "prefab", "level", "load", "spawn", "json"].map(String::from).to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "scene": { "type": ["object", "array"] },
                    "parent": entity_prop,
                },
                "required": ["scene"],
            }),
            output_schema: Some(json!({ "type": "object", "properties": { "root": { "type": "integer" } } })),
            examples: vec![Example::new(json!({ "scene": example_scene() }), "a crate with a lid")],
            ..CapabilityDesc::new("scene.load", Effects::Mutating)
        },
        move |app, args| {
            let parent = entity(&args, "parent")?;
            let bytes = match &args["scene"] {
                Value::Array(a) => a
                    .iter()
                    .map(|b| b.as_u64().filter(|&b| b < 256).map(|b| b as u8))
                    .collect::<Option<Vec<u8>>>()
                    .ok_or_else(|| CapError::InvalidArgs("a binary scene is a byte array".into()))?,
                v @ Value::Object(_) => scene::from_json(&app.world, v, &codecs(app, &r))
                    .map_err(CapError::InvalidArgs)?,
                _ => return Err(CapError::InvalidArgs("`scene` must be a JSON scene or a byte array".into())),
            };
            let root = scene::load(&mut app.world, &bytes, parent)?;
            Ok(json!({ "root": root.to_bits() }))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            title: "Save scene".into(),
            summary: "Writes an entity and its descendants as a scene.".into(),
            description: "Returns the JSON form of the tree of `root` (entities in pre-order with ids \
                          from 1; `Hierarchy` and output components left out; references outside the \
                          tree become null), or with `binary` the binary form as a byte array, which \
                          also keeps outputs. NOT_FOUND for a missing entity."
                .into(),
            keywords: ["scene", "prefab", "save", "export", "json"].map(String::from).to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": { "root": entity_prop, "binary": { "type": "boolean" } },
                "required": ["root"],
            }),
            idempotent: true,
            examples: vec![Example::new(json!({ "root": 4294967296u64 }), "save entity 0 and its subtree")],
            ..CapabilityDesc::new("scene.save", Effects::ReadOnly)
        },
        move |app, args| {
            let bytes = scene::save(&app.world, required(&args, "root")?)?;
            if args["binary"].as_bool() == Some(true) {
                return Ok(json!(bytes));
            }
            scene::to_json(&bytes, &codecs(app, &registry)).map_err(CapError::Failed)
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            title: "Instantiate prefab".into(),
            summary: "Copies a prefab's tree and returns the copy's root.".into(),
            description: "Copies `prefab` and its descendants with their blobs; entity fields pointing \
                          inside the tree point at the copies, the copies lose `luna-ecs::Prefab`, the \
                          copy's root gets `luna-scene::PrefabInstance { prefab }` and is attached under \
                          `parent` when given. NOT_FOUND for a missing entity."
                .into(),
            keywords: ["prefab", "instantiate", "spawn", "copy", "clone"].map(String::from).to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": { "prefab": entity_prop, "parent": entity_prop },
                "required": ["prefab"],
            }),
            examples: vec![Example::new(json!({ "prefab": 4294967296u64 }), "copy entity 0's tree")],
            ..CapabilityDesc::new("scene.instantiate", Effects::Mutating)
        }
        .replaced_by_eval("luna.api(scene).instantiate({ prefab })"),
        |app, args| {
            let parent = entity(&args, "parent")?;
            let root = scene::instantiate(&mut app.world, required(&args, "prefab")?, parent)?;
            Ok(json!({ "root": root.to_bits() }))
        },
    )
}
