#[path = "../../luna-app/tests/common/mod.rs"]
mod common;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use luna_app::testing::{check_capabilities, check_docs, check_module};
use luna_app::{
    App, CapabilityDesc, DocFile, Effects, Module, ModuleContext, ModuleError, ModuleManifest,
};
use luna_docs_http::{DocsHttp, MODULE};
use serde_json::{Value, json};

const SPIN_DOCS: &str = r#"
[docs]

[entry spin.get kind=capability]
summary = "Reads how fast the wheel spins."
see_also = [game.spin.speed_up]
errors = [{status = NOT_FOUND, when = "There is no wheel."}]
"#;

const SPEED_UP: &str = r#"+++
id = "game.spin.speed_up"
summary = "Make the wheel spin <faster>."
refs = ["spin.get"]
+++

The wheel turns twice as fast.

1. Read the speed with `spin.get`.
2. Double it.
"#;

struct Spin;

impl Module for Spin {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.spin", "0.2.0").docs_dir("crates/game-spin/docs")
    }
    fn docs(&self) -> Vec<DocFile> {
        vec![
            ("crates/game-spin/docs/spin.luna", SPIN_DOCS),
            ("crates/game-spin/docs/speed_up.md", SPEED_UP),
        ]
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.capability(
            CapabilityDesc {
                title: "Get spin".into(),
                summary: "How fast the wheel spins.".into(),
                ..CapabilityDesc::new("spin.get", Effects::ReadOnly)
            },
            |_, _| Ok(json!({ "speed": 1.0 })),
        )
    }
}

fn serving() -> (App, u16) {
    let mut app = App::new();
    app.add_module(DocsHttp::default()).unwrap();
    let status = app.invoke("docs_http.get", json!({})).unwrap();
    let url = status["url"].as_str().unwrap().to_string();
    let port = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|p| p.trim_end_matches('/').parse().ok())
        .unwrap_or_else(|| panic!("not a loopback URL: {url}"));
    assert_ne!(port, 0, "the OS picks a port");
    (app, port)
}

/// Sends `head` (request line and headers) and runs frames until the server answers; returns
/// the status code and the body.
fn send(app: &mut App, port: u16, head: String) -> (u16, String) {
    let client = std::thread::spawn(move || {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(head.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    });
    let start = Instant::now();
    while !client.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(10), "no answer");
        app.update();
        std::thread::sleep(Duration::from_millis(1));
    }
    let out = client.join().unwrap();
    let (head, body) = out.split_once("\r\n\r\n").expect("a response head");
    let code = head.split(' ').nth(1).unwrap().parse().unwrap();
    (code, body.to_string())
}

fn get(app: &mut App, port: u16, path: &str) -> (u16, String) {
    let head = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    send(app, port, head)
}

fn page(app: &mut App, port: u16, path: &str) -> String {
    let (code, body) = get(app, port, path);
    assert_eq!(code, 200, "{path}: {body}");
    body
}

#[test]
fn serves_the_index_entry_pages_and_search_results() {
    let (mut app, port) = serving();
    app.add_module(Spin).unwrap();

    let index = page(&mut app, port, "/");
    assert!(index.contains("game.spin") && index.contains("luna.core"));
    assert!(index.contains("href=\"entry/spin.get.html\""), "{index}");

    let entry = page(&mut app, port, "/entry/game.spin.speed_up.html");
    assert!(
        entry.contains("Make the wheel spin &lt;faster&gt;."),
        "{entry}"
    );
    assert!(entry.contains("The wheel turns twice as fast."));
    assert!(
        entry.contains("href=\"../entry/spin.get.html\""),
        "refs link: {entry}"
    );

    let spin = page(&mut app, port, "/entry/spin.get.html");
    assert!(
        spin.contains("href=\"../entry/game.spin.speed_up.html\""),
        "see_also: {spin}"
    );
    assert!(
        spin.contains("href=\"../status.html#NOT_FOUND\""),
        "status link: {spin}"
    );
    assert!(
        spin.contains("Get spin"),
        "the capability's descriptor: {spin}"
    );

    let found = page(&mut app, port, "/search.html?q=wheel+spins");
    assert!(found.contains("href=\"entry/spin.get.html\""), "{found}");

    let ops = page(&mut app, port, "/kind/operation.html");
    assert!(ops.contains("game.spin.speed_up") && !ops.contains("href=\"../entry/spin.get.html\""));

    let status = page(&mut app, port, "/status.html");
    assert!(status.contains("id=\"NOT_FOUND\""));

    assert_eq!(get(&mut app, port, "/entry/no.such.html").0, 404);
    assert_eq!(get(&mut app, port, "/nowhere").0, 404);
}

#[test]
fn json_endpoints_answer_like_docs_search_and_docs_get() {
    let (mut app, port) = serving();
    app.add_module(Spin).unwrap();
    let body = page(
        &mut app,
        port,
        "/api/search?query=wheel%20spins&kind=capability&limit=3",
    );
    let served: Value = serde_json::from_str(&body).unwrap();
    let direct = app.invoke(
        "docs.search",
        json!({ "query": "wheel spins", "kind": "capability", "limit": 3 }),
    );
    assert_eq!(served, direct.unwrap());

    let body = page(&mut app, port, "/api/get?id=spin.get");
    let served: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        served,
        app.invoke("docs.get", json!({ "id": "spin.get" })).unwrap()
    );

    let (code, body) = get(&mut app, port, "/api/get?id=no.such");
    assert_eq!(code, 404);
    let error: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(error["status"], "NOT_FOUND");
}

#[test]
fn pages_follow_modules_as_they_load_and_unload() {
    let (mut app, port) = serving();
    assert_eq!(get(&mut app, port, "/entry/spin.get.html").0, 404);
    assert!(!page(&mut app, port, "/").contains("game.spin"));

    app.add_module(Spin).unwrap();
    page(&mut app, port, "/entry/spin.get.html");
    assert!(page(&mut app, port, "/").contains("game.spin"));

    app.disable_module("game.spin").unwrap();
    assert_eq!(get(&mut app, port, "/entry/spin.get.html").0, 404);
    assert!(!page(&mut app, port, "/").contains("game.spin"));
}

#[test]
fn hot_loading_a_module_adds_its_pages_and_unloading_removes_them() {
    let path = common::install("docs_http", "");
    let (mut app, port) = serving();
    let counter = "/entry/counter%3A%3ACounter.html";
    assert_eq!(get(&mut app, port, counter).0, 404);

    app.load_hot_module(&path).unwrap();
    assert!(page(&mut app, port, counter).contains("counter::Counter"));
    assert!(page(&mut app, port, "/").contains("href=\"entry/counter%3A%3ACounter.html\""));

    app.unload_module("counter").unwrap();
    assert_eq!(get(&mut app, port, counter).0, 404);
    app.reload_module("counter").unwrap();
    page(&mut app, port, counter);
}

#[test]
fn requests_from_other_origins_or_hosts_are_refused() {
    let (mut app, port) = serving();
    let with = |extra: &str| format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra}\r\n");
    assert_eq!(
        send(&mut app, port, with("Origin: http://evil.example\r\n")).0,
        403
    );
    assert_eq!(send(&mut app, port, with("Origin: null\r\n")).0, 403);
    let ok = format!("Origin: http://localhost:{port}\r\n");
    assert_eq!(send(&mut app, port, with(&ok)).0, 200);

    // DNS rebinding: a page of evil.example whose name now resolves to 127.0.0.1.
    let rebound = format!("GET / HTTP/1.1\r\nHost: evil.example:{port}\r\n\r\n");
    assert_eq!(send(&mut app, port, rebound).0, 403);
    let no_host = "GET / HTTP/1.1\r\n\r\n".to_string();
    assert_eq!(send(&mut app, port, no_host).0, 403);

    let post = format!("POST /api/get HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n");
    assert_eq!(send(&mut app, port, post).0, 405);
}

#[test]
fn disabling_the_module_stops_serving() {
    let (mut app, port) = serving();
    page(&mut app, port, "/");
    app.disable_module(MODULE).unwrap();
    let start = Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(start.elapsed() < Duration::from_secs(5), "still listening");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_static_export_writes_the_served_pages() {
    let (mut app, port) = serving();
    app.add_module(Spin).unwrap();
    let dir = std::env::temp_dir().join(format!("luna-docs-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let written = luna_docs_http::export(&mut app, &dir).unwrap();
    assert!(written > 10, "{written} files");
    for path in [
        "index.html",
        "entry/spin.get.html",
        "entry/game.spin.speed_up.html",
        "kind/capability.html",
        "status.html",
    ] {
        let file = std::fs::read_to_string(dir.join(path)).unwrap();
        assert_eq!(file, page(&mut app, port, &format!("/{path}")), "{path}");
    }
    let listing: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("search.json")).unwrap()).unwrap();
    assert!(
        listing["hits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["id"] == "spin.get")
    );
    assert!(
        std::fs::read_to_string(dir.join("search.html"))
            .unwrap()
            .contains("search.json")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn docs_http_follows_the_module_contract() {
    check_module(|| serving().0, MODULE).unwrap();
    check_capabilities(|| serving().0, MODULE).unwrap();
    check_docs(|| serving().0, MODULE).unwrap();
}
