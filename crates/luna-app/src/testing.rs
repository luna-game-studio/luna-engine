//! Test helpers for module authors.

use serde_json::Value;

use crate::{App, CapabilityDesc};

/// Checks that `module` describes what it does well enough for agents:
/// it registers at least one capability, and each capability has an id of the form
/// `<area>.<name>` or `<area>.<group>.<name>` (`a-z`, `0-9`, `_`), a non-empty summary, an object input schema and at least
/// one example. Each example must name the schema's required arguments and run successfully
/// on its own fresh App from `make_app`, which must contain the module.
///
/// Returns every problem found.
pub fn check_capabilities(make_app: impl Fn() -> App, module: &str) -> Result<(), Vec<String>> {
    let app = make_app();
    let descs: Vec<CapabilityDesc> = app.capabilities().of_module(module).cloned().collect();
    let mut problems = Vec::new();
    if descs.is_empty() {
        problems.push(format!("module `{module}` registers no capabilities"));
    }
    for d in &descs {
        let id = &d.id;
        if !valid_id(id) {
            problems.push(format!(
                "`{id}`: id must be `<area>.<name>` or `<area>.<group>.<name>` using only a-z, 0-9 and _"
            ));
        }
        if d.summary.trim().is_empty() {
            problems.push(format!("`{id}`: summary is empty"));
        }
        if d.input_schema.get("type").and_then(Value::as_str) != Some("object") {
            problems.push(format!("`{id}`: input_schema must be an object schema"));
        }
        if d.examples.is_empty() {
            problems.push(format!("`{id}`: has no examples"));
        }
        let required = d
            .input_schema
            .get("required")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for ex in &d.examples {
            let missing: Vec<&str> = required
                .iter()
                .filter_map(Value::as_str)
                .filter(|k| ex.args.get(k).is_none())
                .collect();
            if !missing.is_empty() {
                problems.push(format!(
                    "`{id}`: example \"{}\" lacks required arguments {missing:?}",
                    ex.note
                ));
            } else if let Err(e) = make_app().invoke(id, ex.args.clone()) {
                problems.push(format!("`{id}`: example \"{}\" failed: {e}", ex.note));
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

fn valid_id(id: &str) -> bool {
    let part = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    let parts: Vec<&str> = id.split('.').collect();
    (2..=3).contains(&parts.len()) && parts.iter().all(|p| part(p))
}
