//! Contract modules: the JavaScript module named after a module (`luna.scene`) through which a
//! script imports that module's component and channel handles and its API tables. Generated
//! when the importing script module loads, from the Registry's descriptors and the providers'
//! descriptions, so they always match the running modules.

use std::collections::HashSet;

use luna_app::ModuleExports;
use luna_app::reflect::describe;
use luna_ecs::Registry;
use serde_json::{Value, json};

/// What a contract module exports. Descriptors are JSON in the shape `component()` registers.
pub(crate) struct ContractModule {
    /// Export name, id and descriptor of each component the module registered.
    pub(crate) components: Vec<(String, u32, Value)>,
    /// Export name, id and record descriptor of each channel.
    pub(crate) channels: Vec<(String, u32, Value)>,
    /// Export name and description of each API table it provides.
    pub(crate) apis: Vec<(String, Value)>,
}

/// `name` as a JavaScript identifier: other characters become `_`.
fn ident(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '$' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() || s.starts_with(|c: char| c.is_ascii_digit()) {
        s.insert(0, '_');
    }
    s
}

/// A component's or channel's export name: its name after the crate prefix (`Transform` for
/// `luna-scene::Transform`).
pub(crate) fn data_name(name: &str) -> String {
    ident(name.rsplit_once("::").map_or(name, |(_, short)| short))
}

/// An API table's export name: its name without the `.v<n>` suffix and the provider's name in
/// front (`query` for `luna.physics.query.v1` of `luna.physics`), else its last part (`scene`
/// for `luna.scene.v1`).
pub(crate) fn api_name(module: &str, table: &str) -> String {
    let base = match table.rsplit_once(".v") {
        Some((base, v)) if !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()) => base,
        _ => table,
    };
    let inner = base.strip_prefix(module).and_then(|s| s.strip_prefix('.'));
    let name = inner.unwrap_or_else(|| base.rsplit('.').next().unwrap_or(base));
    ident(name)
}

impl ContractModule {
    pub(crate) fn new(registry: &Registry, exports: &ModuleExports) -> ContractModule {
        // shortcut: a second export with the same name is left out; prefix names if modules
        // start registering the same short name twice.
        let mut used = HashSet::new();
        let mut fresh = |name: String| used.insert(name.clone()).then_some(name);
        let owned = &exports.owned;
        let components = owned.components.iter().filter_map(|n| {
            let id = registry.component_id_by_name(n)?;
            let desc = registry.component_desc(id)?;
            Some((fresh(data_name(n))?, id.0, describe(desc)))
        });
        let components = components.collect();
        let channels = owned.channels.iter().filter_map(|n| {
            let id = registry.channel_id(n)?;
            let desc = registry.channel_desc(id)?;
            let record = describe(&desc.record);
            Some((fresh(data_name(n))?, id.0, record))
        });
        let channels = channels.collect();
        let module = &exports.manifest.name;
        let apis = exports.apis.iter().filter_map(|d| {
            let table = d["api"]["name"].as_str()?;
            Some((fresh(api_name(module, table))?, d.clone()))
        });
        ContractModule {
            components,
            channels,
            apis: apis.collect(),
        }
    }

    /// The contract as the compiler takes it, of module `module`: what a module that imports
    /// it is typed against.
    pub(crate) fn typed(&self, module: &str) -> luna_tsc::Contract {
        let pair = |(n, _, d): &(String, u32, Value)| (n.clone(), d.clone());
        luna_tsc::Contract {
            module: module.to_string(),
            components: self.components.iter().map(pair).collect(),
            channels: self.channels.iter().map(pair).collect(),
            apis: self.apis.clone(),
            functions: Vec::new(),
        }
    }

    /// The module's JavaScript.
    pub(crate) fn js(&self) -> String {
        let mut js = format!(
            "import {{ handle }} from \"{}\";\n",
            crate::source::CONTRACT_RUNTIME
        );
        for (name, id, desc) in self.components.iter().chain(&self.channels) {
            js += &format!("export const {name} = handle({desc}, {id});\n");
        }
        for (name, d) in &self.apis {
            let table = json!({ "name": d["api"]["name"], "minor": d["api"]["minor"] });
            js += &format!(
                "export const {name} = Object.freeze({{ ...{table}, description: {d} }});\n"
            );
        }
        js
    }
}
