//! `abi.json` may only grow from `abi.lock.json`, the last released description: existing
//! entries may gain `deprecated` and nothing else, new entries carry a new `since`, host
//! functions are appended at the end of the table, and the status table only gains codes. Each
//! API table description (`<crate>/api/<name>.luna` for a crate under `crates/` or `examples/`,
//! and a script module's `api/<name>.luna` under `<crate>/examples/` or `scripts/`) grows from its
//! `<name>.lock.luna` by the same rules, compared in their JSON form; all its entries are
//! appended, since an entry's index is its id.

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

/// `abi` (`{major, minor}`) of the host ABI, `api` (`{name, minor}`) of an API table.
fn head(v: &Value) -> &Value {
    v.get("api").unwrap_or(&v["abi"])
}

fn minor(v: &Value) -> u64 {
    head(v)["minor"].as_u64().unwrap_or(0)
}

fn without_deprecated(f: &Value) -> Value {
    let mut f = f.clone();
    if let Some(o) = f.as_object_mut() {
        o.remove("deprecated");
    }
    f
}

/// The entries whose index is their id: host functions, and every entry of an API table.
fn table_names(v: &Value) -> Vec<&str> {
    functions(v)
        .iter()
        .filter(|f| {
            f["surfaces"]
                .as_array()
                .is_none_or(|s| s.contains(&json!("host")))
        })
        .filter_map(|f| f["name"].as_str())
        .collect()
}

/// Why `current` is not an append-only successor of `lock`.
fn check(lock: &Value, current: &Value) -> Result<(), String> {
    let (old, new) = (head(lock), head(current));
    if new["major"] != old["major"] || new["name"] != old["name"] || minor(current) < minor(lock) {
        return Err(format!("version went from {old} to {new}"));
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
    if !table_names(current).starts_with(&table_names(lock)) {
        return Err("host functions and API entries may only be appended at the end".into());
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

/// The `api` directories under `dir`, at any depth.
fn api_dirs(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries {
        let path = e.unwrap().path();
        if !path.is_dir() {
            continue;
        }
        if path.file_name().is_some_and(|n| n == "api") {
            out.push(path.clone());
        }
        api_dirs(&path, out);
    }
}

/// Every `<name>.luna` next to its `<name>.lock.luna` in `<crate>/api/` and, for script
/// modules, in the `api/` directories under `<crate>/examples/` and `<crate>/scripts/`, for every
/// crate under `crates/` and `examples/`, as `(lock, current)` texts.
fn api_files() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let crates = ["crates", "examples"].map(|d| std::fs::read_dir(root.join(d)).unwrap());
    let mut dirs = Vec::new();
    for dir in crates.into_iter().flatten() {
        let dir = dir.unwrap().path();
        dirs.push(dir.join("api"));
        api_dirs(&dir.join("examples"), &mut dirs);
        api_dirs(&dir.join("scripts"), &mut dirs);
    }
    let mut found = Vec::new();
    for api in dirs {
        let Ok(files) = std::fs::read_dir(&api) else {
            continue;
        };
        for f in files {
            let path = f.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            let Some(stem) = name.strip_suffix(".luna") else {
                continue;
            };
            if stem.ends_with(".lock") {
                continue;
            }
            let lock = api.join(format!("{stem}.lock.luna"));
            assert!(lock.exists(), "{} has no lock file", path.display());
            let read = |p: &Path| std::fs::read_to_string(p).unwrap();
            found.push((read(&lock), read(&path)));
        }
    }
    found
}

/// The description in its JSON form.
fn described(text: &str) -> Value {
    let desc = luna_app::ApiDesc::parse(text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    desc.description().clone()
}

/// [`api_files`] in their JSON form.
fn api_descriptions() -> Vec<(Value, Value)> {
    let files = api_files().into_iter();
    files.map(|(l, c)| (described(&l), described(&c))).collect()
}

#[test]
fn api_descriptions_round_trip_and_the_append_only_check_reads_them() {
    let files = api_files();
    assert_eq!(
        files.len(),
        34,
        "every table's description and lock are found"
    );
    for text in files.iter().flat_map(|(l, c)| [l, c]) {
        let written = luna_app::ApiDesc::parse(text).unwrap().to_text().unwrap();
        assert_eq!(&written, text, "the file is in the writer's canonical form");
    }
    for (lock, current) in &files {
        check(&described(lock), &described(current)).unwrap();
    }
}

#[test]
fn every_api_table_description_only_grows_from_its_lock() {
    let found = api_descriptions();
    assert!(
        found.iter().any(|(_, d)| d["api"]["name"] == "counter.v1"),
        "the counter example's API is checked"
    );
    for (lock, current) in found {
        check(&lock, &current).unwrap_or_else(|e| panic!("{}: {e}", current["api"]["name"]));
    }
}

#[test]
fn a_script_api_description_is_checked_append_only() {
    let found = api_descriptions();
    let turret = found
        .iter()
        .find(|(_, d)| d["api"]["name"] == "game.turret.v1");
    let (lock, current) = turret.expect("the turret script's table is found beside the script");
    check(lock, current).unwrap();
    let mut shrunk = current.clone();
    shrunk["functions"].as_array_mut().unwrap().remove(1);
    assert!(check(lock, &shrunk).unwrap_err().contains("removed"));
}

fn api_sample() -> Value {
    json!({
        "api": {"name": "game.nav.v1", "minor": 0},
        "functions": [
            {"name": "path", "since": 0, "thread": "chunk", "input": {}, "output": {}},
            {"name": "bake", "since": 0, "thread": "exclusive", "input": {}, "output": {}}
        ]
    })
}

#[test]
fn reordering_api_entries_fails_because_an_entry_id_is_its_index() {
    let mut current = api_sample();
    current["functions"].as_array_mut().unwrap().swap(0, 1);
    assert!(
        check(&api_sample(), &current)
            .unwrap_err()
            .contains("appended")
    );
}

#[test]
fn a_new_api_entry_needs_a_new_minor_and_renaming_the_table_fails() {
    let mut current = api_sample();
    let added = json!({"name": "clear", "since": 0, "thread": "exclusive"});
    current["functions"].as_array_mut().unwrap().push(added);
    assert!(
        check(&api_sample(), &current)
            .unwrap_err()
            .contains("since")
    );
    current["api"]["minor"] = json!(1);
    current["functions"][2]["since"] = json!(1);
    check(&api_sample(), &current).unwrap();
    current["api"]["name"] = json!("game.nav.v2");
    assert!(check(&api_sample(), &current).is_err());
}

#[test]
fn a_major_version_change_fails() {
    let mut current = sample();
    current["abi"]["major"] = json!(3);
    assert!(check(&sample(), &current).is_err());
}
