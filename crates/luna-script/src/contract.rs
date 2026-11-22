//! Contract modules: the JavaScript module named after a module (`luna.scene`) through which a
//! script imports that module's component and channel handles and its API tables. Generated
//! when the importing script module loads, from the Registry's descriptors and the providers'
//! descriptions, so they always match the running modules.

use std::collections::{BTreeSet, HashSet};

use luna_app::reflect::describe;
use luna_app::{Contract, ModuleExports};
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

pub(crate) use luna_js2rs::{api_name, data_name};

impl ContractModule {
    pub(crate) fn new(registry: &Registry, exports: &ModuleExports) -> ContractModule {
        Self::selected(
            registry,
            &exports.manifest.name,
            &exports.owned,
            &exports.apis,
            None,
        )
    }

    pub(crate) fn selected<'a>(
        registry: &Registry,
        module: &str,
        owned: &Contract,
        apis: impl IntoIterator<Item = &'a Value>,
        names: Option<&BTreeSet<String>>,
    ) -> ContractModule {
        // shortcut: a second export with the same name is left out; prefix names if modules
        // start registering the same short name twice.
        let mut used = HashSet::new();
        let mut fresh = |name: String| {
            (used.insert(name.clone()) && names.is_none_or(|names| names.contains(&name)))
                .then_some(name)
        };
        // In the order of their names, as contract files list them.
        let (mut components, mut channels) = (owned.components.clone(), owned.channels.clone());
        components.sort();
        channels.sort();
        let mut apis: Vec<_> = apis.into_iter().collect();
        apis.sort_by(|a, b| a["api"]["name"].as_str().cmp(&b["api"]["name"].as_str()));
        let components = components.iter().filter_map(|n| {
            let id = registry.component_id_by_name(n)?;
            let desc = registry.component_desc(id)?;
            Some((fresh(data_name(n))?, id.0, describe(desc)))
        });
        let components = components.collect();
        let channels = channels.iter().filter_map(|n| {
            let id = registry.channel_id(n)?;
            let desc = registry.channel_desc(id)?;
            let record = describe(&desc.record);
            Some((fresh(data_name(n))?, id.0, record))
        });
        let channels = channels.collect();
        let apis = apis.into_iter().filter_map(|d| {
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
    pub(crate) fn typed(&self, module: &str) -> luna_js2rs::Contract {
        let pair = |(n, _, d): &(String, u32, Value)| (n.clone(), d.clone());
        luna_js2rs::Contract {
            module: module.to_string(),
            components: self.components.iter().map(pair).collect(),
            channels: self.channels.iter().map(pair).collect(),
            apis: self.apis.clone(),
            ..luna_js2rs::Contract::default()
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
