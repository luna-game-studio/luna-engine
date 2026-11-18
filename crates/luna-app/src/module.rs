use std::sync::Arc;

use luna_ecs::{
    ChannelId, ComponentId, EcsError, Entity, QueryData, QueryState, Registry, Schedule, Stage,
    SystemDesc, SystemId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::{ApiBroker, ApiCall, ApiDesc};
use crate::{Api, App, CapError, CapabilityDesc, CapabilityRegistry};

/// How a module's code is loaded. The host fills it in; static modules are `Static`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Build {
    #[default]
    Static,
    /// A shared library loaded at runtime.
    Native,
    /// A script module, run by the script host; its code reloads live.
    Script,
    /// A shared-library module crate linked into the binary (`App::add_linked_module`).
    Linked,
}

/// What a module promises about repeating its simulation: nothing, the same result for any
/// thread count, or also across platforms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Determinism {
    #[default]
    None,
    Threads,
    Platform,
}

/// A module that must be enabled first, with a semver range its version must match. In a
/// manifest file it is a `[requires <name> version=…]` section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename = "requires", deny_unknown_fields)]
pub struct Requirement {
    pub name: String,
    #[serde(serialize_with = "luna_format::attr")]
    pub version: String,
}

/// An API table by versioned name and minor version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiRef {
    #[serde(serialize_with = "luna_format::word")]
    pub name: String,
    pub minor: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Provides {
    /// Labels other modules may order their systems against.
    #[serde(serialize_with = "luna_format::word")]
    pub labels: Vec<String>,
    pub apis: Vec<ApiRef>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Uses {
    pub apis: Vec<ApiRef>,
}

/// The data a module owns. A name matches a registered name exactly or after its `crate::`
/// prefix (`Spin` matches `game-spin::Spin`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Contract {
    #[serde(serialize_with = "luna_format::word")]
    pub components: Vec<String>,
    #[serde(serialize_with = "luna_format::word")]
    pub channels: Vec<String>,
    #[serde(serialize_with = "luna_format::word")]
    pub blobs: Vec<String>,
    /// Components of the contract that the grant `gpu` opens to other modules (GPU data and
    /// passes).
    #[serde(serialize_with = "luna_format::word")]
    pub gpu: Vec<String>,
}

impl Contract {
    fn lists<'a>(&'a self, other: &'a Contract) -> [(&'a [String], &'a [String]); 3] {
        [
            (&self.components, &other.components),
            (&self.channels, &other.channels),
            (&self.blobs, &other.blobs),
        ]
    }

    /// Names in `owned` that this contract does not list.
    pub(crate) fn undeclared<'a>(
        &'a self,
        owned: &'a Contract,
    ) -> impl Iterator<Item = &'a String> {
        self.lists(owned).into_iter().flat_map(|(listed, got)| {
            got.iter()
                .filter(move |n| !listed.iter().any(|l| names_match(l, n)))
        })
    }

    /// Names this contract lists that `owned` lacks.
    pub(crate) fn missing<'a>(&'a self, owned: &'a Contract) -> impl Iterator<Item = &'a String> {
        self.lists(owned).into_iter().flat_map(|(listed, got)| {
            listed
                .iter()
                .filter(move |l| !got.iter().any(|n| names_match(l, n)))
        })
    }
}

pub(crate) fn names_match(listed: &str, name: &str) -> bool {
    name == listed
        || name
            .rsplit_once("::")
            .is_some_and(|(_, short)| short == listed)
}

/// What a module may touch beyond its own data contract.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Grants {
    /// Owners whose input components it may write.
    #[serde(serialize_with = "luna_format::word")]
    pub registry_write: Vec<String>,
    /// Channels of other modules it may send to.
    #[serde(serialize_with = "luna_format::word")]
    pub send: Vec<String>,
    /// Capability areas it may invoke.
    #[serde(serialize_with = "luna_format::word")]
    pub invoke: Vec<String>,
    pub gpu: bool,
    pub modules: bool,
    pub io_read: bool,
    pub io_write: bool,
}

/// What a sandboxed script module may spend. Other modules are not limited.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// Interpreter checkpoints (loop back-edges and calls) for each frame, and again for each
    /// capability call.
    pub fuel_per_frame: u64,
    /// The cap on the module's script heap.
    pub memory_mb: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            fuel_per_frame: 200_000_000,
            memory_mb: 64,
        }
    }
}

/// What the host reads before running any of a module's code. Hot and script modules ship it as
/// `<file stem>.luna` beside the library or entry file, in its text form (kind `module`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleManifest {
    /// `<owner>.<area>`, unique in the App.
    pub name: String,
    /// Semver.
    pub version: String,
    /// The host ABI `major.minor` the module needs: the major must match, the minor be at most
    /// the host's. `None` for static modules, which are built with the host.
    #[serde(default)]
    pub abi: Option<String>,
    #[serde(default)]
    pub build: Build,
    #[serde(default)]
    pub determinism: Determinism,
    #[serde(default)]
    pub requires: Vec<Requirement>,
    #[serde(default)]
    pub provides: Provides,
    #[serde(default)]
    pub uses: Uses,
    /// `None` until the module lists its data; from then on `load` may register nothing else.
    #[serde(default)]
    pub contract: Option<Contract>,
    #[serde(default)]
    pub grants: Grants,
    /// Applied when the module runs sandboxed.
    #[serde(default)]
    pub limits: Limits,
    /// The module's doc directory: `crates/<crate>/docs` for static modules (relative to the
    /// docs root), relative to the manifest file for hot and script modules, which load every
    /// `*.luna` in it.
    #[serde(default)]
    pub docs: Option<String>,
    /// A script module's entry file, relative to the manifest; `<file stem>.js` beside it when
    /// absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    /// Only for tools (an editor's, a build's): packs leave the module out, and refuse a module
    /// they carry that requires it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tooling: bool,
}

impl ModuleManifest {
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        ModuleManifest {
            name: name.into(),
            version: version.into(),
            abi: None,
            build: Build::Static,
            determinism: Determinism::None,
            requires: Vec::new(),
            provides: Provides::default(),
            uses: Uses::default(),
            contract: None,
            grants: Grants::default(),
            limits: Limits::default(),
            docs: None,
            script: None,
            tooling: false,
        }
    }

    /// Parses a manifest file: `[module <name>]` with the fields as lines, and a
    /// `[requires <module> version=…]` section per requirement. `[when]` sections apply for
    /// `tags`, the active feature tags ([`tags`]). Errors start with their `line:col`.
    pub fn from_text<T: AsRef<str>>(text: &str, tags: &[T]) -> Result<Self, String> {
        let doc = luna_format::parse(text).map_err(|e| e.to_string())?;
        if doc.sections.first().is_none_or(|s| s.kind != "module") {
            return Err("a module manifest starts with `[module <name>]`".into());
        }
        luna_format::from_document(&doc.resolve(tags)).map_err(|e| e.to_string())
    }

    /// The manifest file's canonical text; fields at their default are left out.
    pub fn to_text(&self) -> String {
        use luna_format::{Line, Op, Value};
        let doc = |m: &ModuleManifest| {
            luna_format::to_document(m, "module").expect("manifests have a text form")
        };
        let (mut out, default) = (doc(self), doc(&ModuleManifest::new("", "")));
        let lines = &mut out.sections[0].lines;
        let defaults = &default.sections[0].lines;
        lines.retain(|l| {
            !matches!(&l.op, Op::Set(Value::List(v)) if v.is_empty())
                && !defaults.iter().any(|d| d.key == l.key && d.op == l.op)
        });
        // A contract that lists nothing still limits what the module may register.
        if self.contract.is_some() && !lines.iter().any(|l| l.key.starts_with("contract.")) {
            let later = ["grants.", "limits.", "docs", "script", "tooling"];
            let at = lines
                .iter()
                .position(|l| later.iter().any(|k| l.key.starts_with(k)));
            let line = Line::set("contract.components", Value::List(Vec::new()));
            lines.insert(at.unwrap_or(lines.len()), line);
        }
        luna_format::write(&out)
    }

    /// Requires module `name` at a version matching the semver range `version` (`^1.2`, `*`).
    pub fn requires(mut self, name: impl Into<String>, version: impl Into<String>) -> Self {
        self.requires.push(Requirement {
            name: name.into(),
            version: version.into(),
        });
        self
    }

    pub fn provides_label(mut self, label: impl Into<String>) -> Self {
        self.provides.labels.push(label.into());
        self
    }

    pub fn provides_api(mut self, name: impl Into<String>, minor: u32) -> Self {
        let name = name.into();
        self.provides.apis.push(ApiRef { name, minor });
        self
    }

    /// Uses an API table at `minor` or later; its provider becomes a dependency.
    pub fn uses_api(mut self, name: impl Into<String>, minor: u32) -> Self {
        let name = name.into();
        self.uses.apis.push(ApiRef { name, minor });
        self
    }

    pub fn contract_components(mut self, names: &[&str]) -> Self {
        let c = self.contract.get_or_insert_default();
        c.components.extend(names.iter().map(|n| n.to_string()));
        self
    }

    pub fn contract_channels(mut self, names: &[&str]) -> Self {
        let c = self.contract.get_or_insert_default();
        c.channels.extend(names.iter().map(|n| n.to_string()));
        self
    }

    pub fn contract_blobs(mut self, names: &[&str]) -> Self {
        let c = self.contract.get_or_insert_default();
        c.blobs.extend(names.iter().map(|n| n.to_string()));
        self
    }

    /// Opens these contract components to modules granted `gpu`.
    pub fn contract_gpu(mut self, names: &[&str]) -> Self {
        let c = self.contract.get_or_insert_default();
        c.gpu.extend(names.iter().map(|n| n.to_string()));
        self
    }

    /// The entry file of a script module whose manifest is `<stem>.luna`, relative to the
    /// manifest; a `script` outside the manifest's directory is refused.
    pub fn script_entry(&self, stem: &str) -> Result<String, String> {
        let Some(script) = &self.script else {
            return Ok(format!("{stem}.js"));
        };
        luna_format::within(script).ok_or_else(|| {
            format!(
                "`script = \"{script}\"` names a file outside the module's directory, where \
                 its entry must be"
            )
        })
    }

    /// Names the module's doc directory.
    pub fn docs_dir(mut self, dir: impl Into<String>) -> Self {
        self.docs = Some(dir.into());
        self
    }
}

/// The blob on the `luna.core` singleton listing an App's active feature tags, one per line,
/// once it changed them; until then the built-in ones are active.
pub const TAGS_BLOB: &str = "luna-app::tags";

/// The feature tags every build has: `native` or `web`, `linux`, `windows` or `macos` when it is
/// one of them, and `debug` or `release`.
pub fn builtin_tags() -> Vec<&'static str> {
    let platform = if cfg!(target_arch = "wasm32") {
        "web"
    } else {
        "native"
    };
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let os = std::env::consts::OS;
    let os = ["linux", "windows", "macos"].contains(&os).then_some(os);
    [Some(platform), os, Some(profile)]
        .into_iter()
        .flatten()
        .collect()
}

/// The active feature tags of the App whose Registry is `registry`: blob [`TAGS_BLOB`] on the
/// `luna.core` singleton, one per line, else the built-in ones. `[when]` sections of the files
/// it reads follow them.
pub fn tags(registry: &Registry) -> Vec<String> {
    match state_blob(registry, crate::CORE, TAGS_BLOB) {
        Some(set) => std::str::from_utf8(set)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect(),
        None => builtin_tags().into_iter().map(str::to_string).collect(),
    }
}

/// Makes `tags` the whole active set, built-in ones included: cooking a package for another
/// platform replaces them with the package's.
pub fn set_tags<T: AsRef<str>>(registry: &mut Registry, tags: &[T]) {
    let mut set: Vec<&str> = Vec::new();
    for t in tags.iter().map(AsRef::as_ref) {
        if !set.contains(&t) {
            set.push(t);
        }
    }
    set_state_blob(
        registry,
        crate::CORE,
        TAGS_BLOB,
        set.join("\n").into_bytes(),
    );
}

/// The state blob `blob` that module `module` left on its singleton, if any.
pub fn state_blob<'w>(registry: &'w Registry, module: &str, blob: &str) -> Option<&'w [u8]> {
    registry.blob(registry.find_singleton(module)?, registry.blob_id(blob)?)
}

/// Leaves `bytes` as state blob `blob` on module `module`'s singleton, so its next `load` can
/// continue exactly where it stopped. It is Registry data: snapshots and agents see it.
pub fn set_state_blob(
    registry: &mut Registry,
    module: &str,
    blob: &str,
    bytes: impl Into<Box<[u8]>>,
) {
    let (e, id) = (registry.singleton(module), registry.register_blob(blob));
    registry.set_blob(e, id, bytes);
}

/// A unit of engine functionality. `load` registers systems and capabilities through the context,
/// which records them as owned by the module so disabling removes them again.
pub trait Module: Send + 'static {
    fn manifest(&self) -> ModuleManifest;
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError>;
    /// The module's embedded doc files; the host loads them with the module and drops them on
    /// unload. Hot modules' docs are read from the directory their manifest names instead.
    fn docs(&self) -> Vec<crate::DocFile> {
        Vec::new()
    }
    /// The module's string tables, which `luna.i18n` reads when the module is enabled: a static
    /// module's embedded as JSON (`luna_i18n::strings!`), a hot module's from `strings/` beside
    /// its manifest.
    fn strings(&self) -> Vec<StringsFile> {
        Vec::new()
    }
    /// Runs after the module's systems and capabilities are removed. Registry data stays.
    fn unload(&mut self, _registry: &mut Registry) {}
    /// True once the module's code failed while running (a panic or an error status). The App
    /// then unloads it and reports it as [`ModuleState::Faulted`].
    fn faulted(&self) -> bool {
        false
    }
    /// Called on every enabled module when a frame starts, before any system runs.
    fn begin_frame(&mut self) {}
}

/// Components and channels other modules own that a module's grants do not open to it, with
/// their owners.
#[derive(Clone, Default)]
pub(crate) struct Foreign {
    pub(crate) components: Vec<(ComponentId, String)>,
    pub(crate) channels: Vec<(ChannelId, String)>,
}

/// What a module sees while loading.
pub struct ModuleContext<'a> {
    pub(crate) registry: &'a mut Registry,
    pub(crate) schedule: &'a mut Schedule,
    pub(crate) caps: &'a mut CapabilityRegistry,
    pub(crate) manifest: &'a ModuleManifest,
    /// The module's load order; ties in the system order go to the lower rank.
    pub(crate) rank: u32,
    pub(crate) systems: Vec<(SystemId, String)>,
    pub(crate) apis: &'a mut ApiBroker,
    /// What the module may not write or send to, as of this load.
    pub(crate) foreign: Foreign,
    /// Its dependencies' names: its `requires` and the providers of the APIs it uses.
    pub(crate) deps: &'a [String],
    /// The modules before it in load order, its dependencies among them.
    pub(crate) earlier: &'a [crate::app::ModuleRecord],
    pub(crate) hooks: Vec<EnableHook>,
}

/// Called with what a module offers after it is enabled.
pub(crate) type EnableHook = Box<dyn FnMut(&mut Registry, &ModuleExports) + Send>;

impl ModuleContext<'_> {
    pub fn module_name(&self) -> &str {
        &self.manifest.name
    }

    pub fn manifest(&self) -> &ModuleManifest {
        self.manifest
    }

    pub fn registry(&mut self) -> &mut Registry {
        self.registry
    }

    /// The module's singleton entity, named after the module; created on first use. Its
    /// components hold the module's settings and global state, its blobs the state the module
    /// left on unload.
    pub fn singleton(&mut self) -> Entity {
        self.registry.singleton(&self.manifest.name)
    }

    /// Adds a system declared by `desc`. The schedule keeps its query (`Q`'s terms, or
    /// `desc.query` when `Q` is `()`) and hands it to every run. Fails if the system's
    /// constraints close an ordering cycle.
    pub fn system<Q: QueryData + 'static>(
        &mut self,
        desc: SystemDesc,
        run: impl FnMut(&mut Registry, &mut QueryState<Q>) + Send + 'static,
    ) -> Result<SystemId, ModuleError> {
        let name = desc.name.clone();
        let id = self
            .schedule
            .add_ranked(self.rank, self.registry, desc, run)?;
        self.systems.push((id, name));
        Ok(id)
    }

    /// Adds an exclusive system: no constraints, no declared access, the whole Registry.
    pub fn add_system(
        &mut self,
        stage: Stage,
        name: impl Into<String>,
        run: impl FnMut(&mut Registry) + Send + 'static,
    ) -> SystemId {
        let name = name.into();
        let id = self
            .schedule
            .add_exclusive(self.rank, stage, name.clone(), run);
        self.systems.push((id, name));
        id
    }

    /// Calls `f` with what each module offers after it is enabled, from now until this module
    /// unloads: once this module's `load` succeeds, for every module enabled then (itself
    /// included), and after that for each module enabled later.
    pub fn on_module_enabled(
        &mut self,
        f: impl FnMut(&mut Registry, &ModuleExports) + Send + 'static,
    ) {
        self.hooks.push(Box::new(f));
    }

    /// Fails if another module already registered a capability with this id.
    pub fn capability(
        &mut self,
        desc: CapabilityDesc,
        handler: impl Fn(&mut App, Value) -> Result<Value, CapError> + Send + Sync + 'static,
    ) -> Result<(), ModuleError> {
        self.caps
            .insert(&self.manifest.name, desc, Arc::new(handler))
    }

    /// Gives the capability `id`, which this module registered, what a script may see of its
    /// result: `view` takes out what only the host may see, from what a script's invocation
    /// gets and from the copy of a queued result on the `InvokeResult` channel.
    pub fn script_view(&mut self, id: &str, view: crate::ScriptView) -> Result<(), ModuleError> {
        self.caps.set_script_view(&self.manifest.name, id, view)
    }

    /// Gives `sink` the result of each queued invocation as the host sees it, by ticket, at the
    /// invoke boundary, before its copy on the `InvokeResult` channel, which any system reads,
    /// is posted as scripts see it.
    pub fn on_queued_result(
        &mut self,
        sink: impl Fn(u64, &Result<Value, CapError>) + Send + Sync + 'static,
    ) {
        self.caps.add_sink(&self.manifest.name, Arc::new(sink));
    }

    /// Provides the API table described by `description` (JSON: `{api: {name, minor},
    /// functions: [{name, since, thread, input, output}]}`); `imp` serves every entry. Fails if
    /// the manifest's `provides` does not list the table at this minor or below (`Denied`), or
    /// another enabled module provides the name.
    pub fn provide_api(
        &mut self,
        description: &str,
        imp: impl Fn(&mut ApiCall) -> i32 + Send + Sync + 'static,
    ) -> Result<(), ModuleError> {
        let desc = ApiDesc::parse(description).map_err(ModuleError::Failed)?;
        self.provide(desc, Box::new(imp))
    }

    pub(crate) fn provide(
        &mut self,
        desc: ApiDesc,
        imp: Box<crate::api::ApiFn>,
    ) -> Result<(), ModuleError> {
        let m = self.manifest;
        let listed = m.provides.apis.iter();
        if !listed
            .clone()
            .any(|a| a.name == desc.name && a.minor <= desc.minor)
        {
            return Err(ModuleError::Denied(format!(
                "module `{}` provides API `{}` minor {}, which its manifest's provides does not list",
                m.name, desc.name, desc.minor
            )));
        }
        self.apis.insert(&m.name, desc, imp)
    }

    /// The names of the module's dependencies: its `requires` and the providers of the APIs
    /// it uses.
    pub fn dependencies(&self) -> &[String] {
        self.deps
    }

    /// What dependency `name` (a module it requires, or the provider of an API it uses) offers
    /// it: the data its loads registered and the API tables it provides. `None` for a module
    /// that is not a dependency.
    pub fn dependency(&self, name: &str) -> Option<ModuleExports> {
        if !self.deps.iter().any(|d| d == name) {
            return None;
        }
        let rec = self.earlier.iter().find(|r| r.manifest.name == name)?;
        Some(rec.exports(self.apis))
    }

    /// A handle to an API table the manifest uses, served by its enabled provider.
    pub fn api(&mut self, name: &str) -> Result<Api, ModuleError> {
        self.use_api(name, 0)
    }

    /// A handle to API `name` at `minor` or at the minor the manifest's `uses` lists, whichever
    /// is later; resolution made its provider a dependency.
    pub(crate) fn use_api(&mut self, name: &str, minor: u32) -> Result<Api, ModuleError> {
        let module = &self.manifest.name;
        let uses = self.manifest.uses.apis.iter();
        let Some(listed) = uses.clone().find(|a| a.name == name).map(|a| a.minor) else {
            return Err(ModuleError::Denied(format!(
                "module `{module}` does not list API `{name}` in its manifest's uses"
            )));
        };
        let minor = minor.max(listed);
        self.apis
            .get(name, minor)
            .ok_or_else(|| ModuleError::MissingApi {
                module: module.clone(),
                api: name.to_string(),
                minor,
            })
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
    /// A required module's version is outside the required range, or the range is not semver.
    Version {
        module: String,
        dependency: String,
        required: String,
        found: String,
    },
    /// No registered module provides the API table at the minor version the module uses.
    MissingApi {
        module: String,
        api: String,
        minor: u32,
    },
    /// The module needs a host ABI this host does not speak.
    Abi {
        module: String,
        abi: String,
    },
    /// Not granted by the manifest: an API it does not list, a write or send its grants do not
    /// open, a write to an output or managed component.
    Denied(String),
    /// `load` registered a component, channel or blob its manifest's contract does not list.
    Undeclared {
        module: String,
        name: String,
    },
    DuplicateCapability {
        id: String,
        owner: String,
    },
    /// Another enabled module already provides the API table.
    DuplicateApi {
        api: String,
        owner: String,
    },
    /// The module is part of the core and cannot be disabled.
    Core(String),
    /// A module-specific failure, e.g. from `load`.
    Failed(String),
    /// Registering with the Registry or the schedule failed (e.g. an ordering cycle).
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
            ModuleError::Version {
                module,
                dependency,
                required,
                found,
            } => write!(
                f,
                "module `{module}` requires `{dependency}` {required}, found {found}"
            ),
            ModuleError::MissingApi { module, api, minor } => write!(
                f,
                "module `{module}` uses API `{api}` minor {minor}, which no module provides"
            ),
            ModuleError::Abi { module, abi } => write!(
                f,
                "module `{module}` needs host ABI {abi}, the engine speaks {}.{}",
                luna_abi::ABI_VERSION,
                luna_abi::ABI_MINOR
            ),
            ModuleError::Denied(m) => f.write_str(m),
            ModuleError::Undeclared { module, name } => write!(
                f,
                "module `{module}` registered `{name}`, which its manifest's contract does not list"
            ),
            ModuleError::DuplicateCapability { id, owner } => {
                write!(f, "capability `{id}` is already registered by `{owner}`")
            }
            ModuleError::DuplicateApi { api, owner } => {
                write!(f, "API `{api}` is already provided by `{owner}`")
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
    /// Unloaded while a module it depends on is disabled or faulted; loaded again when that
    /// module is enabled.
    Suspended,
    /// `luna.core`: the ECS, schedule and module host; never disabled.
    Core,
}

/// One string table a module ships.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StringsFile {
    /// Embedded: the table's path from the root of its repository
    /// (`crates/luna-ui/strings/zh-CN.strings.toml`) and its JSON.
    Embedded(&'static str, &'static str),
    /// A file read when it is needed: TOML, or JSON when its name ends in `.json`.
    File(std::path::PathBuf),
}

/// What a module offers the modules that depend on it.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleExports {
    pub manifest: ModuleManifest,
    /// The components, channels and blobs its loads registered, by full name.
    pub owned: Contract,
    /// The descriptions of the API tables it provides while enabled.
    pub apis: Vec<Value>,
    /// Its string tables.
    pub strings: Vec<StringsFile>,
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
