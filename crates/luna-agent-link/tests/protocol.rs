use luna_agent_link::protocol::handle;
use luna_app::App;
use luna_ecs::Entity;
use serde_json::{Value, json};

#[test]
fn catalog_request_is_answered_with_the_apps_catalog() {
    let mut app = App::new();
    let reply = handle(
        &mut app,
        &json!({"jsonrpc": "2.0", "id": 7, "method": "catalog", "params": {}}),
    );
    assert_eq!(
        reply,
        Some(json!({"jsonrpc": "2.0", "id": 7, "result": app.catalog_json()}))
    );
}

fn invoke(app: &mut App, id: &str, args: Value) -> Value {
    handle(
        app,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "invoke", "params": {"id": id, "args": args}}),
    )
    .unwrap()
}

#[test]
fn invoke_runs_the_capability_and_returns_its_output_as_value() {
    let mut app = App::new();
    let reply = invoke(&mut app, "ecs.spawn", json!({"components": {}}));
    let entity = reply["result"]["value"]["entity"].as_u64().unwrap();
    assert_eq!(reply["id"], 1);
    assert!(app.world.contains(Entity::from_bits(entity).unwrap()));
}

#[test]
fn rejected_arguments_are_invalid_params_with_the_capabilitys_message() {
    let mut app = App::new();
    let reply = invoke(&mut app, "ecs.get", json!({}));
    assert_eq!(reply["error"]["code"], -32602);
    assert_eq!(
        reply["error"]["message"],
        "`entity` must be an entity id (an integer returned by ecs.spawn or ecs.query)"
    );
}

#[test]
fn unknown_capability_is_method_not_found_with_suggestions() {
    let mut app = App::new();
    let reply = invoke(&mut app, "ecs.spawm", json!({}));
    assert_eq!(reply["error"]["code"], -32601);
    let message = reply["error"]["message"].as_str().unwrap();
    assert!(message.contains("ecs.spawn"), "{message}");
}

#[test]
fn capability_failure_is_a_server_error_with_its_message() {
    let mut app = App::new();
    let reply = invoke(&mut app, "module.disable", json!({"name": "luna.core"}));
    assert_eq!(reply["error"]["code"], -32000);
    assert_eq!(
        reply["error"]["message"],
        "module `luna.core` is part of the core and cannot be disabled"
    );
}

#[test]
fn invoke_without_a_capability_id_is_invalid_params() {
    let mut app = App::new();
    let reply = handle(
        &mut app,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "invoke", "params": {}}),
    )
    .unwrap();
    assert_eq!(reply["error"]["code"], -32602);
}

#[test]
fn unknown_methods_are_method_not_found_and_notifications_get_no_reply() {
    let mut app = App::new();
    let reply = handle(
        &mut app,
        &json!({"jsonrpc": "2.0", "id": 3, "method": "dance"}),
    )
    .unwrap();
    assert_eq!(reply["error"]["code"], -32601);
    assert_eq!(
        handle(&mut app, &json!({"jsonrpc": "2.0", "method": "catalog"})),
        None
    );
}
