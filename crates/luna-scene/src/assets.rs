//! The `luna.assets` module: the project's asset database ([`crate::database`]), the
//! `luna.assets.v1` API table that finds and loads assets by id or path, the importers other
//! modules register by file extension, and the capabilities through which agents list, read,
//! write, check, move, remove and extract the project's files.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use luna_abi::status;
use luna_app::{
    ApiCall, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError,
    ModuleManifest, api_facade, set_state_blob,
};
use luna_ecs::{Component, ComponentId, Entity, ScalarKind, Symbol, World, component};
use luna_format::{Document, Span};
use serde_json::{Value, json};

use crate::SCENE;
use crate::api::{Empty, codecs};
use crate::contract::{self, CONTRACTS_BLOB};
use crate::database::{self, Database, Shared, lock, normalize};
use crate::index::{self, is_source};
use crate::scene::AssetId;
use crate::text::{KINDS_BLOB, kinds, write_scene};

/// Name of the assets module.
pub const ASSETS: &str = "luna.assets";
/// Blob holding a source file's bytes while its importer runs.
pub const SOURCE_BLOB: &str = "luna-scene::source";

component! {
    /// An asset: an entity loaded from a file of the project, or imported from a source. `kind`
    /// is the symbol of the file's kind (`scene`, `material`, `import`, …); `importer` the
    /// symbol of the importer's API table name and `version` the importer version that wrote
    /// the imported form (`u32::MAX` and 0 for an entity file); `key` the FNV-1a 128 hash of the
    /// file's bytes (most significant word first); `state` [`Asset::READY`] or
    /// [`Asset::FAILED`]. Its id is its [`AssetId`]; where its file is, the project's index
    /// knows (`luna.assets.v1`).
    #[derive(Default)]
    pub struct Asset {
        #[symbol] pub kind: u32,
        #[symbol] pub importer: u32,
        pub version: u32,
        pub key: [u32; 4],
        pub state: u32,
    }
}

impl Asset {
    /// The asset loaded or its importer succeeded.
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

component! {
    /// Input of `luna.assets.v1` `find` and `load`: an asset id and the symbol of a path hint
    /// (`u32::MAX` for none), used when the project knows no file with the id.
    #[derive(Default)]
    pub struct AssetKey { pub id: u64, pub path: u32 }
}

component! {
    /// Input of `luna.assets.v1` `find_path` and `load_path`: the symbol of a path relative to
    /// the project root.
    #[derive(Default)]
    pub struct AssetPath { pub path: u32 }
}

component! {
    /// Output of `luna.assets.v1` `find`, `find_path`, `load` and `load_path`.
    #[derive(Default)]
    pub struct AssetEntity { pub asset: Option<Entity> }
}

api_facade! {
    /// Typed calls into `luna.assets.v1`.
    pub mod assets_api = "luna.assets.v1" {
        0 => fn register_kind(KindName) -> Empty;
        1 => fn find(AssetKey) -> AssetEntity;
        2 => fn find_path(AssetPath) -> AssetEntity;
        3 => fn load(AssetKey) -> AssetEntity;
        4 => fn load_path(AssetPath) -> AssetEntity;
    }
}

api_facade! {
    /// Typed calls into `luna.assets.importer.v1`.
    pub mod importer_api = "luna.assets.importer.v1" {
        0 => fn register(ImporterName) -> Empty;
    }
}

/// The `luna.assets` static module over the project below its root.
pub struct AssetsModule {
    root: String,
}

impl AssetsModule {
    /// The project root: a directory natively, a URL prefix in the browser. Natively the
    /// module scans it when it loads.
    pub fn new(root: impl Into<String>) -> Self {
        AssetsModule { root: root.into() }
    }
}

impl Default for AssetsModule {
    fn default() -> Self {
        AssetsModule::new("assets")
    }
}

/// Makes `kind` a data kind of entity files whose root holds `component` (a full name), as
/// `luna.assets.v1` `register_kind` does. Modules that own such a component call it from their
/// `load`; while `luna.assets` is not loaded nothing reads data files, so nothing is registered.
/// `INVALID` for `scene` or a name with a space.
pub fn register_kind(world: &mut World, kind: &str, component: &str) -> Result<(), i32> {
    if kind == "scene" || kind.contains(' ') || component.contains(' ') {
        return Err(status::INVALID);
    }
    if world.find_singleton(ASSETS).is_none() {
        return Ok(());
    }
    let mut lines: Vec<String> = kinds(world)
        .into_iter()
        .filter(|k| k.0 != kind)
        .map(|(k, c)| format!("{k} {c}"))
        .collect();
    lines.push(format!("{kind} {component}"));
    set_state_blob(world, ASSETS, KINDS_BLOB, lines.join("\n").into_bytes());
    Ok(())
}

#[cfg(feature = "module")]
impl Module for AssetsModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(ASSETS, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-scene/docs")
            .requires(SCENE, "*")
            .contract_components(&[Asset::NAME])
            .contract_blobs(&[SOURCE_BLOB, KINDS_BLOB, CONTRACTS_BLOB])
            .provides_api(assets_api::NAME, 1)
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
        let db: Shared = Arc::new(Mutex::new(Database {
            root: self.root.clone(),
            ..Database::default()
        }));
        world.register_blob(CONTRACTS_BLOB);
        lock(&db).scan();
        database::publish(world, &db);
        ctx.singleton();
        follow_contracts(ctx, &self.root, &db);
        let d = db.clone();
        ctx.provide_api(include_str!("../api/luna.assets.v1.luna"), move |call| {
            assets_entry(&d, call)
        })?;
        let d = db.clone();
        ctx.provide_api(
            include_str!("../api/luna.assets.importer.v1.luna"),
            move |call| register_importer(&d, call),
        )?;
        capabilities(ctx, db)
    }
}

fn assets_entry(_db: &Shared, call: &mut ApiCall) -> i32 {
    let entry = call.entry;
    if entry == 0 {
        let Ok(n) = call.input::<KindName>() else {
            return status::INVALID;
        };
        let Some(w) = call.world.write() else {
            return status::WRONG_PHASE;
        };
        let (Some(kind), Some(component)) = (
            w.symbol_name(Symbol(n.kind)).map(str::to_string),
            w.symbol_name(Symbol(n.component)).map(str::to_string),
        ) else {
            return status::NOT_FOUND;
        };
        return match register_kind(w, &kind, &component) {
            Ok(()) => status::OK,
            Err(s) => s,
        };
    }
    let (id, path) = match entry {
        1 | 3 => match call.input::<AssetKey>() {
            Ok(k) => (Some(k.id), k.path),
            Err(s) => return s,
        },
        _ => match call.input::<AssetPath>() {
            Ok(p) => (None, p.path),
            Err(s) => return s,
        },
    };
    let w = call.world.read();
    let path = (path != u32::MAX)
        .then(|| w.symbol_name(Symbol(path)).map(str::to_string))
        .flatten()
        .unwrap_or_default();
    let found = match (entry, id) {
        (1 | 2, id) => id
            .and_then(|id| database::find(w, id))
            .or_else(|| {
                (!path.is_empty())
                    .then(|| database::find_path(w, &path))
                    .flatten()
            })
            .ok_or_else(String::new),
        (_, id) => {
            let Some(w) = call.world.write() else {
                return status::WRONG_PHASE;
            };
            match id {
                Some(id) => database::load_asset(w, id, &path),
                None => database::load_path(w, &path),
            }
        }
    };
    match found {
        Ok(asset) => call.output(&AssetEntity { asset: Some(asset) }),
        Err(m) if m.is_empty() => status::NOT_FOUND,
        Err(m) => {
            log::error!("luna.assets.v1: {m}");
            if m.contains("no file") || m.contains("not found") {
                status::NOT_FOUND
            } else {
                status::FAILED
            }
        }
    }
}

/// Lists the contract files below `root` in blob [`CONTRACTS_BLOB`], then, as each module is
/// enabled, writes its contract file and drops it from the list: from then on the World holds
/// the module's descriptors, which stay registered when it unloads.
fn follow_contracts(ctx: &mut ModuleContext, root: &str, db: &Shared) {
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
    let (root, db) = (root.to_string(), db.clone());
    ctx.on_module_enabled(move |world, exports| {
        let importers: Vec<(String, String, u32)> = {
            let d = lock(&db);
            d.importers
                .iter()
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

fn register_importer(db: &Shared, call: &mut ApiCall) -> i32 {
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
    let mut d = db.lock().unwrap_or_else(PoisonError::into_inner);
    d.importers
        .insert(ext.to_ascii_lowercase(), (table.to_string(), n.version));
    status::OK
}

fn string<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, CapError> {
    match &args[key] {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s)),
        v => Err(CapError::InvalidArgs(format!(
            "`{key}` must be a string, got {v}"
        ))),
    }
}

fn required<'a>(args: &'a Value, key: &str) -> Result<&'a str, CapError> {
    string(args, key)?.ok_or_else(|| CapError::InvalidArgs(format!("`{key}` is required")))
}

fn id_arg(text: &str) -> Result<u64, CapError> {
    luna_format::AssetId::parse(text)
        .map(|i| i.bits())
        .map_err(|e| CapError::InvalidArgs(e.message))
}

fn id_text(id: u64) -> String {
    AssetId { id }.to_string()
}

/// One diagnostic of a file as agents get it.
fn diagnostic(path: &str, line: u32, col: u32, message: &str) -> Value {
    json!({ "path": path, "line": line, "col": col, "message": message })
}

/// The `.luna` file holding an asset at `path`: the file itself, or a source's description.
fn file_of(path: &str) -> String {
    if is_source(path) {
        format!("{path}.luna")
    } else {
        path.to_string()
    }
}

/// The diagnostics of `.luna` text as file `path`: syntax, then for an entity file every error
/// against the World's descriptors, then each reference whose path hint is not where the
/// project has the asset. With `fix`, the hints are rewritten and the fixed document returned.
fn check_text(
    world: &mut World,
    db: &Shared,
    path: &str,
    text: &str,
    fix: bool,
) -> (Vec<Value>, Option<Document>) {
    let mut doc = match luna_format::parse(text) {
        Ok(doc) => doc,
        Err(e) => return (vec![diagnostic(path, e.line, e.col, &e.message)], None),
    };
    let mut out = Vec::new();
    let kind = doc
        .sections
        .first()
        .map_or("", |s| s.kind.as_str())
        .to_string();
    let kind = kind.as_str();
    if kind == "scene" || kinds(world).iter().any(|k| k.0 == kind) {
        if let Err(errors) = database::read_doc(world, &doc) {
            out.extend(
                errors
                    .iter()
                    .map(|e| diagnostic(path, e.line, e.col, &e.message)),
            );
        }
    } else if !SCHEMA_KINDS.contains(&kind) {
        let known: Vec<String> = kinds(world).into_iter().map(|k| k.0).collect();
        let message = format!(
            "no file kind is named \"{kind}\"; kinds: scene, {}, {}",
            known.join(", "),
            SCHEMA_KINDS.join(", ")
        );
        out.push(diagnostic(path, 1, 1, &message));
    }
    let mut stale = Vec::new();
    let db = lock(db);
    index::edit_refs(
        &mut doc,
        &mut |at: Span, p: &mut String, id: &mut String| {
            let now = luna_format::AssetId::parse(id)
                .ok()
                .and_then(|i| db.path_of(i.bits()));
            match now {
                Some(now) if now != p => {
                    stale.push((at, format!("`@{p}#{id}`: the asset is at `{now}` now")));
                    if fix {
                        *p = now.to_string();
                    }
                    fix
                }
                _ => false,
            }
        },
    );
    if !fix {
        out.extend(
            stale
                .iter()
                .map(|(at, m)| diagnostic(path, at.line, at.col, m)),
        );
    }
    let fixed = (fix && !stale.is_empty()).then_some(doc);
    (out, fixed)
}

/// Kinds whose schema the engine owns rather than component descriptors.
const SCHEMA_KINDS: [&str; 9] = [
    "import", "preset", "project", "package", "module", "docs", "api", "contract", "index",
];

/// Every asset reference of `.luna` text: id and path hint.
fn references(text: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    if let Ok(mut doc) = luna_format::parse(text) {
        index::edit_refs(&mut doc, &mut |_, p: &mut String, id: &mut String| {
            if let Ok(i) = luna_format::AssetId::parse(id) {
                out.push((i.bits(), p.clone()));
            }
            false
        });
    }
    out
}

/// The `.luna` files of the project whose references name asset `id`.
fn referencing(db: &Database, id: u64) -> Vec<String> {
    let needle = format!("#{}", id_text(id));
    let files = db.index.files().keys().filter(|p| !is_source(p));
    files
        .filter(|p| {
            let text = database::read(&db.root, p).unwrap_or_default();
            let text = String::from_utf8_lossy(&text);
            text.contains(&needle) && references(&text).iter().any(|r| r.0 == id)
        })
        .cloned()
        .collect()
}

/// Points the references of the project's files at the paths where their assets are now.
fn refresh_project_hints(db: &mut Database, files: &[String]) -> Vec<String> {
    let mut rewritten = Vec::new();
    for p in files {
        let Ok(bytes) = database::read(&db.root, p) else {
            continue;
        };
        let Ok(mut doc) = luna_format::parse(&String::from_utf8_lossy(&bytes)) else {
            continue;
        };
        if database::refresh_hints(db, &mut doc)
            && database::write(&db.root, p, luna_format::write(&doc).as_bytes()).is_ok()
        {
            db.refresh(p);
            rewritten.push(p.clone());
        }
    }
    rewritten
}

/// Points every entity field of `entities` that names a key of `map` at its value.
fn repoint(
    world: &mut World,
    entities: &[Entity],
    map: &std::collections::HashMap<Entity, Entity>,
) {
    let ids: Vec<ComponentId> = world
        .components()
        .filter(|(_, d)| d.fields.iter().any(|f| f.kind == ScalarKind::Entity))
        .map(|(id, _)| id)
        .collect();
    for id in ids {
        let desc = world.component_desc(id).unwrap().clone();
        for &e in entities {
            let Some(p) = world.get_raw_mut(e, id) else {
                continue;
            };
            // SAFETY: the row holds `desc.size` bytes of this component.
            let row = unsafe { std::slice::from_raw_parts_mut(p, desc.size as usize) };
            for f in desc.fields.iter().filter(|f| f.kind == ScalarKind::Entity) {
                for k in 0..f.count {
                    let at = (f.offset + 8 * k) as usize;
                    let bits = u64::from_ne_bytes(row[at..at + 8].try_into().unwrap());
                    if let Some(to) = Entity::from_bits(bits).and_then(|t| map.get(&t)) {
                        row[at..at + 8].copy_from_slice(&to.to_bits().to_ne_bytes());
                    }
                }
            }
        }
    }
}

/// The entity and its descendants, in pre-order.
fn tree(world: &World, root: Entity) -> Vec<Entity> {
    std::iter::once(root)
        .chain(world.descendants(root))
        .collect()
}

fn capabilities(ctx: &mut ModuleContext, db: Shared) -> Result<(), ModuleError> {
    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Import asset".into(),
            summary: "Imports a source file into an asset entity, unless it is up to date.".into(),
            description: "Runs the importer registered for the extension of `path` (relative to \
                          the project root) on the file's bytes, on `bytes` when given, or on \
                          blob `luna-scene::source` of entity `source` when given (large \
                          sources, without a JSON byte array), and returns `{asset, id, \
                          cached}`. The asset's `luna-scene::AssetId` is the `id=` of the \
                          source's description (`<path>.luna`) when the project has one, else \
                          `id` when given (10 characters such as `7n6g68cgg2`), else one derived \
                          from the path; CONFLICT when `id` differs from the description's. When \
                          the asset already holds this source's import by the importer's current \
                          version, nothing runs and `cached` is true. NOT_FOUND for an extension \
                          without an importer or a missing file; the importer's error status \
                          when it fails, which leaves the asset marked failed."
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
                    "id": { "type": "string" },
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
            let path = normalize(required(&args, "path")?)?;
            let id = string(&args, "id")?.map(id_arg).transpose()?;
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
                (Value::Null, Value::Null) => None,
                (Value::Null, source) => Some(held(source)?),
                (Value::Array(a), Value::Null) => Some(
                    a.iter()
                        .map(|b| b.as_u64().filter(|&b| b < 256).map(|b| b as u8))
                        .collect::<Option<Vec<u8>>>()
                        .ok_or_else(|| CapError::InvalidArgs("`bytes` is a byte array".into()))?,
                ),
                _ => {
                    return Err(CapError::InvalidArgs(
                        "give `bytes` (a byte array) or `source`, not both".into(),
                    ));
                }
            };
            let (asset, cached) = database::import(&mut app.world, &d, &path, bytes, id)?;
            let id = app.world.get::<AssetId>(asset).map(AssetId::to_string);
            Ok(json!({ "asset": asset.to_bits(), "id": id, "cached": cached }))
        },
    )?;

    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "List assets".into(),
            summary: "Lists the project's assets: ids, paths, kinds and whether they are loaded.".into(),
            description: "Every asset of the project as `{id, path, kind, state}`: entity files \
                          (`scene` and data kinds), presets and sources with a description \
                          (`import`), from the index of the last scan (when `luna.assets` loaded, \
                          or `asset.check` without `path` and `text`), and sources imported \
                          without one. `state` is `ready` or `failed` for an asset in the World, \
                          else `unloaded`. `kind` keeps only that kind; `under` only paths below \
                          that directory. Sorted by path."
                .into(),
            keywords: ["asset", "list", "file", "project", "id", "path"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": { "kind": { "type": "string" }, "under": { "type": "string" } },
            }),
            idempotent: true,
            examples: vec![Example::new(json!({ "kind": "scene" }), "the project's scenes")],
            ..CapabilityDesc::new("asset.list", Effects::ReadOnly)
        },
        move |app, args| {
            let kind = string(&args, "kind")?;
            let under = string(&args, "under")?.map(normalize).transpose()?;
            let d = lock(&d);
            let mut assets: Vec<(String, String, u64)> = d
                .index
                .files()
                .iter()
                .filter(|(p, e)| e.id != 0 && !is_source(p))
                .map(|(p, e)| {
                    let p = match e.kind.as_str() {
                        "import" => p.strip_suffix(".luna").unwrap(),
                        _ => p,
                    };
                    (p.to_string(), e.kind.clone(), e.id)
                })
                .collect();
            let known: BTreeSet<u64> = assets.iter().map(|a| a.2).collect();
            assets.extend(
                d.imported
                    .iter()
                    .filter(|i| !known.contains(i.0))
                    .map(|(id, p)| (p.clone(), "import".into(), *id)),
            );
            assets.sort();
            let state = |id: u64| {
                let e = d.loaded.get(&id).copied().filter(|&e| {
                    app.world.get::<AssetId>(e).map(|a| a.id) == Some(id)
                });
                match e.and_then(|e| app.world.get::<Asset>(e)).map(|a| a.state) {
                    Some(Asset::FAILED) => "failed",
                    Some(_) => "ready",
                    None => "unloaded",
                }
            };
            let list: Vec<Value> = assets
                .into_iter()
                .filter(|a| kind.is_none_or(|k| a.1 == k))
                .filter(|a| {
                    under
                        .as_ref()
                        .is_none_or(|u| a.0.strip_prefix(u.as_str()).is_some_and(|r| r.starts_with('/')))
                })
                .map(|(path, kind, id)| {
                    json!({ "id": id_text(id), "path": path, "kind": kind, "state": state(id) })
                })
                .collect();
            Ok(json!(list))
        },
    )?;

    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Get asset".into(),
            summary: "Reads an asset's file: its canonical text, kind, references and referrers."
                .into(),
            description: "Finds the asset by `id` (10 characters) or `path` and returns `{path, \
                          id, kind, text, references, referenced_by}`: `text` is the `.luna` file \
                          (a source's description, `<path>.luna`) in canonical form, comments \
                          kept; `references` the assets it names as `{id, path}` (the path hint \
                          as written); `referenced_by` the project's files that name it. \
                          NOT_FOUND for an unknown id or a path without a file."
                .into(),
            keywords: ["asset", "get", "read", "file", "text", "references"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": { "id": { "type": "string" }, "path": { "type": "string" } },
            }),
            idempotent: true,
            examples: vec![Example::new(
                json!({ "path": "materials/red.luna" }),
                "read the red material",
            )],
            ..CapabilityDesc::new("asset.get", Effects::ReadOnly)
        },
        move |_app, args| {
            let d = lock(&d);
            let path = match (string(&args, "id")?, string(&args, "path")?) {
                (Some(id), None) => {
                    let id = id_arg(id)?;
                    d.path_of(id)
                        .ok_or_else(|| {
                            CapError::NotFound(format!("no asset has the id {}", id_text(id)))
                        })?
                        .to_string()
                }
                (None, Some(path)) => normalize(path)?,
                _ => return Err(CapError::InvalidArgs("give `id` or `path`".into())),
            };
            let file = file_of(&path);
            let bytes = database::read(&d.root, &file)?;
            let text = String::from_utf8_lossy(&bytes);
            let doc = luna_format::parse(&text)
                .map_err(|e| CapError::InvalidArgs(format!("{file}:{e}")))?;
            let kind = doc
                .sections
                .first()
                .map_or(String::new(), |s| s.kind.clone());
            let id = doc.sections.first().and_then(database::attr_id);
            let refs: Vec<Value> = references(&text)
                .into_iter()
                .map(|(id, p)| json!({ "id": id_text(id), "path": p }))
                .collect();
            let by = id.map(|i| referencing(&d, i.bits())).unwrap_or_default();
            Ok(json!({
                "path": path,
                "id": id.map(|i| i.to_string()),
                "kind": kind,
                "text": luna_format::write(&doc),
                "references": refs,
                "referenced_by": by,
            }))
        },
    )?;

    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Save asset".into(),
            summary: "Checks `.luna` text and writes it to a project file in canonical form.".into(),
            description: "Parses `text`, checks an entity file (`scene` or a data kind) against \
                          the World's component descriptors, and writes it to `path` in \
                          canonical form, comments kept. A file kind with ids (`scene`, data \
                          kinds, `import`, `preset`) keeps the id of the file it replaces, else \
                          takes the text's `id=` unless another file has it, else gets a new id. \
                          Asset references get the paths where the project has their assets now. \
                          Returns `{path, id}`. INVALID when the text has errors, listed one per \
                          line as `path:line:col: message`; FAILED in the browser, which has no \
                          project files."
                .into(),
            keywords: ["asset", "save", "write", "file", "text", "scene", "material"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": { "path": { "type": "string" }, "text": { "type": "string" } },
                "required": ["path", "text"],
            }),
            examples: vec![Example::new(
                json!({ "path": "scenes/empty.luna", "text": "[scene]\nTransform.translation = (0, 1, 0)\n" }),
                "write a scene of one entity; it gets an id",
            )],
            ..CapabilityDesc::new("asset.save", Effects::Mutating)
        },
        move |app, args| {
            let path = normalize(required(&args, "path")?)?;
            let text = required(&args, "text")?;
            let (errors, _) = check_text(&mut app.world, &d, &path, text, false);
            let errors: Vec<String> = errors
                .iter()
                .filter(|e| !e["message"].as_str().unwrap_or("").contains("the asset is at"))
                .map(|e| format!("{}:{}:{}: {}", e["path"].as_str().unwrap(), e["line"], e["col"], e["message"].as_str().unwrap()))
                .collect();
            if !errors.is_empty() {
                return Err(CapError::InvalidArgs(errors.join("\n")));
            }
            let doc = luna_format::parse(text).unwrap();
            let (path, id) = database::save(&app.world, &d, &path, doc, false)?;
            Ok(json!({ "path": path, "id": id.map(id_text) }))
        },
    )?;

    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Check assets".into(),
            summary: "Reports the errors of project files or `.luna` text without writing; fixes path hints on request.".into(),
            description: "Checks `text` (as file `path` when given), or the file at `path`, or, \
                          with neither, scans the project again (repairing descriptions whose \
                          source moved and duplicate ids, as at load) and checks every `.luna` \
                          file. A file is checked for syntax, an entity file (`scene` or a data \
                          kind) also against the World's component descriptors, and every asset \
                          reference whose path hint is not where the project has the asset now \
                          is reported. Returns `{errors, fixed, repairs, hashed}`: `errors` as \
                          `{path, line, col, message}`, `repairs` what the scan changed, \
                          `hashed` how many files it read again (those whose size or time \
                          changed). With `fix`, stale path hints are rewritten instead of \
                          reported: in the files (listed in `fixed`), or in the returned `text`."
                .into(),
            keywords: ["asset", "check", "validate", "lint", "fix", "file", "references"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "text": { "type": "string" },
                    "fix": { "type": "boolean" },
                },
            }),
            idempotent: true,
            examples: vec![Example::new(
                json!({ "path": "scenes/a.luna", "text": "[scene]\nTransform.scale = (2, 2, 2)\n" }),
                "check scene text before saving it",
            )],
            ..CapabilityDesc::new("asset.check", Effects::Mutating)
        },
        move |app, args| {
            let fix = args["fix"].as_bool() == Some(true);
            let path = string(&args, "path")?.map(normalize).transpose()?;
            if let Some(text) = string(&args, "text")? {
                let at = path.as_deref().unwrap_or("text");
                let (errors, fixed) = check_text(&mut app.world, &d, at, text, fix);
                let mut out = json!({ "errors": errors, "fixed": [], "repairs": [], "hashed": 0 });
                if fix {
                    out["text"] = json!(fixed.map_or(text.to_string(), |doc| luna_format::write(&doc)));
                }
                return Ok(out);
            }
            let (files, repairs, hashed) = match path {
                Some(p) => (vec![p], vec![], 0),
                None => {
                    let scan = lock(&d).scan();
                    let files = scan.index.files().keys().filter(|p| !is_source(p)).cloned().collect();
                    (files, scan.repairs, scan.hashed)
                }
            };
            let mut errors = Vec::new();
            let mut fixed = Vec::new();
            let root = lock(&d).root.clone();
            for p in &files {
                let bytes = database::read(&root, p)?;
                let text = String::from_utf8_lossy(&bytes);
                let (e, doc) = check_text(&mut app.world, &d, p, &text, fix);
                errors.extend(e);
                if let Some(doc) = doc {
                    database::write(&root, p, luna_format::write(&doc).as_bytes())?;
                    lock(&d).refresh(p);
                    fixed.push(p.clone());
                }
            }
            if !fixed.is_empty() {
                lock(&d).save_index();
            }
            Ok(json!({ "errors": errors, "fixed": fixed, "repairs": repairs, "hashed": hashed }))
        },
    )?;

    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Move asset".into(),
            summary:
                "Moves or renames a project file with its description and rewrites path hints."
                    .into(),
            description: "Moves the file at `from` to `to` (paths relative to the project root), \
                          and a source's description (`<from>.luna`) with it, keeping their ids; \
                          then rewrites the path hints of every project file that references the \
                          asset. Returns `{moved, rewritten}`: the `[from, to]` pairs and the \
                          files whose hints changed. CONFLICT when `to` exists, NOT_FOUND when \
                          `from` does not; FAILED in the browser."
                .into(),
            keywords: ["asset", "move", "rename", "file", "path"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": { "from": { "type": "string" }, "to": { "type": "string" } },
                "required": ["from", "to"],
            }),
            examples: vec![Example::new(
                json!({ "from": "materials/red.luna", "to": "materials/paint/red.luna" }),
                "move a material into a subdirectory",
            )],
            ..CapabilityDesc::new("asset.move", Effects::Mutating)
        },
        move |_app, args| {
            let from = normalize(required(&args, "from")?)?;
            let to = normalize(required(&args, "to")?)?;
            if cfg!(target_arch = "wasm32") {
                return Err(CapError::Failed("no project files in the browser".into()));
            }
            let mut d = lock(&d);
            let root = Path::new(&d.root).to_path_buf();
            if !root.join(&from).is_file() {
                return Err(CapError::NotFound(format!("no file is at `{from}`")));
            }
            let mut pairs = vec![(from.clone(), to.clone())];
            if is_source(&from) && root.join(format!("{from}.luna")).is_file() {
                pairs.push((format!("{from}.luna"), format!("{to}.luna")));
            }
            if let Some((_, t)) = pairs.iter().find(|(_, t)| root.join(t).exists()) {
                return Err(CapError::Conflict(format!("`{t}` exists")));
            }
            let id = d.id_of(&from);
            for (f, t) in &pairs {
                let target = root.join(t);
                std::fs::create_dir_all(target.parent().unwrap())
                    .and_then(|_| std::fs::rename(root.join(f), &target))
                    .map_err(|e| CapError::Failed(format!("moving `{f}` to `{t}`: {e}")))?;
                d.refresh(f);
                d.refresh(t);
            }
            if let Some(id) = id
                && let Some(p) = d.imported.get_mut(&id)
            {
                *p = to.clone();
            }
            let files = id.map(|id| referencing(&d, id)).unwrap_or_default();
            let rewritten = refresh_project_hints(&mut d, &files);
            d.save_index();
            Ok(json!({ "moved": pairs, "rewritten": rewritten }))
        },
    )?;

    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Remove asset".into(),
            summary:
                "Deletes a project file with its description and reports references left dangling."
                    .into(),
            description: "Deletes the file at `path` and a source's description \
                          (`<path>.luna`). Returns `{removed, dangling}`: the deleted files and \
                          the project files that still reference the asset, which fail to load \
                          until they are fixed. The asset's entity, if loaded, stays in the \
                          World. NOT_FOUND when no file is at `path`; FAILED in the browser."
                .into(),
            keywords: ["asset", "remove", "delete", "file"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"],
            }),
            examples: vec![Example::new(
                json!({ "path": "presets/props.luna" }),
                "delete a preset",
            )],
            ..CapabilityDesc::new("asset.remove", Effects::Destructive)
        },
        move |_app, args| {
            let path = normalize(required(&args, "path")?)?;
            if cfg!(target_arch = "wasm32") {
                return Err(CapError::Failed("no project files in the browser".into()));
            }
            let mut d = lock(&d);
            let root = Path::new(&d.root).to_path_buf();
            if !root.join(&path).is_file() {
                return Err(CapError::NotFound(format!("no file is at `{path}`")));
            }
            let id = d.id_of(&path);
            let mut removed = vec![path.clone()];
            if is_source(&path) && root.join(format!("{path}.luna")).is_file() {
                removed.push(format!("{path}.luna"));
            }
            for p in &removed {
                std::fs::remove_file(root.join(p))
                    .map_err(|e| CapError::Failed(format!("removing `{p}`: {e}")))?;
                d.refresh(p);
            }
            if let Some(id) = id {
                d.imported.remove(&id);
            }
            d.save_index();
            let dangling = id.map(|id| referencing(&d, id)).unwrap_or_default();
            Ok(json!({ "removed": removed, "dangling": dangling }))
        },
    )?;

    let d = db;
    ctx.capability(
        CapabilityDesc {
            title: "Create asset".into(),
            summary: "Extracts an entity and its subtree into a new data-asset file and points references at it.".into(),
            description: "Writes the tree of `entity` as a new `.luna` file at `path` with a new \
                          id (its header is the data kind whose component the entity holds, \
                          else `scene`), loads that file as a shared asset (a scene as a prefab), \
                          points every entity field of the tree `entity` belongs to that named \
                          `entity` or an entity below it at the asset or its part, and despawns \
                          the extracted entities. A save of that tree then writes `@path#id`. \
                          Returns `{path, id, asset}`. CONFLICT when `path` exists; NOT_FOUND \
                          for a missing entity; FAILED in the browser."
                .into(),
            keywords: ["asset", "create", "extract", "material", "prefab", "file", "share"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "entity": { "type": "integer", "minimum": 1 },
                    "path": { "type": "string" },
                },
                "required": ["entity", "path"],
            }),
            examples: vec![Example::new(
                json!({ "entity": EXAMPLE_ENTITY, "path": "prefabs/lid.luna" }),
                "extract the lid of the example scene into a prefab",
            )],
            ..CapabilityDesc::new("asset.create", Effects::Mutating)
        },
        move |app, args| {
            let entity = args["entity"]
                .as_u64()
                .and_then(Entity::from_bits)
                .filter(|&e| app.world.contains(e))
                .ok_or_else(|| CapError::NotFound(format!("no entity {}", args["entity"])))?;
            let path = normalize(required(&args, "path")?)?;
            let root_dir = lock(&d).root.clone();
            if Path::new(&root_dir).join(&path).exists() {
                return Err(CapError::Conflict(format!("`{path}` exists")));
            }
            let mut doc = write_scene(&app.world, entity, &codecs(&app.world)).map_err(CapError::Failed)?;
            doc.sections[0].attrs.retain(|a| a.0 != "id");
            let (path, id) = database::save(&app.world, &d, &path, doc, false)?;
            let id = id.unwrap();
            let asset = database::load_asset(&mut app.world, id, &path).map_err(CapError::Failed)?;
            let from = tree(&app.world, entity);
            let to = tree(&app.world, asset);
            let map = from.iter().copied().zip(to).collect();
            let top = app.world.ancestors(entity).last().unwrap_or(entity);
            let rest: Vec<Entity> = tree(&app.world, top)
                .into_iter()
                .filter(|e| !from.contains(e))
                .collect();
            repoint(&mut app.world, &rest, &map);
            app.world.despawn(entity);
            Ok(json!({ "path": path, "id": id_text(id), "asset": asset.to_bits() }))
        },
    )
}

/// The entity the `asset.create` example extracts: the second of the scene the module's tests
/// load into a fresh App.
const EXAMPLE_ENTITY: u64 = 4294967299;
