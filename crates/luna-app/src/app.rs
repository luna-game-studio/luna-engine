use std::path::Path;

use luna_ecs::{Schedule, SystemId, World};
use serde_json::Value;

use crate::core_module::{CORE, CoreModule};
use crate::hot::{HotModule, Source};
use crate::{
    CapError, CapabilityRegistry, Module, ModuleContext, ModuleError, ModuleInfo, ModuleManifest,
    ModuleState, Plugin,
};

struct ModuleRecord {
    manifest: ModuleManifest,
    plugin: Option<String>,
    module: Box<dyn Module>,
    enabled: bool,
    /// Unloaded because its code failed; cleared when it is enabled again.
    faulted: bool,
    /// Systems registered by the module's last `load`.
    systems: Vec<(SystemId, String)>,
}

/// A running game: the World, its Schedule, the modules and the capability catalog.
pub struct App {
    pub world: World,
    pub schedule: Schedule,
    /// In dependency order: every module comes after the modules it depends on.
    modules: Vec<ModuleRecord>,
    capabilities: CapabilityRegistry,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    pub fn new() -> Self {
        let mut app = App {
            world: World::new(),
            schedule: Schedule::new(),
            modules: Vec::new(),
            capabilities: CapabilityRegistry::default(),
        };
        app.add_module(CoreModule)
            .expect("the core module always loads");
        app
    }

    /// Runs the schedule once, then unloads modules whose code faulted during it, including
    /// modules whose systems broke their declared access (debug builds).
    pub fn update(&mut self) {
        self.schedule.run(&mut self.world);
        for (id, why) in self.schedule.take_faults() {
            let owner = self
                .modules
                .iter()
                .position(|m| m.enabled && m.systems.iter().any(|(s, _)| *s == id));
            match owner {
                Some(i) => {
                    let name = &self.modules[i].manifest.name;
                    eprintln!("module `{name}` faulted and will be unloaded: {why}");
                    self.unload_at(i);
                    self.modules[i].faulted = true;
                }
                None => {
                    eprintln!("{why}; the system is removed");
                    self.schedule.remove_system(id);
                }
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

    /// Unloads faulted modules, leaving their dependents enabled.
    // shortcut: dependents keep running without the faulted module, add cascading unload when a
    // dependent needs it.
    fn unload_faulted(&mut self) {
        for i in 0..self.modules.len() {
            if self.modules[i].enabled && self.modules[i].module.faulted() {
                self.unload_at(i);
                self.modules[i].faulted = true;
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
        self.add_hot(&name, Source::Path(path.to_path_buf()))?;
        Ok(name)
    }

    /// Loads a wasm hot module from its bytes under `name` and enables it.
    pub fn load_hot_module_wasm(&mut self, name: &str, bytes: Vec<u8>) -> Result<(), ModuleError> {
        self.add_hot(name, Source::Wasm(bytes))
    }

    fn add_hot(&mut self, name: &str, source: Source) -> Result<(), ModuleError> {
        let r = self.add_module(HotModule::new(name.to_string(), source));
        if let Err(e) = &r
            && !matches!(e, ModuleError::Duplicate(_))
            && let Ok(i) = self.index(name)
        {
            self.modules.remove(i);
        }
        r
    }

    /// Removes the module's systems and capabilities and runs its unload; a hot module's code
    /// is closed. World data stays. The module stays registered, so it can be reloaded.
    pub fn unload_module(&mut self, name: &str) -> Result<(), ModuleError> {
        self.disable_module(name)
    }

    /// Unloads the module and loads it again; a hot module loads its file again, picking up
    /// new code. Components re-bind by name. If loading fails (e.g. a component changed its
    /// layout) the module stays unloaded and the error is returned.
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

    /// Duplicate names, missing dependencies and cycles register nothing. A module that fails to enable
    /// stops there: modules enabled so far stay enabled, the rest stay registered but disabled.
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
                enabled: false,
                faulted: false,
                systems: Vec::new(),
            })
            .collect();
        let known = |pending: &[ModuleRecord], name: &str| {
            self.index(name).is_ok() || pending.iter().any(|p| p.manifest.name == name)
        };
        for (i, rec) in pending.iter().enumerate() {
            if known(&pending[..i], &rec.manifest.name) {
                return Err(ModuleError::Duplicate(rec.manifest.name.clone()));
            }
        }
        for rec in &pending {
            if let Some(dep) = rec
                .manifest
                .dependencies
                .iter()
                .find(|d| !known(&pending, d))
            {
                return Err(ModuleError::MissingDependency {
                    module: rec.manifest.name.clone(),
                    dependency: dep.clone(),
                });
            }
        }
        let start = self.modules.len();
        while !pending.is_empty() {
            let Some(i) = pending.iter().position(|r| {
                r.manifest
                    .dependencies
                    .iter()
                    .all(|d| self.index(d).is_ok())
            }) else {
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

    fn index(&self, name: &str) -> Result<usize, ModuleError> {
        self.modules
            .iter()
            .position(|m| m.manifest.name == name)
            .ok_or_else(|| ModuleError::Unknown(name.to_string()))
    }

    fn is_enabled(&self, name: &str) -> bool {
        self.modules
            .iter()
            .any(|m| m.enabled && m.manifest.name == name)
    }

    /// Runs the module's `load`. Does nothing if it is already enabled. If `load` fails, whatever
    /// it registered is removed again and the module stays disabled.
    pub fn enable_module(&mut self, name: &str) -> Result<(), ModuleError> {
        let i = self.index(name)?;
        if self.modules[i].enabled {
            return Ok(());
        }
        if let Some(dep) = self.modules[i]
            .manifest
            .dependencies
            .iter()
            .find(|d| !self.is_enabled(d))
        {
            return Err(ModuleError::MissingDependency {
                module: name.to_string(),
                dependency: dep.clone(),
            });
        }
        let rec = &mut self.modules[i];
        let mut ctx = ModuleContext {
            world: &mut self.world,
            schedule: &mut self.schedule,
            caps: &mut self.capabilities,
            module: &rec.manifest.name,
            rank: i as u32,
            systems: Vec::new(),
        };
        let loaded = rec.module.load(&mut ctx);
        rec.systems = ctx.systems;
        if let Err(e) = loaded {
            self.remove_registrations(i);
            return Err(e);
        }
        self.modules[i].enabled = true;
        self.modules[i].faulted = false;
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
        if !rec.enabled {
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
        };
        let r = f(&mut ctx);
        rec.systems.extend(ctx.systems);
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
    }

    /// Enabled modules that depend on `name`.
    fn dependents(&self, name: &str) -> Vec<String> {
        let deps = self
            .modules
            .iter()
            .filter(|m| m.enabled && m.manifest.dependencies.iter().any(|d| d == name));
        deps.map(|m| m.manifest.name.clone()).collect()
    }

    /// Removes the module's systems and capabilities, then runs its `unload`. World data stays.
    /// Does nothing if it is already disabled.
    pub fn disable_module(&mut self, name: &str) -> Result<(), ModuleError> {
        let i = self.index(name)?;
        if !self.modules[i].enabled {
            return Ok(());
        }
        if self.modules[i].manifest.name == CORE {
            return Err(ModuleError::Core(name.to_string()));
        }
        let dependents = self.dependents(name);
        if !dependents.is_empty() {
            return Err(ModuleError::HasDependents {
                module: name.to_string(),
                dependents,
            });
        }
        self.unload_at(i);
        Ok(())
    }

    fn unload_at(&mut self, i: usize) {
        self.remove_registrations(i);
        let rec = &mut self.modules[i];
        rec.module.unload(&mut self.world);
        rec.enabled = false;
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

    /// Disables the plugin's modules in reverse dependency order. Fails without disabling anything
    /// if an enabled module outside the plugin depends on one of them.
    pub fn disable_plugin(&mut self, plugin: &str) -> Result<(), ModuleError> {
        let names = self.plugin_modules(plugin)?;
        for n in &names {
            let outside: Vec<String> = self
                .dependents(n)
                .into_iter()
                .filter(|d| !names.contains(d))
                .collect();
            if !outside.is_empty() {
                return Err(ModuleError::HasDependents {
                    module: n.clone(),
                    dependents: outside,
                });
            }
        }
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
            state: match (m.enabled, m.faulted) {
                (true, _) => ModuleState::Enabled,
                (false, true) => ModuleState::Faulted,
                (false, false) => ModuleState::Disabled,
            },
            systems: m.systems.iter().map(|(_, n)| n.clone()).collect(),
            capabilities: self
                .capabilities
                .of_module(&m.manifest.name)
                .map(|d| d.id.clone())
                .collect(),
        }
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

    /// Runs the capability `id` with JSON arguments.
    pub fn invoke(&mut self, id: &str, args: Value) -> Result<Value, CapError> {
        let Some(handler) = self.capabilities.handler(id) else {
            return Err(CapError::Unknown {
                id: id.to_string(),
                suggestions: self.capabilities.closest(id, 3),
            });
        };
        // One tick for every write of the invocation, unless it runs inside a system's run.
        let outer = self.world.in_run();
        if !outer {
            self.world.begin_run();
        }
        let r = handler(self, args);
        if !outer {
            self.world.end_run();
        }
        self.unload_faulted();
        r
    }
}
