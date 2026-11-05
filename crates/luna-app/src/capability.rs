use std::collections::BTreeMap;
use std::sync::Arc;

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
    /// `<area>.<verb_noun>` or `<area>.<group>.<verb_noun>`, unique and stable.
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
        }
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
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CapError {
    /// No capability has this id; `suggestions` are the closest registered ids.
    Unknown {
        id: String,
        suggestions: Vec<String>,
    },
    InvalidArgs(String),
    Failed(String),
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
            CapError::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for CapError {}

impl From<ModuleError> for CapError {
    fn from(e: ModuleError) -> Self {
        CapError::Failed(e.to_string())
    }
}

/// A capability handler. It gets the whole App, so capabilities can also manage modules.
pub type CapabilityFn = Arc<dyn Fn(&mut App, Value) -> Result<Value, CapError> + Send + Sync>;

struct Entry {
    module: String,
    desc: CapabilityDesc,
    handler: CapabilityFn,
}

/// The capability catalog: capabilities of enabled modules, keyed by id, each owned by a module.
#[derive(Default)]
pub struct CapabilityRegistry {
    entries: BTreeMap<String, Entry>,
    version: u64,
}

impl CapabilityRegistry {
    /// Bumped on every registration and removal.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn get(&self, id: &str) -> Option<&CapabilityDesc> {
        self.entries.get(id).map(|e| &e.desc)
    }

    /// `(owning module, descriptor)` in id order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &CapabilityDesc)> {
        self.entries.values().map(|e| (e.module.as_str(), &e.desc))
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
        desc: CapabilityDesc,
        handler: CapabilityFn,
    ) -> Result<(), ModuleError> {
        if let Some(e) = self.entries.get(&desc.id) {
            return Err(ModuleError::DuplicateCapability {
                id: desc.id,
                owner: e.module.clone(),
            });
        }
        self.entries.insert(
            desc.id.clone(),
            Entry {
                module: module.to_string(),
                desc,
                handler,
            },
        );
        self.version += 1;
        Ok(())
    }

    pub(crate) fn remove_module(&mut self, module: &str) {
        let before = self.entries.len();
        self.entries.retain(|_, e| e.module != module);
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

    pub(crate) fn handler(&self, id: &str) -> Option<CapabilityFn> {
        self.entries.get(id).map(|e| e.handler.clone())
    }
}

fn edit_distance(a: &str, b: &str) -> usize {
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
