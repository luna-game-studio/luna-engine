//! The `luna.assets` module: asset entities imported from source files by importers that other
//! modules register by file extension and version, cached by the source's hash and the
//! importer's version.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use luna_abi::status;
use luna_app::{
    ApiCall, ApiWorld, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext,
    ModuleError, ModuleManifest, api_facade, set_state_blob,
};
use luna_ecs::{Component, Entity, Symbol, World, component};
use luna_platform::{AssetError, Assets};
use serde_json::{Value, json};

use crate::SCENE;
use crate::api::Empty;
use crate::contract::{self, CONTRACTS_BLOB};
use crate::scene::AssetId;
use crate::text::{KINDS_BLOB, kinds};

/// Name of the assets module.
pub const ASSETS: &str = "luna.assets";
/// Blob holding a source file's bytes while its importer runs.
pub const SOURCE_BLOB: &str = "luna-scene::source";

component! {
    /// An imported asset. Its imported form is what its importer wrote on the entity (a
    /// `luna-renderer::Mesh` and its blob, a texture's pixels); its [`AssetId`] comes from its
    /// source path, so files name it the same in every session. `importer` is the symbol of the
    /// importer's API table name, `version` the importer version that wrote the imported form,
    /// `hash` the FNV-1a 128 hash of the source bytes (most significant word first), `state`
    /// [`Asset::READY`] or [`Asset::FAILED`], `path` the source's path below the asset root,
    /// which files write beside the id when they reference the asset.
    #[derive(Default)]
    pub struct Asset {
        pub importer: u32,
        pub version: u32,
        pub hash: [u32; 4],
        pub state: u32,
        #[symbol] pub path: u32,
    }
}

impl Asset {
    /// The importer succeeded.
    pub const READY: u32 = 1;
    /// The importer failed; the entity holds whatever it wrote before failing.
    pub const FAILED: u32 = 2;
}

component! {
    /// Input of an importer's `import` entry: the source bytes are blob [`SOURCE_BLOB`] of
    /// `source`; the imported form goes onto `asset`.
    #[derive(Default)]
    pub struct Import { pub asset: Option<Entity>, pub source: Option<Entity> }
}

component! {
    /// Input of `luna.assets.importer.v1` `register`: symbols naming a file extension and an
    /// importer's API table, and the importer's version.
    #[derive(Default)]
    pub struct ImporterName { pub extension: u32, pub importer: u32, pub version: u32 }
}

component! {
    /// Input of `luna.assets.v1` `register_kind`: symbols naming a data kind and the component
    /// the root of its files holds.
    #[derive(Default)]
    pub struct KindName { pub kind: u32, pub component: u32 }
}

api_facade! {
    /// Typed calls into `luna.assets.v1`.
    pub mod assets_api = "luna.assets.v1" {
        0 => fn register_kind(KindName) -> Empty;
    }
}

api_facade! {
    /// Typed calls into `luna.assets.importer.v1`.
    pub mod importer_api = "luna.assets.importer.v1" {
        0 => fn register(ImporterName) -> Empty;
    }
}

/// Lowercase extension to the importer's table name and version.
type Registry = Arc<Mutex<HashMap<String, (String, u32)>>>;

/// The `luna.assets` static module: `asset.import` reads source files below its root.
pub struct AssetsModule {
    root: String,
}

impl AssetsModule {
    /// Imports files below `root`: a directory natively, a URL prefix on the web.
    pub fn new(root: impl Into<String>) -> Self {
        AssetsModule { root: root.into() }
    }
}

impl Default for AssetsModule {
    fn default() -> Self {
        AssetsModule::new("assets")
    }
}

#[cfg(feature = "module")]
impl Module for AssetsModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(ASSETS, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-scene/docs")
            .requires(SCENE, "*")
            .contract_components(&[Asset::NAME])
            .contract_blobs(&[SOURCE_BLOB, KINDS_BLOB, CONTRACTS_BLOB])
            .provides_api(assets_api::NAME, 0)
            .provides_api(importer_api::NAME, 0)
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        vec![(
            "crates/luna-scene/docs/assets.luna",
            include_str!("../docs/assets.luna"),
        )]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let world = ctx.world();
        world.register::<Asset>();
        world.register_blob(SOURCE_BLOB);
        world.register_blob(KINDS_BLOB);
        world.register_blob(CONTRACTS_BLOB);
        // Made here: the first kind registered in another module's load would make it that
        // module's.
        ctx.singleton();
        ctx.provide_api(include_str!("../api/luna.assets.v1.luna"), register_kind)?;
        let registry = Registry::default();
        follow_contracts(ctx, &self.root, &registry);
        let r = registry.clone();
        ctx.provide_api(
            include_str!("../api/luna.assets.importer.v1.luna"),
            move |call| register_importer(&r, call),
        )?;
        let root = self.root.clone();
        ctx.capability(
            CapabilityDesc {
                title: "Import asset".into(),
                summary: "Imports a source file into an asset entity, unless it is up to date.".into(),
                description: "Runs the importer registered for the extension of `path` (relative to \
                              the asset root) on the file's bytes, on `bytes` when given, \
                              or on blob `luna-scene::source` of entity `source` when given (large \
                              sources, without a JSON byte array), and returns `{asset, id, \
                              cached}`. The asset entity is the same for the \
                              same path in every session (its `luna-scene::AssetId` comes from the \
                              path), so scene files name it by `id`, 10 characters such as \
                              `7n6g68cgg2`. When the asset already holds this source's import by \
                              the importer's current version, nothing runs and `cached` is true. \
                              NOT_FOUND for an extension without an importer or a missing file; the \
                              importer's error status when it fails, which leaves the asset marked \
                              failed."
                    .into(),
                keywords: ["asset", "import", "mesh", "texture", "image", "file", "cache"]
                    .map(String::from)
                    .to_vec(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "path": { "type": "string" },
                        "bytes": { "type": "array", "items": { "type": "integer", "minimum": 0, "maximum": 255 } },
                        "source": { "type": "integer" },
                    },
                    "required": ["path"],
                }),
                output_schema: Some(json!({
                    "type": "object",
                    "properties": {
                        "asset": { "type": "integer" },
                        "id": { "type": "string" },
                        "cached": { "type": "boolean" },
                    },
                })),
                examples: vec![Example::new(
                    json!({ "path": "notes/hi.txt", "bytes": [104, 105] }),
                    "import two bytes as `notes/hi.txt`",
                )],
                ..CapabilityDesc::new("asset.import", Effects::Mutating)
            },
            move |app, args| {
                let path = args["path"]
                    .as_str()
                    .ok_or_else(|| CapError::InvalidArgs("`path` is required".into()))?;
                // Resolved without a root, so `./a.png` and `a.png` are one asset.
                let path = Assets::new("").resolve(path).map_err(read_error)?;
                let ext = path
                    .rsplit('/')
                    .next()
                    .and_then(|name| name.rsplit_once('.'))
                    .map_or(String::new(), |(_, e)| e.to_ascii_lowercase());
                let found = {
                    let r = registry.lock().unwrap_or_else(PoisonError::into_inner);
                    r.get(&ext).cloned().ok_or_else(|| {
                        let mut known: Vec<&str> = r.keys().map(String::as_str).collect();
                        known.sort();
                        CapError::NotFound(format!(
                            "no importer for `{path}`; extensions with one: {}",
                            known.join(", ")
                        ))
                    })
                };
                let (table, version) = found?;
                let held = |v: &Value| {
                    let e = v.as_u64().and_then(Entity::from_bits).ok_or_else(|| {
                        CapError::InvalidArgs("`source` is an entity".into())
                    })?;
                    let blob = app.world.blob_id(SOURCE_BLOB);
                    let bytes = blob.and_then(|b| app.world.blob(e, b)).ok_or_else(|| {
                        CapError::NotFound(format!("entity {v} holds no `{SOURCE_BLOB}` blob"))
                    })?;
                    Ok::<_, CapError>(bytes.to_vec())
                };
                let bytes = match (&args["bytes"], &args["source"]) {
                    (Value::Null, Value::Null) => read(&root, &path)?,
                    (Value::Null, source) => held(source)?,
                    (Value::Array(a), Value::Null) => a
                        .iter()
                        .map(|b| b.as_u64().filter(|&b| b < 256).map(|b| b as u8))
                        .collect::<Option<Vec<u8>>>()
                        .ok_or_else(|| CapError::InvalidArgs("`bytes` is a byte array".into()))?,
                    _ => {
                        return Err(CapError::InvalidArgs(
                            "give `bytes` (a byte array) or `source`, not both".into(),
                        ));
                    }
                };
                let api = app.api(&table).ok_or_else(|| {
                    CapError::NotFound(format!("the importer `{table}` is not provided"))
                })?;
                let (asset, cached) = import(&mut app.world, &api, &path, bytes, version)?;
                let id = app.world.get::<AssetId>(asset).map(AssetId::to_string);
                Ok(json!({ "asset": asset.to_bits(), "id": id, "cached": cached }))
            },
        )
    }
}

/// Lists the contract files below `root` in blob [`CONTRACTS_BLOB`], then, as each module is
/// enabled, writes its contract file and drops it from the list: from then on the World holds
/// the module's descriptors, which stay registered when it unloads.
fn follow_contracts(ctx: &mut ModuleContext, root: &str, registry: &Registry) {
    // The browser has no files, and loads the modules whose data its scenes hold.
    if cfg!(target_arch = "wasm32") {
        return;
    }
    let found = contract::files::read_all(root);
    let lines: Vec<String> = found.into_iter().flat_map(|(_, l)| l).collect();
    set_state_blob(
        ctx.world(),
        ASSETS,
        CONTRACTS_BLOB,
        lines.join("\n").into_bytes(),
    );
    let (root, registry) = (root.to_string(), registry.clone());
    ctx.on_module_enabled(move |world, exports| {
        let importers: Vec<(String, String, u32)> = {
            let r = registry.lock().unwrap_or_else(PoisonError::into_inner);
            r.iter()
                .map(|(ext, (table, version))| (ext.clone(), table.clone(), *version))
                .collect()
        };
        let doc = contract::contract(world, exports, &importers);
        let module = &exports.manifest.name;
        if let Err(e) = contract::files::write(&root, module, &luna_format::write(&doc)) {
            eprintln!("writing the contract file of `{module}` below `{root}`: {e}");
        }
        let held = luna_app::state_blob(world, ASSETS, CONTRACTS_BLOB).unwrap_or_default();
        let prefix = format!("{module} ");
        let lines: Vec<&str> = std::str::from_utf8(held)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.starts_with(&prefix))
            .collect();
        let lines = lines.join("\n").into_bytes();
        set_state_blob(world, ASSETS, CONTRACTS_BLOB, lines);
    });
}

fn register_importer(registry: &Registry, call: &mut ApiCall) -> i32 {
    let Ok(n) = call.input::<ImporterName>() else {
        return status::INVALID;
    };
    let w = call.world.read();
    let (Some(ext), Some(table)) = (
        w.symbol_name(Symbol(n.extension)),
        w.symbol_name(Symbol(n.importer)),
    ) else {
        return status::NOT_FOUND;
    };
    let mut r = registry.lock().unwrap_or_else(PoisonError::into_inner);
    r.insert(ext.to_ascii_lowercase(), (table.to_string(), n.version));
    status::OK
}

/// Adds a data kind to blob [`KINDS_BLOB`] of the module's singleton, replacing one of the same
/// name.
fn register_kind(call: &mut ApiCall) -> i32 {
    let Ok(n) = call.input::<KindName>() else {
        return status::INVALID;
    };
    let Some(w) = call.world.write() else {
        return status::WRONG_PHASE;
    };
    let (Some(kind), Some(component)) = (
        w.symbol_name(Symbol(n.kind)),
        w.symbol_name(Symbol(n.component)),
    ) else {
        return status::NOT_FOUND;
    };
    if kind == "scene" || kind.contains(' ') || component.contains(' ') {
        return status::INVALID;
    }
    let line = format!("{kind} {component}");
    let mut kinds: Vec<String> = kinds(w)
        .into_iter()
        .filter(|k| k.0 != kind)
        .map(|(k, c)| format!("{k} {c}"))
        .collect();
    kinds.push(line);
    set_state_blob(w, ASSETS, KINDS_BLOB, kinds.join("\n").into_bytes());
    status::OK
}

fn read_error(e: AssetError) -> CapError {
    match e {
        AssetError::InvalidPath(_) => CapError::InvalidArgs(e.to_string()),
        AssetError::NotFound(_) => CapError::NotFound(e.to_string()),
        _ => CapError::Failed(e.to_string()),
    }
}

/// The bytes of `path` below `root`.
fn read(root: &str, path: &str) -> Result<Vec<u8>, CapError> {
    match Assets::new(root).read_bytes(path).poll() {
        Some(result) => result.map_err(read_error),
        // shortcut: browser reads are fetches that finish after this call returns; pass `bytes`
        // there until imports run in a system that waits for them.
        None => Err(CapError::Failed(format!(
            "reading `{path}` finishes later in the browser; pass its `bytes`"
        ))),
    }
}

/// Imports `bytes` as the asset of `path` with importer table `api` at `version`, unless the
/// asset already holds that import. Returns the asset and whether it was up to date.
fn import(
    world: &mut World,
    api: &luna_app::Api,
    path: &str,
    bytes: Vec<u8>,
    version: u32,
) -> Result<(Entity, bool), CapError> {
    let id = path_asset_id(path).expect("a resolved path");
    let hash = fnv1a_128(&bytes);
    let mut asset = Asset {
        importer: world.intern(api.name()).0,
        version,
        hash: [96, 64, 32, 0].map(|s| (hash >> s) as u32),
        state: Asset::READY,
        path: world.intern(path).0,
    };
    let mut existing = None;
    world
        .query::<(Entity, &AssetId, &Asset)>()
        .for_each(world, |(e, i, a)| {
            if *i == id {
                existing = Some((e, *a));
            }
        });
    if let Some((e, held)) = existing
        && held == asset
    {
        return Ok((e, true));
    }
    let e = existing.map_or_else(|| world.spawn((id,)), |(e, _)| e);
    let source = world.spawn_empty();
    let blob = world.register_blob(SOURCE_BLOB);
    world.set_blob(source, blob, bytes);
    let input = Import {
        asset: Some(e),
        source: Some(source),
    };
    let result = api.call::<Import, Empty>(0, ApiWorld::Exclusive(world), &input);
    world.despawn(source);
    if result.is_err() {
        asset.state = Asset::FAILED;
    }
    world.insert(e, (asset,));
    match result {
        Ok(_) => Ok((e, false)),
        Err(s) => Err(CapError::from_status(
            s,
            format!("the importer `{}` failed on `{path}`", api.name()),
        )),
    }
}

/// The id of the asset imported from `path` (relative to the asset root, so `./a.png` and
/// `a.png` name one asset): the top 50 bits of the path's FNV-1a 128 hash. None for a path that
/// is not a relative asset path.
// shortcut: moving a file changes its id; read ids from import descriptions once they exist.
pub fn path_asset_id(path: &str) -> Option<AssetId> {
    let path = Assets::new("").resolve(path).ok()?;
    Some(AssetId {
        id: (fnv1a_128(path.as_bytes()) >> 78) as u64,
    })
}

/// FNV-1a with 128 bits.
fn fnv1a_128(bytes: &[u8]) -> u128 {
    const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
    const PRIME: u128 = 0x0000000001000000000000000000013b;
    bytes
        .iter()
        .fold(OFFSET, |h, &b| (h ^ b as u128).wrapping_mul(PRIME))
}

#[cfg(test)]
mod tests {
    #[test]
    fn fnv1a_128_matches_the_reference_values() {
        assert_eq!(super::fnv1a_128(b""), 0x6c62272e07bb014262b821756295c58d);
        assert_eq!(super::fnv1a_128(b"a"), 0xd228cb696f1a8caf78912b704e4a8964);
    }
}
