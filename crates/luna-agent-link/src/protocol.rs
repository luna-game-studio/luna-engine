//! Engine-link messages: JSON-RPC 2.0 values, one per WebSocket text frame.

use luna_abi::status;
use luna_app::CapError;
use serde_json::{Value, json};

const INVALID_PARAMS: i64 = -32602;
const METHOD_NOT_FOUND: i64 = -32601;
const INTERNAL_ERROR: i64 = -32603;
const SERVER_ERROR: i64 = -32000;

/// What a bridge request asks for.
#[derive(Debug, PartialEq)]
pub enum Request {
    Catalog,
    Invoke { id: String, args: Value },
}

/// Reads a bridge request: its JSON-RPC id and what it asks, or the error to reply with when
/// it cannot be served. `None` for anything that is not a request.
pub fn request(msg: &Value) -> Option<(Value, Result<Request, Value>)> {
    let id = msg.get("id")?.clone();
    let method = msg.get("method")?.as_str()?;
    let params = msg.get("params").unwrap_or(&Value::Null);
    let r = match method {
        "catalog" => Ok(Request::Catalog),
        "invoke" => match params.get("id").and_then(Value::as_str) {
            Some(cap) => Ok(Request::Invoke {
                id: cap.to_string(),
                args: params.get("args").cloned().unwrap_or_else(|| json!({})),
            }),
            None => Err(error(
                INVALID_PARAMS,
                "missing capability `id`".into(),
                status::INVALID,
            )),
        },
        _ => Err(error(
            METHOD_NOT_FOUND,
            format!("unknown method `{method}`"),
            status::NOT_FOUND,
        )),
    };
    Some((id, r))
}

/// The reply to request `id`: its result or its error object.
pub fn reply(id: &Value, result: Result<Value, Value>) -> Value {
    match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
    }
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

/// The notification that makes this connection the bridge's current engine.
pub fn hello(catalog_version: u64) -> Value {
    let target = if cfg!(target_arch = "wasm32") {
        "web"
    } else {
        "native"
    };
    json!({"jsonrpc": "2.0", "method": "hello", "params": {
        "engine_version": env!("CARGO_PKG_VERSION"),
        "target": target,
        "catalog_version": catalog_version,
    }})
}

/// Tells the bridge to fetch the catalog again.
pub fn catalog_changed(version: u64) -> Value {
    json!({"jsonrpc": "2.0", "method": "catalog_changed", "params": {"version": version}})
}

/// Tells the bridge about a project file it can mention to the agent.
pub fn file_changed(message: &str) -> Value {
    json!({"jsonrpc": "2.0", "method": "file_changed", "params": {"message": message}})
}

pub fn file_changes_lost(lost: u64) -> Value {
    json!({"jsonrpc": "2.0", "method": "file_changed", "params": {"lost": lost}})
}
