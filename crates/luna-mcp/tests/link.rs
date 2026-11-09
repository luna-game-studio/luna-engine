mod common;

use std::time::Duration;

use common::{FakeEngine, bind_link, catalog_json, wait_for_catalog};
use luna_mcp::link::InvokeError;
use serde_json::json;
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest};

const LONG: Duration = Duration::from_secs(30);

#[tokio::test]
async fn without_an_engine_there_is_no_catalog_and_invoke_fails() {
    let link = bind_link(LONG).await;
    assert!(link.catalog().is_none());
    let err = link.invoke("unit.spawn", json!({})).await.unwrap_err();
    assert!(matches!(err, InvokeError::NoEngine), "{err:?}");
}

#[tokio::test]
async fn connected_engine_serves_its_catalog_and_invocations() {
    let link = bind_link(LONG).await;
    let _engine = FakeEngine::connect(link.local_addr(), catalog_json()).await;
    let catalog = wait_for_catalog(&link, |_| true).await;
    assert_eq!(catalog.version, 1);
    assert_eq!(catalog.capabilities[0].id, "unit.spawn");

    let value = link
        .invoke("unit.spawn", json!({"components": {}}))
        .await
        .unwrap();
    assert_eq!(value, json!({"entity": 42}));
}

#[tokio::test]
async fn engine_errors_are_returned_with_code_and_message() {
    let link = bind_link(LONG).await;
    let _engine = FakeEngine::connect(link.local_addr(), catalog_json()).await;
    wait_for_catalog(&link, |_| true).await;
    match link.invoke("unit.despawn", json!({})).await.unwrap_err() {
        InvokeError::Engine { code, message, .. } => {
            assert_eq!(code, -32602);
            assert_eq!(message, "unit.despawn: missing field `entity`");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn catalog_changed_refetches_the_catalog() {
    let link = bind_link(LONG).await;
    let engine = FakeEngine::connect(link.local_addr(), catalog_json()).await;
    wait_for_catalog(&link, |c| c.capabilities.len() == 3).await;
    engine.change_catalog(json!([catalog_json()[0]]));
    let catalog = wait_for_catalog(&link, |c| c.capabilities.len() == 1).await;
    assert_eq!(catalog.capabilities[0].id, "unit.spawn");
}

#[tokio::test]
async fn invoke_times_out_when_the_engine_does_not_answer() {
    let link = bind_link(Duration::from_millis(200)).await;
    let _engine = FakeEngine::connect(link.local_addr(), catalog_json()).await;
    wait_for_catalog(&link, |_| true).await;
    let err = link.invoke("test.hang", json!({})).await.unwrap_err();
    assert!(matches!(err, InvokeError::Timeout(_)), "{err:?}");
}

#[tokio::test]
async fn newest_engine_replaces_the_older_one() {
    let link = bind_link(LONG).await;
    let old = FakeEngine::connect(link.local_addr(), catalog_json()).await;
    wait_for_catalog(&link, |c| c.capabilities.len() == 3).await;
    let _new = FakeEngine::connect(link.local_addr(), json!([catalog_json()[2]])).await;
    let catalog = wait_for_catalog(&link, |c| c.capabilities.len() == 1).await;
    assert_eq!(catalog.capabilities[0].id, "render.debug_view.set");
    tokio::time::timeout(Duration::from_secs(5), old.closed.notified())
        .await
        .expect("older engine link was not closed");
}

#[tokio::test]
async fn engine_disconnect_clears_the_catalog() {
    let link = bind_link(LONG).await;
    let engine = FakeEngine::connect(link.local_addr(), catalog_json()).await;
    wait_for_catalog(&link, |_| true).await;
    drop(engine);
    let mut rx = link.watch_catalog();
    tokio::time::timeout(Duration::from_secs(5), rx.wait_for(Option::is_none))
        .await
        .expect("catalog was not cleared")
        .unwrap();
    assert!(matches!(
        link.invoke("unit.spawn", json!({})).await,
        Err(InvokeError::NoEngine)
    ));
}

async fn handshake_with_origin(origin: &str) -> Result<(), tungstenite::Error> {
    let link = bind_link(LONG).await;
    let mut request = format!("ws://{}", link.local_addr())
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("Origin", origin.parse().unwrap());
    tokio_tungstenite::connect_async(request).await.map(|_| ())
}

#[tokio::test]
async fn browser_pages_on_localhost_may_connect() {
    handshake_with_origin("http://localhost:8080")
        .await
        .unwrap();
    handshake_with_origin("http://127.0.0.1:3000")
        .await
        .unwrap();
}

#[tokio::test]
async fn browser_pages_from_other_origins_are_rejected() {
    match handshake_with_origin("https://evil.example").await {
        Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), 403),
        other => panic!("expected 403, got {other:?}"),
    }
    assert!(
        handshake_with_origin("http://localhost.evil.example")
            .await
            .is_err()
    );
}
