//! Engine-link messages: JSON-RPC 2.0 values, one per WebSocket text frame.

use luna_app::{App, CapError};
use serde_json::{Value, json};

const INVALID_PARAMS: i64 = -32602;
const METHOD_NOT_FOUND: i64 = -32601;
const CAPABILITY_FAILED: i64 = -32000;

/// Answers a bridge request; `None` for anything that is not a request.
pub fn handle(app: &mut App, msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg.get("method")?.as_str()?;
    let params = msg.get("params").unwrap_or(&Value::Null);
    let result = match method {
        "catalog" => Ok(app.catalog_json()),
        "invoke" => invoke(app, params),
        _ => Err((METHOD_NOT_FOUND, format!("unknown method `{method}`"))),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err((code, message)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
        }
    })
}

fn invoke(app: &mut App, params: &Value) -> Result<Value, (i64, String)> {
    let Some(id) = params.get("id").and_then(Value::as_str) else {
        return Err((INVALID_PARAMS, "missing capability `id`".into()));
    };
    let args = params.get("args").cloned().unwrap_or_else(|| json!({}));
    match app.invoke(id, args) {
        Ok(value) => Ok(json!({ "value": value })),
        Err(CapError::InvalidArgs(m)) => Err((INVALID_PARAMS, m)),
        Err(e @ CapError::Unknown { .. }) => Err((METHOD_NOT_FOUND, e.to_string())),
        Err(CapError::Failed(m)) => Err((CAPABILITY_FAILED, m)),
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
