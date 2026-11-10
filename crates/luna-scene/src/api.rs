//! The `luna.scene` API tables and capabilities over scenes and prefabs.

use luna_abi::status;
use luna_app::{
    ApiCall, App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError,
    api_facade, set_state_blob,
};
use luna_ecs::{Entity, Symbol, component};
use serde_json::{Value, json};

use crate::SCENE;
use crate::contract::{self, CODECS_BLOB};
use crate::scene::{self, AssetId, Codecs, Name, PrefabInstance, VALUE_BLOB};
use crate::text::{read_scene, write_scene};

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
    let world = ctx.world();
    world.register::<AssetId>();
    world.register::<Name>();
    world.register::<PrefabInstance>();
    world.register_blob(SCENE_BLOB);
    world.register_blob(VALUE_BLOB);
    world.register_blob(CODECS_BLOB);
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

/// Adds a codec to blob [`CODECS_BLOB`] of the module's singleton, replacing one for the same
/// blob.
fn register_codec(call: &mut ApiCall) -> i32 {
    let Ok(n) = call.input::<CodecName>() else {
        return status::INVALID;
    };
    let Some(w) = call.world.write() else {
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

/// The registered codecs whose tables are provided now.
fn codecs(app: &App) -> Codecs {
    contract::codecs(&app.world)
        .into_iter()
        .filter_map(|(blob, api)| Some((blob, app.api(&api)?)))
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

fn capabilities(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let entity_prop = json!({ "type": "integer", "minimum": 1 });
    ctx.capability(
        CapabilityDesc {
            title: "Load scene".into(),
            summary: "Spawns a scene from its text or binary form and returns its root.".into(),
            description: "`scene` is an entity file as text: the header section `[scene]` (or \
                          `[scene id=7n6g68cgg2]`, or a data kind's header) is the root, and \
                          `[entity name parent=…]` sections are the other entities, children of \
                          the root unless `parent` names another. Lines set component fields \
                          (`RigidBody.mass = 5kg`, short or full component names, missing fields \
                          at their default), add a component with its defaults (`Camera`), or set \
                          a blob (`shape = {kind = box, half_extents = (1, 1, 1)}` through its \
                          codec, a string, or `base64\"…\"`). Entity fields take `&name` (an \
                          entity of the file, `&root` for the root), `@path#id` or \
                          `@path#id:part/path` (an asset already in the World by its \
                          `luna-scene::AssetId`), or `none`. Every entity gets `luna-scene::Name`. \
                          `[entity name from=@path#id]` (or `@path#id:part`) copies that asset, \
                          which must be in the World, as an instance with \
                          `luna-scene::PrefabInstance`, and the section's lines write to the \
                          copy; `[entity name/part/path]` writes to a copied entity by its names \
                          (`&name/part` references one), `-Component` or `-blob` removes from a \
                          copied entity, `[remove name/part]` drops one with its subtree, \
                          `use=@path#id` on a part's section replaces the part by that asset, and \
                          `from=` on the header makes the file a variant whose parts are \
                          `root/part`. \
                          Or `scene` is a binary scene as a byte array. The root is attached under \
                          `parent` when given. When the root carries `luna-ecs::Prefab`, every \
                          loaded entity does, so queries skip them until `luna.scene.v1` \
                          `instantiate` copies them. INVALID lists every error of the text with \
                          its line and column."
                .into(),
            keywords: ["scene", "prefab", "level", "load", "spawn", "text", "luna"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "scene": { "type": ["string", "array"] },
                    "parent": entity_prop,
                },
                "required": ["scene"],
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
            let bytes = match &args["scene"] {
                Value::Array(a) => a
                    .iter()
                    .map(|b| b.as_u64().filter(|&b| b < 256).map(|b| b as u8))
                    .collect::<Option<Vec<u8>>>()
                    .ok_or_else(|| {
                        CapError::InvalidArgs("a binary scene is a byte array".into())
                    })?,
                Value::String(text) => {
                    let doc = luna_format::parse(text)
                        .map_err(|e| CapError::InvalidArgs(e.to_string()))?;
                    let assets = scene::assets_by_id(&mut app.world);
                    let find = |id| assets.get(&id).copied();
                    read_scene(&app.world, &doc, &codecs(app), &find).map_err(|errors| {
                        let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
                        CapError::InvalidArgs(lines.join("\n"))
                    })?
                }
                _ => {
                    return Err(CapError::InvalidArgs(
                        "`scene` must be scene text or a byte array".into(),
                    ));
                }
            };
            let root = scene::load(&mut app.world, &bytes, parent)?;
            Ok(json!({ "root": root.to_bits() }))
        },
    )?;
    ctx.capability(
        CapabilityDesc {
            title: "Save scene".into(),
            summary: "Writes an entity and its descendants as a scene.".into(),
            description: "Returns the tree of `root` as entity-file text in canonical form (the \
                          form `scene.load` reads): entities in pre-order under their \
                          `luna-scene::Name`s or generated unique names, fields at their default, \
                          outputs, `Hierarchy` and `Name` left out, references outside the tree \
                          as `@path#id` when they point at an asset or a named part of one, else \
                          left out. An instance of an asset is written as `from=` and what \
                          differs from the asset: part sections, `-Component`, `[remove]` for \
                          missing parts and `parent=` for added entities. With `binary`, the \
                          binary form as a byte array, which also \
                          keeps outputs. NOT_FOUND for a missing entity."
                .into(),
            keywords: ["scene", "prefab", "save", "export", "text", "luna"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": { "root": entity_prop, "binary": { "type": "boolean" } },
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
                return Ok(json!(scene::save(&app.world, root)?));
            }
            if !app.world.contains(root) {
                return Err(luna_ecs::EcsError::DeadEntity(root).into());
            }
            let doc = write_scene(&app.world, root, &codecs(app)).map_err(CapError::Failed)?;
            Ok(json!(luna_format::write(&doc)))
        },
    )
}
