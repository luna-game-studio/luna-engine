use std::collections::BTreeMap;
use std::sync::Arc;

use luna_ecs::Registry;
use serde_json::{Value, json};

use crate::{App, ModuleError};

/// What invoking a capability does to the running game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effects {
    ReadOnly,
    Mutating,
    Destructive,
}

impl Effects {
    pub fn as_str(self) -> &'static str {
        match self {
            Effects::ReadOnly => "read_only",
            Effects::Mutating => "mutating",
            Effects::Destructive => "destructive",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Example {
    pub args: Value,
    pub note: String,
}

impl Example {
    pub fn new(args: Value, note: impl Into<String>) -> Self {
        Example {
            args,
            note: note.into(),
        }
    }
}

/// Describes a capability to agents: what it does, its JSON arguments and result, and examples.
#[derive(Clone, Debug, PartialEq)]
pub struct CapabilityDesc {
    /// `<area>.<verb>` or `<area>.<group>.<verb>`, unique and stable.
    pub id: String,
    pub title: String,
    /// One line shown in search hits.
    pub summary: String,
    /// Markdown: when and how to use it, limits.
    pub description: String,
    pub keywords: Vec<String>,
    /// JSON Schema of the arguments; always an object schema.
    pub input_schema: Value,
    pub output_schema: Option<Value>,
    pub effects: Effects,
    pub idempotent: bool,
    pub examples: Vec<Example>,
    /// Ids of docs that explain the capability further.
    pub docs: Vec<String>,
    /// The module that registered it; the catalog fills it in.
    pub module: String,
    /// The module version that added it; empty when not recorded.
    pub since: String,
    /// Why it is deprecated and what replaces it.
    pub deprecated: Option<String>,
    /// Former ids that still invoke and describe it.
    pub aliases: Vec<String>,
}

impl CapabilityDesc {
    /// A descriptor with an empty object input schema and no text; fill the rest with struct update syntax.
    pub fn new(id: impl Into<String>, effects: Effects) -> Self {
        CapabilityDesc {
            id: id.into(),
            title: String::new(),
            summary: String::new(),
            description: String::new(),
            keywords: Vec::new(),
            input_schema: json!({ "type": "object", "properties": {} }),
            output_schema: None,
            effects,
            idempotent: false,
            examples: Vec::new(),
            docs: Vec::new(),
            module: String::new(),
            since: String::new(),
            deprecated: None,
            aliases: Vec::new(),
        }
    }

    /// Marks it deprecated in favour of `script.eval` code whose gist is `snippet`; the doc
    /// entry's `eval` example holds the whole call.
    pub fn replaced_by_eval(mut self, snippet: &str) -> Self {
        self.deprecated = Some(format!(
            "Use script.eval: `{snippet}`; the doc entry's eval example shows the whole call."
        ));
        self
    }

    /// Parses the shape [`CapabilityDesc::to_json`] produces. `id` and `effects` are required;
    /// missing text and lists are empty and a missing input schema is an empty object schema.
    pub fn from_json(v: &Value) -> Result<Self, String> {
        let text = |key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        let strings = |key: &str| -> Vec<String> {
            let items = v.get(key).and_then(Value::as_array).into_iter().flatten();
            items.filter_map(|s| s.as_str().map(String::from)).collect()
        };
        let Some(id) = v.get("id").and_then(Value::as_str) else {
            return Err("capability descriptor needs a string `id`".into());
        };
        let effects = [Effects::ReadOnly, Effects::Mutating, Effects::Destructive]
            .into_iter()
            .find(|e| v.get("effects").and_then(Value::as_str) == Some(e.as_str()))
            .ok_or_else(|| {
                format!("capability `{id}`: `effects` must be read_only, mutating or destructive")
            })?;
        let examples = v
            .get("examples")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        let mut desc = CapabilityDesc::new(id, effects);
        if let Some(schema) = v.get("input_schema") {
            desc.input_schema = schema.clone();
        }
        Ok(CapabilityDesc {
            title: text("title"),
            summary: text("summary"),
            description: text("description"),
            keywords: strings("keywords"),
            output_schema: v.get("output_schema").filter(|s| !s.is_null()).cloned(),
            idempotent: v
                .get("idempotent")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            examples: examples
                .map(|e| Example {
                    args: e.get("args").cloned().unwrap_or(Value::Null),
                    note: e.get("note").and_then(Value::as_str).unwrap_or("").into(),
                })
                .collect(),
            docs: strings("docs"),
            module: text("module"),
            since: text("since"),
            deprecated: v
                .get("deprecated")
                .and_then(Value::as_str)
                .map(String::from),
            aliases: strings("aliases"),
            ..desc
        })
    }

    pub fn to_json(&self) -> Value {
        let examples: Vec<Value> = self
            .examples
            .iter()
            .map(|e| json!({ "args": e.args, "note": e.note }))
            .collect();
        json!({
            "id": self.id,
            "title": self.title,
            "summary": self.summary,
            "description": self.description,
            "keywords": self.keywords,
            "input_schema": self.input_schema,
            "output_schema": self.output_schema,
            "effects": self.effects.as_str(),
            "idempotent": self.idempotent,
            "examples": examples,
            "docs": self.docs,
            "module": self.module,
            "since": self.since,
            "deprecated": self.deprecated,
            "aliases": self.aliases,
        })
    }
}

/// Why a capability failed. The kinds are the error statuses of the one status table
/// (`luna_abi::status`); [`CapError::status`] gives the code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CapError {
    /// `NOT_FOUND` for the capability itself: no capability has this id; `suggestions` are the
    /// closest registered ids.
    Unknown {
        id: String,
        suggestions: Vec<String>,
    },
    /// `INVALID`: bad arguments.
    InvalidArgs(String),
    NotFound(String),
    WrongPhase(String),
    Denied(String),
    Conflict(String),
    Limit(String),
    Failed(String),
    /// A bug caught at the boundary: a panic or a trap.
    Panic(String),
    /// An error from the dispatcher before it could enter the capability handler.
    #[doc(hidden)]
    InvocationRefused(Box<CapError>),
}

impl CapError {
    /// The error's code in the status table.
    pub fn status(&self) -> i32 {
        use luna_abi::status::*;
        match self {
            CapError::Unknown { .. } | CapError::NotFound(_) => NOT_FOUND,
            CapError::InvalidArgs(_) => INVALID,
            CapError::WrongPhase(_) => WRONG_PHASE,
            CapError::Denied(_) => DENIED,
            CapError::Conflict(_) => CONFLICT,
            CapError::Limit(_) => LIMIT,
            CapError::Failed(_) => FAILED,
            CapError::Panic(_) => PANIC,
            CapError::InvocationRefused(error) => error.status(),
        }
    }

    /// The error of status `status` with `message`; codes that are not errors give `Failed`.
    pub fn from_status(status: i32, message: impl Into<String>) -> CapError {
        use luna_abi::status::*;
        let m = message.into();
        match status {
            INVALID => CapError::InvalidArgs(m),
            NOT_FOUND => CapError::NotFound(m),
            WRONG_PHASE => CapError::WrongPhase(m),
            DENIED => CapError::Denied(m),
            CONFLICT => CapError::Conflict(m),
            LIMIT => CapError::Limit(m),
            PANIC => CapError::Panic(m),
            _ => CapError::Failed(m),
        }
    }

    /// The handler's message without the kind; for an unknown id, the unknown-id text.
    pub fn message(&self) -> String {
        match self {
            CapError::Unknown { .. } => self.to_string(),
            CapError::InvocationRefused(error) => error.message(),
            CapError::InvalidArgs(m)
            | CapError::NotFound(m)
            | CapError::WrongPhase(m)
            | CapError::Denied(m)
            | CapError::Conflict(m)
            | CapError::Limit(m)
            | CapError::Failed(m)
            | CapError::Panic(m) => m.clone(),
        }
    }

    pub(crate) fn without_invocation_context(self) -> Self {
        match self {
            Self::InvocationRefused(error) => *error,
            error => error,
        }
    }
}

impl std::fmt::Display for CapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CapError::Unknown { id, suggestions } if suggestions.is_empty() => {
                write!(f, "unknown capability `{id}`")
            }
            CapError::Unknown { id, suggestions } => write!(
                f,
                "unknown capability `{id}`; did you mean {}?",
                suggestions.join(", ")
            ),
            CapError::InvalidArgs(m) => write!(f, "invalid arguments: {m}"),
            CapError::InvocationRefused(error) => error.fmt(f),
            other => f.write_str(&other.message()),
        }
    }
}

impl std::error::Error for CapError {}

impl From<ModuleError> for CapError {
    fn from(e: ModuleError) -> Self {
        let m = e.to_string();
        match e {
            ModuleError::Unknown(_) | ModuleError::UnknownPlugin(_) => CapError::NotFound(m),
            ModuleError::Duplicate(_)
            | ModuleError::DuplicateCapability { .. }
            | ModuleError::DuplicateApi { .. }
            | ModuleError::DependencyCycle(_) => CapError::Conflict(m),
            ModuleError::Denied(_) => CapError::Denied(m),
            ModuleError::Ecs(e) => CapError::from(e),
            _ => CapError::Failed(m),
        }
    }
}

impl From<luna_ecs::EcsError> for CapError {
    fn from(e: luna_ecs::EcsError) -> Self {
        use luna_ecs::EcsError::*;
        let m = e.to_string();
        match e {
            UnknownComponent(_) | UnknownChannel(_) | DeadEntity(_) => CapError::NotFound(m),
            LayoutMismatch(_) | AccessConflict(_) | OrderCycle(_) => CapError::Conflict(m),
            ManagedWrite(_) | ChannelSendDenied(_) => CapError::Denied(m),
            PayloadTooLarge { .. } => CapError::Limit(m),
            InvalidDescriptor(_) | SizeMismatch { .. } | InvalidLink(_) | InvalidSnapshot(_) => {
                CapError::InvalidArgs(m)
            }
        }
    }
}

/// A capability handler. It gets the whole App, so capabilities can also manage modules.
pub type CapabilityFn = Arc<dyn Fn(&mut App, Value) -> Result<Value, CapError> + Send + Sync>;

/// What a script may see of a capability's result: it takes out what only the host may.
pub type ScriptView = fn(&mut Value);

/// Gets the result of each queued invocation as the host sees it, by ticket, at the invoke
/// boundary.
pub type ResultSink = Arc<dyn Fn(u64, &Result<Value, CapError>) + Send + Sync>;

type BoundarySink = Box<dyn Fn(&Registry) + Send + Sync>;

struct Entry {
    desc: CapabilityDesc,
    handler: CapabilityFn,
    script_view: Option<ScriptView>,
}

/// The capability catalog: capabilities of enabled modules, keyed by id, each owned by a module.
#[derive(Default)]
pub struct CapabilityRegistry {
    entries: BTreeMap<String, Entry>,
    /// Alias to the id it stands for.
    aliases: BTreeMap<String, String>,
    version: u64,
    /// Each sink of queued results, with the module that added it.
    sinks: Vec<(String, ResultSink)>,
    boundary_sinks: Vec<(String, BoundarySink)>,
}

impl CapabilityRegistry {
    /// Bumped on every registration and removal.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The capability with this id or alias.
    pub fn get(&self, id: &str) -> Option<&CapabilityDesc> {
        self.entry(id).map(|e| &e.desc)
    }

    fn entry(&self, id: &str) -> Option<&Entry> {
        let id = self.aliases.get(id).map_or(id, String::as_str);
        self.entries.get(id)
    }

    /// `(owning module, descriptor)` in id order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &CapabilityDesc)> {
        self.entries
            .values()
            .map(|e| (e.desc.module.as_str(), &e.desc))
    }

    pub fn of_module<'a>(&'a self, module: &'a str) -> impl Iterator<Item = &'a CapabilityDesc> {
        self.iter()
            .filter(move |(m, _)| *m == module)
            .map(|(_, d)| d)
    }

    /// `{version, capabilities: [descriptor]}`.
    pub fn to_json(&self) -> Value {
        let caps: Vec<Value> = self.entries.values().map(|e| e.desc.to_json()).collect();
        json!({ "version": self.version, "capabilities": caps })
    }

    pub(crate) fn insert(
        &mut self,
        module: &str,
        mut desc: CapabilityDesc,
        handler: CapabilityFn,
    ) -> Result<(), ModuleError> {
        for id in std::iter::once(&desc.id).chain(&desc.aliases) {
            if let Some(e) = self.entry(id) {
                return Err(ModuleError::DuplicateCapability {
                    id: id.clone(),
                    owner: e.desc.module.clone(),
                });
            }
        }
        desc.module = module.to_string();
        for alias in &desc.aliases {
            self.aliases.insert(alias.clone(), desc.id.clone());
        }
        self.entries.insert(
            desc.id.clone(),
            Entry {
                desc,
                handler,
                script_view: None,
            },
        );
        self.version += 1;
        Ok(())
    }

    /// Gives the capability `id`, which `module` registered, `view`.
    pub(crate) fn set_script_view(
        &mut self,
        module: &str,
        id: &str,
        view: ScriptView,
    ) -> Result<(), ModuleError> {
        match self.entries.get_mut(id) {
            Some(e) if e.desc.module == module => {
                e.script_view = Some(view);
                Ok(())
            }
            _ => Err(ModuleError::Failed(format!(
                "`{module}` registered no capability `{id}` to give a script view"
            ))),
        }
    }

    /// The result `result` of the capability `id` as a script may see it.
    pub(crate) fn for_scripts(&self, id: &str, result: &mut Result<Value, CapError>) {
        let view = self.entry(id).and_then(|e| e.script_view);
        if let (Some(view), Ok(value)) = (view, result) {
            view(value);
        }
    }

    pub(crate) fn add_sink(&mut self, module: &str, sink: ResultSink) {
        self.sinks.push((module.to_string(), sink));
    }

    pub(crate) fn sinks(&self) -> Vec<ResultSink> {
        self.sinks.iter().map(|(_, sink)| sink.clone()).collect()
    }

    pub(crate) fn add_boundary_sink(&mut self, module: &str, sink: BoundarySink) {
        self.boundary_sinks.push((module.to_string(), sink));
    }

    pub(crate) fn finish_invocations(&self, registry: &Registry) {
        for (_, sink) in &self.boundary_sinks {
            sink(registry);
        }
    }

    pub(crate) fn remove_module(&mut self, module: &str) {
        self.sinks.retain(|(owner, _)| owner != module);
        self.boundary_sinks.retain(|(owner, _)| owner != module);
        let before = self.entries.len();
        self.entries.retain(|_, e| e.desc.module != module);
        let entries = &self.entries;
        self.aliases.retain(|_, id| entries.contains_key(id));
        if self.entries.len() != before {
            self.version += 1;
        }
    }

    /// Up to `n` registered ids ordered by edit distance to `id`.
    pub(crate) fn closest(&self, id: &str, n: usize) -> Vec<String> {
        let mut ids: Vec<(usize, &String)> = self
            .entries
            .keys()
            .map(|k| (edit_distance(id, k), k))
            .collect();
        ids.sort();
        ids.into_iter().take(n).map(|(_, k)| k.clone()).collect()
    }

    pub(crate) fn handler(&self, id: &str) -> Option<(&CapabilityDesc, CapabilityFn)> {
        self.entry(id).map(|e| (&e.desc, e.handler.clone()))
    }
}

pub(crate) fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (diag + (ca != *cb) as usize)
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            diag = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}
