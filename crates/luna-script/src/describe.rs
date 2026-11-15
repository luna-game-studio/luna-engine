//! `script.describe`: the TypeScript declarations `script.eval` code is written against: the
//! `luna` runtime, a contract module, or one API table, component or channel of one, with the
//! doc summary and `eval` examples of each item declared.

use luna_app::{App, CapError, ModuleState};
use serde_json::{Value, json};

use crate::contract::ContractModule;
use crate::dts::{LUNA_D_TS, api_declaration, contract_declarations, data_declaration};

/// The summary and `eval` examples of the doc entries `ids` that exist.
fn docs(app: &mut App, ids: &[String]) -> Vec<Value> {
    let mut out = Vec::new();
    for id in ids {
        let Ok(got) = app.invoke("docs.get", json!({ "id": id })) else {
            continue;
        };
        let entry = &got["entry"];
        let examples = entry["examples"].as_array().into_iter().flatten();
        let eval: Vec<&Value> = examples.filter(|x| x["lang"] == "eval").collect();
        out.push(json!({ "id": id, "summary": entry["summary"], "examples": eval }));
    }
    out
}

/// How `script.eval` code imports `name` from `module`, and the runtime types it is declared in.
fn header(module: &str, name: &str) -> String {
    format!(
        "// script.eval imports it as: import {{ {name} }} from \"{module}\";\nimport type {{ \
         ApiTable, ChannelHandle, ComponentHandle, Entity }} from \"luna\";\n\n"
    )
}

/// `script.describe { module? | api? | component? | channel? } -> { declarations, docs }`.
pub(crate) fn describe(app: &mut App, args: Value) -> Result<Value, CapError> {
    let kinds = ["module", "api", "component", "channel"];
    let given: Vec<(&str, &Value)> = kinds
        .into_iter()
        .filter_map(|k| args.get(k).map(|v| (k, v)))
        .collect();
    let (kind, name) = match given[..] {
        [] => return Ok(json!({ "declarations": LUNA_D_TS, "docs": [] })),
        [(k, v)] => (
            k,
            v.as_str()
                .ok_or_else(|| CapError::InvalidArgs(format!("`{k}` must be a string")))?,
        ),
        _ => {
            return Err(CapError::InvalidArgs(
                "give one of `module`, `api`, `component` or `channel`".into(),
            ));
        }
    };
    let modules = app.modules().into_iter();
    let enabled = modules.filter(|m| matches!(m.state, ModuleState::Enabled | ModuleState::Core));
    let names: Vec<String> = enabled.map(|m| m.manifest.name).collect();
    for module in names {
        let Some(exports) = app.exports(&module) else {
            continue;
        };
        let c = ContractModule::new(&app.registry, &exports);
        let named = |d: &Value| d["name"] == name;
        let (declarations, ids) = match kind {
            "module" if module == name => {
                let data = c.components.iter().chain(&c.channels);
                let data = data.filter_map(|(_, _, d)| d["name"].as_str());
                let mut ids: Vec<String> = data.map(str::to_string).collect();
                ids.extend(c.apis.iter().flat_map(|(_, d)| entry_ids(d)));
                let text = contract_declarations(app, &module).unwrap_or_default();
                (text, ids)
            }
            "component" | "channel" => {
                let (list, handle) = if kind == "component" {
                    (&c.components, "ComponentHandle")
                } else {
                    (&c.channels, "ChannelHandle")
                };
                let Some((export, _, desc)) = list.iter().find(|(_, _, d)| named(d)) else {
                    continue;
                };
                let text = header(&module, export) + &data_declaration(app, export, desc, handle);
                (text, vec![name.to_string()])
            }
            "api" => {
                let Some((export, d)) = c.apis.iter().find(|(_, d)| d["api"]["name"] == name)
                else {
                    continue;
                };
                (
                    header(&module, export) + &api_declaration(app, export, d),
                    entry_ids(d),
                )
            }
            _ => continue,
        };
        let mut out = json!({ "declarations": declarations, "docs": docs(app, &ids) });
        if kind == "module" {
            out["functions"] = functions(app, name);
        }
        return Ok(out);
    }
    Err(CapError::NotFound(format!(
        "no enabled module has the {kind} `{name}`"
    )))
}

/// Each function of script module `module` with its key, position and form (`compiled`,
/// `jit`, `interpreted` or `stale`) when it was loaded with a library or through the typed
/// tier; null otherwise.
fn functions(app: &App, module: &str) -> Value {
    let w = &app.registry;
    let blob = (w
        .find_singleton(crate::MODULE)
        .zip(w.blob_id(crate::SCRIPTS)))
    .and_then(|(e, b)| w.blob(e, b));
    let all: Option<Value> = blob.and_then(|b| serde_json::from_slice(b).ok());
    all.map_or(Value::Null, |a| a[module]["functions"].clone())
}

/// The doc ids of a table's entries: `<table>.<entry>`.
fn entry_ids(d: &Value) -> Vec<String> {
    let table = d["api"]["name"].as_str().unwrap_or_default();
    let functions = d["functions"].as_array().into_iter().flatten();
    let names = functions.filter_map(|f| f["name"].as_str());
    names.map(|n| format!("{table}.{n}")).collect()
}
