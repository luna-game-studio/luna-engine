//! `abi.json` may only grow from `abi.lock.json`, the last released description: existing
//! entries may gain `deprecated` and nothing else, new entries carry a new `since`, host
//! functions are appended at the end of the table, and the status table only gains codes. API
//! tables are checked against their locks by the same rules, where all entries are appended,
//! since an entry's index is its id.

use std::path::Path;

use luna_app::testing::check_append_only as check;
use serde_json::{Value, json};

fn read(file: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{file}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{file}: {e}"))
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
