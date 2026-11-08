//! Engine-link messages: JSON-RPC 2.0 values, one per WebSocket text frame.

use luna_abi::status;
use luna_app::{App, CapError};
use serde_json::{Value, json};

const INVALID_PARAMS: i64 = -32602;
const METHOD_NOT_FOUND: i64 = -32601;
const INTERNAL_ERROR: i64 = -32603;
const SERVER_ERROR: i64 = -32000;

/// Answers a bridge request; `None` for anything that is not a request.
pub fn handle(app: &mut App, msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg.get("method")?.as_str()?;
    let params = msg.get("params").unwrap_or(&Value::Null);
    let result = match method {
        "catalog" => Ok(app.catalog_json()),
        "invoke" => invoke(app, params),
        _ => Err(error(
            METHOD_NOT_FOUND,
            format!("unknown method `{method}`"),
            status::NOT_FOUND,
        )),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
    })
}

/// The JSON-RPC error object for a failed capability: the status's JSON-RPC code (`INVALID`
/// is invalid params, `PANIC` an internal error, an unknown capability method-not-found, any
/// other status a server error), the message, and the status name as `data.status`.
pub fn rpc_error(e: &CapError) -> Value {
    let code = match (e, e.status()) {
        (CapError::Unknown { .. }, _) => METHOD_NOT_FOUND,
        (_, status::INVALID) => INVALID_PARAMS,
        (_, status::PANIC) => INTERNAL_ERROR,
        _ => SERVER_ERROR,
    };
    error(code, e.message(), e.status())
}

fn error(code: i64, message: String, status: i32) -> Value {
    json!({"code": code, "message": message, "data": {"status": status::name(status)}})
}

fn invoke(app: &mut App, params: &Value) -> Result<Value, Value> {
    let Some(id) = params.get("id").and_then(Value::as_str) else {
        return Err(error(
            INVALID_PARAMS,
            "missing capability `id`".into(),
            status::INVALID,
        ));
    };
    let args = params.get("args").cloned().unwrap_or_else(|| json!({}));
    match app.invoke(id, args) {
        Ok(value) => Ok(json!({ "value": value })),
        Err(e) => Err(rpc_error(&e)),
    }
}

/// The notification that makes this connection the bridge's current engine.
pub fn hello(app: &App) -> Value {
    let target = if cfg!(target_arch = "wasm32") {
        "web"
    } else {
        "native"
    };
    json!({"jsonrpc": "2.0", "method": "hello", "params": {
        "engine_version": env!("CARGO_PKG_VERSION"),
        "target": target,
        "catalog_version": app.catalog_version(),
    }})
}

/// Tells the bridge to fetch the catalog again.
pub fn catalog_changed(version: u64) -> Value {
    json!({"jsonrpc": "2.0", "method": "catalog_changed", "params": {"version": version}})
}
