use std::sync::Arc;

use luna_ecs::{EcsError, QueryData, QueryState, Schedule, Stage, SystemDesc, SystemId, World};
use serde_json::Value;

use crate::{App, CapError, CapabilityDesc, CapabilityRegistry};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleManifest {
    pub name: String,
    pub version: String,
    /// Names of modules that must be enabled before this one.
    pub dependencies: Vec<String>,
}

impl ModuleManifest {
    pub fn new(name: impl Into<String>, version: impl Into<String>, dependencies: &[&str]) -> Self {
        ModuleManifest {
            name: name.into(),
            version: version.into(),
            dependencies: dependencies.iter().map(|d| d.to_string()).collect(),
        }
    }
}

/// A unit of engine functionality. `load` registers systems and capabilities through the context,
/// which records them as owned by the module so disabling removes them again.
pub trait Module: Send + 'static {
    fn manifest(&self) -> ModuleManifest;
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError>;
    /// Runs after the module's systems and capabilities are removed. World data stays.
    fn unload(&mut self, _world: &mut World) {}
    /// True once the module's code failed while running (a panic or an error status). The App
    /// then unloads it and reports it as [`ModuleState::Faulted`].
    fn faulted(&self) -> bool {
        false
    }
}

/// What a module sees while loading.
pub struct ModuleContext<'a> {
    pub(crate) world: &'a mut World,
    pub(crate) schedule: &'a mut Schedule,
    pub(crate) caps: &'a mut CapabilityRegistry,
    pub(crate) module: &'a str,
    /// The module's load order; ties in the system order go to the lower rank.
    pub(crate) rank: u32,
    pub(crate) systems: Vec<(SystemId, String)>,
}

impl ModuleContext<'_> {
    pub fn module_name(&self) -> &str {
        self.module
    }

    pub fn world(&mut self) -> &mut World {
        self.world
    }

    /// Adds a system declared by `desc`. The schedule keeps its query (`Q`'s terms, or
    /// `desc.query` when `Q` is `()`) and hands it to every run. Fails if the system's
    /// constraints close an ordering cycle.
    pub fn system<Q: QueryData + 'static>(
        &mut self,
        desc: SystemDesc,
        run: impl FnMut(&mut World, &mut QueryState<Q>) + Send + 'static,
    ) -> Result<SystemId, ModuleError> {
        let name = desc.name.clone();
        let id = self.schedule.add_ranked(self.rank, self.world, desc, run)?;
        self.systems.push((id, name));
        Ok(id)
    }

    /// Adds an exclusive system: no constraints, no declared access, the whole World.
    pub fn add_system(
        &mut self,
        stage: Stage,
        name: impl Into<String>,
        run: impl FnMut(&mut World) + Send + 'static,
    ) -> SystemId {
        let name = name.into();
        let id = self
            .schedule
            .add_exclusive(self.rank, stage, name.clone(), run);
        self.systems.push((id, name));
        id
    }

    /// Fails if another module already registered a capability with this id.
    pub fn capability(
        &mut self,
        desc: CapabilityDesc,
        handler: impl Fn(&mut App, Value) -> Result<Value, CapError> + Send + Sync + 'static,
    ) -> Result<(), ModuleError> {
        self.caps.insert(self.module, desc, Arc::new(handler))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModuleError {
    Duplicate(String),
    Unknown(String),
    UnknownPlugin(String),
    MissingDependency {
        module: String,
        dependency: String,
    },
    DependencyCycle(Vec<String>),
    HasDependents {
        module: String,
        dependents: Vec<String>,
    },
    DuplicateCapability {
        id: String,
        owner: String,
    },
    /// The module is part of the core and cannot be disabled.
    Core(String),
    /// A module-specific failure, e.g. from `load`.
    Failed(String),
    /// Registering with the World or the schedule failed (e.g. an ordering cycle).
    Ecs(EcsError),
}

impl From<EcsError> for ModuleError {
    fn from(e: EcsError) -> Self {
        ModuleError::Ecs(e)
    }
}

impl std::fmt::Display for ModuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModuleError::Duplicate(m) => write!(f, "module `{m}` is already registered"),
            ModuleError::Unknown(m) => write!(f, "no module named `{m}`"),
            ModuleError::UnknownPlugin(p) => write!(f, "no plugin named `{p}`"),
            ModuleError::MissingDependency { module, dependency } => {
                write!(
                    f,
                    "module `{module}` depends on `{dependency}`, which is not enabled"
                )
            }
            ModuleError::DependencyCycle(ms) => write!(
                f,
                "modules depend on each other in a cycle: {}",
                ms.join(", ")
            ),
            ModuleError::HasDependents { module, dependents } => {
                write!(
                    f,
                    "module `{module}` is needed by enabled modules: {}",
                    dependents.join(", ")
                )
            }
            ModuleError::DuplicateCapability { id, owner } => {
                write!(f, "capability `{id}` is already registered by `{owner}`")
            }
            ModuleError::Core(m) => {
                write!(f, "module `{m}` is part of the core and cannot be disabled")
            }
            ModuleError::Failed(m) => f.write_str(m),
            ModuleError::Ecs(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ModuleError {}

/// A named set of modules enabled and disabled together.
pub struct Plugin {
    pub name: String,
    pub modules: Vec<Box<dyn Module>>,
}

impl Plugin {
    pub fn new(name: impl Into<String>) -> Self {
        Plugin {
            name: name.into(),
            modules: Vec::new(),
        }
    }

    pub fn with(mut self, module: impl Module) -> Self {
        self.modules.push(Box::new(module));
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleState {
    Enabled,
    Disabled,
    /// Unloaded because its code failed while running; enabling or reloading it tries again.
    Faulted,
}

/// A snapshot of one registered module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleInfo {
    pub manifest: ModuleManifest,
    pub plugin: Option<String>,
    pub state: ModuleState,
    pub systems: Vec<String>,
    pub capabilities: Vec<String>,
}
