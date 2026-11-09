use luna_agent_link::protocol::{Request, reply, request, rpc_error};
use luna_app::App;
use serde_json::{Value, json};

#[test]
fn catalog_and_invoke_requests_are_read_with_their_ids() {
    let (id, r) = request(&json!({"jsonrpc": "2.0", "id": 7, "method": "catalog"})).unwrap();
    assert_eq!(id, 7);
    assert!(matches!(r, Ok(Request::Catalog)));

    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "invoke",
                     "params": {"id": "script.eval", "args": {"code": "return 1;"}}});
    let (_, r) = request(&msg).unwrap();
    let Ok(Request::Invoke { id, args }) = r else {
        panic!("{r:?}")
    };
    assert_eq!(id, "script.eval");
    assert_eq!(args, json!({"code": "return 1;"}));

    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "invoke", "params": {"id": "x.get"}});
    let Some((_, Ok(Request::Invoke { args, .. }))) = request(&msg) else {
        panic!()
    };
    assert_eq!(args, json!({}), "missing arguments are an empty object");
}

#[test]
fn replies_carry_the_request_id_and_the_result_or_error() {
    assert_eq!(
        reply(&json!(3), Ok(json!({"value": 1}))),
        json!({"jsonrpc": "2.0", "id": 3, "result": {"value": 1}})
    );
    assert_eq!(
        reply(&json!(4), Err(json!({"code": -1}))),
        json!({"jsonrpc": "2.0", "id": 4, "error": {"code": -1}})
    );
}

fn error_of(app: &mut App, id: &str, args: Value) -> Value {
    rpc_error(&app.invoke(id, args).unwrap_err())
}

#[test]
fn rejected_arguments_are_invalid_params_with_the_capabilitys_message() {
    let error = error_of(&mut App::new(), "ecs.snapshot.restore", json!({}));
    assert_eq!(error["code"], -32602);
    assert_eq!(
        error["message"],
        "`snapshot` must be the array of bytes ecs.snapshot.save returned"
    );
}

#[test]
fn unknown_capability_is_method_not_found_with_suggestions() {
    let error = error_of(&mut App::new(), "ecs.snapshot.sav", json!({}));
    assert_eq!(error["code"], -32601);
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("ecs.snapshot.save"), "{message}");
}

#[test]
fn capability_failure_is_a_server_error_with_its_message() {
    let error = error_of(
        &mut App::new(),
        "module.disable",
        json!({"name": "luna.core"}),
    );
    assert_eq!(error["code"], -32000);
    assert_eq!(
        error["message"],
        "module `luna.core` is part of the core and cannot be disabled"
    );
}

#[test]
fn invoke_without_a_capability_id_is_invalid_params() {
    let msg = json!({"jsonrpc": "2.0", "id": 2, "method": "invoke", "params": {}});
    let (_, r) = request(&msg).unwrap();
    assert_eq!(r.unwrap_err()["code"], -32602);
}

#[test]
fn unknown_methods_are_method_not_found_and_notifications_are_not_requests() {
    let (_, r) = request(&json!({"jsonrpc": "2.0", "id": 3, "method": "dance"})).unwrap();
    assert_eq!(r.unwrap_err()["code"], -32601);
    assert!(request(&json!({"jsonrpc": "2.0", "method": "catalog"})).is_none());
}
