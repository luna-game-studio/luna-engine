//! The `luna.assets` module: the project's asset database ([`crate::database`]), the
//! `luna.assets.v1` API table that finds and loads assets by id or path, the importers other
//! modules register by file extension, and the capabilities through which agents list, read,
//! write, check, move, remove and extract the project's files.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::PoisonError;

use luna_abi::status;
use luna_app::{
    ApiCall, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError,
    ModuleManifest, set_state_blob,
};
use luna_data::{Diagnostic, Item, Pos, Reference, Where};
use luna_ecs::{Entity, QueryState, Registry, Stage, Symbol, SystemDesc, component};
use serde_json::{Value, json};

use crate::SCENE;
use crate::api::{Empty, codecs};
use crate::asset_ref;
use crate::contract::{self, CONTRACTS_BLOB};
use crate::database::{self, Database, Shared, lock, normalize};
use crate::import::description_path;
use crate::index::{self, SCHEMA_KINDS};
use crate::residency::{AssetResidency, PAYLOAD_BLOB, Preload, RESIDENCY};
use crate::scene::{AssetId, Name, tree};
use crate::text::{KINDS_BLOB, kinds, write_scene};

/// Name of the assets module.
pub const ASSETS: &str = "luna.assets";
/// Blob holding a source file's bytes while its importer runs.
pub const SOURCE_BLOB: &str = "luna-scene::source";
/// Blob an importer's `scan` entry writes on the source: one `file <path>` or `asset <path>`
/// per line, relative to the source.
pub const DEPS_BLOB: &str = "luna-scene::deps";
/// Blob a cook puts on an import's settings entity: the characters (UTF-8) a font is cut to.
/// An importer that cuts keeps those and no others; any other importer leaves it alone.
pub const KEEP_CHARS_BLOB: &str = "luna-scene::keep_chars";
/// Blob an importer that cuts writes on the asset: the characters of
/// [`KEEP_CHARS_BLOB`] its source lacks (UTF-8).
pub const LACKING_CHARS_BLOB: &str = "luna-scene::lacking_chars";
/// Blob an importer that fails may write on the asset: why (UTF-8), which the import's error
/// then says after the source's path.
pub const IMPORT_ERROR_BLOB: &str = "luna-scene::import_error";
/// Label of the system that imports or reads again the files of loaded assets that changed.
pub const WATCH: &str = "luna.assets.watch";
/// Blob on the `luna.assets` singleton, written by `luna.i18n` on every switch: the active
/// language's remaps, 16-byte records sorted by the first, an asset's id (`u64`) and the id of
/// the asset whose payload it loads with instead (`u64`). The asset keeps its entity and id.
pub const REMAPS_BLOB: &str = "luna-scene::asset_remaps";

component! {
    /// An asset: an entity loaded from a file of the project, or imported from a source. `kind`
    /// is the symbol of the file's kind (`scene`, `material`, `import`, …); `importer` the
    /// symbol of the importer's API table name and `version` the importer version that wrote
    /// the imported form (`u32::MAX` and 0 for an entity file); `key` (most significant word
    /// first) the FNV-1a 128 hash of an entity file's bytes, or an import's key: the hash of
    /// the source, the importer and its version, the resolved settings and the dependencies;
    /// `state` [`Asset::READY`], [`Asset::FAILED`] or [`Asset::UNLOADED`]. Its id is its
    /// [`AssetId`]; where its file is, the project's index knows (`luna.assets.v1`).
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
    /// A stub: nothing used the import, so its payload went; its entities, their rows and the
    /// blobs code wrote on them stay, and loading it, or a field naming it, brings it back.
    pub const UNLOADED: u32 = 3;
}

component! {
    /// Input of an importer's `import` and `scan` entries: the source bytes are blob
    /// [`SOURCE_BLOB`] of `source` and its dependencies its children; the resolved settings
    /// component is on `settings` (none for an importer without settings); the imported form
    /// goes onto `asset` (none for `scan`).
    #[derive(Default)]
    pub struct Import {
        pub asset: Option<Entity>,
        pub source: Option<Entity>,
        pub settings: Option<Entity>,
    }
}

component! {
    /// Input of `luna.assets.importer.v2` `register`: symbols naming a file extension, an
    /// importer's API table and its settings component (`u32::MAX` for none), and the importer's
    /// version.
    #[derive(Default)]
    pub struct ImporterName {
        pub extension: u32,
        pub importer: u32,
        pub version: u32,
        pub settings: u32,
    }
}

component! {
    /// On the `luna.assets` singleton. Every `watch_ms` milliseconds, natively, the system
    /// `luna.assets.watch` looks at the files behind loaded assets and imports or reads again
    /// those that changed; 0 turns it off; 500 in debug builds, 0 in release builds. Every
    /// `sweep_ms` the system `luna.assets.residency` finds the assets in use and unloads the
    /// imports it can read back that nothing used for `idle_ms` (0: never by idle time), then,
    /// while the resident imports hold more than `ram_budget_mb` MiB (0: no budget), the one
    /// unused longest; `sweep_ms` 0 turns residency off. The stubs a sweep finds in use load
    /// again at most `reload_mb` MiB a frame, lowest entity first; the first always goes.
    pub struct AssetSettings {
        #[unit(ms)]
        pub watch_ms: u32,
        pub ram_budget_mb: u32,
        #[unit(ms)]
        pub idle_ms: u32,
        #[unit(ms)]
        pub sweep_ms: u32,
        pub reload_mb: u32,
    }
}

impl Default for AssetSettings {
    fn default() -> Self {
        let on = cfg!(debug_assertions) && !cfg!(target_arch = "wasm32");
        // A return after the idle time reloads 21 MiB from a mapped pack in about 1.2 ms and a
        // mark of a million rows takes 1.4 ms, so the residency defaults stand: the VRAM
        // cache's idle time, and the renderer's upload bound a frame for `reload_mb`.
        AssetSettings {
            watch_ms: if on { 500 } else { 0 },
            ram_budget_mb: if cfg!(target_arch = "wasm32") {
                256
            } else {
                1024
            },
            idle_ms: 10_000,
            sweep_ms: 1000,
            reload_mb: 16,
        }
    }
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

component! {
    /// Input of `luna.assets.v1` `mount`: the pack's bytes are blob [`SOURCE_BLOB`] of `source`.
    #[derive(Default)]
    pub struct Mount { pub source: Option<Entity> }
}

luna_app::api! {
    /// Typed calls into `luna.assets.v1`.
    pub mod assets_api = "luna.assets.v1", minor 2 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID, NOT_FOUND)]
            fn register_kind(KindName) -> Empty;
        1 => #[since(1)] #[thread(chunk)] #[status(OK, NOT_FOUND, INVALID)]
            fn find(AssetKey) -> AssetEntity;
        2 => #[since(1)] #[thread(chunk)] #[status(OK, NOT_FOUND, INVALID)]
            fn find_path(AssetPath) -> AssetEntity;
        3 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID, FAILED)]
            fn load(AssetKey) -> AssetEntity;
        4 => #[since(1)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID, FAILED)]
            fn load_path(AssetPath) -> AssetEntity;
        5 => #[since(2)] #[thread(exclusive)] #[status(OK, INVALID, NOT_FOUND)]
            fn mount(Mount) -> Empty;
    }
}

luna_app::api! {
    /// Typed calls into `luna.assets.importer.v2`.
    pub mod importer_api = "luna.assets.importer.v2", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn register(ImporterName) -> Empty;
    }
}

/// The `luna.assets` static module over the project below its root.
pub struct AssetsModule {
    root: String,
    project: Option<luna_data::Item>,
    packs: Vec<crate::Pack>,
    contracts: PathBuf,
    /// The static modules the build has, when known.
    statics: Option<Vec<String>>,
    defer_repairs: bool,
}

impl AssetsModule {
    /// The project root: a directory natively, a URL prefix in the browser. Natively the
    /// module scans it when it loads.
    pub fn new(root: impl Into<String>) -> Self {
        let root = root.into();
        AssetsModule {
            contracts: Path::new(&root).join(".luna-cache/contracts"),
            root,
            project: None,
            packs: Vec::new(),
            statics: None,
            defer_repairs: false,
        }
    }

    /// The packs of a packaged build, mounted in this order when the module loads instead of
    /// scanning the root.
    pub fn with_packs(mut self, packs: Vec<crate::Pack>) -> Self {
        self.packs = packs;
        self
    }

    /// The project's model (`luna.project`, or a pack's `luna.json`), `when` tables kept: its
    /// `[importer."<importer>"]` tables are the default settings of imports, and the components
    /// of its `[singleton."<module>"]` tables are written to the module's singleton each time
    /// the module loads, `when` tables applied for the App's feature tags.
    pub fn with_project(mut self, project: luna_data::Item) -> Self {
        self.project = Some(project);
        self
    }

    /// The static and linked modules the build has, by name: a contract file of one it lacks
    /// serves no docs. Unnamed, every one's does.
    pub fn with_static_modules(mut self, names: Vec<String>) -> Self {
        self.statics = Some(names);
        self
    }

    /// Uses a separate directory for build target contracts.
    pub fn with_contract_dir(mut self, contracts: PathBuf) -> Self {
        self.contracts = contracts;
        self
    }

    /// Indexes the project on load and defers its first repairs until
    /// [`Self::finish_startup_scan`] after the project modules register their data kinds.
    pub fn with_deferred_repairs(mut self) -> Self {
        self.defer_repairs = true;
        self
    }

    /// Restores moved descriptions for the named sources with available importers.
    /// References to duplicated asset ids wait for the final scan. Each maps to an id to use
    /// afterwards, or to `None` to load it by path.
    pub fn prepare_startup_imports<'a>(
        registry: &Registry,
        references: impl Iterator<Item = &'a str>,
    ) -> BTreeMap<&'a str, Option<u64>> {
        database::get(registry)
            .map(|db| lock(&db).prepare_startup_imports(references))
            .unwrap_or_default()
    }

    /// Repairs moved descriptions and duplicate asset ids with all startup data kinds known.
    pub fn finish_startup_scan(registry: &Registry) {
        if let Some(db) = database::get(registry) {
            lock(&db).finish_startup_scan();
        }
    }
}

/// Table `[<kind>."<name>"]` of model `file`, its `when` tables resolved for `tags`.
pub(crate) fn table_of(
    file: &Item,
    kind: &str,
    name: &str,
    tags: &[String],
) -> Result<Option<luna_data::Table>, Vec<Diagnostic>> {
    let Some(table) = (file.as_table()).and_then(|t| t.get(kind)?.as_table()?.get(name)) else {
        return Ok(None);
    };
    let resolved = luna_data::when::resolve(table, tags)?;
    match resolved.value {
        luna_data::Value::Table(t) => Ok(Some(t)),
        _ => Err(vec![Diagnostic::new(
            table.at,
            format!("[{kind}.\"{name}\"] is a table"),
        )]),
    }
}

/// Writes the components of the project's `[singleton."<module>"]` table to the module's
/// singleton.
fn write_singleton(registry: &mut Registry, module: &str) {
    let Some(project) = database::get(registry).and_then(|db| lock(&db).project.clone()) else {
        return;
    };
    let components = match table_of(&project, "singleton", module, &luna_app::tags(registry)) {
        Ok(Some(t)) => t,
        Ok(None) => return,
        Err(errors) => {
            for e in errors {
                log::error!("luna.project:{e}");
            }
            return;
        }
    };
    let Some(e) = registry.find_singleton(module) else {
        log::error!("luna.project: [singleton.\"{module}\"]: `{module}` has no singleton");
        return;
    };
    if let Err(errors) = crate::text::write_fields(registry, e, &components) {
        for e in errors {
            log::error!("luna.project:{e}");
        }
    }
}

impl Default for AssetsModule {
    fn default() -> Self {
        AssetsModule::new("assets")
    }
}

/// Makes `kind` a data kind of entity files whose root holds `component` (a full name), as
/// `luna.assets.v1` `register_kind` does. Modules that own such a component call it from their
/// `load`. Registration takes effect while `luna.assets` is loaded.
/// `INVALID` for a reserved or invalid extension, or a component name with a space.
/// `CONFLICT` if a loaded import already uses the extension.
pub fn register_kind(registry: &mut Registry, kind: &str, component: &str) -> Result<(), i32> {
    if !index::data_kind_name(kind) || component.contains(' ') {
        return Err(status::INVALID);
    }
    if registry.find_singleton(ASSETS).is_none() {
        return Ok(());
    }
    let db = database::get(registry);
    if let Some(path) = db.as_ref().and_then(|d| {
        lock(d)
            .loaded_import_of_kind(registry, kind)
            .map(str::to_owned)
    }) {
        log::error!("luna.assets: `{kind}` is already used by loaded import `{path}`");
        return Err(status::CONFLICT);
    }
    let mut lines: Vec<String> = kinds(registry)
        .into_iter()
        .filter(|k| k.0 != kind)
        .map(|(k, c)| format!("{k} {c}"))
        .collect();
    lines.push(format!("{kind} {component}"));
    set_state_blob(registry, ASSETS, KINDS_BLOB, lines.join("\n").into_bytes());
    if let Some(db) = db {
        lock(&db).set_data_kinds(data_kind_names(registry));
    }
    Ok(())
}

fn data_kind_names(registry: &Registry) -> std::collections::BTreeSet<String> {
    kinds(registry)
        .into_iter()
        .map(|(kind, _)| kind)
        .chain(
            contract::Contracts::of(registry)
                .kinds()
                .map(|(kind, _)| kind.to_string()),
        )
        .collect()
}

#[cfg(feature = "module")]
impl Module for AssetsModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(ASSETS, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-scene/docs/assets")
            .requires(SCENE, "*")
            .provides_api(assets_api::NAME, 2)
            .provides_api(importer_api::NAME, 0)
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        luna_app::doc_files!("crates/luna-scene/docs/assets")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        registry.register::<Asset>();
        registry.register::<AssetSettings>();
        registry.register::<AssetResidency>();
        registry.register::<Preload>();
        registry.register_blob(PAYLOAD_BLOB);
        registry.register_blob(SOURCE_BLOB);
        registry.register_blob(DEPS_BLOB);
        registry.register_blob(KINDS_BLOB);
        registry.register_blob(KEEP_CHARS_BLOB);
        registry.register_blob(LACKING_CHARS_BLOB);
        registry.register_blob(IMPORT_ERROR_BLOB);
        registry.register_blob(REMAPS_BLOB);
        let db = Shared::default();
        {
            let mut d = lock(&db);
            d.root.clone_from(&self.root);
            d.project.clone_from(&self.project);
            d.mounts.clone_from(&self.packs);
            if std::mem::take(&mut self.defer_repairs)
                && self.packs.is_empty()
                && !cfg!(target_arch = "wasm32")
            {
                d.startup_index = Some(index::Index::default());
            }
        }
        registry.register_blob(CONTRACTS_BLOB);
        database::publish(registry, &db);
        let singleton = ctx.singleton();
        ctx.registry()
            .insert(singleton, (AssetSettings::default(),));
        let d = db.clone();
        ctx.on_module_enabled(move |registry, exports| {
            let name = &exports.manifest.name;
            write_singleton(registry, name);
            let mut d = lock(&d);
            let manifest = &exports.manifest;
            if manifest.build == luna_app::Build::Static
                && !manifest.tooling
                && !manifest.provides.apis.is_empty()
            {
                d.static_apis
                    .insert(name.clone(), manifest.provides.apis.clone());
            }
            // A cook counts the characters of the tables compiled into the binary.
            let tables = &mut d.strings;
            tables.retain(|(module, _, _)| module != name);
            for table in &exports.strings {
                if let luna_app::StringsFile::Embedded(path, json) = table {
                    tables.push((name.clone(), path, json));
                }
            }
        });
        follow_contracts(
            ctx,
            &self.root,
            &self.contracts,
            &db,
            self.statics.as_deref(),
            self.packs.is_empty(),
        );
        let d = db.clone();
        ctx.provide(assets_api::table(), move |call| assets_entry(&d, call))?;
        let d = db.clone();
        ctx.provide(importer_api::table(), move |call| {
            register_importer(&d, call)
        })?;
        let d = db.clone();
        ctx.add_system(Stage::Last, WATCH, move |registry| {
            crate::import::watch(registry, &d);
            // The browser has no files to write schemas to.
            #[cfg(not(target_arch = "wasm32"))]
            if lock(&d).schemas_stale
                && let Err(e) = crate::schema::write_schemas(registry)
            {
                eprintln!("writing the schemas of the project's files: {e}");
            }
        });
        let mut sweep = SystemDesc::new(RESIDENCY, Stage::Last);
        sweep.labels = vec![RESIDENCY.into()];
        sweep.after = vec![WATCH.into()];
        sweep.exclusive = true;
        let d = db.clone();
        // What other modules declared to the mark, whether they loaded before or after this.
        let declared = crate::residency::declarations(ctx.registry());
        ctx.system(sweep, move |registry, _: &mut QueryState<()>| {
            crate::residency::run(registry, &d, &declared)
        })?;
        capabilities(ctx, db)
    }
}

fn assets_entry(_db: &Shared, call: &mut ApiCall) -> i32 {
    let entry = call.entry;
    if entry == 5 {
        let Ok(Mount {
            source: Some(source),
        }) = call.input::<Mount>()
        else {
            return status::INVALID;
        };
        let Some(w) = call.registry.write() else {
            return status::WRONG_PHASE;
        };
        let bytes = w.blob_id(SOURCE_BLOB).and_then(|b| w.blob(source, b));
        let Some(bytes) = bytes.map(<[u8]>::to_vec) else {
            return status::NOT_FOUND;
        };
        return match database::mount(w, bytes) {
            Ok(()) => status::OK,
            Err(m) => {
                log::error!("luna.assets.v1: mount: {m}");
                status::INVALID
            }
        };
    }
    if entry == 0 {
        let Ok(n) = call.input::<KindName>() else {
            return status::INVALID;
        };
        let Some(w) = call.registry.write() else {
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
            Err(status::CONFLICT) => status::INVALID,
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
    let w = call.registry.read();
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
            let Some(w) = call.registry.write() else {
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
            // Whether the project knows an asset by that id or path, rather than what the
            // message happens to say: known means its import failed.
            let known = database::known(call.registry.read(), id, &path);
            if known {
                status::FAILED
            } else {
                status::NOT_FOUND
            }
        }
    }
}

/// Lists the contract files below `root` in blob [`CONTRACTS_BLOB`] and serves the docs of the
/// modules they describe that the project can still load (see [`loadable`]) until those load,
/// then, as each module is enabled, writes its contract file and drops it from the list: from
/// then on the Registry holds the module's descriptors, which stay registered when it unloads.
fn follow_contracts(
    ctx: &mut ModuleContext,
    root: &str,
    contracts: &Path,
    db: &Shared,
    statics: Option<&[String]>,
    scan_project: bool,
) {
    // The browser has no files, and loads the modules whose data its scenes hold.
    if cfg!(target_arch = "wasm32") {
        return;
    }
    let files = contract::files::read_all(root, contracts);
    let lines: Vec<&str> = files
        .iter()
        .flat_map(|(_, lines, _, _)| lines.iter().map(String::as_str))
        .collect();
    set_state_blob(
        ctx.registry(),
        ASSETS,
        CONTRACTS_BLOB,
        lines.join("\n").into_bytes(),
    );
    {
        let mut d = lock(db);
        d.set_data_kinds(data_kind_names(ctx.registry()));
        if scan_project {
            d.scan();
        }
    }
    let tags = luna_app::tags(ctx.registry());
    let manifests = manifested(db, &tags);
    for (module, _, docs, build) in files {
        if loadable(&module, &build, manifests.as_deref(), statics) {
            ctx.serve_not_loaded_docs(&module, docs);
        }
    }
    let (root, db) = (root.to_string(), db.clone());
    let contracts = contracts.to_path_buf();
    ctx.on_module_enabled(move |registry, exports| {
        let importers = lock(&db).importers.clone();
        let text = contract::contract(registry, exports, &importers, &root);
        let module = &exports.manifest.name;
        if let Err(e) = contract::files::write(&root, &contracts, module, &text) {
            eprintln!(
                "writing the contract file of `{module}` below {}: {e}",
                contracts.display()
            );
        }
        let held = luna_app::state_blob(registry, ASSETS, CONTRACTS_BLOB).unwrap_or_default();
        let prefix = format!("{module} ");
        let lines: Vec<&str> = std::str::from_utf8(held)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.starts_with(&prefix))
            .collect();
        let lines = lines.join("\n").into_bytes();
        set_state_blob(registry, ASSETS, CONTRACTS_BLOB, lines);
        let mut d = lock(&db);
        d.set_data_kinds(data_kind_names(registry));
        for e in &exports.component_docs {
            d.component_docs.insert(e.id.clone(), e.clone());
        }
        // Written once per frame, not once per module a frame enables.
        d.schemas_stale = true;
    });
}

/// Whether the project can still load module `module`, built as `build` when its contract file
/// was written: a hot or script one whose manifest is one of `manifests` (unknown without a
/// project), a static or linked one that `statics` names (unknown when not given).
fn loadable(
    module: &str,
    build: &str,
    manifests: Option<&[String]>,
    statics: Option<&[String]>,
) -> bool {
    let known = match build {
        "native" | "script" => manifests,
        _ => statics,
    };
    known.is_none_or(|names| names.iter().any(|n| n == module))
}

/// The modules whose manifests the project gives, for `tags`: those its `[module."…"]` tables
/// name, and those of the `luna.module` files below its `module_dirs`. None without a project.
fn manifested(db: &Shared, tags: &[String]) -> Option<Vec<String>> {
    let d = lock(db);
    let project = d.project.as_ref()?;
    let mut names: Vec<String> = crate::modules::module_sections(project, tags)
        .map(|s| s.into_iter().map(|s| s.name).collect())
        .unwrap_or_default();
    let resolved = luna_data::when::resolve(project, tags).ok()?;
    let head = resolved
        .as_table()
        .and_then(|t| t.get("project")?.as_table());
    let dirs = head
        .and_then(|h| h.get("module_dirs"))
        .and_then(|d| match &d.value {
            luna_data::Value::Array(a) => {
                Some(a.iter().filter_map(Item::as_str).collect::<Vec<_>>())
            }
            _ => None,
        });
    let dirs = dirs.unwrap_or_default();
    let below = |p: &str| {
        dirs.iter().any(|d| {
            let d = d.trim_end_matches('/');
            p.strip_prefix(d).is_some_and(|r| r.starts_with('/'))
        })
    };
    for (path, e) in d.index.files() {
        if e.kind != "module" || !below(path) {
            continue;
        }
        let text = database::read(&d.root, path).ok();
        let file = text.and_then(|t| database::parse_toml(&String::from_utf8_lossy(&t)).ok());
        let name = file.as_ref().and_then(|f| {
            f.as_table()?
                .get("module")?
                .as_table()?
                .get("name")?
                .as_str()
                .map(str::to_string)
        });
        names.extend(name);
    }
    Some(names)
}

fn register_importer(db: &Shared, call: &mut ApiCall) -> i32 {
    let Ok(n) = call.input::<ImporterName>() else {
        return status::INVALID;
    };
    let w = call.registry.read();
    let name = |s: u32| w.symbol_name(Symbol(s)).map(str::to_string);
    let (Some(ext), Some(table)) = (name(n.extension), name(n.importer)) else {
        return status::NOT_FOUND;
    };
    let settings = match n.settings {
        u32::MAX => None,
        s => match name(s) {
            Some(s) => Some(s),
            None => return status::NOT_FOUND,
        },
    };
    let mut d = db.lock().unwrap_or_else(PoisonError::into_inner);
    let extension = ext.to_ascii_lowercase();
    d.importers
        .retain(|i| i.extension != extension || i.table != table);
    // The last registration for an extension is its default.
    d.importers.push(database::Importer {
        extension,
        table,
        version: n.version,
        settings,
    });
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
    luna_data::AssetId::parse(text)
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

/// A diagnostic of the model as agents get it: of file `path` at its line and column, or of
/// sent data at its JSON Pointer.
fn located(path: &str, d: &Diagnostic) -> Value {
    match &d.at {
        Where::Pos(p) => diagnostic(path, p.line, p.col, &d.message),
        Where::Pointer(ptr) => json!({ "pointer": ptr, "message": d.message }),
    }
}

/// `path:line:col: message`, or `pointer: message` for sent data.
fn line_of(e: &Value) -> String {
    match e["pointer"].as_str() {
        Some(ptr) => format!("{ptr}: {}", e["message"].as_str().unwrap_or("")),
        None => format!(
            "{}:{}:{}: {}",
            e["path"].as_str().unwrap_or(""),
            e["line"],
            e["col"],
            e["message"].as_str().unwrap_or("")
        ),
    }
}

/// The file holding an asset at `path`: the file itself, or a source's description.
fn file_of(db: &Database, path: &str) -> Result<String, CapError> {
    if index::ignored(path) {
        return Err(CapError::InvalidArgs(format!(
            "`{path}` needs a luna file extension"
        )));
    }
    if db.is_source(path) {
        Ok(description_path(path))
    } else {
        Ok(path.to_string())
    }
}

/// Every `@path#id` string of model `item` whose path is not where the project has the asset
/// now: where it is (its position, or its JSON Pointer below `ptr`) and the message; with
/// `fix`, it is rewritten instead.
fn stale(db: &Database, item: &mut Item, ptr: &str, fix: bool, out: &mut Vec<Diagnostic>) {
    match &mut item.value {
        luna_data::Value::String(s) => {
            let Ok(Reference::Asset {
                path,
                id: Some(id),
                part,
            }) = Reference::parse(s)
            else {
                return;
            };
            let Some(now) = db.path_of(id.bits()).filter(|now| *now != path) else {
                return;
            };
            let message = format!("`@{path}#{id}`: the asset is at `{now}` now");
            out.push(crate::text::diag(item.at, ptr, message));
            if fix && let Ok(r) = Reference::asset(now, Some(id), part.as_deref()) {
                *s = r.to_string();
            }
        }
        luna_data::Value::Array(a) => {
            for (i, x) in a.iter_mut().enumerate() {
                stale(db, x, &format!("{ptr}/{i}"), fix, out);
            }
        }
        luna_data::Value::Table(t) => {
            let keys: Vec<String> = t.iter().map(|(k, _)| k.name.clone()).collect();
            for k in keys {
                let p = format!("{ptr}/{}", k.replace('~', "~0").replace('/', "~1"));
                stale(db, t.get_mut(&k).unwrap(), &p, fix, out);
            }
        }
        _ => {}
    }
}

/// How an asset check uses stale path hints. Saves handle references during the edit.
enum PathHints {
    Report,
    Rewrite,
    Ignore,
}

/// Checks the kind table against the name, then the file against the Registry's descriptors.
/// For asset checks, stale path hints are either reported or rewritten.
fn check_model(
    registry: &mut Registry,
    db: &Shared,
    path: Option<&str>,
    file: &mut Item,
    hints: PathHints,
) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let kind = path.and_then(index::kind_of_name);
    if let Some(kind) = kind
        && let Err(e) = index::check_kind(kind, file)
    {
        return vec![e];
    }
    let entity = kind.is_none_or(|k| k == "scene" || lock(db).data_kinds.contains(k));
    match (kind, entity) {
        (Some(k), false) if !SCHEMA_KINDS.contains(&k) => {
            let d = lock(db);
            let known: Vec<&str> = d.data_kinds.iter().map(String::as_str).collect();
            let message = format!(
                "no file kind is named \"{k}\"; kinds: scene, {}, {}",
                known.join(", "),
                SCHEMA_KINDS.join(", ")
            );
            out.push(Diagnostic::new(Pos { line: 1, col: 1 }, message));
        }
        (_, true) => {
            if let Err(errors) = database::read_doc(registry, file) {
                out.extend(errors);
            }
        }
        _ => {}
    }
    if !matches!(hints, PathHints::Ignore) {
        let mut stale_hints = Vec::new();
        let fix = matches!(hints, PathHints::Rewrite);
        stale(&lock(db), file, "", fix, &mut stale_hints);
        if !fix {
            out.extend(stale_hints);
        }
    }
    out
}

/// The diagnostics of TOML text as file `path` ([`check_model`] after the syntax), and with
/// `fix` the text with its stale hints rewritten as edits, when one was.
fn check_toml(
    registry: &mut Registry,
    db: &Shared,
    path: &str,
    text: &str,
    fix: bool,
) -> (Vec<Value>, Option<String>) {
    let mut file = match database::parse_toml(text) {
        Ok(file) => file,
        Err(errors) => return (errors.iter().map(|e| located(path, e)).collect(), None),
    };
    let named = (path != "text").then_some(path);
    let errors = check_model(registry, db, named, &mut file, PathHints::Report);
    let out = errors.iter().map(|e| located(path, e)).collect();
    if !fix {
        return (out, None);
    }
    let d = lock(db);
    let fixed = index::edit_toml_refs(text, &mut |p, id| refresh(&d, p, id));
    let out = errors
        .iter()
        .filter(|e| !e.message.contains("the asset is at"))
        .map(|e| located(path, e))
        .collect();
    (out, fixed)
}

/// Points a reference's path hint `p` at where the project has asset `id` now; true when it
/// moved.
fn refresh(db: &Database, p: &mut String, id: &str) -> bool {
    let now = luna_data::AssetId::parse(id)
        .ok()
        .and_then(|i| db.path_of(i.bits()));
    match now {
        Some(now) if now != p => {
            *p = now.to_string();
            true
        }
        _ => false,
    }
}

/// Every asset reference of a project file's text: id and path hint.
fn references(text: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    let mut take = |p: &mut String, id: &mut String| {
        if let Ok(i) = luna_data::AssetId::parse(id) {
            out.push((i.bits(), p.clone()));
        }
        false
    };
    index::edit_toml_refs(text, &mut take);
    out
}

fn source_entries(model: &Item, kind: &str) -> Vec<Value> {
    let Some(top) = model.as_table() else {
        return Vec::new();
    };
    let entry = |name_path: &str, section: &str, at: Pos| {
        json!({
            "name_path": name_path,
            "section": section,
            "line": at.line,
            "column": at.col,
        })
    };
    let mut entries = Vec::new();
    if let Some(root) = top.get(kind).filter(|item| item.as_table().is_some()) {
        entries.push(entry("root", kind, root.at));
    }
    let Some(luna_data::Value::Array(rows)) = top.get("entity").map(|item| &item.value) else {
        return entries;
    };
    let rows: Vec<_> = rows
        .iter()
        .filter_map(|item| {
            let row = item.as_table()?;
            let name = row.get("name")?.as_str()?;
            let parent = row.get("parent").and_then(Item::as_str).unwrap_or("root");
            Some((name, parent, item.at))
        })
        .collect();
    let parents: BTreeMap<_, _> = rows
        .iter()
        .map(|&(name, parent, _)| (name, parent))
        .collect();
    for (name, _, at) in rows {
        let mut names = Vec::new();
        let mut visited = BTreeSet::new();
        let mut next = name;
        while !next.is_empty() && next != "root" && visited.insert(next) {
            if let Some((instance, part)) = next.split_once('/') {
                names.push(part);
                next = instance;
            } else {
                names.push(next);
                next = parents.get(next).copied().unwrap_or("root");
            }
        }
        names.reverse();
        entries.push(entry(&names.join("/"), "entity", at));
    }
    entries
}

/// The files of the project whose references name asset `id`.
fn referencing(db: &Database, id: u64) -> Vec<String> {
    let needle = format!("#{}", id_text(id));
    let files = db.index.files().iter().filter(|(_, e)| !e.kind.is_empty());
    files
        .filter_map(|(p, _)| {
            let text = database::read(&db.root, p).unwrap_or_default();
            let text = String::from_utf8_lossy(&text);
            (text.contains(&needle) && references(&text).iter().any(|r| r.0 == id))
                .then(|| p.clone())
        })
        .collect()
}

/// Points the references of the project's files at the paths where their assets are now, as
/// edits of the reference strings.
fn refresh_project_hints(db: &mut Database, files: &[String]) -> Vec<String> {
    let mut rewritten = Vec::new();
    for p in files {
        let Ok(bytes) = database::read(&db.root, p) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let fixed = index::edit_toml_refs(&text, &mut |path, id| refresh(db, path, id));
        if let Some(text) = fixed
            && database::write(&db.root, p, text.as_bytes()).is_ok()
        {
            db.refresh(p);
            rewritten.push(p.clone());
        }
    }
    rewritten
}

/// The id in the kind table `kind` of TOML text `text`.
fn toml_id(text: &str, kind: &str) -> Option<u64> {
    let file = database::parse_toml(text).ok()?;
    let id = file
        .as_table()?
        .get(kind)?
        .as_table()?
        .get("id")?
        .as_str()?;
    luna_data::AssetId::parse(id).ok().map(|i| i.bits())
}

/// `text` with the kind table `kind`'s `id` set to `id`: its value replaced, or a line after
/// the table's header.
fn with_id(text: &str, kind: &str, id: u64) -> String {
    let id = AssetId { id }.to_string();
    if toml_id(text, kind).is_none() {
        let header = format!("[{kind}]");
        let mut out = String::with_capacity(text.len() + 20);
        let mut done = false;
        for line in text.split_inclusive('\n') {
            out.push_str(line);
            if !done && line.trim() == header {
                if !line.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(&format!("id = \"{id}\"\n"));
                done = true;
            }
        }
        if done {
            return out;
        }
    }
    index::set_id(text, kind, &id).unwrap_or_else(|| text.to_string())
}

fn capabilities(ctx: &mut ModuleContext, db: Shared) -> Result<(), ModuleError> {
    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Import asset".into(),
            summary: "Imports a source file into an asset entity, unless it is up to date.".into(),
            description: "Imports the source file at `path` (relative to the project root) \
                          through its description `<path>.import`: the importer it names, \
                          its settings (the importer's settings component: its default, then \
                          the project's `[importer.\"<importer>\"]` defaults, then the description's `preset`, \
                          then the description's own, each with the `when` tables of the active \
                          tags) and its `[[entity]]` entries, applied after every import as a \
                          variant's are. The source is the file's bytes, `bytes` when \
                          given, or blob `luna-scene::source` of entity `source` when given \
                          (large sources, without a JSON byte array). Returns `{asset, id, \
                          cached}`. The asset's `luna-scene::AssetId` is the description's \
                          `id`; a source without one gets a description natively, with `id` \
                          when given (10 characters such as `7n6g68cgg2`) or a new id, and the \
                          extension's importer. CONFLICT when `id` differs from the \
                          description's. When the asset already holds the import of this \
                          source, importer version, settings and dependencies, or the import \
                          cache (`.luna-cache/imports/<id>.scene`) does, no importer runs and \
                          `cached` is true; `force` imports anyway. Importing again writes into \
                          the same entities. NOT_FOUND for an extension or a named importer that \
                          is not registered, or a missing file; INVALID for a description with \
                          errors; the importer's error status when it fails, which leaves the \
                          asset marked failed."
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
                    "force": { "type": "boolean" },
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
                let blob = app.registry.blob_id(SOURCE_BLOB);
                let bytes = blob.and_then(|b| app.registry.blob(e, b)).ok_or_else(|| {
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
            let force = args["force"].as_bool() == Some(true);
            let (asset, cached) =
                crate::import::import(&mut app.registry, &d, &path, bytes, id, force)?;
            let id = app.registry.get::<AssetId>(asset).map(AssetId::to_string);
            Ok(json!({ "asset": asset.to_bits(), "id": id, "cached": cached }))
        },
    )?;

    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "List assets".into(),
            summary: "Lists the project's assets: ids, paths, kinds and whether they are loaded."
                .into(),
            description: "Every asset of the project as `{id, path, kind, state}`: entity files \
                          (`scene` and data kinds), presets and sources with a description \
                          (`import`), from the index of the last scan (when `luna.assets` loaded, \
                          or `asset.check` without `path` and `text`), the assets of mounted \
                          packs (which win for the same id), and sources imported without one. \
                          `state` is `ready` (loaded; an import the last sweep found in use), \
                          `warm` (an import loaded and unused, kept for the idle time, or for \
                          good when it cannot be read back), \
                          `unloaded` (a stub: its entities stay, its payload went; loading it \
                          brings it back), `failed` or `not_loaded` (no entity yet); an import \
                          with an entity also gets `bytes`, its payload's size, and one that \
                          holds the active language's remap of it (`[assets]` in a string \
                          table) `remapped_from`, the path of the asset whose payload it shows \
                          in place of its own. `kind` keeps only that kind; `under` only paths \
                          below that directory. Sorted by path."
                .into(),
            keywords: ["asset", "list", "file", "project", "id", "path"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": { "kind": { "type": "string" }, "under": { "type": "string" } },
            }),
            idempotent: true,
            examples: vec![Example::new(
                json!({ "kind": "scene" }),
                "the project's scenes",
            )],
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
                .filter(|(path, e)| index::Index::holds_asset(path, e, &d.data_kinds))
                .map(|(p, e)| (index::asset_path(p, e).to_string(), e.kind.clone(), e.id))
                .collect();
            let mut known: BTreeSet<u64> = BTreeSet::new();
            let mut mounted = Vec::new();
            for e in d.mounts.iter().rev().flat_map(|p| p.entries()) {
                if e.id != 0 && known.insert(e.id) {
                    mounted.push((e.path.to_string(), e.kind.to_string(), e.id));
                }
            }
            assets.retain(|a| !known.contains(&a.2));
            assets.extend(mounted);
            known.extend(assets.iter().map(|a| a.2));
            assets.extend(
                d.imported
                    .iter()
                    .filter(|i| !known.contains(i.0))
                    .map(|(id, p)| (p.clone(), "import".into(), *id)),
            );
            assets.sort();
            let w = &app.registry;
            let entry = |id: u64, path: String, kind: String| {
                let e = d.loaded_entity(w, id);
                let held = e.and_then(|e| w.get::<AssetResidency>(e));
                let state = match e.and_then(|e| w.get::<Asset>(e)).map(|a| a.state) {
                    None => "not_loaded",
                    Some(Asset::FAILED) => "failed",
                    Some(Asset::UNLOADED) => "unloaded",
                    Some(_) if held.is_some_and(|r| !r.in_use) => "warm",
                    Some(_) => "ready",
                };
                let mut v =
                    json!({ "id": id_text(id), "path": path, "kind": kind, "state": state });
                if e.is_some() && kind == "import" {
                    v["bytes"] = json!(held.map_or(0, |r| r.bytes));
                }
                let from = d
                    .remapped
                    .get(&id)
                    .filter(|_| matches!(state, "ready" | "warm"));
                if let Some(from) = from {
                    v["remapped_from"] = json!(d.path_of(*from));
                }
                v
            };
            let list: Vec<Value> = assets
                .into_iter()
                .filter(|a| kind.is_none_or(|k| a.1 == k))
                .filter(|a| {
                    under.as_ref().is_none_or(|u| {
                        a.0.strip_prefix(u.as_str())
                            .is_some_and(|r| r.starts_with('/'))
                    })
                })
                .map(|(path, kind, id)| entry(id, path, kind))
                .collect();
            Ok(json!(list))
        },
    )?;

    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Asset residency statistics".into(),
            summary: "The residency policy, the imports in use, warm and unloaded with their \
                      bytes, per payload blob, and the unload and reload counters."
                .into(),
            description: "An import nothing uses stays resident (warm) for `idle_ms`, then \
                          becomes a stub: its entities stay, the blobs its import put on them \
                          (its payload) go; while the resident imports hold more than \
                          `ram_budget_mb` MiB, the warm one unused longest goes first. Returns \
                          the policy (`ram_budget_mb`, `idle_ms`, `sweep_ms`, `reload_mb` of \
                          `luna-scene::AssetSettings`); `resident` and `resident_bytes`, the \
                          imports holding their payload, of them `in_use` and `warm` (with \
                          `warm_bytes`); `unloaded`, the stubs; `over_budget`, whether the last \
                          sweep left the resident imports above the budget, with only imports \
                          in use or that cannot be read back (from bytes with no file) left to \
                          unload; `by_blob`, the \
                          resident bytes per payload blob name (`luna-renderer::pixels`, \
                          `luna-renderer::mesh`, a font's or a clip's bytes), which is what each \
                          kind of asset holds; the counters since the module loaded: `unloads` \
                          (`unloads_idle`, `unloads_budget`), `reloads`, `reload_bytes`, \
                          `reloads_deferred` (stubs found in use that waited for a later frame \
                          under `reload_mb`, each counted once), `remap_reloads` (resident \
                          imports written over in place with another payload when a language \
                          switch changed their remap, counted among `reloads` too) and \
                          `warm_hits` (a warm import found in use again, read from nothing); and \
                          the last mark's \
                          `mark_ms` and `mark_rows`. Entity files are never unloaded and are \
                          not counted. Change the policy with `luna.registry.set` in \
                          `script.eval`."
                .into(),
            keywords: ["asset", "memory", "ram", "budget", "unload", "residency"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({ "type": "object", "properties": {} }),
            idempotent: true,
            examples: vec![Example::new(json!({}), "what the loaded imports hold")],
            ..CapabilityDesc::new("asset.stats", Effects::ReadOnly)
        },
        move |app, _| Ok(crate::residency::stats(&mut app.registry, &d)),
    )?;

    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Get asset".into(),
            summary: "Reads an asset's file: the model as JSON, its text, kind, references and referrers."
                .into(),
            description: "Finds the asset by `id` (10 characters) or `path` and returns `{path, \
                          id, kind, data, text, hash, entries, references, referenced_by}` and `source_path`. \
                          The `path` is the asset path. The `source_path` names the document that `text`, \
                          `hash` and the line and column in `entries` describe. `data` is the file \
                          as the data model (JSON, the form `scene.load` and `asset.save` take), \
                          `text` the file as written, comments included (for a source, its \
                          description `<path>.import`); `hash` the 32-digit hexadecimal hash of \
                          those file bytes. `entries` gives each written entity's `name_path` \
                          relative to the asset root (`root` for the root itself), the TOML \
                          `section`, and its one-based `line` and `column`. `references` lists the assets it \
                          names as `{id, path}` (the path hint as written); `referenced_by` the \
                          project's files that name it. With `raw`, reads the original file \
                          bytes and returns `{path, bytes, hash, data: {base64}}`. Require an \
                          explicit `path` with `raw`. NOT_FOUND for an unknown id or a path \
                          without a file."
                .into(),
            keywords: ["asset", "get", "read", "file", "text", "references"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "path": { "type": "string" },
                    "raw": { "type": "boolean", "description": "Read the original file as base64" },
                },
            }),
            idempotent: true,
            examples: vec![Example::new(
                json!({ "path": "materials/red.material" }),
                "read the red material",
            )],
            ..CapabilityDesc::new("asset.get", Effects::ReadOnly)
        },
        move |_app, args| {
            let d = lock(&d);
            let raw = args["raw"].as_bool() == Some(true);
            let path = match (string(&args, "id")?, string(&args, "path")?) {
                (Some(id), None) if !raw => {
                    let id = id_arg(id)?;
                    d.path_of(id)
                        .ok_or_else(|| {
                            CapError::NotFound(format!("no asset has the id {}", id_text(id)))
                        })?
                        .to_string()
                }
                (None, Some(path)) => normalize(path)?,
                _ if raw => return Err(CapError::InvalidArgs("give `path` with `raw`".into())),
                _ => return Err(CapError::InvalidArgs("give `id` or `path`".into())),
            };
            if raw {
                let bytes = database::read(&d.root, &path)?;
                return Ok(json!({
                    "path": path,
                    "bytes": bytes.len(),
                    "hash": format!("{:032x}", index::fnv1a_128(&bytes)),
                    "data": crate::text::base64_item(&bytes).to_json(),
                }));
            }
            let file = file_of(&d, &path)?;
            let bytes = database::read(&d.root, &file)?;
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let model = database::parse_toml(&text).map_err(|e| {
                let lines: Vec<String> = e.iter().map(|e| format!("{file}:{e}")).collect();
                CapError::InvalidArgs(lines.join("\n"))
            })?;
            let kind = index::kind_of_name(&file).unwrap_or_default().to_string();
            let id = toml_id(&text, &kind);
            let refs: Vec<Value> = references(&text)
                .into_iter()
                .map(|(id, p)| json!({ "id": id_text(id), "path": p }))
                .collect();
            let by = id.map(|i| referencing(&d, i)).unwrap_or_default();
            let mut out = json!({
                "path": path,
                "source_path": file,
                "id": id.map(id_text),
                "kind": kind,
                "text": text,
                "hash": format!("{:032x}", index::fnv1a_128(&bytes)),
                "entries": source_entries(&model, &kind),
                "references": refs,
                "referenced_by": by,
            });
            out["data"] = model.to_json();
            Ok(out)
        },
    )?;

    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Save asset".into(),
            summary: "Checks an entity file, as the data model or TOML text, and writes it to a project file.".into(),
            description: "Writes `path`, a `<name>.scene` or a data kind's \
                          `<name>.<kind>`, from `data` or `text`, after checking it against \
                          the Registry's component descriptors. `data` is the file as the data \
                          model (a JSON object, as `asset.get` returns it): an existing file is \
                          edited into it, keeping its comments and the layout of what did not \
                          change, and a new one is written in the canonical layout, its asset \
                          references pointed at where the project has their assets now. `text` \
                          is TOML, with comments and layout kept around edits. Write `@path` \
                          or `@path:part` to reference an asset. The save adds the id when the \
                          project knows the asset. The file keeps the id of the file it \
                          replaces, else takes the one written unless another file has it, \
                          else gets a new one. An import description (`<source>.import`) \
                          or a preset (`<name>.preset`) takes TOML `text`. Returns \
                          `{path, id}`. INVALID when \
                          the file has errors, listed one per line as `path:line:col: message` \
                          (text) or `pointer: message` (data); FAILED in the browser, which has \
                          no project files. By default the save checks the last loaded or saved \
                          version when known. Pass `expected_hash` with the `hash` from `asset.get` \
                          to require that version instead. CONFLICT says the file changed on disk. \
                          Read it again with `asset.get`, reapply your changes and retry with its hash."
                .into(),
            keywords: ["asset", "save", "write", "file", "scene", "material", "toml"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "data": crate::schema::entity_file_schema(),
                    "text": { "type": "string" },
                    "expected_hash": { "type": "string", "pattern": database::FILE_HASH_PATTERN },
                },
                "required": ["path"],
            }),
            examples: vec![Example::new(
                json!({ "path": "scenes/empty.scene",
                        "data": { "scene": { "Transform": { "translation": [0, 1, 0] } } } }),
                "write a scene of one entity; it gets an id",
            )],
            ..CapabilityDesc::new("asset.save", Effects::Mutating)
        },
        move |app, args| {
            let path = normalize(required(&args, "path")?)?;
            let expected_hash = database::expected_hash(&args["expected_hash"])?;
            let refuse = |errors: &[Diagnostic]| {
                let lines: Vec<String> = errors.iter().map(|e| line_of(&located(&path, e))).collect();
                CapError::InvalidArgs(lines.join("\n"))
            };
            let validate = |registry: &mut Registry, file: &mut Item| {
                let errors = check_model(registry, &d, Some(&path), file, PathHints::Ignore);
                if errors.is_empty() { Ok(()) } else { Err(refuse(&errors)) }
            };
            // Descriptions and presets take text: their entries and settings are read against
            // an importer, which a check without one cannot do.
            let settings = matches!(index::kind_of_name(&path), Some("import" | "preset"));
            let kind = match settings {
                true => index::kind_of_name(&path).unwrap_or_default().to_string(),
                false => database::entity_kind(&path)?,
            };
            match (&args["data"], string(&args, "text")?) {
                (Value::Object(_), None) if settings => Err(CapError::InvalidArgs(format!(
                    "`{path}` takes `text`, TOML, as an import description or a preset"
                ))),
                (Value::Object(_), None) => {
                    let mut file = luna_data::json::from_value(&args["data"])
                        .map_err(|e| refuse(&e))?;
                    validate(&mut app.registry, &mut file)?;
                    if let luna_data::Value::Table(t) = &mut file.value {
                        crate::text::canonical(&app.registry, &kind, t);
                    }
                    let (path, id) = database::save_entity(
                        app, &d, &path, file, None, expected_hash, false,
                    )?;
                    Ok(json!({ "path": path, "id": id_text(id) }))
                }
                (Value::Null, Some(text)) => {
                    let mut file = database::parse_toml(text).map_err(|e| refuse(&e))?;
                    validate(&mut app.registry, &mut file)?;
                    let mut d = lock(&d);
                    let before = d.read_for_save(&app.registry, &path, None, expected_hash)?;
                    let old = before.as_deref()
                        .and_then(|b| toml_id(&String::from_utf8_lossy(b), &kind));
                    // A description's id is its source's.
                    let asset = path.strip_suffix(crate::import::DESCRIPTION).unwrap_or(&path);
                    let id = database::choose_id(&d, asset, old, toml_id(text, &kind));
                    let text = match toml_id(text, &kind) == Some(id) {
                        true => text.to_string(),
                        false => with_id(text, &kind, id),
                    };
                    let luna_data::Value::Table(top) = &mut file.value else {
                        unreachable!("checked to be a table")
                    };
                    let mut edits = Vec::new();
                    crate::text::edit_asset_fields(&app.registry, &kind, top, |at, item| {
                        if database::refresh_reference(&d, item, false) {
                            edits.push((at.to_vec(), item.clone()));
                        }
                    });
                    let text = if edits.is_empty() {
                        text
                    } else {
                        index::set_values(&text, &edits)
                            .ok_or_else(|| CapError::Failed(format!("cannot write asset references in `{path}`")))?
                    };
                    d.finish_save(app, &path, None, before.as_deref(), text.as_bytes(), false)?;
                    Ok(json!({ "path": path, "id": id_text(id) }))
                }
                _ => Err(CapError::InvalidArgs(
                    "give `data` (the file as a JSON object) or `text` (TOML)".into(),
                )),
            }
        },
    )?;

    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Check assets".into(),
            summary: "Reports the errors of project files, TOML text or sent data without writing; fixes path hints on request.".into(),
            description: "Checks `data` (an entity file as a JSON object) or `text` (TOML), as \
                          file `path` when given, or the file at `path`, or, with none of them, \
                          scans the project again (repairing descriptions whose source moved \
                          and duplicate ids, as at load) and checks every file of the project. \
                          A file is checked for syntax, an entity file (`scene` or a data kind) \
                          also against the Registry's component descriptors and its kind table \
                          against its name, and every asset reference whose path hint is not \
                          where the project has the asset now is reported. Returns `{errors, \
                          fixed, repairs, hashed}`: `errors` as `{path, line, col, message}` for \
                          files and text and `{pointer, message}` for data, `repairs` what the \
                          scan changed, `hashed` how many files it read again (those whose size \
                          or time changed). With `fix`, stale path hints are rewritten instead \
                          of reported: in the files (listed in `fixed`, each an edit of the \
                          reference strings), or in the returned `text` or `data`."
                .into(),
            keywords: ["asset", "check", "validate", "lint", "fix", "file", "references"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "data": crate::schema::entity_file_schema(),
                    "text": { "type": "string" },
                    "fix": { "type": "boolean" },
                },
            }),
            idempotent: true,
            examples: vec![Example::new(
                json!({ "path": "scenes/a.scene", "text": "[scene]\nTransform = { scale = [2, 2, 2] }\n" }),
                "check scene text before saving it",
            )],
            ..CapabilityDesc::new("asset.check", Effects::Mutating)
        },
        move |app, args| {
            let fix = args["fix"].as_bool() == Some(true);
            let path = string(&args, "path")?.map(normalize).transpose()?;
            let empty = json!({ "errors": [], "fixed": [], "repairs": [], "hashed": 0 });
            if let Some(path) = path.as_deref().filter(|p| index::ignored(p)) {
                return Err(CapError::InvalidArgs(format!("`{path}` needs a luna file extension")));
            }
            // A string or translation table is no entity file: `check_strings` and `check_docs`
            // check it.
            if path.as_deref().is_some_and(index::is_table) {
                return Ok(empty);
            }
            if args["data"].is_object() {
                let mut out = empty;
                let at = path.as_deref().unwrap_or("data");
                let mut file = match luna_data::json::from_value(&args["data"]) {
                    Ok(file) => file,
                    Err(e) => {
                        out["errors"] = json!(e.iter().map(|e| located(at, e)).collect::<Vec<_>>());
                        return Ok(out);
                    }
                };
                let hints = if fix { PathHints::Rewrite } else { PathHints::Report };
                let errors = check_model(&mut app.registry, &d, path.as_deref(), &mut file, hints);
                out["errors"] = json!(errors.iter().map(|e| located(at, e)).collect::<Vec<_>>());
                if fix {
                    out["data"] = file.to_json();
                }
                return Ok(out);
            }
            if let Some(text) = string(&args, "text")? {
                let at = path.as_deref().unwrap_or("text");
                let (errors, fixed) = check_toml(&mut app.registry, &d, at, text, fix);
                let mut out = empty;
                out["errors"] = json!(errors);
                if fix {
                    out["text"] = json!(fixed.unwrap_or_else(|| text.to_string()));
                }
                return Ok(out);
            }
            let (files, repairs, hashed) = match path {
                Some(p) => (vec![p], vec![], 0),
                None => {
                    let scan = lock(&d).scan();
                    let files = scan.index.files().iter().filter(|(_, e)| !e.kind.is_empty()).map(|(p, _)| p.clone()).collect();
                    (files, scan.repairs, scan.hashed)
                }
            };
            let mut errors = Vec::new();
            let mut fixed = Vec::new();
            let root = lock(&d).root.clone();
            for p in &files {
                let bytes = database::read(&root, p)?;
                let text = String::from_utf8_lossy(&bytes);
                let (e, new) = check_toml(&mut app.registry, &d, p, &text, fix);
                errors.extend(e);
                if let Some(new) = new {
                    database::write(&root, p, new.as_bytes())?;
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
                          and a source's description (`<from>.import`) with it, keeping their ids; \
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
                json!({ "from": "materials/red.material", "to": "materials/paint/red.material" }),
                "move a material into a subdirectory",
            )],
            ..CapabilityDesc::new("asset.move", Effects::Mutating)
        },
        move |app, args| {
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
            if d.is_source(&from) && root.join(description_path(&from)).is_file() {
                pairs.push((description_path(&from), description_path(&to)));
            }
            if let Some((_, t)) = pairs.iter().find(|(_, t)| root.join(t).exists()) {
                return Err(CapError::Conflict(format!("`{t}` exists")));
            }
            let keep_kind = match d.file_kind(&to) {
                Some("project" | "module" | "package") => false,
                Some(kind) => d.file_kind(&from) == Some(kind),
                None => d.is_source(&from) && d.is_source(&to),
            };
            if !keep_kind {
                return Err(CapError::InvalidArgs(format!(
                    "cannot move `{from}` to `{to}`: the destination must keep the file kind"
                )));
            }
            let id = d.id_of(&from);
            for (f, t) in &pairs {
                let target = root.join(t);
                std::fs::create_dir_all(target.parent().unwrap())
                    .and_then(|_| std::fs::rename(root.join(f), &target))
                    .map_err(|e| CapError::Failed(format!("moving `{f}` to `{t}`: {e}")))?;
                d.file_moved(&mut app.registry, f, t);
            }
            if let Some(id) = id
                && let Some(p) = d.imported.get_mut(&id)
            {
                *p = to.clone();
            }
            let files = id.map(|id| referencing(&d, id)).unwrap_or_default();
            let rewritten = refresh_project_hints(&mut d, &files);
            d.save_index();
            drop(d);
            // The index and all rewritten files are ready before readers hear about the move.
            for (_, target) in &pairs {
                luna_app::report_file_change(&mut app.registry, target, "move", None);
            }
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
                          (`<path>.import`). Returns `{removed, dangling}`: the deleted files and \
                          the project files that still reference the asset, which fail to load \
                          until they are fixed. The asset's entity, if loaded, stays in the \
                          Registry. NOT_FOUND when no file is at `path`; FAILED in the browser."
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
                json!({ "path": "presets/props.preset" }),
                "delete a preset",
            )],
            ..CapabilityDesc::new("asset.remove", Effects::Destructive)
        },
        move |app, args| {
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
            if d.is_source(&path) && root.join(description_path(&path)).is_file() {
                removed.push(description_path(&path));
            }
            for p in &removed {
                std::fs::remove_file(root.join(p))
                    .map_err(|e| CapError::Failed(format!("removing `{p}`: {e}")))?;
                d.file_removed(&mut app.registry, p);
            }
            if let Some(id) = id {
                d.imported.remove(&id);
            }
            d.save_index();
            let dangling = id.map(|id| referencing(&d, id)).unwrap_or_default();
            Ok(json!({ "removed": removed, "dangling": dangling }))
        },
    )?;

    let d = db.clone();
    ctx.capability(
        CapabilityDesc {
            title: "Pack package".into(),
            summary: "Cooks a package of the project into its pack file.".into(),
            description: "Cooks the package named `package` (the file `<name>.package` \
                          anywhere in the project, conventionally `packages/<name>.package`) \
                          into one pack (`.lpk`) and writes it to the \
                          package's `output`, relative to the project root. While cooking, the \
                          package's feature tags are active (its platform's, its profile and its \
                          `tags`) and its `[importer.\"…\"]` tables replace the project's. The pack \
                          holds the binary scene of the project's `main_scene`, of the package's \
                          `include` references and of the assets its `include_paths` globs \
                          match, and of everything they reference; the other files those globs \
                          match, raw; the project as `luna.json`, its model as sorted JSON (its \
                          `[project]`, `[module.\"…\"]` and `[singleton.\"…\"]` tables with the \
                          package's singleton tables merged in), the manifests in JSON \
                          and JavaScript of the modules below the project's `module_dirs` \
                          and in the directories of its `[module.\"…\"]` tables, and, when the \
                          package's `docs` lists languages (`[\"en\", \"zh-CN\"]`), their docs, every enabled \
                          module's operations (`docs/<module>.json`) and its translations into \
                          each other language listed (`docs/<module>.<lang>.json`). Modules \
                          with `tooling = true` stay out of the pack. A module that ships \
                          cannot require one. Of the \
                          package's `languages` (`[\"en\", \"zh-CN\"]`, each one of the project's; the \
                          project's when left out) it holds the string tables as JSON without \
                          their descriptions, the project's as `strings/<lang>.strings.json` and \
                          those beside a module's manifest as \
                          `strings/<module>/<lang>.strings.json`, and its `luna.json` lists \
                          those languages. The fonts `[fonts]` names for those languages and for \
                          scripts are in it, the package's `[fonts]` entries in place of the \
                          project's for their keys: each cut to the characters of the packed \
                          tables, of the tables compiled into the enabled modules, of the \
                          packed scene and entity files, of what modules draw in each packed \
                          language (`luna.i18n`: the digits and separators of its numbers), \
                          their capitals, and a base set of ASCII, CJK punctuation and what the \
                          engine draws by itself, or whole when its entry says `full = true`; \
                          a font that cannot be cut without losing what it draws with (CFF \
                          outlines, a collection of several faces, kerning outside `GPOS`, SVG \
                          glyphs) fails the cook, naming `full = true`, and so does a font of \
                          `[fonts]` that `exclude_paths` leaves out and a project the \
                          packed game could not open. \
                          `exclude_paths` globs win. Sources, import descriptions, \
                          presets and settings never ship. A native package's compiled modules \
                          and mixed modules ship their libraries, which \
                          `luna-module build` put below `.luna-cache/libraries/<profile>/`, in \
                          `modules/` beside the pack. Web packages and native packages with \
                          `linked_modules = true` use the libraries linked into the game binary. \
                          Imports reuse the import cache's entries whose key matches. Returns `{output, \
                          entries, imported, libraries, languages, fonts, lacking}`: the pack's \
                          path, its entry count, the sources whose importer ran, the libraries \
                          written beside it, per language `{language, messages}` (the \
                          messages packed), per font of `[fonts]` `{key, font, whole, kept, \
                          lacking}` (its key, its path, whether it is packed whole and, when \
                          cut, how many of the characters asked for it has and lacks), and per \
                          message `{language, message, characters}` the characters of its text, \
                          placeholders and markup tags aside, that none of its language's cut \
                          fonts has. \
                          NOT_FOUND for an unknown package; INVALID for errors in it or the files \
                          it ships, a library that is not built, or a compiled module's library \
                          that is not of the module as it is (stale: built from other files or \
                          contracts); FAILED in the browser, which has no project files."
                .into(),
            keywords: ["asset", "pack", "package", "cook", "build", "export", "lpk"]
                .map(String::from)
                .to_vec(),
            input_schema: json!({
                "type": "object",
                "properties": { "package": { "type": "string" } },
                "required": ["package"],
            }),
            examples: vec![Example::new(
                json!({ "package": "web" }),
                "cook the web build",
            )],
            ..CapabilityDesc::new("asset.pack", Effects::Mutating)
        },
        move |app, args| {
            let name = required(&args, "package")?;
            if cfg!(target_arch = "wasm32") {
                return Err(CapError::Failed("no project files in the browser".into()));
            }
            let (root, packages) = {
                let d = lock(&d);
                let files = d.index.files().iter();
                let packages: Vec<String> = files
                    .filter(|(_, e)| e.kind == "package")
                    .map(|(p, _)| p.clone())
                    .collect();
                (d.root.clone(), packages)
            };
            // A package is named by its file: `web` is `**/web.package`.
            let file_name = format!("{name}.package");
            let named = |p: &&String| p.rsplit('/').next() == Some(file_name.as_str());
            let file = match packages.iter().filter(named).collect::<Vec<_>>()[..] {
                [file] => file.clone(),
                [] => {
                    return Err(CapError::NotFound(format!(
                        "no package is named `{name}`; package files: {}",
                        packages.join(", ")
                    )));
                }
                ref files => {
                    let files: Vec<&str> = files.iter().map(|f| f.as_str()).collect();
                    return Err(CapError::InvalidArgs(format!(
                        "two package files are named `{name}`: {}",
                        files.join(", ")
                    )));
                }
            };
            let text = String::from_utf8_lossy(&database::read(&root, &file)?).into_owned();
            let mut package = crate::Package::from_text(&text)
                .map_err(|e| CapError::InvalidArgs(format!("{file}:{e}")))?;
            package.file = file.clone();
            let operations = match package.docs.is_empty() {
                true => Vec::new(),
                false => app.markdown_entries(),
            };
            let mut translations = Vec::new();
            for lang in package.docs.iter().filter(|l| *l != "en") {
                let tables = app.translations(lang);
                if tables.is_empty() {
                    return Err(CapError::InvalidArgs(format!(
                        "{file}: docs lists `{lang}`, but no enabled module's docs are \
                         translated into it"
                    )));
                }
                translations.extend(tables.into_iter().map(|(m, t)| (m, lang.clone(), t)));
            }
            let cooked = crate::cook(&mut app.registry, &package, &operations, &translations)
                .map_err(CapError::InvalidArgs)?;
            let entries = crate::Pack::read(cooked.pack.clone()).map_err(CapError::Failed)?;
            let out = Path::new(&root).join(&package.output);
            database::write_whole(&out, &cooked.pack)
                .map_err(|e| CapError::Failed(format!("writing {}: {e}", out.display())))?;
            let modules = out.parent().unwrap_or(Path::new("")).join("modules");
            let mut libraries = Vec::new();
            for (file, from) in &cooked.libraries {
                let to = modules.join(file);
                let bytes = std::fs::read(from)
                    .map_err(|e| CapError::Failed(format!("{}: {e}", from.display())))?;
                database::write_whole(&to, &bytes)
                    .map_err(|e| CapError::Failed(format!("writing {}: {e}", to.display())))?;
                // The CPU level it was built for goes beside it.
                if let Ok(level) = std::fs::read(crate::library_cpu_file(from)) {
                    let at = crate::library_cpu_file(&to);
                    database::write_whole(&at, &level)
                        .map_err(|e| CapError::Failed(format!("writing {}: {e}", at.display())))?;
                }
                libraries.push(to.to_string_lossy().into_owned());
            }
            let languages: Vec<Value> = (cooked.languages.iter())
                .map(|(language, messages)| json!({ "language": language, "messages": messages }))
                .collect();
            Ok(json!({
                "output": out.to_string_lossy(),
                "entries": entries.entries().count(),
                "imported": cooked.imported,
                "libraries": libraries,
                "languages": languages,
                "fonts": cooked.fonts,
                "lacking": cooked.lacking,
            }))
        },
    )?;

    let d = db;
    ctx.capability(
        CapabilityDesc {
            title: "Create asset".into(),
            summary: "Extracts an entity and its subtree into a new data-asset file and points references at it.".into(),
            description: "Writes the tree of `entity` as a new entity file at `path` with a new \
                          id (`<name>.<kind>`, the data kind whose component the entity \
                          holds, else `<name>.scene`), loads that file as a shared asset (a scene as a prefab), \
                          points every entity field of the tree `entity` belongs to that named \
                          `entity` or an entity below it at the asset or its part, and despawns \
                          the extracted entities. A save of that tree then writes `@path#id`. \
                          For a part of an import, it also appends the entry `[[entity]]` \
                          `name = \"root/<part>\"`, `use = \"@path#id\"` to the import's \
                          description, an edit that keeps the rest of the file, and imports it \
                          again, so the file replaces the part at every import. \
                          Returns `{path, id, asset}`. CONFLICT when `path` exists; NOT_FOUND \
                          for a missing entity; INVALID for a part of an import whose name \
                          path holds a name with `/`, `:` or `#`, before anything is written; \
                          FAILED in the browser."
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
                json!({ "entity": EXAMPLE_ENTITY, "path": "prefabs/lid.scene" }),
                "extract the lid of the example scene into a prefab",
            )],
            ..CapabilityDesc::new("asset.create", Effects::Mutating)
        },
        move |app, args| {
            let entity = args["entity"]
                .as_u64()
                .and_then(Entity::from_bits)
                .filter(|&e| app.registry.contains(e))
                .ok_or_else(|| CapError::NotFound(format!("no entity {}", args["entity"])))?;
            let path = normalize(required(&args, "path")?)?;
            let root_dir = lock(&d).root.clone();
            if Path::new(&root_dir).join(&path).exists() {
                return Err(CapError::Conflict(format!("`{path}` exists")));
            }
            // Checked before anything is written: the part's path becomes an entry's name in the
            // import's description, and a name the reader cannot take would break every import
            // of it from then on.
            let part = import_part(&app.registry, entity);
            if let Some((source, part)) = &part
                && !part.split('/').all(crate::text::is_name)
            {
                return Err(CapError::InvalidArgs(format!(
                    "`{part}` of `{source}` cannot be named in the import's description: {}; \
                     rename the part first",
                    crate::text::NAME_RULE
                )));
            }
            let mut file = write_scene(&app.registry, entity, &codecs(&app.registry)).map_err(CapError::Failed)?;
            let kind = file.iter().next().map(|(k, _)| k.name.clone()).unwrap_or_default();
            if let Some(luna_data::Value::Table(t)) = file.get_mut(&kind).map(|t| &mut t.value) {
                t.remove("id");
            }
            let file = Item::new(luna_data::Value::Table(file));
            let (path, id) = database::save_entity(app, &d, &path, file, None, None, false)?;
            let asset = database::load_asset(&mut app.registry, id, &path).map_err(CapError::Failed)?;
            let from = tree(&app.registry, entity);
            let to = tree(&app.registry, asset);
            let map = from.iter().copied().zip(to).collect();
            let top = app.registry.ancestors(entity).last().unwrap_or(entity);
            let rest: Vec<Entity> = tree(&app.registry, top)
                .into_iter()
                .filter(|e| !from.contains(e))
                .collect();
            asset_ref::remap(&mut app.registry, &rest, &map);
            app.registry.despawn(entity);
            // An import's part stays replaced by the file at every import after this one.
            if let Some((source, part)) = part {
                let file = description_path(&source);
                let text = String::from_utf8_lossy(&database::read(&root_dir, &file)?).into_owned();
                let to = Reference::asset(&path, luna_data::AssetId::from_bits(id), None)
                    .map_err(CapError::InvalidArgs)?
                    .to_string();
                let text = crate::text::part_use_section(&text, &part, &to)
                    .map_err(|e| CapError::InvalidArgs(format!("{file}:{e}")))?;
                database::write(&root_dir, &file, text.as_bytes())?;
                crate::import::import(&mut app.registry, &d, &source, None, None, false)?;
            }
            Ok(json!({ "path": path, "id": id_text(id), "asset": asset.to_bits() }))
        },
    )
}

/// The source path of the import `e` is a part of, and the part's path below the import.
fn import_part(registry: &Registry, e: Entity) -> Option<(String, String)> {
    let name = |e| {
        Some(
            registry
                .symbol_name(Symbol(registry.get::<Name>(e)?.name))?
                .to_string(),
        )
    };
    let mut path = vec![name(e)?];
    for a in registry.ancestors(e) {
        let kind = registry
            .get::<Asset>(a)
            .and_then(|x| registry.symbol_name(Symbol(x.kind)));
        if kind == Some("import") {
            path.reverse();
            let source = database::asset_path(registry, registry.get::<AssetId>(a)?.id)?;
            return Some((source, path.join("/")));
        }
        path.push(name(a)?);
    }
    None
}

/// The entity the `asset.create` example extracts: the second of the scene the module's tests
/// load into a fresh App.
const EXAMPLE_ENTITY: u64 = 4294967299;
