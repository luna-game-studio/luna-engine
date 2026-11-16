mod common;

use std::time::Duration;

use common::{FakeEngine, bind_link, catalog_json, wait_for_catalog};
use luna_mcp::server::Bridge;
use rmcp::model::CallToolResult;
use serde_json::{Value, json};

async fn bridge() -> Bridge {
    Bridge::new(bind_link(Duration::from_millis(300)).await)
}

async fn bridge_with_engine() -> (Bridge, FakeEngine) {
    let bridge = bridge().await;
    let engine = FakeEngine::connect(bridge.link().local_addr(), catalog_json()).await;
    wait_for_catalog(bridge.link(), |_| true).await;
    (bridge, engine)
}

async fn call(b: &Bridge, tool: &str, args: Value) -> CallToolResult {
    b.call(tool, args).await.unwrap()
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
async fn search_without_an_engine_tells_the_agent_how_to_connect_one() {
    let b = bridge().await;
    let r = call(&b, "luna_search", json!({"query": "spawn"})).await;
    assert!(is_error(&r));
    let port = b.link().local_addr().port();
    let t = text(&r);
    assert!(t.contains("no engine connected"), "{t}");
    assert!(t.contains(&format!("ws://127.0.0.1:{port}")), "{t}");
}

#[tokio::test]
async fn search_limit_caps_hits_but_total_counts_all_matches() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(&b, "luna_search", json!({"query": "module", "limit": 2})).await;
    let s = r.structured_content.unwrap();
    assert_eq!(s["hits"].as_array().unwrap().len(), 2);
    assert!(s["total"].as_u64().unwrap() > 2);
}

#[tokio::test]
async fn search_is_answered_by_the_engine_s_doc_store() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(&b, "luna_search", json!({"query": "spawn unit"})).await;
    let s = r.structured_content.clone().unwrap();
    assert_eq!(s["hits"][0]["id"], "unit.spawn");
    assert_eq!(s["hits"][0]["kind"], "capability");
    assert_eq!(s["hits"][0]["title"], "Spawn unit");
    assert!(text(&r).starts_with("unit.spawn [capability] Spawn unit — "));
}

#[tokio::test]
async fn doc_hits_carry_the_doc_prefix() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(
        &b,
        "luna_search",
        json!({"query": "hierarchy", "kind": "doc"}),
    )
    .await;
    let s = r.structured_content.unwrap();
    let hits = s["hits"].as_array().unwrap();
    assert_eq!(hits[0]["id"], "doc:luna-ecs::Hierarchy");
    assert!(hits.iter().all(|h| h["kind"] == "doc"), "{hits:?}");
}

#[tokio::test]
async fn search_by_module_name_finds_that_modules_entries() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(
        &b,
        "luna_search",
        json!({"query": "view", "module": "luna.renderer"}),
    )
    .await;
    let s = r.structured_content.unwrap();
    assert_eq!(s["hits"][0]["id"], "render.debug_view.set");
    assert_eq!(s["total"], 1);
}

#[tokio::test]
async fn bad_search_arguments_are_reported_to_the_agent() {
    let r = call(&bridge().await, "luna_search", json!({"q": "x"})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("query"), "{}", text(&r));
}

#[tokio::test]
async fn describe_returns_the_full_capability_contract() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(&b, "luna_describe", json!({"id": "unit.spawn"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    let s = r.structured_content.unwrap();
    assert_eq!(s["effects"], "mutating");
    assert_eq!(s["input_schema"]["required"], json!(["components"]));
    assert_eq!(s["module"], "game.unit");
}

#[tokio::test]
async fn describe_of_a_former_id_returns_the_renamed_capability() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(&b, "luna_describe", json!({"id": "render.debug_view"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(r.structured_content.unwrap()["id"], "render.debug_view.set");
}

#[tokio::test]
async fn describe_of_an_unknown_id_suggests_close_ids() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(&b, "luna_describe", json!({"id": "unit.spawn_all"})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("unit.spawn"), "{}", text(&r));
}

#[tokio::test]
async fn describe_of_a_doc_entry_points_to_read_doc() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(&b, "luna_describe", json!({"id": "luna-ecs::Hierarchy"})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("luna_read_doc"), "{}", text(&r));
}

#[tokio::test]
async fn invoke_returns_the_capability_output() {
    let (b, _engine) = bridge_with_engine().await;
    let r = b
        .call(
            "luna_invoke",
            json!({"id": "unit.spawn", "args": {"components": {}}}),
        )
        .await
        .unwrap();
    assert!(!is_error(&r));
    assert_eq!(r.structured_content.unwrap(), json!({"entity": 42}));
}

#[tokio::test]
async fn script_eval_over_the_link_returns_the_value_and_logs() {
    let (b, _engine) = bridge_with_engine().await;
    let code = "const n: number = 6;\nconsole.log(\"computing\", n);\nreturn n * 7;";
    let r = call(
        &b,
        "luna_invoke",
        json!({"id": "script.eval", "args": {"code": code}}),
    )
    .await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        r.structured_content.unwrap(),
        json!({"value": 42, "logs": ["computing 6"]})
    );
}

#[tokio::test]
async fn invoke_without_an_engine_tells_the_agent_how_to_connect_one() {
    let b = bridge().await;
    let r = b
        .call("luna_invoke", json!({"id": "unit.spawn", "args": {}}))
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
        .call("luna_invoke", json!({"id": "unit.despawn", "args": {}}))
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
        .call("luna_invoke", json!({"id": "unit.despawn_all", "args": {}}))
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(text(&r).contains("unit.despawn"), "{}", text(&r));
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
async fn read_doc_returns_an_entry_as_markdown() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(
        &b,
        "luna_read_doc",
        json!({"id": "doc:luna-ecs::Hierarchy"}),
    )
    .await;
    assert!(!is_error(&r), "{}", text(&r));
    let t = text(&r);
    assert!(
        t.starts_with("# luna-ecs::Hierarchy (component, module luna.core)"),
        "{t}"
    );
    assert!(t.contains("## Fields"), "{t}");
}

#[tokio::test]
async fn read_doc_of_an_operation_lists_the_entries_it_uses() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(&b, "luna_read_doc", json!({"id": "op.module.hot_reload"})).await;
    let t = text(&r);
    assert!(t.contains("## Steps\n\n1. "), "{t}");
    assert!(t.contains("## Uses\n\n"), "{t}");
    assert!(t.contains("- `module.reload` (capability)"), "{t}");
}

#[tokio::test]
async fn read_doc_pages_long_text_with_a_continue_hint() {
    let (b, _engine) = bridge_with_engine().await;
    let id = "doc:op.module.hot_reload";
    let first = call(&b, "luna_read_doc", json!({"id": id, "max_chars": 100})).await;
    let first = text(&first);
    let (page1, hint) = first
        .split_once("\n\n[truncated")
        .expect("missing continue hint");
    assert!(hint.contains("offset=100"), "{hint}");
    assert_eq!(page1.chars().count(), 100);

    let second = call(
        &b,
        "luna_read_doc",
        json!({"id": id, "offset": 100, "max_chars": 100}),
    )
    .await;
    let second = text(&second);
    let page2 = second
        .split_once("\n\n[truncated")
        .map_or(second.as_str(), |(p, _)| p);
    let whole = text(&call(&b, "luna_read_doc", json!({"id": id})).await);
    assert!(whole.starts_with(&format!("{page1}{page2}")));
}

#[tokio::test]
async fn read_doc_of_an_unknown_id_suggests_entries() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(
        &b,
        "luna_read_doc",
        json!({"id": "doc:luna-ecs::Hierarchi"}),
    )
    .await;
    assert!(is_error(&r));
    assert!(text(&r).contains("luna-ecs::Hierarchy"), "{}", text(&r));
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

#[tokio::test]
async fn luna_search_and_luna_read_doc_pass_lang_and_return_lang_and_stale() {
    let (b, _engine) = bridge_with_engine().await;
    let ask = json!({"query": "hot reload module", "lang": "zh-CN"});
    let s = call(&b, "luna_search", ask)
        .await
        .structured_content
        .unwrap();
    let hits = s["hits"].as_array().unwrap();
    let hit = |id: &str| hits.iter().find(|h| h["id"] == id).unwrap().clone();
    let reload = hit("doc:op.module.hot_reload");
    assert_eq!(reload["lang"], "zh-CN", "{reload}");
    assert!(
        reload["summary"].as_str().unwrap().contains("热模块"),
        "{reload}"
    );
    assert!(
        reload.get("stale").is_none(),
        "a fresh translation: {reload}"
    );
    // Every engine entry has its Chinese; the game's own capability has none and stays English.
    let s = call(
        &b,
        "luna_search",
        json!({"query": "spawn unit", "lang": "zh-CN"}),
    )
    .await
    .structured_content
    .unwrap();
    let hits = s["hits"].as_array().unwrap();
    let spawn = hits.iter().find(|h| h["id"] == "unit.spawn");
    assert_eq!(
        spawn.map(|h| &h["lang"]),
        Some(&json!("en")),
        "an entry without a translation: {hits:?}"
    );

    let r = call(&b, "luna_search", json!({"query": "march", "lang": "zh"})).await;
    let march = r.structured_content.clone().unwrap()["hits"][0].clone();
    assert_eq!(march["id"], "doc:op.unit.march");
    assert_eq!(
        (&march["lang"], &march["stale"]),
        (&json!("zh-CN"), &json!(true))
    );
    let line = text(&r).lines().next().unwrap().to_string();
    assert!(line.ends_with(" [stale]"), "{line}");

    let r = call(
        &b,
        "luna_read_doc",
        json!({"id": "doc:op.module.hot_reload", "lang": "zh-CN"}),
    )
    .await;
    let t = text(&r);
    assert!(
        t.starts_with(
            "# op.module.hot_reload (operation, module luna.core, zh-CN)\n\n从原生共享库"
        ),
        "{t}"
    );
    let r = call(
        &b,
        "luna_read_doc",
        json!({"id": "doc:op.module.hot_reload"}),
    )
    .await;
    let t = text(&r);
    assert!(
        t.starts_with("# op.module.hot_reload (operation, module luna.core)\n\nLoad"),
        "English without lang: {t}"
    );
}

#[tokio::test]
async fn luna_docs_lang_is_the_default_lang_of_the_bridge() {
    let link = bind_link(Duration::from_millis(300)).await;
    let b = Bridge::new(link).with_lang(Some("zh-CN".into()));
    let _engine = FakeEngine::connect(b.link().local_addr(), catalog_json()).await;
    wait_for_catalog(b.link(), |_| true).await;
    let search = |lang: Option<&str>| {
        let mut args = json!({"query": "hot reload module"});
        if let Some(l) = lang {
            args["lang"] = json!(l);
        }
        args
    };
    let lang_of = |r: CallToolResult| {
        let s = r.structured_content.unwrap();
        let hits = s["hits"].as_array().unwrap().clone();
        let reload = hits
            .into_iter()
            .find(|h| h["id"] == "doc:op.module.hot_reload");
        reload.unwrap()["lang"].clone()
    };
    assert_eq!(
        lang_of(call(&b, "luna_search", search(None)).await),
        "zh-CN"
    );
    assert_eq!(
        lang_of(call(&b, "luna_search", search(Some("en"))).await),
        "en"
    );
    let r = call(&b, "luna_read_doc", json!({"id": "op.module.hot_reload"})).await;
    assert!(text(&r).starts_with("# op.module.hot_reload (operation, module luna.core, zh-CN)"));

    let link = bind_link(Duration::from_millis(300)).await;
    let b = Bridge::new(link).with_lang(Some("zh_CN".into()));
    let _engine = FakeEngine::connect(b.link().local_addr(), catalog_json()).await;
    wait_for_catalog(b.link(), |_| true).await;
    let r = call(&b, "luna_search", search(None)).await;
    assert!(is_error(&r));
    let t = text(&r);
    assert!(t.contains("zh-CN") && t.contains("LUNA_DOCS_LANG"), "{t}");
    let r = call(&b, "luna_search", search(Some("en"))).await;
    assert!(!is_error(&r), "a call's own lang wins: {}", text(&r));
}

#[tokio::test]
async fn search_hits_and_read_doc_mark_a_disabled_module_and_one_that_is_not_loaded() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(&b, "luna_search", json!({"query": "stock depot"})).await;
    let hit = r.structured_content.clone().unwrap()["hits"][0].clone();
    assert_eq!(
        (&hit["id"], &hit["module"], &hit["enabled"], &hit["loaded"]),
        (
            &json!("depot.stock"),
            &json!("game.depot"),
            &json!(false),
            &json!(true)
        )
    );
    let line = text(&r).lines().next().unwrap().to_string();
    assert!(line.ends_with(" [disabled]"), "{line}");

    let r = call(&b, "luna_search", json!({"query": "fetch relic"})).await;
    let hit = r.structured_content.clone().unwrap()["hits"][0].clone();
    assert_eq!(
        (&hit["id"], &hit["enabled"], &hit["loaded"]),
        (&json!("gone.fetch"), &json!(false), &json!(false))
    );
    let line = text(&r).lines().next().unwrap().to_string();
    assert!(line.ends_with(" [not loaded]"), "{line}");

    let r = call(&b, "luna_search", json!({"query": "spawn unit"})).await;
    let hit = r.structured_content.clone().unwrap()["hits"][0].clone();
    assert_eq!(
        (&hit["enabled"], &hit["loaded"]),
        (&json!(true), &json!(true))
    );
    let line = text(&r).lines().next().unwrap().to_string();
    assert!(
        !line.contains(" [disabled]") && !line.contains("[not loaded]"),
        "{line}"
    );

    let t = text(&call(&b, "luna_read_doc", json!({"id": "depot.stock"})).await);
    assert!(
        t.contains("\n> Module game.depot is disabled: enable it with module.enable first.\n"),
        "{t}"
    );
    let t = text(&call(&b, "luna_read_doc", json!({"id": "gone.fetch"})).await);
    assert!(
        t.contains(
            "\n> Module game.gone is not loaded: add it to the project and build it first.\n"
        ),
        "{t}"
    );
    let t = text(&call(&b, "luna_read_doc", json!({"id": "unit.spawn"})).await);
    assert!(!t.contains("> Module"), "{t}");
}

#[tokio::test]
async fn luna_read_doc_marks_a_stale_translation() {
    let (b, _engine) = bridge_with_engine().await;
    let r = call(
        &b,
        "luna_read_doc",
        json!({"id": "doc:op.unit.march", "lang": "zh-CN"}),
    )
    .await;
    let t = text(&r);
    assert!(
        t.starts_with(
            "# op.unit.march (operation, module game.unit, zh-CN)\n\n> Translated from an older \
             English text; read it with lang \"en\" for the current one.\n\n让单位行军到某一点。"
        ),
        "{t}"
    );
    let fresh = call(
        &b,
        "luna_read_doc",
        json!({"id": "doc:op.module.hot_reload", "lang": "zh-CN"}),
    )
    .await;
    assert!(!text(&fresh).contains("older English"), "{}", text(&fresh));
}

#[tokio::test]
async fn an_empty_luna_docs_lang_leaves_the_bridge_in_english() {
    let link = bind_link(Duration::from_millis(300)).await;
    let b = Bridge::new(link).with_lang(Some(String::new()));
    let _engine = FakeEngine::connect(b.link().local_addr(), catalog_json()).await;
    wait_for_catalog(b.link(), |_| true).await;
    let r = call(&b, "luna_search", json!({"query": "hot reload module"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    let s = r.structured_content.unwrap();
    let hits = s["hits"].as_array().unwrap();
    let reload = hits
        .iter()
        .find(|h| h["id"] == "doc:op.module.hot_reload")
        .unwrap();
    assert_eq!(reload["lang"], "en");
}
