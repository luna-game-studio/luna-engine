mod common;

use std::time::Duration;

use common::{FakeEngine, bind_link, catalog_json, wait_for_catalog};
use luna_mcp::docs::load_corpus;
use luna_mcp::server::Bridge;
use rmcp::model::CallToolResult;
use serde_json::{Value, json};

async fn bridge() -> Bridge {
    let link = bind_link(Duration::from_millis(300)).await;
    Bridge::new(load_corpus(&common::docs_dir()).unwrap(), link)
}

async fn bridge_with_engine() -> (Bridge, FakeEngine) {
    let bridge = bridge().await;
    let engine = FakeEngine::connect(bridge.link().local_addr(), catalog_json()).await;
    wait_for_catalog(bridge.link(), |_| true).await;
    (bridge, engine)
}

fn text(r: &CallToolResult) -> String {
    r.content
        .iter()
        .filter_map(|c| c.as_text())
        .map(|t| t.text.as_str())
        .collect()
}

fn is_error(r: &CallToolResult) -> bool {
    r.is_error == Some(true)
}

#[test]
fn the_tool_list_is_the_four_static_tools() {
    let names: Vec<String> = Bridge::tools()
        .into_iter()
        .map(|t| t.name.into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "luna_search",
            "luna_describe",
            "luna_invoke",
            "luna_read_doc"
        ]
    );
}

#[tokio::test]
async fn search_without_an_engine_returns_doc_hits_and_says_so() {
    let r = bridge()
        .await
        .call("luna_search", json!({"query": "延迟渲染"}))
        .await
        .unwrap();
    assert!(!is_error(&r));
    let s = r.structured_content.clone().unwrap();
    assert_eq!(s["hits"][0]["id"], "doc:requirements.md#r5-渲染");
    assert_eq!(s["hits"][0]["kind"], "doc");
    assert!(s["note"].as_str().unwrap().contains("no engine connected"));
    assert!(text(&r).contains("doc:requirements.md#r5-渲染"));
}

#[tokio::test]
async fn search_limit_caps_hits_but_total_counts_all_matches() {
    let r = bridge()
        .await
        .call("luna_search", json!({"query": "module", "limit": 2}))
        .await
        .unwrap();
    let s = r.structured_content.unwrap();
    assert_eq!(s["hits"].as_array().unwrap().len(), 2);
    assert!(s["total"].as_u64().unwrap() > 2);
}

#[tokio::test]
async fn capability_search_without_an_engine_is_an_actionable_error() {
    let b = bridge().await;
    let r = b
        .call(
            "luna_search",
            json!({"query": "spawn", "kind": "capability"}),
        )
        .await
        .unwrap();
    assert!(is_error(&r));
    let port = b.link().local_addr().port();
    assert!(
        text(&r).contains(&format!("ws://127.0.0.1:{port}")),
        "{}",
        text(&r)
    );
}

#[tokio::test]
async fn search_with_an_engine_finds_capabilities() {
    let (b, _engine) = bridge_with_engine().await;
    let r = b
        .call("luna_search", json!({"query": "spawn entity"}))
        .await
        .unwrap();
    let s = r.structured_content.unwrap();
    assert_eq!(s["hits"][0]["id"], "ecs.spawn");
    assert_eq!(s["hits"][0]["kind"], "capability");
    assert!(s.get("note").is_none());
}

#[tokio::test]
async fn search_by_module_name_finds_that_modules_capabilities() {
    let (b, _engine) = bridge_with_engine().await;
    let r = b
        .call(
            "luna_search",
            json!({"query": "view", "module": "luna.renderer"}),
        )
        .await
        .unwrap();
    let s = r.structured_content.unwrap();
    assert_eq!(s["hits"][0]["id"], "render.set_debug_view");
    assert_eq!(s["total"], 1);
}

#[tokio::test]
async fn bad_search_arguments_are_reported_to_the_agent() {
    let r = bridge()
        .await
        .call("luna_search", json!({"q": "x"}))
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(text(&r).contains("query"), "{}", text(&r));
}

#[tokio::test]
async fn describe_returns_the_full_capability_contract() {
    let (b, _engine) = bridge_with_engine().await;
    let r = b
        .call("luna_describe", json!({"id": "ecs.spawn"}))
        .await
        .unwrap();
    assert!(!is_error(&r));
    let s = r.structured_content.unwrap();
    assert_eq!(s["effects"], "mutating");
    assert_eq!(s["input_schema"]["required"], json!(["components"]));
    assert_eq!(s["examples"][0]["note"], "spawn at origin");
    assert_eq!(s["module"], "luna.core");
}

#[tokio::test]
async fn describe_of_a_former_id_returns_the_renamed_capability() {
    let (b, _engine) = bridge_with_engine().await;
    let r = b
        .call("luna_describe", json!({"id": "ecs.create_entity"}))
        .await
        .unwrap();
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(r.structured_content.unwrap()["id"], "ecs.spawn");
}

#[tokio::test]
async fn describe_of_an_unknown_id_suggests_close_ids() {
    let (b, _engine) = bridge_with_engine().await;
    let r = b
        .call("luna_describe", json!({"id": "ecs.spawn_entity"}))
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(text(&r).contains("ecs.spawn"), "{}", text(&r));
}

#[tokio::test]
async fn invoke_returns_the_capability_output() {
    let (b, _engine) = bridge_with_engine().await;
    let r = b
        .call(
            "luna_invoke",
            json!({"id": "ecs.spawn", "args": {"components": {}}}),
        )
        .await
        .unwrap();
    assert!(!is_error(&r));
    assert_eq!(r.structured_content.unwrap(), json!({"entity": 42}));
}

#[tokio::test]
async fn invoke_without_an_engine_tells_the_agent_how_to_connect_one() {
    let b = bridge().await;
    let r = b
        .call("luna_invoke", json!({"id": "ecs.spawn", "args": {}}))
        .await
        .unwrap();
    assert!(is_error(&r));
    let port = b.link().local_addr().port();
    let t = text(&r);
    assert!(t.contains("no engine connected"), "{t}");
    assert!(t.contains(&format!("ws://127.0.0.1:{port}")), "{t}");
}

#[tokio::test]
async fn invoke_with_bad_args_includes_the_expected_schema() {
    let (b, _engine) = bridge_with_engine().await;
    let r = b
        .call("luna_invoke", json!({"id": "ecs.despawn", "args": {}}))
        .await
        .unwrap();
    assert!(is_error(&r));
    let t = text(&r);
    assert!(t.contains("missing field `entity`"), "{t}");
    assert!(t.contains("\"required\":[\"entity\"]"), "{t}");
}

#[tokio::test]
async fn invoke_of_an_unknown_capability_suggests_close_ids() {
    let (b, _engine) = bridge_with_engine().await;
    let r = b
        .call("luna_invoke", json!({"id": "ecs.despawn_all", "args": {}}))
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(text(&r).contains("ecs.despawn"), "{}", text(&r));
}

#[tokio::test]
async fn invoke_timeout_is_an_error_result() {
    let (b, engine) = bridge_with_engine().await;
    engine.change_catalog(json!([{
        "id": "test.hang", "title": "Hang", "summary": "Never answers.",
        "input_schema": {"type": "object"}, "effects": "read_only"
    }]));
    wait_for_catalog(b.link(), |c| c.capabilities[0].id == "test.hang").await;
    let r = b
        .call("luna_invoke", json!({"id": "test.hang", "args": {}}))
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(text(&r).contains("did not answer"), "{}", text(&r));
}

#[tokio::test]
async fn read_doc_returns_a_section() {
    let r = bridge()
        .await
        .call(
            "luna_read_doc",
            json!({"id": "doc:requirements.md#r5-渲染"}),
        )
        .await
        .unwrap();
    assert!(!is_error(&r));
    let t = text(&r);
    assert!(t.starts_with("## R5 渲染"), "{t}");
    assert!(t.contains("R5.2 延迟渲染"));
    assert!(!t.contains("R6"));
}

#[tokio::test]
async fn read_doc_without_a_fragment_returns_the_whole_file() {
    let r = bridge()
        .await
        .call("luna_read_doc", json!({"id": "doc:requirements.md"}))
        .await
        .unwrap();
    let t = text(&r);
    assert!(
        t.contains("## R1 语言与平台") && t.contains("## R8 流程"),
        "{t}"
    );
}

#[tokio::test]
async fn read_doc_pages_long_text_with_a_continue_hint() {
    let b = bridge().await;
    let first = b
        .call(
            "luna_read_doc",
            json!({"id": "doc:requirements.md", "max_chars": 300}),
        )
        .await
        .unwrap();
    let first = text(&first);
    let (page1, hint) = first
        .split_once("\n\n[truncated")
        .expect("missing continue hint");
    assert!(hint.contains("offset=300"), "{hint}");
    assert_eq!(page1.chars().count(), 300);

    let second = b
        .call(
            "luna_read_doc",
            json!({"id": "doc:requirements.md", "offset": 300, "max_chars": 300}),
        )
        .await
        .unwrap();
    let second = text(&second);
    let page2 = second
        .split_once("\n\n[truncated")
        .map_or(second.as_str(), |(p, _)| p);
    let whole = text(
        &b.call("luna_read_doc", json!({"id": "doc:requirements.md"}))
            .await
            .unwrap(),
    );
    assert!(whole.starts_with(&format!("{page1}{page2}")));
}

#[tokio::test]
async fn read_doc_of_an_unknown_id_suggests_sections() {
    let r = bridge()
        .await
        .call(
            "luna_read_doc",
            json!({"id": "doc:requirements.md#r5-render"}),
        )
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(text(&r).contains("doc:requirements.md#"), "{}", text(&r));
}

#[tokio::test]
async fn unknown_tools_are_protocol_errors() {
    let err = bridge()
        .await
        .call("luna_nope", Value::Object(Default::default()))
        .await
        .unwrap_err();
    assert_eq!(err.code.0, -32602);
}
