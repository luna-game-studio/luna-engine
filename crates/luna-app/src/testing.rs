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

/// The id of a scheduled system, for tests replaying its effects through the App.
pub fn system_id(app: &App, name: &str) -> Option<luna_ecs::SystemId> {
    app.schedule
        .systems()
        .find_map(|(id, desc)| (desc.name == name).then_some(id))
}

/// Checks that `module` keeps the module contract: its name is `<owner>.<area>`, its version
/// is semver, it loaded in the App from `make_app`, and at most [`MAX_EXCLUSIVE_SYSTEMS`]
/// systems skip declaring their access.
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
    let systems = app
        .schedule
        .systems()
        .filter(|(id, _)| rec.systems.iter().any(|(s, _)| s == id));
    let mut exclusive = 0;
    for (_, d) in systems {
        exclusive += d.exclusive as usize;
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

/// Checks every API table `module` provides in the App from `make_app` against its lock,
/// `<dir>/<table>.lock.json`, the description at the last release, by
/// [`check_append_only`]. With `LUNA_UPDATE_LOCKS=1` in the environment it writes each lock
/// from the table's description instead, unless the lock it would replace does not allow the
/// change: that lock is kept, and the change is reported.
///
/// Returns every problem found.
pub fn check_api_locks(
    make_app: impl Fn() -> App,
    module: &str,
    dir: &std::path::Path,
) -> Result<(), Vec<String>> {
    let app = make_app();
    let update = std::env::var("LUNA_UPDATE_LOCKS").is_ok_and(|v| v == "1");
    let mut problems = Vec::new();
    let tables = app.apis.descriptions(module);
    if tables.is_empty() {
        problems.push(format!("module `{module}` provides no API table"));
    }
    for current in tables {
        let name = current["api"]["name"].as_str().unwrap_or_default();
        let path = dir.join(format!("{name}.lock.json"));
        let lock = std::fs::read_to_string(&path).map_err(|e| e.to_string());
        let lock = lock.and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()));
        let found = match lock {
            Ok(lock) => check_append_only(&lock, &current),
            Err(_) if update => Ok(()),
            Err(e) => Err(format!(
                "{e}; run the test with LUNA_UPDATE_LOCKS=1 to write the lock"
            )),
        };
        match found {
            Err(e) if update => problems.push(format!(
                "`{name}` ({}): {e}; the lock is kept",
                path.display()
            )),
            Err(e) => problems.push(format!("`{name}` ({}): {e}", path.display())),
            Ok(()) if update => {
                let text = serde_json::to_string_pretty(&current).expect("descriptions serialize");
                if let Err(e) = std::fs::write(&path, text + "\n") {
                    problems.push(format!("{}: {e}", path.display()));
                }
            }
            Ok(()) => {}
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// Why `current` is not an append-only successor of `lock`, both API table descriptions or both
/// `abi.json`s: the name, major and status codes stay, the minor does not go down, existing
/// entries may gain `deprecated` and nothing else, new entries carry a `since` above the lock's
/// minor and at most the current one, and entries whose index is their id (every API entry,
/// and host functions) are only appended.
pub fn check_append_only(lock: &Value, current: &Value) -> Result<(), String> {
    let functions = |v: &Value| v["functions"].as_array().cloned().unwrap_or_default();
    let head = |v: &Value| v.get("api").unwrap_or(&v["abi"]).clone();
    let minor = |v: &Value| head(v)["minor"].as_u64().unwrap_or(0);
    let without_deprecated = |f: &Value| {
        let mut f = f.clone();
        if let Some(o) = f.as_object_mut() {
            o.remove("deprecated");
        }
        f
    };
    let table_names = |v: &Value| -> Vec<Value> {
        let host = |f: &&Value| {
            let host = Value::from("host");
            f["surfaces"].as_array().is_none_or(|s| s.contains(&host))
        };
        let names = functions(v);
        names
            .iter()
            .filter(host)
            .map(|f| f["name"].clone())
            .collect()
    };
    let (old, new) = (head(lock), head(current));
    if new["major"] != old["major"] || new["name"] != old["name"] || minor(current) < minor(lock) {
        return Err(format!("version went from {old} to {new}"));
    }
    let status = |v: &Value| v["status"].as_array().cloned().unwrap_or_default();
    if !status(current).starts_with(&status(lock)) {
        return Err("status codes may only be appended".into());
    }
    let (locked, now) = (functions(lock), functions(current));
    let mut seen = std::collections::HashSet::new();
    for f in &now {
        let name = f["name"].as_str().unwrap_or("");
        if !seen.insert(name) {
            return Err(format!("`{name}` is described twice"));
        }
    }
    for old in &locked {
        let name = old["name"].as_str().unwrap_or("");
        let Some(new) = now.iter().find(|f| f["name"] == old["name"]) else {
            return Err(format!("`{name}` was removed"));
        };
        if without_deprecated(new) != without_deprecated(old)
            || (old.get("deprecated").is_some() && new.get("deprecated") != old.get("deprecated"))
        {
            return Err(format!("`{name}` changed; only `deprecated` may be added"));
        }
    }
    for new in &now {
        let name = new["name"].as_str().unwrap_or("");
        let is_new = !locked.iter().any(|f| f["name"] == new["name"]);
        let since = new["since"].as_u64();
        if is_new && !(since > Some(minor(lock)) && since <= Some(minor(current))) {
            return Err(format!(
                "`{name}` is new, so its `since` must be a minor above {} and at most {}",
                minor(lock),
                minor(current)
            ));
        }
    }
    if !table_names(current).starts_with(&table_names(lock)) {
        return Err("host functions and API entries may only be appended at the end".into());
    }
    Ok(())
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
