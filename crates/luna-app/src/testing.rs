//! Test helpers for module authors.

use serde_json::Value;

mod docs;
#[cfg(not(target_arch = "wasm32"))]
pub use docs::translatable;
pub use docs::{DocsReport, TranslationState, check_docs};

use crate::{App, CapabilityDesc};

/// Puts a copy of docs directory `from`, its kind directories included, at `to`, as installing
/// a hot module does. What `to` held goes first, so a file `from` no longer has is not read as
/// the module's.
pub fn install_docs(from: &std::path::Path, to: &std::path::Path) {
    let _ = std::fs::remove_dir_all(to);
    copy_dir(from, to);
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for f in std::fs::read_dir(from).unwrap() {
        let f = f.unwrap().path();
        let into = to.join(f.file_name().unwrap());
        match f.is_dir() {
            true => copy_dir(&f, &into),
            false => drop(std::fs::copy(&f, into).unwrap()),
        }
    }
}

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

/// Exclusive systems a module may have: systems that take the whole Registry instead of declaring
/// their access.
pub const MAX_EXCLUSIVE_SYSTEMS: usize = 2;

/// Checks that `module` keeps the module contract: its name is `<owner>.<area>`, its version
/// is semver, it loaded in the App from `make_app`, the components, channels and blobs it
/// registers match its manifest's `contract`, every label its systems carry is in
/// `provides.labels`, and at most [`MAX_EXCLUSIVE_SYSTEMS`] systems skip declaring their access.
///
/// Returns every problem found.
pub fn check_module(make_app: impl Fn() -> App, module: &str) -> Result<(), Vec<String>> {
    let app = make_app();
    let Some(rec) = app.modules.iter().find(|r| r.manifest.name == module) else {
        return Err(vec![format!("no module named `{module}`")]);
    };
    let m = &rec.manifest;
    let mut problems = Vec::new();
    let mut problem = |p: String| problems.push(format!("`{module}`: {p}"));
    if !valid_name(module) {
        problem("name must be `<owner>.<area>` using only a-z, 0-9 and _".into());
    }
    if semver::Version::parse(&m.version).is_err() {
        problem(format!("version `{}` is not semver", m.version));
    }
    let state = app.module_state(module);
    if state != Some(crate::ModuleState::Enabled) {
        problem(format!("is {state:?} after `make_app`, not enabled"));
    }
    match &m.contract {
        Some(c) => {
            for name in c.missing(&rec.owned) {
                problem(format!(
                    "contract lists `{name}`, which it does not register"
                ));
            }
            for name in c.undeclared(&rec.owned) {
                problem(format!(
                    "registers `{name}`, which its contract does not list"
                ));
            }
        }
        None => {
            let o = &rec.owned;
            if let Some(name) = o
                .components
                .iter()
                .chain(&o.channels)
                .chain(&o.blobs)
                .next()
            {
                problem(format!(
                    "registers `{name}` but its manifest has no contract"
                ));
            }
        }
    }
    let systems = app
        .schedule
        .systems()
        .filter(|(id, _)| rec.systems.iter().any(|(s, _)| s == id));
    let mut exclusive = 0;
    for (_, d) in systems {
        exclusive += d.exclusive as usize;
        for label in d.labels.iter().filter(|l| !m.provides.labels.contains(l)) {
            problem(format!(
                "system `{}` has label `{label}`, which `provides.labels` does not list",
                d.name
            ));
        }
    }
    if exclusive > MAX_EXCLUSIVE_SYSTEMS {
        problem(format!(
            "{exclusive} exclusive systems; at most {MAX_EXCLUSIVE_SYSTEMS} may skip declaring their access"
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

fn valid_name(name: &str) -> bool {
    let parts: Vec<&str> = name.split('.').collect();
    parts.len() >= 2 && parts.iter().all(|p| valid_part(p))
}

fn valid_part(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The verbs a capability id may end with. Adding one needs a reason: agents search by verb.
/// `stats` is the one noun, kept for counters.
pub const VERBS: &[&str] = &[
    "get",
    "list",
    "find",
    "describe",
    "explain",
    "set",
    "create",
    "remove",
    "spawn",
    "despawn",
    "attach",
    "detach",
    "load",
    "save",
    "restore",
    "import",
    "instantiate",
    "step",
    "pause",
    "resume",
    "enable",
    "disable",
    "reload",
    "send",
    "read",
    "press",
    "select",
    "click",
    "move",
    "drag",
    "scroll",
    "key",
    "type",
    "cast",
    "apply",
    "query",
    "simulate",
    "screenshot",
    "search",
    // Handing a link to the system's handler is neither a set nor a send.
    "open",
    // Stopping the whole program is not a pause or a disable: nothing resumes it.
    "exit",
    // Running an agent's code against the engine is none of the verbs above.
    "eval",
    "stats",
    // Validating without an effect is neither a get nor a describe.
    "check",
    // Cooking files into a pack is none of the verbs above.
    "pack",
];

/// Areas named other than their module's short name, and the module that owns each.
const AREA_OWNERS: &[(&str, &str)] = &[
    ("ecs", crate::CORE),
    ("module", crate::CORE),
    ("schedule", crate::CORE),
    ("docs", crate::CORE),
    ("render", "luna.renderer"),
    ("asset", "luna.assets"),
];

/// Checks that ids `module` registers are `<area>.<verb>` or `<area>.<group>.<verb>` using only
/// `a-z`, `0-9` and `_`, that the verb is in [`VERBS`], and that the area is the module's: its
/// short name (`physics` for `luna.physics`) or an area it owns by name (`render` for
/// `luna.renderer`).
///
/// Returns one problem per broken rule.
pub fn check_capability_ids<'a>(
    module: &str,
    ids: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let short = module.rsplit('.').next().unwrap_or(module);
    let mut problems = Vec::new();
    for id in ids {
        if !valid_id(id) {
            problems.push(format!(
                "`{id}`: id must be `<area>.<verb>` or `<area>.<group>.<verb>` using only a-z, 0-9 and _"
            ));
            continue;
        }
        let (area, verb) = (
            id.split('.').next().unwrap(),
            id.rsplit('.').next().unwrap(),
        );
        if !VERBS.contains(&verb) {
            problems.push(format!(
                "`{id}`: `{verb}` is not a capability verb; use one of {}",
                VERBS.join(", ")
            ));
        }
        let owner = AREA_OWNERS
            .iter()
            .find(|(a, _)| *a == area)
            .map(|(_, m)| *m);
        if owner.map_or(area != short, |m| m != module) {
            problems.push(format!(
                "`{id}`: area `{area}` is not module `{module}`'s; use `{short}`"
            ));
        }
    }
    problems
}

fn valid_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('.').collect();
    (2..=3).contains(&parts.len()) && parts.iter().all(|p| valid_part(p))
}
