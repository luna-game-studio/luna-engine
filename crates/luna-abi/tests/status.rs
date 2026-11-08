//! One status table: the host ABI, the C API, `CapError` and the agent link's JSON-RPC errors
//! all follow the `status` table of `abi.json`.

use std::path::Path;

use luna_app::CapError;
use serde_json::Value;

/// `(code, name, JSON-RPC code)` rows of `abi.json`.
fn table() -> Vec<(i32, String, Option<i64>)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("abi.json");
    let abi: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    abi["status"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["code"].as_i64().unwrap() as i32,
                s["name"].as_str().unwrap().to_string(),
                s["jsonrpc"].as_i64(),
            )
        })
        .collect()
}

fn errors() -> impl Iterator<Item = (i32, String, i64)> {
    table()
        .into_iter()
        .filter_map(|(code, name, rpc)| Some((code, name, rpc?)))
}

#[test]
fn the_host_statuses_are_the_table() {
    let host: Vec<(i32, String)> = luna_abi::status::ALL
        .iter()
        .map(|(c, n)| (*c, n.to_string()))
        .collect();
    let table: Vec<(i32, String)> = table().into_iter().map(|(c, n, _)| (c, n)).collect();
    assert_eq!(host, table);
}

#[test]
fn the_c_statuses_are_the_table() {
    use luna_capi::*;
    let c = [
        (LUNA_OK, "OK"),
        (LUNA_ERR_INVALID, "INVALID"),
        (LUNA_ERR_NOT_FOUND, "NOT_FOUND"),
        (LUNA_ERR_WRONG_PHASE, "WRONG_PHASE"),
        (LUNA_ERR_DENIED, "DENIED"),
        (LUNA_ERR_CONFLICT, "CONFLICT"),
        (LUNA_ERR_LIMIT, "LIMIT"),
        (LUNA_ERR_FAILED, "FAILED"),
        (LUNA_ERR_PANIC, "PANIC"),
    ];
    let c: Vec<(i32, String)> = c.iter().map(|(v, n)| (*v, n.to_string())).collect();
    let table: Vec<(i32, String)> = table().into_iter().map(|(c, n, _)| (c, n)).collect();
    assert_eq!(c, table);
}

#[test]
fn every_error_status_is_a_cap_error_kind_with_that_status() {
    for (code, name, _) in errors() {
        assert_eq!(
            CapError::from_status(code, "m").status(),
            code,
            "{name} does not survive CapError"
        );
    }
}

#[test]
fn the_agent_link_reports_each_status_with_its_json_rpc_code_and_name() {
    for (code, name, rpc) in errors() {
        let error = luna_agent_link::protocol::rpc_error(&CapError::from_status(code, "m"));
        assert_eq!(error["code"], rpc, "{name}");
        assert_eq!(error["message"], "m", "{name}");
        assert_eq!(error["data"]["status"], name.as_str());
    }
}

#[test]
fn an_unknown_capability_is_method_not_found_with_status_not_found() {
    let unknown = CapError::Unknown {
        id: "x.get".into(),
        suggestions: vec![],
    };
    let error = luna_agent_link::protocol::rpc_error(&unknown);
    assert_eq!(error["code"], -32601);
    assert_eq!(error["data"]["status"], "NOT_FOUND");
}
