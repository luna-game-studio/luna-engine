use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, atomic::AtomicU64};

use luna_ecs::{ChannelId, Component, EventCursor, Registry, Schedule, SystemId};
use serde_json::Value;

use crate::api::ApiBroker;
use crate::core_module::{CORE, CoreModule};
use crate::docs::{DocStore, Text};
use crate::hot::{HotModule, Source};
use crate::module::{EnableHook, Foreign, names_match};
use crate::{
    Api, Build, CapError, CapabilityRegistry, Contract, Module, ModuleContext, ModuleError,
    ModuleExports, ModuleInfo, ModuleManifest, ModuleState, Plugin,
};

pub(crate) struct ModuleRecord {
    pub(crate) manifest: ModuleManifest,
    plugin: Option<String>,
    pub(crate) module: Box<dyn Module>,
    /// `Enabled`, `Disabled`, `Faulted` or `Suspended`; the core is `Enabled`.
    state: ModuleState,
    /// Modules that must be enabled first: its `requires` and the providers of the APIs it uses.
    pub(crate) deps: Vec<String>,
    /// The components, channels and blobs its loads registered first.
    pub(crate) owned: Contract,
    /// The singletons its loads created first.
    pub(crate) singletons: Vec<String>,
    /// Systems registered by the module's last `load`.
    pub(crate) systems: Vec<(SystemId, String)>,
    /// What its last `load` asked to hear of modules being enabled.
    hooks: Vec<EnableHook>,
}

impl ModuleRecord {
    fn owned_contract(&self) -> Contract {
        let mut owned = self.owned.clone();
        if self.manifest.name == CORE {
            // What every Registry registers before any module loads belongs to the core.
            let w = Registry::new();
            let new = |have: &[String], n: &str| !have.iter().any(|h| h == n);
            for (_, d) in w.components() {
                if new(&owned.components, &d.name) {
                    owned.components.push(d.name.clone());
                }
            }
            let ids = (0..).map_while(|i| w.channel_desc(ChannelId(i)));
            for d in ids {
                if new(&owned.channels, &d.record.name) {
                    owned.channels.push(d.record.name.clone());
                }
            }
        }
        owned
    }

    pub(crate) fn exports(
        &self,
        apis: &ApiBroker,
        caps: &CapabilityRegistry,
        docs: &DocStore,
    ) -> ModuleExports {
        ModuleExports {
            manifest: self.manifest.clone(),
            owned: self.owned_contract(),
            apis: apis.descriptions(&self.manifest.name),
            strings: self.module.strings(),
            capabilities: caps.of_module(&self.manifest.name).cloned().collect(),
            docs: docs
                .home(&self.manifest.name)
                .or(self.manifest.docs.clone()),
            component_docs: docs.components(&self.manifest.name),
        }
    }
}

/// A running game: the Registry, its Schedule, the modules and the capability catalog. Systems
/// run only as part of a module: the schedule is reached through [`ModuleContext`].
pub struct App {
    pub registry: Registry,
    pub(crate) schedule: Schedule,
    /// In dependency order: every module comes after the modules it depends on.
    pub(crate) modules: Vec<ModuleRecord>,
    pub(crate) capabilities: CapabilityRegistry,
    pub(crate) apis: ApiBroker,
    pub(crate) docs: DocStore,
    /// Where the invoke boundary stopped reading queued invocations.
    pub(crate) requests: EventCursor,
    pub(crate) invoke_origin: Option<String>,
    _invoke_tags: Arc<AtomicU64>,
    /// The allowed areas of each sandboxed caller in the current capability call stack.
    sandbox_invocations: Vec<Vec<String>>,
    eval_depth: u8,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

/// The text of a caught panic.
fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    let text = p.downcast_ref::<&str>().map(|s| s.to_string());
    text.or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without a message".into())
}

/// How many components, channels and blobs `registry` has registered.
pub(crate) fn registered(registry: &Registry) -> [usize; 3] {
    let channels = (0..).take_while(|&i| registry.channel_desc(ChannelId(i)).is_some());
    [
        registry.components().count(),
        channels.count(),
        registry.blob_names().count(),
    ]
}

/// Whether this host speaks ABI `abi` (`major.minor`): the same major, a minor at most its own.
fn speaks(abi: &str) -> bool {
    let parsed = abi
        .split_once('.')
        .and_then(|(major, minor)| Some((major.parse::<u32>().ok()?, minor.parse::<u32>().ok()?)));
    parsed.is_some_and(|(major, minor)| {
        major == luna_abi::ABI_VERSION && minor <= luna_abi::ABI_MINOR
    })
}

/// The names registered after `before` was taken with [`registered`].
fn registered_since(registry: &Registry, [c, ch, b]: [usize; 3]) -> Contract {
    let channels = (ch as u32..).map_while(|i| registry.channel_desc(ChannelId(i)));
    Contract {
        components: registry
            .components()
            .skip(c)
            .map(|(_, d)| d.name.clone())
            .collect(),
        channels: channels.map(|d| d.record.name.clone()).collect(),
        blobs: registry
            .blob_names()
            .skip(b)
            .map(|(_, n)| n.to_string())
            .collect(),
    }
}

impl App {
    pub fn new() -> Self {
        let mut app = App {
            registry: Registry::new(),
            schedule: Schedule::new(),
            modules: Vec::new(),
            capabilities: CapabilityRegistry::default(),
            apis: ApiBroker::default(),
            docs: DocStore::default(),
            requests: EventCursor {
                channel: ChannelId(0),
                next: 0,
            },
            invoke_origin: None,
            _invoke_tags: crate::invoke::tags(),
            sandbox_invocations: Vec::new(),
            eval_depth: 0,
        };
        app.apis.publish(&app.registry);
        crate::invoke::TAGS.set(&app.registry, &app._invoke_tags);
        app.add_module(CoreModule)
            .expect("the core module always loads");
        let requests = app.registry.channel_id(crate::InvokeRequest::NAME).unwrap();
        app.requests = app.registry.channel_cursor(requests);
        app
    }

    /// Runs the schedule once, then unloads modules whose code faulted during it (a panic, a
    /// failing hot module, an access violation in debug builds) and suspends their dependents,
    /// then runs the invoke boundary: the invocations queued during the frame, in order.
    /// A module's systems after its fault are skipped; everyone else's run.
    pub fn update(&mut self) {
        self.publish_catalog_version();
        for m in &mut self.modules {
            if m.state == ModuleState::Enabled {
                m.module.begin_frame();
            }
        }
        self.schedule.run(&mut self.registry);
        self.unload_system_faults();
        self.run_invocations();
    }

    /// Runs `n` fixed steps now (the `Fixed` stage only, paused or not), then unloads modules
    /// that faulted during them, as [`App::update`] does.
    pub fn run_fixed(&mut self, n: u64) {
        self.schedule.run_fixed(&mut self.registry, n);
        self.unload_system_faults();
    }

    fn unload_system_faults(&mut self) {
        for (id, why) in self.schedule.take_faults() {
            let owner = self.modules.iter().position(|m| {
                m.state == ModuleState::Enabled && m.systems.iter().any(|(s, _)| *s == id)
            });
            if let Some(i) = owner {
                self.fault(i, &why);
            }
        }
        self.unload_faulted();
    }

    /// The module that registered system `id`, if a module did.
    pub fn system_module(&self, id: SystemId) -> Option<&str> {
        let m = self
            .modules
            .iter()
            .find(|m| m.systems.iter().any(|(s, _)| *s == id))?;
        Some(&m.manifest.name)
    }

    /// Unloads the enabled module at `i` as faulted and suspends its dependents. The core is
    /// never unloaded.
    fn fault(&mut self, i: usize, why: &str) {
        let name = &self.modules[i].manifest.name;
        if self.modules[i].state != ModuleState::Enabled || name == CORE {
            eprintln!("module `{name}` failed: {why}");
            return;
        }
        eprintln!("module `{name}` faulted and will be unloaded: {why}");
        self.unload_at(i, ModuleState::Faulted);
    }

    /// Unloads modules whose code reported a failure, or whose API entries panicked.
    fn unload_faulted(&mut self) {
        for i in 0..self.modules.len() {
            if self.modules[i].state == ModuleState::Enabled && self.modules[i].module.faulted() {
                self.fault(i, "its code failed");
            }
        }
        for module in self.apis.panicked() {
            if let Ok(i) = self.index(&module) {
                self.fault(i, "an API entry it provides panicked");
            }
        }
    }

    /// Loads a hot module from a native shared library (`.so`, `.dll`, `.dylib`) and enables it;
    /// returns its name. Its manifest is the `luna.module` in the library's directory, resolved
    /// before any of its code loads. Without one the module is named after the library's stem
    /// (`libfoo.so` is `foo`), at version `0.0.0`, with no requirements, APIs or grants. A
    /// module that fails to load is not registered. The web build refuses every file: it links
    /// source modules statically and extends further through scripts.
    pub fn load_hot_module(&mut self, path: impl AsRef<Path>) -> Result<String, ModuleError> {
        let path = path.as_ref();
        if cfg!(target_arch = "wasm32") {
            return Err(web_refuses(path));
        }
        let dir = path.parent().unwrap_or(Path::new(""));
        let file = dir.join("luna.module");
        let manifest = match std::fs::read_to_string(&file) {
            Ok(text) => ModuleManifest::from_text(&text, &self.tags())
                .map_err(|e| ModuleError::Failed(format!("{}:{e}", file.display())))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                ModuleManifest::new(stem.strip_prefix("lib").unwrap_or(&stem), "0.0.0")
            }
            Err(e) => {
                let why = format!("cannot read {}: {e}", file.display());
                return Err(ModuleError::Failed(why));
            }
        };
        self.load_hot_module_with(path, manifest, dir)
    }

    /// [`App::load_hot_module`] of the library at `path` with `manifest` instead of the
    /// `luna.module` beside it, its relative paths (`docs`) from directory `dir`: a module crate
    /// a project builds elsewhere than its manifest.
    pub fn load_hot_module_with(
        &mut self,
        path: impl AsRef<Path>,
        mut manifest: ModuleManifest,
        dir: &Path,
    ) -> Result<String, ModuleError> {
        let path = path.as_ref();
        if cfg!(target_arch = "wasm32") {
            return Err(web_refuses(path));
        }
        if let Some(docs) = &manifest.docs {
            manifest.docs = Some(dir.join(docs).display().to_string());
        }
        manifest.build = Build::Native;
        self.add_hot(manifest, Source::File(path.to_path_buf()))
    }

    /// Adds a module crate linked into the binary (its `luna_module!`'s `linked()`) and enables
    /// it; returns its name. It is resolved from its manifest, the JSON form its build script
    /// wrote, like a loaded hot module and runs through the same host and checks, without
    /// loading a library; its `build` is `linked`. A reload runs its load again on the same
    /// code. A module that fails to load is not registered.
    pub fn add_linked_module(
        &mut self,
        linked: crate::LinkedModule,
    ) -> Result<String, ModuleError> {
        let mut manifest = ModuleManifest::from_json(linked.manifest, &self.tags())
            .map_err(|e| ModuleError::Failed(format!("a linked module's manifest: {e}")))?;
        manifest.build = Build::Linked;
        self.add_hot(manifest, Source::Linked(linked))
    }

    /// Adds linked modules in order, as [`App::add_linked_module`]; stops at the first that
    /// fails. An App's web build lists its source modules here, dependencies first.
    pub fn add_linked_modules(
        &mut self,
        linked: &[crate::LinkedModule],
    ) -> Result<(), ModuleError> {
        linked
            .iter()
            .try_for_each(|l| self.add_linked_module(*l).map(drop))
    }

    fn add_hot(&mut self, manifest: ModuleManifest, source: Source) -> Result<String, ModuleError> {
        let name = manifest.name.clone();
        let r = self.add_module(HotModule::new(manifest, source));
        if let Err(e) = &r
            && !matches!(e, ModuleError::Duplicate(_))
            && let Ok(i) = self.index(&name)
        {
            self.modules.remove(i);
        }
        r.map(|()| name)
    }

    /// Removes the module's systems and capabilities and runs its unload; a hot module's code
    /// is closed. Registry data stays. The module stays registered, so it can be reloaded.
    pub fn unload_module(&mut self, name: &str) -> Result<(), ModuleError> {
        self.disable_module(name)
    }

    /// Unloads the module and loads it again; a hot module loads its file again, picking up
    /// new code. Its dependents are suspended meanwhile and loaded again after it. Components
    /// re-bind by name; a component the module owns whose layout changed migrates by field name.
    /// If loading fails (e.g. the layout of a component it does not own changed) the module stays
    /// unloaded and the error is returned.
    pub fn reload_module(&mut self, name: &str) -> Result<(), ModuleError> {
        self.disable_module(name)?;
        self.enable_module(name)
    }

    /// Registers a module and enables it.
    pub fn add_module(&mut self, module: impl Module) -> Result<(), ModuleError> {
        self.register(None, vec![Box::new(module)])
    }

    /// Registers the plugin's modules and enables them in dependency order.
    pub fn add_plugin(&mut self, plugin: Plugin) -> Result<(), ModuleError> {
        self.register(Some(plugin.name), plugin.modules)
    }

    /// Resolves the manifests before any module code runs: duplicate names, missing modules,
    /// versions outside the required ranges, used APIs nobody provides and cycles register
    /// nothing. A module that fails to enable stops there: modules enabled so far stay enabled,
    /// the rest stay registered but disabled.
    fn register(
        &mut self,
        plugin: Option<String>,
        modules: Vec<Box<dyn Module>>,
    ) -> Result<(), ModuleError> {
        let mut pending: Vec<ModuleRecord> = modules
            .into_iter()
            .map(|module| ModuleRecord {
                manifest: module.manifest(),
                plugin: plugin.clone(),
                module,
                state: ModuleState::Disabled,
                deps: Vec::new(),
                owned: Contract::default(),
                singletons: Vec::new(),
                systems: Vec::new(),
                hooks: Vec::new(),
            })
            .collect();
        for (i, rec) in pending.iter().enumerate() {
            let name = &rec.manifest.name;
            if rec.manifest.tooling && rec.manifest.build == Build::Static {
                return Err(ModuleError::Denied(format!(
                    "static module `{name}` cannot be a tooling module"
                )));
            }
            if cfg!(target_arch = "wasm32") && rec.manifest.tooling {
                return Err(ModuleError::Denied(format!(
                    "tooling module `{name}` requires a native App"
                )));
            }
            if self.index(name).is_ok() || pending[..i].iter().any(|p| p.manifest.name == *name) {
                return Err(ModuleError::Duplicate(name.clone()));
            }
        }
        for i in 0..pending.len() {
            pending[i].deps = self.resolve(&pending, &pending[i].manifest)?;
        }
        let start = self.modules.len();
        while !pending.is_empty() {
            let Some(i) = pending
                .iter()
                .position(|r| r.deps.iter().all(|d| self.index(d).is_ok()))
            else {
                self.modules.truncate(start);
                return Err(ModuleError::DependencyCycle(
                    pending.into_iter().map(|r| r.manifest.name).collect(),
                ));
            };
            self.modules.push(pending.remove(i));
        }
        let names: Vec<String> = self.modules[start..]
            .iter()
            .map(|r| r.manifest.name.clone())
            .collect();
        names.iter().try_for_each(|n| self.enable_module(n))
    }

    /// Checks `m`'s requirements and used APIs against the registered and `pending` manifests;
    /// returns the modules it depends on.
    fn resolve(
        &self,
        pending: &[ModuleRecord],
        m: &ModuleManifest,
    ) -> Result<Vec<String>, ModuleError> {
        let known = || self.modules.iter().chain(pending).map(|r| &r.manifest);
        if let Some(abi) = m.abi.as_ref().filter(|a| !speaks(a)) {
            return Err(ModuleError::Abi {
                module: m.name.clone(),
                abi: abi.clone(),
            });
        }
        let mut deps = Vec::new();
        for (name, required) in &m.requires {
            let Some(dep) = known().find(|d| d.name == *name) else {
                return Err(ModuleError::MissingDependency {
                    module: m.name.clone(),
                    dependency: name.clone(),
                });
            };
            let range = semver::VersionReq::parse(required);
            let version = semver::Version::parse(&dep.version);
            if !matches!((range, version), (Ok(r), Ok(v)) if r.matches(&v)) {
                return Err(ModuleError::Version {
                    module: m.name.clone(),
                    dependency: name.clone(),
                    required: required.clone(),
                    found: dep.version.clone(),
                });
            }
            deps.push(name.clone());
        }
        for (api, &minor) in &m.uses.apis {
            let provides =
                |d: &ModuleManifest| d.provides.apis.get(api).is_some_and(|&p| p >= minor);
            let Some(provider) = known().find(|d| provides(d)) else {
                return Err(ModuleError::MissingApi {
                    module: m.name.clone(),
                    api: api.clone(),
                    minor,
                });
            };
            deps.push(provider.name.clone());
        }
        Ok(deps)
    }

    fn index(&self, name: &str) -> Result<usize, ModuleError> {
        self.modules
            .iter()
            .position(|m| m.manifest.name == name)
            .ok_or_else(|| ModuleError::Unknown(name.to_string()))
    }

    /// What module `i`'s reference docs are joined with besides its components and channels,
    /// and its capabilities' and singletons' entries.
    fn declared(&self, i: usize) -> crate::docs::Declared {
        let rec = &self.modules[i];
        let name = &rec.manifest.name;
        let apis = self.apis.descriptions(name);
        let outputs = apis.iter().flat_map(|d| {
            let functions = d["functions"].as_array().into_iter().flatten();
            functions.filter_map(|f| f["output"]["name"].as_str())
        });
        let w = &self.registry;
        let components = outputs.filter(|n| w.component_id_by_name(n).is_some());
        let components = components.map(str::to_string).collect();
        let mut generated: Vec<crate::DocEntry> = (self.capabilities.of_module(name))
            .map(crate::docs::capability_entry)
            .collect();
        let mut singletons = rec.singletons.clone();
        if name == CORE {
            // What every Registry makes before any module loads belongs to the core, and so
            // does its own singleton, made when the schedule or an invoke first needs it.
            singletons.extend(Registry::new().singletons().map(|(n, _)| n.to_string()));
            singletons.push(CORE.to_string());
            singletons.dedup();
        }
        for s in singletons {
            let e = w.find_singleton(&s);
            let held = e
                .into_iter()
                .flat_map(|e| w.components().filter(move |(c, _)| w.has(e, *c)));
            let held = held.map(|(_, d)| d.name.clone()).collect();
            let blobs = e.into_iter().flat_map(|e| w.blobs_of(e));
            let blobs: Vec<String> = blobs
                .filter_map(|(id, _)| w.blob_name(id).map(str::to_string))
                .collect();
            generated.push(crate::docs::singleton_entry(&s, name, held, &blobs));
        }
        let home = rec.manifest.docs.as_deref();
        crate::docs::Declared {
            apis,
            components,
            generated,
            home: home.map(|d| d.trim_end_matches('/').to_string()),
            ..Default::default()
        }
    }

    /// The components and channels of other modules that module `i`'s grants do not open.
    fn foreign(&self, i: usize) -> Option<Foreign> {
        let rec = &self.modules[i];
        if !rec.module.sandboxed() {
            return None;
        }
        let grants = &rec.manifest.grants;
        let mut f = Foreign::default();
        let others = self.modules.iter().enumerate();
        for (_, rec) in others.filter(|(j, _)| *j != i) {
            let owner = &rec.manifest.name;
            if !grants.registry_write.contains(owner) {
                let gpu = &rec.manifest.open_to_gpu;
                let opened = |n: &&String| grants.gpu && gpu.iter().any(|l| names_match(l, n));
                let ids = rec.owned.components.iter().filter(|n| !opened(n));
                let ids = ids.filter_map(|n| self.registry.component_id_by_name(n));
                f.components.extend(ids.map(|id| (id, owner.clone())));
            }
            let channels = rec
                .owned
                .channels
                .iter()
                .filter(|n| !grants.send.contains(n));
            let ids = channels.filter_map(|n| self.registry.channel_id(n));
            f.channels.extend(ids.map(|id| (id, owner.clone())));
        }
        Some(f)
    }

    fn is_enabled(&self, name: &str) -> bool {
        self.modules
            .iter()
            .any(|m| m.state == ModuleState::Enabled && m.manifest.name == name)
    }

    /// Runs the module's `load`, then loads the modules suspended for want of it. Does nothing
    /// if it is already enabled. If `load` fails, whatever it registered is removed again and the
    /// module stays unloaded.
    pub fn enable_module(&mut self, name: &str) -> Result<(), ModuleError> {
        let i = self.index(name)?;
        self.load_at(i)?;
        for j in i + 1..self.modules.len() {
            let rec = &self.modules[j];
            if rec.state == ModuleState::Suspended
                && rec.deps.iter().all(|d| self.is_enabled(d))
                && let Err(e) = self.load_at(j)
            {
                let name = &self.modules[j].manifest.name;
                eprintln!("module `{name}` stays suspended: {e}");
            }
        }
        Ok(())
    }

    fn load_at(&mut self, i: usize) -> Result<(), ModuleError> {
        let rec = &self.modules[i];
        if rec.state == ModuleState::Enabled {
            return Ok(());
        }
        if let Some(dep) = rec.deps.iter().find(|d| !self.is_enabled(d)) {
            return Err(ModuleError::MissingDependency {
                module: rec.manifest.name.clone(),
                dependency: dep.clone(),
            });
        }
        let before = registered(&self.registry);
        let singletons: Vec<String> = self.registry.singletons().map(|(n, _)| n.into()).collect();
        let foreign = self.foreign(i);
        let (earlier, rest) = self.modules.split_at_mut(i);
        let rec = &mut rest[0];
        let mut ctx = ModuleContext {
            registry: &mut self.registry,
            schedule: &mut self.schedule,
            caps: &mut self.capabilities,
            manifest: &rec.manifest,
            rank: i as u32,
            systems: Vec::new(),
            apis: &mut self.apis,
            foreign,
            deps: &rec.deps,
            earlier,
            hooks: Vec::new(),
            docs: &mut self.docs,
        };
        let loaded = rec.module.load(&mut ctx);
        rec.systems = ctx.systems;
        rec.hooks = ctx.hooks;
        let new = registered_since(&self.registry, before);
        rec.owned.components.extend(new.components);
        rec.owned.channels.extend(new.channels);
        rec.owned.blobs.extend(new.blobs);
        let made = self.registry.singletons().map(|(n, _)| n.to_string());
        let made: Vec<String> = made.filter(|n| !singletons.contains(n)).collect();
        rec.singletons.extend(made);
        if let Err(e) = loaded {
            self.remove_registrations(i);
            return Err(e);
        }
        let rec = &self.modules[i];
        let files: Vec<Text> = match (&rec.manifest.docs, rec.manifest.build) {
            (Some(dir), Build::Native | Build::Script) => crate::docs::dir_files(Path::new(dir)),
            _ => rec
                .module
                .docs()
                .into_iter()
                .map(|(p, t)| Text::Embedded(p, t))
                .collect(),
        };
        let declared = self.declared(i);
        let rec = &self.modules[i];
        self.docs
            .insert(&rec.manifest.name, files, &self.registry, declared);
        self.modules[i].state = ModuleState::Enabled;
        self.announce(i);
        Ok(())
    }

    /// Runs the enable hooks that hear of module `i` just enabled: every enabled module's for
    /// it, and its own for every enabled module.
    fn announce(&mut self, i: usize) {
        let enabled: Vec<usize> = (0..self.modules.len())
            .filter(|&j| self.modules[j].state == ModuleState::Enabled)
            .collect();
        for &k in &enabled {
            if self.modules[k].hooks.is_empty() {
                continue;
            }
            let mut hooks = std::mem::take(&mut self.modules[k].hooks);
            let heard = if k == i { &enabled[..] } else { &[i][..] };
            for &j in heard {
                let exports = self.modules[j].exports(&self.apis, &self.capabilities, &self.docs);
                for hook in &mut hooks {
                    hook(&mut self.registry, &exports);
                }
            }
            self.modules[k].hooks = hooks;
        }
    }

    /// The active feature tags: the built-in ones, then those added with [`App::add_tags`].
    /// Manifests, import descriptions, presets and the project's sections follow them.
    pub fn tags(&self) -> Vec<String> {
        crate::tags(&self.registry)
    }

    /// Adds feature tags (a project's `tags`) to the active ones, for files read from now on.
    pub fn add_tags(&mut self, tags: &[&str]) {
        let mut set = self.tags();
        set.extend(tags.iter().map(|t| t.to_string()));
        crate::set_tags(&mut self.registry, &set);
    }

    /// Reads static modules' doc files from `root` (their paths are relative to it) instead of
    /// the embedded copies, falling back to those for files it lacks; `None` uses only the
    /// embedded copies.
    pub fn set_docs_root(&mut self, root: Option<std::path::PathBuf>) {
        self.docs.set_root(root);
    }

    /// Takes a packed project's Markdown entries from its pack: `(module, JSON)` pairs, each the
    /// JSON list of the module's entries the pack holds as `docs/<module>.json`. Modules' Markdown
    /// files are not read from then on, as the browser has none.
    pub fn set_pack_docs(&mut self, operations: impl IntoIterator<Item = (String, String)>) {
        self.docs.set_packed(operations.into_iter().collect());
    }

    /// The entries of every enabled module read from Markdown, in English, by module: its
    /// operations, and its reference docs joined with their declarations (components, channels,
    /// API entries, host and C functions). What a pack ships; capabilities and singletons are
    /// generated wherever the module runs.
    pub fn markdown_entries(&mut self) -> Vec<(String, Vec<crate::DocEntry>)> {
        let modules = self.docs.modules();
        let entries = modules.filter(|(_, d)| d.enabled).map(|(m, d)| {
            let generated = ["capability", "singleton"];
            let list = (d.entries.iter()).filter(|e| !generated.contains(&e.kind.as_str()));
            (m.to_string(), list.cloned().collect::<Vec<_>>())
        });
        entries.filter(|(_, list)| !list.is_empty()).collect()
    }

    /// The translations into `lang` of every enabled module, by module, whatever file each came
    /// from: what a pack ships, as a JSON object keyed by entry id holding each translation's
    /// text under its keys (`summary`, `keywords`, `goal`, `steps`, `details`,
    /// `fields.<name>`, `examples.<n>.title`) and its `source`.
    pub fn translations(&mut self, lang: &str) -> Vec<(String, serde_json::Value)> {
        let modules = self.docs.modules();
        let tables = modules.filter(|(_, d)| d.enabled).map(|(m, d)| {
            let own = d.translations.iter().filter(|t| t.lang == lang);
            let table = own.map(|t| (t.entry.id.clone(), crate::docs::table(t)));
            (m.to_string(), table.collect::<serde_json::Map<_, _>>())
        });
        let tables = tables.filter(|(_, table)| !table.is_empty());
        tables
            .map(|(m, t)| (m, serde_json::Value::Object(t)))
            .collect()
    }

    /// Runs `f` with the context of an enabled module, as during its `load`: what `f` registers is
    /// owned by the module and removed when it is disabled.
    pub fn with_module<R>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut ModuleContext) -> R,
    ) -> Result<R, ModuleError> {
        let i = self.index(name)?;
        if self.modules[i].state != ModuleState::Enabled {
            return Err(ModuleError::Failed(format!(
                "module `{name}` is not enabled"
            )));
        }
        let before = registered(&self.registry);
        let caps = self.capabilities.version();
        let foreign = self.foreign(i);
        let (earlier, rest) = self.modules.split_at_mut(i);
        let rec = &mut rest[0];
        let mut ctx = ModuleContext {
            registry: &mut self.registry,
            schedule: &mut self.schedule,
            caps: &mut self.capabilities,
            manifest: &rec.manifest,
            rank: i as u32,
            systems: Vec::new(),
            apis: &mut self.apis,
            foreign,
            deps: &rec.deps,
            earlier,
            hooks: Vec::new(),
            docs: &mut self.docs,
        };
        let r = f(&mut ctx);
        rec.systems.extend(ctx.systems);
        rec.hooks.extend(ctx.hooks);
        let new = registered_since(&self.registry, before);
        let documented = !new.components.is_empty() || !new.channels.is_empty();
        rec.owned.components.extend(new.components);
        rec.owned.channels.extend(new.channels);
        rec.owned.blobs.extend(new.blobs);
        // What it registers now may be what its reference files document, or a capability.
        if documented || self.capabilities.version() != caps {
            let declared = self.declared(i);
            self.docs.declare(name, &self.registry, declared);
        }
        Ok(r)
    }

    /// Removes a system from the schedule and from the module that owns it.
    pub fn remove_system(&mut self, id: SystemId) -> bool {
        for rec in &mut self.modules {
            rec.systems.retain(|(s, _)| *s != id);
        }
        self.schedule.remove_system(id)
    }

    fn remove_registrations(&mut self, i: usize) {
        let rec = &mut self.modules[i];
        rec.hooks.clear();
        for (id, _) in rec.systems.drain(..) {
            self.schedule.remove_system(id);
        }
        self.capabilities.remove_module(&rec.manifest.name);
        self.apis.remove_module(&rec.manifest.name);
    }

    /// Unloads the module (removes its systems and capabilities, then runs its `unload`); its
    /// enabled dependents are suspended first, in reverse dependency order. Registry data stays,
    /// and so do its docs, served with `enabled: false`.
    /// Disabling a suspended module keeps it unloaded when its dependencies come back.
    pub fn disable_module(&mut self, name: &str) -> Result<(), ModuleError> {
        let i = self.index(name)?;
        if self.modules[i].manifest.name == CORE {
            return Err(ModuleError::Core(name.to_string()));
        }
        match self.modules[i].state {
            ModuleState::Enabled => self.unload_at(i, ModuleState::Disabled),
            ModuleState::Suspended => self.modules[i].state = ModuleState::Disabled,
            _ => {}
        }
        Ok(())
    }

    /// Suspends the enabled modules that depend on module `i`, directly or not, then unloads
    /// it into `state`.
    fn unload_at(&mut self, i: usize, state: ModuleState) {
        let mut down = vec![self.modules[i].manifest.name.clone()];
        let mut dependents = Vec::new();
        for j in i + 1..self.modules.len() {
            let rec = &self.modules[j];
            if rec.state == ModuleState::Enabled && rec.deps.iter().any(|d| down.contains(d)) {
                down.push(rec.manifest.name.clone());
                dependents.push(j);
            }
        }
        for j in dependents.into_iter().rev() {
            self.unload_one(j, ModuleState::Suspended);
        }
        self.unload_one(i, state);
    }

    fn unload_one(&mut self, i: usize, state: ModuleState) {
        self.remove_registrations(i);
        let rec = &mut self.modules[i];
        self.docs.disable(&rec.manifest.name);
        self.docs.drop_served_by(&rec.manifest.name);
        let cleanup = rec.module.unload_invocations(&self.registry);
        rec.module.unload(&mut self.registry);
        rec.state = state;
        if !cleanup.is_empty() {
            let module = rec.manifest.name.clone();
            for (id, args) in cleanup {
                if let Err(why) = self.invoke_from(&id, args, Some(module.clone()), true) {
                    eprintln!("module `{module}` unload invoking `{id}` failed: {why}");
                }
            }
        }
    }

    fn plugin_modules(&self, plugin: &str) -> Result<Vec<String>, ModuleError> {
        let names: Vec<String> = self
            .modules
            .iter()
            .filter(|m| m.plugin.as_deref() == Some(plugin))
            .map(|m| m.manifest.name.clone())
            .collect();
        if names.is_empty() {
            return Err(ModuleError::UnknownPlugin(plugin.to_string()));
        }
        Ok(names)
    }

    /// Enables the plugin's modules in dependency order.
    pub fn enable_plugin(&mut self, plugin: &str) -> Result<(), ModuleError> {
        self.plugin_modules(plugin)?
            .iter()
            .try_for_each(|n| self.enable_module(n))
    }

    /// Disables the plugin's modules in reverse dependency order; modules outside it that
    /// depend on them are suspended.
    pub fn disable_plugin(&mut self, plugin: &str) -> Result<(), ModuleError> {
        let names = self.plugin_modules(plugin)?;
        names.iter().rev().try_for_each(|n| self.disable_module(n))
    }

    pub fn module_state(&self, name: &str) -> Option<ModuleState> {
        self.module(name).map(|m| m.state)
    }

    /// All registered modules in dependency order.
    pub fn modules(&self) -> Vec<ModuleInfo> {
        self.modules.iter().map(|m| self.info(m)).collect()
    }

    pub fn module(&self, name: &str) -> Option<ModuleInfo> {
        Some(self.info(&self.modules[self.index(name).ok()?]))
    }

    fn info(&self, m: &ModuleRecord) -> ModuleInfo {
        ModuleInfo {
            manifest: m.manifest.clone(),
            plugin: m.plugin.clone(),
            state: if m.manifest.name == CORE {
                ModuleState::Core
            } else {
                m.state
            },
            systems: m.systems.iter().map(|(_, n)| n.clone()).collect(),
            capabilities: self
                .capabilities
                .of_module(&m.manifest.name)
                .map(|d| d.id.clone())
                .collect(),
            owned: m.owned.clone(),
        }
    }

    /// What module `name` offers the modules that depend on it.
    pub fn exports(&self, name: &str) -> Option<ModuleExports> {
        let rec = &self.modules[self.index(name).ok()?];
        Some(rec.exports(&self.apis, &self.capabilities, &self.docs))
    }

    /// The types a module owns and the API tables it currently provides.
    pub fn contract_exports(&self, name: &str) -> Option<(Contract, Vec<Api>)> {
        let rec = &self.modules[self.index(name).ok()?];
        Some((rec.owned_contract(), self.apis.tables_of(name)))
    }

    /// The enabled provider of API table `name`, for calls from outside any module (C).
    pub fn api(&self, name: &str) -> Option<Api> {
        self.apis.get(name, 0)
    }

    pub fn capabilities(&self) -> &CapabilityRegistry {
        &self.capabilities
    }

    /// Bumped whenever a capability is registered or removed.
    pub fn catalog_version(&self) -> u64 {
        self.capabilities.version()
    }

    /// `{version, capabilities: [descriptor]}`.
    pub fn catalog_json(&self) -> Value {
        self.capabilities.to_json()
    }

    /// [`App::invoke`] for a script: the result without what only the host may see (see
    /// [`ModuleContext::script_view`](crate::ModuleContext::script_view)).
    pub fn invoke_for_scripts(&mut self, id: &str, args: Value) -> Result<Value, CapError> {
        self.invoke_from_script(id, args, None)
            .map_err(CapError::without_invocation_context)
    }

    /// A sandboxed script's call. Its granted areas apply to every capability on the stack.
    /// The invoke request channel stays blocked through the call and its cleanup.
    pub fn invoke_for_sandboxed_script(
        &mut self,
        id: &str,
        args: Value,
        areas: &[String],
    ) -> Result<Value, CapError> {
        self.invoke_from_script(id, args, Some(areas))
            .map_err(CapError::without_invocation_context)
    }

    /// Keeps information about a refusal before entering the handler for the script host.
    #[doc(hidden)]
    pub fn invoke_from_script(
        &mut self,
        id: &str,
        args: Value,
        areas: Option<&[String]>,
    ) -> Result<Value, CapError> {
        let invoke = |app: &mut App| {
            let mut result = app.invoke_with_grants(id, args, areas, false);
            app.capabilities.for_scripts(id, &mut result);
            result
        };
        if areas.is_none() {
            return invoke(self);
        }
        let previous = self
            .registry
            .replace_blocked_event_channel(Some(self.requests.channel));
        let result = catch_unwind(AssertUnwindSafe(|| invoke(self)));
        self.registry.replace_blocked_event_channel(previous);
        result.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }

    /// Runs the capability `id` with JSON arguments. A handler that panics faults its module
    /// and returns [`CapError::Panic`]; an error it returns does not.
    pub fn invoke(&mut self, id: &str, args: Value) -> Result<Value, CapError> {
        self.invoke_with_grants(id, args, None, false)
            .map_err(CapError::without_invocation_context)
    }

    pub(crate) fn invoke_with_grants(
        &mut self,
        id: &str,
        args: Value,
        areas: Option<&[String]>,
        from_unload: bool,
    ) -> Result<Value, CapError> {
        let target = self.capabilities.handler(id);
        let canonical = target.as_ref().map_or(id, |(d, _)| d.id.as_str());
        let is_eval = canonical == "script.eval";
        let denied = |reason| CapError::InvocationRefused(Box::new(CapError::Denied(reason)));
        if is_eval {
            if areas.is_some() || !self.sandbox_invocations.is_empty() {
                return Err(denied(
                    "a sandboxed module may not invoke `script.eval`".into(),
                ));
            }
            // Run an unload's cleanup while its dependencies still serve capabilities.
            if self.eval_depth != 0 && !(from_unload && self.eval_depth == 1) {
                return Err(denied("script.eval does not invoke `script.eval`".into()));
            }
        }
        let area = canonical.split('.').next().unwrap_or(canonical);
        let mut grants = self
            .sandbox_invocations
            .iter()
            .map(Vec::as_slice)
            .chain(areas);
        if grants.any(|granted| !granted.iter().any(|a| a == area)) {
            return Err(denied(format!(
                "invokes `{canonical}`, whose area `{area}` a sandboxed caller's grants.invoke does not list"
            )));
        }
        let Some((desc, handler)) = target else {
            return Err(CapError::Unknown {
                id: id.to_string(),
                suggestions: self.capabilities.closest(id, 3),
            });
        };
        let owner = desc.module.clone();
        // One tick for every write of the invocation, unless it runs inside a system's run.
        let outer = self.registry.in_run();
        if !outer {
            self.registry.begin_run();
        }
        let sandbox_depth = self.sandbox_invocations.len();
        if let Some(areas) = areas {
            self.sandbox_invocations.push(areas.to_vec());
        }
        let eval_depth = self.eval_depth;
        self.eval_depth += u8::from(is_eval);
        let r = catch_unwind(AssertUnwindSafe(|| handler(self, args)));
        self.eval_depth = eval_depth;
        self.sandbox_invocations.truncate(sandbox_depth);
        if !outer {
            self.registry.end_run();
        }
        let r = r.unwrap_or_else(|p| {
            let why = format!("capability `{id}` panicked: {}", panic_text(&*p));
            if let Ok(i) = self.index(&owner) {
                self.fault(i, &why);
            }
            Err(CapError::Panic(why))
        });
        self.unload_faulted();
        r
    }
}

/// The web build's refusal of the hot module library at `path`.
fn web_refuses(path: &Path) -> ModuleError {
    ModuleError::Failed(format!(
        "cannot load {}: the web build links source modules statically and extends further \
         through scripts",
        path.display()
    ))
}
