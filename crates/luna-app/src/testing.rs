//! Test helpers for module authors.

use serde_json::Value;

use crate::{App, CapabilityDesc};

/// Checks that `module` describes what it does well enough for agents:
/// it registers at least one capability, and each capability has an id that passes
/// [`check_capability_ids`], a non-empty summary, an object input schema and at least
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
    problems.extend(check_capability_ids(
        module,
        descs.iter().map(|d| d.id.as_str()),
    ));
    for d in &descs {
        let id = &d.id;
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

/// The verbs a capability id may end with. Adding one needs a reason: agents search by verb.
/// `stats` is the one noun, kept for counters.
pub const VERBS: &[&str] = &[
    "get", "list", "find", "describe", "explain", "set", "create", "remove", "spawn", "despawn",
    "attach", "detach", "load", "save", "restore", "import", "instantiate", "step", "pause",
    "resume", "enable", "disable", "reload", "send", "read", "press", "select", "click", "move",
    "drag", "scroll", "key", "type", "cast", "query", "simulate", "screenshot", "stats",
];

/// Areas named other than their module's short name, and the module that owns each.
const AREA_OWNERS: &[(&str, &str)] = &[
    ("ecs", crate::CORE),
    ("module", crate::CORE),
    ("render", "luna.renderer"),
];

/// Ids registered before the verb rule. They are renamed, keeping the old id as an alias, by
/// the tickets that rework their modules; the list only shrinks.
pub const LEGACY_IDS: &[&str] = &[];

/// Checks that ids `module` registers are `<area>.<verb>` or `<area>.<group>.<verb>` using only
/// `a-z`, `0-9` and `_`, that the verb is in [`VERBS`], and that the area is the module's: its
/// short name (`physics` for `luna.physics`) or an area it owns by name (`render` for
/// `luna.renderer`). Ids in [`LEGACY_IDS`] skip the verb and area rules.
///
/// Returns one problem per broken rule.
pub fn check_capability_ids<'a>(module: &str, ids: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let short = module.rsplit('.').next().unwrap_or(module);
    let mut problems = Vec::new();
    for id in ids {
        if !valid_id(id) {
            problems.push(format!(
                "`{id}`: id must be `<area>.<verb>` or `<area>.<group>.<verb>` using only a-z, 0-9 and _"
            ));
            continue;
        }
        if LEGACY_IDS.contains(&id) {
            continue;
        }
        let (area, verb) = (id.split('.').next().unwrap(), id.rsplit('.').next().unwrap());
        if !VERBS.contains(&verb) {
            problems.push(format!(
                "`{id}`: `{verb}` is not a capability verb; use one of {}",
                VERBS.join(", ")
            ));
        }
        let owner = AREA_OWNERS.iter().find(|(a, _)| *a == area).map(|(_, m)| *m);
        if owner.map_or(area != short, |m| m != module) {
            problems.push(format!(
                "`{id}`: area `{area}` is not module `{module}`'s; use `{short}`"
            ));
        }
    }
    problems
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
