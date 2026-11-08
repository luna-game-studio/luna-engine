use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use luna_ecs::{ChannelId, Component, EventCursor, Schedule, SystemId, World};
use serde_json::Value;

use crate::api::ApiBroker;
use crate::core_module::{CORE, CoreModule};
use crate::hot::{HotModule, Source};
use crate::{
    Api, ApiRef, Build, CapError, CapabilityRegistry, Contract, Module, ModuleContext, ModuleError,
    ModuleInfo, ModuleManifest, ModuleState, Plugin,
};

pub(crate) struct ModuleRecord {
    pub(crate) manifest: ModuleManifest,
    plugin: Option<String>,
    module: Box<dyn Module>,
    /// `Enabled`, `Disabled`, `Faulted` or `Suspended`; the core is `Enabled`.
    state: ModuleState,
    /// Modules that must be enabled first: its `requires` and the providers of the APIs it uses.
    deps: Vec<String>,
    /// The components, channels and blobs its loads registered first.
    pub(crate) owned: Contract,
    /// Systems registered by the module's last `load`.
    pub(crate) systems: Vec<(SystemId, String)>,
}

impl ModuleRecord {
    /// Records the APIs a load provided and used that the manifest does not list (hot modules
    /// declare them while loading); the providers of used APIs become dependencies.
    fn absorb(&mut self, provided: Vec<ApiRef>, used: Vec<(ApiRef, String)>) {
        let m = &mut self.manifest;
        for api in provided {
            if !m.provides.apis.iter().any(|a| a.name == api.name) {
                m.provides.apis.push(api);
            }
        }
        for (api, provider) in used {
            if !m.uses.apis.iter().any(|a| a.name == api.name) {
                m.uses.apis.push(api);
            }
            if !self.deps.contains(&provider) {
                self.deps.push(provider);
            }
        }
    }
}

/// A running game: the World, its Schedule, the modules and the capability catalog. Systems
/// run only as part of a module: the schedule is reached through [`ModuleContext`].
pub struct App {
    pub world: World,
    pub(crate) schedule: Schedule,
    /// In dependency order: every module comes after the modules it depends on.
    pub(crate) modules: Vec<ModuleRecord>,
    capabilities: CapabilityRegistry,
    apis: ApiBroker,
    /// Where the invoke boundary stopped reading queued invocations.
    pub(crate) requests: EventCursor,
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

/// How many components, channels and blobs `world` has registered.
fn registered(world: &World) -> [usize; 3] {
    let channels = (0..).take_while(|&i| world.channel_desc(ChannelId(i)).is_some());
    [
        world.components().count(),
        channels.count(),
        world.blob_names().count(),
    ]
}

/// The names registered after `before` was taken with [`registered`].
fn registered_since(world: &World, [c, ch, b]: [usize; 3]) -> Contract {
    let channels = (ch as u32..).map_while(|i| world.channel_desc(ChannelId(i)));
    Contract {
        components: world
            .components()
            .skip(c)
            .map(|(_, d)| d.name.clone())
            .collect(),
        channels: channels.map(|d| d.record.name.clone()).collect(),
        blobs: world
            .blob_names()
            .skip(b)
            .map(|(_, n)| n.to_string())
            .collect(),
    }
}

impl App {
    pub fn new() -> Self {
        let mut app = App {
            world: World::new(),
            schedule: Schedule::new(),
            modules: Vec::new(),
            capabilities: CapabilityRegistry::default(),
            apis: ApiBroker::default(),
            requests: EventCursor {
                channel: ChannelId(0),
                next: 0,
            },
        };
        app.add_module(CoreModule)
            .expect("the core module always loads");
        let requests = app.world.channel_id(crate::InvokeRequest::NAME).unwrap();
        app.requests = app.world.channel_cursor(requests);
        app
    }

    /// Runs the schedule once, then unloads modules whose code faulted during it (a panic, a
    /// failing hot module, an access violation in debug builds) and suspends their dependents,
    /// then runs the invoke boundary: the invocations queued during the frame, in order.
    /// A module's systems after its fault are skipped; everyone else's run.
    pub fn update(&mut self) {
        self.publish_catalog_version();
        self.schedule.run(&mut self.world);
        self.unload_system_faults();
    }

    /// Runs `n` fixed steps now (the `Fixed` stage only, paused or not), then unloads modules
    /// that faulted during them, as [`App::update`] does.
    pub fn run_fixed(&mut self, n: u64) {
        self.schedule.run_fixed(&mut self.world, n);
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
        self.run_invocations();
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

    /// Unloads modules whose code reported a failure.
    fn unload_faulted(&mut self) {
        for i in 0..self.modules.len() {
            if self.modules[i].state == ModuleState::Enabled && self.modules[i].module.faulted() {
                self.fault(i, "its code failed");
            }
        }
    }

    /// Loads a hot module from a native dynamic library or a `.wasm` file and enables it.
    /// Its name is the file stem without a `lib` prefix (`libfoo.so` and `foo.wasm` are `foo`).
    /// A module that fails to load is not registered.
    pub fn load_hot_module(&mut self, path: impl AsRef<Path>) -> Result<String, ModuleError> {
        let path = path.as_ref();
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let name = stem.strip_prefix("lib").unwrap_or(&stem).to_string();
        let build = match path.extension() {
            Some(e) if e == "wasm" => Build::Wasm,
            _ => Build::Native,
        };
        self.add_hot(&name, Source::Path(path.to_path_buf()), build)?;
        Ok(name)
    }

    /// Loads a wasm hot module from its bytes under `name` and enables it.
    pub fn load_hot_module_wasm(&mut self, name: &str, bytes: Vec<u8>) -> Result<(), ModuleError> {
        self.add_hot(name, Source::Wasm(bytes), Build::Wasm)
    }

    fn add_hot(&mut self, name: &str, source: Source, build: Build) -> Result<(), ModuleError> {
        let r = self.add_module(HotModule::new(name.to_string(), source));
        if let Ok(i) = self.index(name) {
            match &r {
                Ok(()) => self.modules[i].manifest.build = build,
                Err(ModuleError::Duplicate(_)) => {}
                Err(_) => {
                    self.modules.remove(i);
                }
            }
        }
        r
    }

    /// Removes the module's systems and capabilities and runs its unload; a hot module's code
    /// is closed. World data stays. The module stays registered, so it can be reloaded.
    pub fn unload_module(&mut self, name: &str) -> Result<(), ModuleError> {
        self.disable_module(name)
    }

    /// Unloads the module and loads it again; a hot module loads its file again, picking up
    /// new code. Its dependents are suspended meanwhile and loaded again after it. Components
    /// re-bind by name. If loading fails (e.g. a component changed its layout) the module stays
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
                systems: Vec::new(),
            })
            .collect();
        for (i, rec) in pending.iter().enumerate() {
            let name = &rec.manifest.name;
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
        let mut deps = Vec::new();
        for req in &m.requires {
            let Some(dep) = known().find(|d| d.name == req.name) else {
                return Err(ModuleError::MissingDependency {
                    module: m.name.clone(),
                    dependency: req.name.clone(),
                });
            };
            let range = semver::VersionReq::parse(&req.version);
            let version = semver::Version::parse(&dep.version);
            if !matches!((range, version), (Ok(r), Ok(v)) if r.matches(&v)) {
                return Err(ModuleError::Version {
                    module: m.name.clone(),
                    dependency: req.name.clone(),
                    required: req.version.clone(),
                    found: dep.version.clone(),
                });
            }
            deps.push(req.name.clone());
        }
        for api in &m.uses.apis {
            let provides = |d: &ModuleManifest| {
                let mut apis = d.provides.apis.iter();
                apis.any(|p| p.name == api.name && p.minor >= api.minor)
            };
            let Some(provider) = known().find(|d| provides(d)) else {
                return Err(ModuleError::MissingApi {
                    module: m.name.clone(),
                    api: api.name.clone(),
                    minor: api.minor,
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

    fn is_enabled(&self, name: &str) -> bool {
        self.modules
            .iter()
            .any(|m| m.state == ModuleState::Enabled && m.manifest.name == name)
    }

    /// Runs the module's `load`, then loads the modules suspended for want of it. Does nothing
    /// if it is already enabled. If `load` fails, or registers data its manifest's contract does
    /// not list, whatever it registered is removed again and the module stays unloaded.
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
        let before = registered(&self.world);
        let rec = &mut self.modules[i];
        let mut ctx = ModuleContext {
            world: &mut self.world,
            schedule: &mut self.schedule,
            caps: &mut self.capabilities,
            module: &rec.manifest.name,
            rank: i as u32,
            systems: Vec::new(),
            apis: &mut self.apis,
            uses: &rec.manifest.uses.apis,
            provided: Vec::new(),
            used: Vec::new(),
        };
        let loaded = rec.module.load(&mut ctx);
        let (provided, used) = (ctx.provided, ctx.used);
        rec.systems = ctx.systems;
        rec.absorb(provided, used);
        let new = registered_since(&self.world, before);
        rec.owned.components.extend(new.components);
        rec.owned.channels.extend(new.channels);
        rec.owned.blobs.extend(new.blobs);
        let undeclared = rec.manifest.contract.as_ref().and_then(|c| {
            let name = c.undeclared(&rec.owned).next()?;
            Some(ModuleError::Undeclared {
                module: rec.manifest.name.clone(),
                name: name.clone(),
            })
        });
        if let Err(e) = loaded {
            self.remove_registrations(i);
            return Err(e);
        }
        if let Some(e) = undeclared {
            self.remove_registrations(i);
            self.modules[i].module.unload(&mut self.world);
            return Err(e);
        }
        self.modules[i].state = ModuleState::Enabled;
        Ok(())
    }

    /// Runs `f` with the context of an enabled module, as during its `load`: what `f` registers is
    /// owned by the module and removed when it is disabled.
    pub fn with_module<R>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut ModuleContext) -> R,
    ) -> Result<R, ModuleError> {
        let i = self.index(name)?;
        let rec = &mut self.modules[i];
        if rec.state != ModuleState::Enabled {
            return Err(ModuleError::Failed(format!(
                "module `{name}` is not enabled"
            )));
        }
        let mut ctx = ModuleContext {
            world: &mut self.world,
            schedule: &mut self.schedule,
            caps: &mut self.capabilities,
            module: &rec.manifest.name,
            rank: i as u32,
            systems: Vec::new(),
            apis: &mut self.apis,
            uses: &rec.manifest.uses.apis,
            provided: Vec::new(),
            used: Vec::new(),
        };
        let r = f(&mut ctx);
        let (provided, used) = (ctx.provided, ctx.used);
        rec.systems.extend(ctx.systems);
        rec.absorb(provided, used);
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
        for (id, _) in rec.systems.drain(..) {
            self.schedule.remove_system(id);
        }
        self.capabilities.remove_module(&rec.manifest.name);
        self.apis.remove_module(&rec.manifest.name);
    }

    /// Unloads the module (removes its systems and capabilities, then runs its `unload`); its
    /// enabled dependents are suspended first, in reverse dependency order. World data stays.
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
        rec.module.unload(&mut self.world);
        rec.state = state;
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
        }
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

    /// Runs the capability `id` with JSON arguments. A handler that panics faults its module
    /// and returns [`CapError::Panic`]; an error it returns does not.
    pub fn invoke(&mut self, id: &str, args: Value) -> Result<Value, CapError> {
        let Some(handler) = self.capabilities.handler(id) else {
            return Err(CapError::Unknown {
                id: id.to_string(),
                suggestions: self.capabilities.closest(id, 3),
            });
        };
        let owner = self.capabilities.get(id).map(|d| d.module.clone());
        // One tick for every write of the invocation, unless it runs inside a system's run.
        let outer = self.world.in_run();
        if !outer {
            self.world.begin_run();
        }
        let r = catch_unwind(AssertUnwindSafe(|| handler(self, args)));
        if !outer {
            self.world.end_run();
        }
        let r = r.unwrap_or_else(|p| {
            let why = format!("capability `{id}` panicked: {}", panic_text(&*p));
            if let Some(i) = owner.and_then(|o| self.index(&o).ok()) {
                self.fault(i, &why);
            }
            Err(CapError::Panic(why))
        });
        self.unload_faulted();
        r
    }
}
