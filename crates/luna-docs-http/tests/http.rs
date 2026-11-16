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

const SPEED_UP: &str = r#"+++
id = "game.spin.speed_up"
summary = "Make the wheel spin <faster>."
refs = ["spin.get"]
+++

The wheel turns twice as fast.

1. Read the speed with `spin.get`.
2. Double it.
"#;

/// The spin module's Chinese table, made from an older English text: its `source` is no hash
/// of `SPEED_UP`.
const SPEED_UP_ZH: &str = r#"["game.spin.speed_up"]
summary = "让轮子转得更快。"
source = "0000000000000000"
"#;

struct Spin;

impl Module for Spin {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.spin", "0.2.0").docs_dir("crates/game-spin/docs")
    }
    fn docs(&self) -> Vec<DocFile> {
        vec![
            ("crates/game-spin/docs/speed_up.md", SPEED_UP),
            ("crates/game-spin/docs/zh-CN.docs.toml", SPEED_UP_ZH),
        ]
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.capability(
            CapabilityDesc {
                title: "Get spin".into(),
                summary: "Reads how fast the wheel spins.".into(),
                description: "Gives the wheel's speed in turns per second.".into(),
                examples: vec![luna_app::Example::new(json!({}), "the speed now")],
                docs: vec!["game.spin.speed_up".into()],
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
    let (code, _, body) = response(app, port, head);
    (code, body)
}

/// As [`send`], with the response's head.
fn response(app: &mut App, port: u16, head: String) -> (u16, String, String) {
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
    (code, head.to_string(), body.to_string())
}

/// The value of header `name` in a response head.
fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n").skip(1).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// A GET of `path` with `Accept-Language: accept`.
fn accepting(port: u16, path: &str, accept: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept-Language: {accept}\r\n\r\n")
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

    let index = page(&mut app, port, "/en/");
    assert!(index.contains("game.spin") && index.contains("luna.core"));
    assert!(index.contains("href=\"entry/spin.get.html\""), "{index}");

    let entry = page(&mut app, port, "/en/entry/game.spin.speed_up.html");
    assert!(
        entry.contains("Make the wheel spin &lt;faster&gt;."),
        "{entry}"
    );
    assert!(entry.contains("The wheel turns twice as fast."));
    assert!(
        entry.contains("href=\"../entry/spin.get.html\""),
        "refs link: {entry}"
    );

    let spin = page(&mut app, port, "/en/entry/spin.get.html");
    assert!(
        spin.contains("href=\"../entry/game.spin.speed_up.html\""),
        "see_also: {spin}"
    );
    let c_get = page(&mut app, port, "/en/entry/luna_docs_get.html");
    assert!(
        c_get.contains("href=\"../status.html#NOT_FOUND\""),
        "status link: {c_get}"
    );
    assert!(
        spin.contains("Get spin"),
        "the capability's descriptor: {spin}"
    );
    for once in ["turns per second", "the speed now"] {
        assert_eq!(spin.matches(once).count(), 1, "{once} shown once: {spin}");
    }

    let found = page(&mut app, port, "/en/search.html?q=wheel+spins");
    assert!(found.contains("href=\"entry/spin.get.html\""), "{found}");

    let ops = page(&mut app, port, "/en/kind/operation.html");
    assert!(ops.contains("game.spin.speed_up") && !ops.contains("href=\"../entry/spin.get.html\""));

    let status = page(&mut app, port, "/en/status.html");
    assert!(status.contains("id=\"NOT_FOUND\""));

    assert_eq!(get(&mut app, port, "/en/entry/no.such.html").0, 404);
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
fn pages_follow_modules_as_they_load_and_stay_when_they_are_disabled() {
    let (mut app, port) = serving();
    assert_eq!(get(&mut app, port, "/en/entry/spin.get.html").0, 404);
    assert!(!page(&mut app, port, "/en/").contains("game.spin"));

    app.add_module(Spin).unwrap();
    page(&mut app, port, "/en/entry/spin.get.html");
    assert!(page(&mut app, port, "/en/").contains("game.spin"));

    let live = page(&mut app, port, "/en/entry/spin.get.html");
    assert!(!live.contains("This module is"), "{live}");

    // A disabled module's docs stay, and its pages say so.
    app.disable_module("game.spin").unwrap();
    let off = page(&mut app, port, "/en/entry/spin.get.html");
    assert!(
        off.contains("This module is disabled: enable it with module.enable."),
        "{off}"
    );
    let zh = page(&mut app, port, "/zh-CN/entry/spin.get.html");
    assert!(
        zh.contains("此模块已禁用：用 module.enable 启用它。"),
        "{zh}"
    );
    assert!(page(&mut app, port, "/en/").contains("game.spin"));
}

/// Module `game.archive`, which serves the docs of module `game.gone`, not loaded: its
/// capability `gone.fetch`.
struct Archive;

impl Module for Archive {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.archive", "0.1.0")
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let fetch = CapabilityDesc {
            summary: "Fetch a lost relic.".into(),
            ..CapabilityDesc::new("gone.fetch", Effects::ReadOnly)
        };
        let docs = luna_app::NotLoadedDocs {
            capabilities: vec![fetch],
            ..Default::default()
        };
        ctx.serve_not_loaded_docs("game.gone", docs);
        Ok(())
    }
}

#[test]
fn the_page_of_an_entry_of_a_module_that_is_not_loaded_says_so() {
    let (mut app, port) = serving();
    app.add_module(Archive).unwrap();
    let gone = page(&mut app, port, "/en/entry/gone.fetch.html");
    assert!(
        gone.contains("This module is not loaded: add it to the project and build it."),
        "{gone}"
    );
    let zh = page(&mut app, port, "/zh-CN/entry/gone.fetch.html");
    assert!(zh.contains("此模块未加载：把它加入项目并构建。"), "{zh}");
}

#[test]
fn hot_loading_a_module_adds_its_pages_and_unloading_keeps_them() {
    let path = common::install("docs_http", "");
    let (mut app, port) = serving();
    let counter = "/en/entry/counter%3A%3ACounter.html";
    assert_eq!(get(&mut app, port, counter).0, 404);

    app.load_hot_module(&path).unwrap();
    assert!(page(&mut app, port, counter).contains("counter::Counter"));
    assert!(page(&mut app, port, "/en/").contains("href=\"entry/counter%3A%3ACounter.html\""));

    app.unload_module("counter").unwrap();
    page(&mut app, port, counter);
    app.reload_module("counter").unwrap();
    page(&mut app, port, counter);
}

#[test]
fn requests_from_other_origins_or_hosts_are_refused() {
    let (mut app, port) = serving();
    let with = |extra: &str| format!("GET /en/ HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra}\r\n");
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
    page(&mut app, port, "/en/");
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
        let file = std::fs::read_to_string(dir.join("en").join(path)).unwrap();
        assert_eq!(file, page(&mut app, port, &format!("/en/{path}")), "{path}");
    }
    let listing: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("en/search.json")).unwrap())
            .unwrap();
    assert!(
        listing["hits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["id"] == "spin.get")
    );
    assert!(
        std::fs::read_to_string(dir.join("en/search.html"))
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

#[test]
fn a_locale_less_page_redirects_to_the_language_accept_language_picks() {
    let (mut app, port) = serving();
    let ask = accepting(
        port,
        "/entry/spin.get.html",
        "fr-CH, fr;q=0.9, zh-CN;q=0.8, en;q=0.5",
    );
    let (code, head, body) = response(&mut app, port, ask);
    assert_eq!(code, 302, "{head}");
    assert_eq!(
        header(&head, "location"),
        Some("/zh-CN/entry/spin.get.html")
    );
    assert_eq!(header(&head, "vary"), Some("Accept-Language"));
    assert!(
        body.contains("href=\"/zh-CN/entry/spin.get.html\""),
        "{body}"
    );

    let ask = accepting(port, "/search.html?q=wheel", "en-GB, zh;q=0.9");
    let (_, head, _) = response(&mut app, port, ask);
    assert_eq!(header(&head, "location"), Some("/en/search.html?q=wheel"));
    let ask = accepting(port, "/", "zh-TW, zh-Hans;q=0.5");
    let (_, head, _) = response(&mut app, port, ask);
    assert_eq!(
        header(&head, "location"),
        Some("/zh-CN/"),
        "zh-TW reaches no language served, zh-Hans reaches zh-CN"
    );
}

#[test]
fn a_locale_less_page_without_accept_language_redirects_to_english() {
    let (mut app, port) = serving();
    let (code, head, _) = response(
        &mut app,
        port,
        format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
    );
    assert_eq!((code, header(&head, "location")), (302, Some("/en/")));
    for accept in ["*", "fr, de;q=0.5", "zh;q=0", "zh;Q=0", "zh ; q=0"] {
        let ask = accepting(port, "/entry/spin.get.html", accept);
        let (code, head, _) = response(&mut app, port, ask);
        let location = header(&head, "location");
        assert_eq!(
            (code, location),
            (302, Some("/en/entry/spin.get.html")),
            "{accept}"
        );
    }
    assert_eq!(
        get(&mut app, port, "/nowhere").0,
        404,
        "only a page is sent on"
    );
}

#[test]
fn a_chinese_page_sets_html_lang_and_content_language_and_links_its_english_page() {
    let (mut app, port) = serving();
    let ask = accepting(port, "/zh-CN/entry/op.docs.find.html", "en");
    let (code, head, zh) = response(&mut app, port, ask);
    assert_eq!(
        code, 200,
        "a language in the path is not negotiated: {head}"
    );
    assert!(zh.contains("<html lang=\"zh-CN\">"), "{zh}");
    assert_eq!(header(&head, "content-language"), Some("zh-CN"));
    assert!(
        zh.contains("href=\"../../en/entry/op.docs.find.html\""),
        "{zh}"
    );
    assert!(zh.contains(">English</a>"), "{zh}");
    assert!(zh.contains("查找做某件事的方法"), "the translation: {zh}");
    assert!(zh.contains("<h2>步骤</h2>"), "the chrome in Chinese: {zh}");

    let ask = format!("GET /en/entry/op.docs.find.html HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    let (_, head, en) = response(&mut app, port, ask);
    assert!(en.contains("<html lang=\"en\">"), "{en}");
    assert_eq!(header(&head, "content-language"), Some("en"));
    assert!(
        en.contains("href=\"../../zh-CN/entry/op.docs.find.html\"") && en.contains(">中文</a>"),
        "{en}"
    );
    assert!(en.contains("<h2>Steps</h2>"), "{en}");

    let index = page(&mut app, port, "/zh-CN/");
    assert!(
        index.contains("href=\"entry/op.docs.find.html\""),
        "a page's links stay in its language: {index}"
    );
    assert_eq!(
        get(&mut app, port, "/fr/").0,
        404,
        "a language without pages"
    );
}

#[test]
fn an_english_entry_on_a_chinese_page_is_marked_lang_en() {
    let (mut app, port) = serving();
    app.add_module(Spin).unwrap();
    let spin = page(&mut app, port, "/zh-CN/entry/spin.get.html");
    assert!(
        spin.contains("<p lang=\"en\">Reads how fast the wheel spins.</p>"),
        "{spin}"
    );
    let find = page(&mut app, port, "/zh-CN/entry/op.docs.find.html");
    assert!(
        !find.contains("<p lang=\"en\">"),
        "a translated entry: {find}"
    );
    let english = page(&mut app, port, "/en/entry/spin.get.html");
    assert!(
        english.contains("<p>Reads how fast the wheel spins.</p>"),
        "{english}"
    );

    let index = page(&mut app, port, "/zh-CN/");
    let row = |id: &str| -> String {
        let link = format!("href=\"entry/{id}.html\"");
        let rows = index.split("<tr>");
        rows.into_iter()
            .find(|r| r.contains(&link))
            .unwrap()
            .to_string()
    };
    assert!(
        row("spin.get").contains("lang=\"en\""),
        "{}",
        row("spin.get")
    );
    assert!(
        !row("op.docs.find").contains("lang=\"en\""),
        "{}",
        row("op.docs.find")
    );
}

#[test]
fn a_stale_entry_shows_a_note_linking_its_english_page() {
    let (mut app, port) = serving();
    app.add_module(Spin).unwrap();
    let stale = page(&mut app, port, "/zh-CN/entry/game.spin.speed_up.html");
    assert!(stale.contains("让轮子转得更快。"), "{stale}");
    let note = stale
        .split("此译文早于当前的英文原文。")
        .nth(1)
        .unwrap_or_else(|| panic!("no note: {stale}"));
    let note = &note[..note.find("</p>").unwrap()];
    assert!(
        note.contains("href=\"../../en/entry/game.spin.speed_up.html\""),
        "{note}"
    );
    let fresh = page(&mut app, port, "/zh-CN/entry/op.docs.find.html");
    assert!(!fresh.contains("此译文早于"), "{fresh}");
}

#[test]
fn the_api_endpoints_take_lang_like_the_capabilities() {
    let (mut app, port) = serving();
    app.add_module(Spin).unwrap();
    let body = page(&mut app, port, "/api/search?query=wheel&lang=zh-CN");
    let served: Value = serde_json::from_str(&body).unwrap();
    let direct = app.invoke("docs.search", json!({ "query": "wheel", "lang": "zh-CN" }));
    assert_eq!(served, direct.unwrap());
    let hits = served["hits"].as_array().unwrap();
    assert!(hits.iter().any(|h| h["lang"] == "zh-CN"), "{served}");

    let body = page(&mut app, port, "/api/get?id=game.spin.speed_up&lang=zh");
    let served: Value = serde_json::from_str(&body).unwrap();
    let direct = app.invoke(
        "docs.get",
        json!({ "id": "game.spin.speed_up", "lang": "zh" }),
    );
    assert_eq!(served, direct.unwrap());
    assert_eq!(served["entry"]["lang"], "zh-CN");

    let (code, body) = get(&mut app, port, "/api/get?id=spin.get&lang=zh_CN");
    assert_eq!(code, 400, "{body}");
    let error: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(error["status"], "INVALID");

    let ask = accepting(port, "/api/get?id=game.spin.speed_up", "zh");
    let (code, _, body) = response(&mut app, port, ask);
    let served: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (code, &served["entry"]["lang"]),
        (200, &json!("en")),
        "not negotiated"
    );
}

#[test]
fn the_export_writes_one_tree_per_language() {
    let (mut app, port) = serving();
    app.add_module(Spin).unwrap();
    let dir = std::env::temp_dir().join(format!("luna-docs-export-langs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    luna_docs_http::export(&mut app, &dir).unwrap();
    for lang in ["en", "zh-CN"] {
        for path in ["index.html", "entry/game.spin.speed_up.html", "status.html"] {
            let file = std::fs::read_to_string(dir.join(lang).join(path)).unwrap();
            let served = page(&mut app, port, &format!("/{lang}/{path}"));
            assert_eq!(file, served, "{lang}/{path}");
        }
        let listing = std::fs::read_to_string(dir.join(lang).join("search.json")).unwrap();
        let listing: Value = serde_json::from_str(&listing).unwrap();
        let hits = listing["hits"].as_array().unwrap();
        let speed_up = hits
            .iter()
            .find(|h| h["id"] == "game.spin.speed_up")
            .unwrap();
        assert_eq!(speed_up["lang"], lang, "{speed_up}");
    }
    let root = std::fs::read_to_string(dir.join("index.html")).unwrap();
    assert!(
        root.contains("href=\"en/index.html\"") && root.contains("href=\"zh-CN/index.html\""),
        "{root}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_target_holding_a_control_character_is_refused() {
    let (mut app, port) = serving();
    // A page without a language is redirected, its target going back in `Location`, where a
    // line feed would start a header of the client's choosing.
    let ask =
        format!("GET /entry/a\nX-Injected:yes\n.html HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    let (code, head, _) = response(&mut app, port, ask);
    assert_eq!(code, 400, "{head}");
    assert!(!head.contains("X-Injected"), "{head}");
}
