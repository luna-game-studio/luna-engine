//! `abi.json` may only grow from `abi.lock.json`, the last released description: existing
//! entries may gain `deprecated` and nothing else, new entries carry a new `since`, host
//! functions are appended at the end of the table, and the status table only gains codes.

use std::path::Path;

use serde_json::{Value, json};

fn read(file: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{file}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{file}: {e}"))
}

fn functions(v: &Value) -> &[Value] {
    v["functions"].as_array().map_or(&[], Vec::as_slice)
}

fn minor(v: &Value) -> u64 {
    v["abi"]["minor"].as_u64().unwrap_or(0)
}

fn without_deprecated(f: &Value) -> Value {
    let mut f = f.clone();
    if let Some(o) = f.as_object_mut() {
        o.remove("deprecated");
    }
    f
}

fn host_names(v: &Value) -> Vec<&str> {
    functions(v)
        .iter()
        .filter(|f| {
            f["surfaces"]
                .as_array()
                .is_some_and(|s| s.contains(&json!("host")))
        })
        .filter_map(|f| f["name"].as_str())
        .collect()
}

/// Why `current` is not an append-only successor of `lock`.
fn check(lock: &Value, current: &Value) -> Result<(), String> {
    if current["abi"]["major"] != lock["abi"]["major"] || minor(current) < minor(lock) {
        return Err(format!(
            "ABI version went from {} to {}",
            lock["abi"], current["abi"]
        ));
    }
    let (old, new) = (
        lock["status"].as_array().cloned().unwrap_or_default(),
        current["status"].as_array().cloned().unwrap_or_default(),
    );
    if !new.starts_with(&old) {
        return Err("status codes may only be appended".into());
    }
    let mut seen = std::collections::HashSet::new();
    for f in functions(current) {
        let name = f["name"].as_str().unwrap_or("");
        if !seen.insert(name) {
            return Err(format!("`{name}` is described twice"));
        }
    }
    for old in functions(lock) {
        let name = old["name"].as_str().unwrap_or("");
        let Some(new) = functions(current).iter().find(|f| f["name"] == old["name"]) else {
            return Err(format!("`{name}` was removed"));
        };
        if without_deprecated(new) != without_deprecated(old)
            || (old.get("deprecated").is_some() && new.get("deprecated") != old.get("deprecated"))
        {
            return Err(format!("`{name}` changed; only `deprecated` may be added"));
        }
    }
    for new in functions(current) {
        let name = new["name"].as_str().unwrap_or("");
        let is_new = !functions(lock).iter().any(|f| f["name"] == new["name"]);
        let since = new["since"].as_u64();
        if is_new && !(since > Some(minor(lock)) && since <= Some(minor(current))) {
            return Err(format!(
                "`{name}` is new, so its `since` must be a minor above {} and at most {}",
                minor(lock),
                minor(current)
            ));
        }
    }
    if !host_names(current).starts_with(&host_names(lock)) {
        return Err("host functions may only be appended at the end of the table".into());
    }
    Ok(())
}

#[test]
fn the_abi_description_only_grows_from_the_lock() {
    check(&read("abi.lock.json"), &read("abi.json")).unwrap();
}

fn sample() -> Value {
    json!({
        "abi": {"major": 2, "minor": 0},
        "status": [{"code": 0, "name": "OK"}, {"code": -1, "name": "INVALID"}],
        "functions": [
            {"name": "log", "surfaces": ["host"], "since": 0, "thread": "any",
             "params": [{"name": "level", "type": "uint32_t"}], "result": "void"},
            {"name": "get", "surfaces": ["host"], "since": 0, "thread": "exclusive",
             "params": [{"name": "run", "type": "uint64_t"}], "result": "int32_t"},
            {"name": "luna_app_create", "surfaces": ["capi"], "since": 0, "thread": "any",
             "params": [{"name": "out", "type": "LunaApp**"}], "result": "LunaStatus"}
        ]
    })
}

#[test]
fn an_unchanged_description_passes() {
    check(&sample(), &sample()).unwrap();
}

#[test]
fn removing_a_function_fails() {
    let mut current = sample();
    current["functions"].as_array_mut().unwrap().remove(2);
    assert!(check(&sample(), &current).unwrap_err().contains("removed"));
}

#[test]
fn changing_a_parameter_fails() {
    let mut current = sample();
    current["functions"][1]["params"][0]["type"] = json!("uint32_t");
    assert!(check(&sample(), &current).unwrap_err().contains("changed"));
}

#[test]
fn changing_a_thread_class_fails() {
    let mut current = sample();
    current["functions"][1]["thread"] = json!("chunk");
    assert!(check(&sample(), &current).is_err());
}

#[test]
fn deprecating_a_function_passes() {
    let mut current = sample();
    current["functions"][1]["deprecated"] = json!("use something else");
    check(&sample(), &current).unwrap();
}

#[test]
fn a_new_function_needs_a_new_minor_as_since() {
    let mut current = sample();
    let added = json!({"name": "blob_id", "surfaces": ["host"], "since": 0, "thread": "load",
                       "params": [], "result": "int32_t"});
    current["functions"]
        .as_array_mut()
        .unwrap()
        .insert(2, added);
    assert!(check(&sample(), &current).unwrap_err().contains("since"));
    current["abi"]["minor"] = json!(1);
    current["functions"][2]["since"] = json!(1);
    check(&sample(), &current).unwrap();
}

#[test]
fn host_functions_are_appended_at_the_end_of_the_table() {
    let mut current = sample();
    current["functions"].as_array_mut().unwrap().swap(0, 1);
    assert!(check(&sample(), &current).unwrap_err().contains("appended"));
}

#[test]
fn changing_a_status_code_fails() {
    let mut current = sample();
    current["status"][1]["code"] = json!(-2);
    assert!(check(&sample(), &current).unwrap_err().contains("status"));
}

#[test]
fn a_major_version_change_fails() {
    let mut current = sample();
    current["abi"]["major"] = json!(3);
    assert!(check(&sample(), &current).is_err());
}
