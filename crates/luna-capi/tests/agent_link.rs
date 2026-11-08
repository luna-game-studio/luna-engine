use std::ptr;
use std::time::{Duration, Instant};

use luna_capi::*;
use luna_mcp::link::{EngineLink, LinkConfig};
use serde_json::json;
use tokio::runtime::Runtime;

#[test]
fn a_c_hosted_app_answers_module_list_over_the_agent_link() {
    let rt = Runtime::new().unwrap();
    let link = rt
        .block_on(EngineLink::bind(LinkConfig {
            port: 0,
            ..LinkConfig::default()
        }))
        .unwrap();
    let mut app = ptr::null_mut();
    assert_eq!(unsafe { luna_app_create(&mut app) }, LUNA_OK);
    let port = link.local_addr().port();
    assert_eq!(unsafe { luna_agent_link_add_module(app, port) }, LUNA_OK);

    let bridge = link.clone();
    let call = rt.spawn(async move {
        while bridge.catalog().is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        bridge
            .invoke("module.list", json!({}))
            .await
            .map_err(|e| e.to_string())
    });
    let start = Instant::now();
    while !call.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(10), "no answer");
        assert_eq!(unsafe { luna_app_update(app) }, LUNA_OK);
        std::thread::sleep(Duration::from_millis(5));
    }
    let list = rt.block_on(call).unwrap().unwrap();
    let names: Vec<&str> = list["modules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["luna.core", "luna.agent_link"]);
    assert_eq!(unsafe { luna_app_destroy(app) }, LUNA_OK);
}
