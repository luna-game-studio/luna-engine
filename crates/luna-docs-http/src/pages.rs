//! The docs site: which capability call each path needs, and the HTML made from its result, in
//! each language the site has pages in. The server and the static export share it, so both
//! write the same pages.

use std::fmt::Write;

use luna_app::CapError;
use serde_json::{Value, json};

/// The languages the site has pages in, under `/<lang>/`, and each one's own name.
pub(crate) const LANGS: [&str; 2] = ["en", "zh-CN"];
const NAMES: [&str; 2] = ["English", "中文"];

/// The page chrome: its English, and its Chinese. Kind names stay as the code spells them.
const CHROME: &[(&str, &str)] = &[
    ("luna docs", "luna 文档"),
    ("statuses", "状态码"),
    ("search", "搜索"),
    ("Modules", "模块"),
    (
        "{n} entries of the loaded modules.",
        "已加载模块的 {n} 个条目。",
    ),
    ("{n} matches.", "{n} 个匹配。"),
    ("Search", "搜索"),
    ("Search: ", "搜索："),
    ("Statuses", "状态码"),
    (
        "Every error in the engine is one of these statuses: capability errors, host and C \
         function results, the agent link.",
        "引擎中的每个错误都是这些状态码之一：能力的错误、宿主函数与 C 函数的结果、智能体连接。",
    ),
    ("code", "代码"),
    ("name", "名称"),
    ("meaning", "含义"),
    ("{kind} of {module}", "{module} 的 {kind}"),
    ("Deprecated:", "已弃用："),
    ("since {version}", "自 {version} 起"),
    ("Goal", "目标"),
    ("Steps", "步骤"),
    ("Parameters", "参数"),
    ("Fields", "字段"),
    ("Returns", "返回"),
    ("Errors", "错误"),
    ("Examples", "示例"),
    ("Uses", "用到"),
    ("See also", "另见"),
    ("Capability: ", "能力："),
    ("Input", "输入"),
    (
        "This translation is older than the current English.",
        "此译文早于当前的英文原文。",
    ),
    ("Read the English", "阅读英文原文"),
    (
        "This module is disabled: enable it with module.enable.",
        "此模块已禁用：用 module.enable 启用它。",
    ),
    (
        "This module is not loaded: add it to the project and build it.",
        "此模块未加载：把它加入项目并构建。",
    ),
];

/// `en`, the chrome's English, in `lang`.
fn tr(lang: &str, en: &'static str) -> &'static str {
    let row = CHROME.iter().find(|(e, _)| *e == en);
    match lang {
        "zh-CN" => row.map_or(en, |r| r.1),
        _ => en,
    }
}

/// ` lang="<text>"` for text in language `text` on a page in `page`, else nothing.
fn mark(page: &str, text: &str) -> String {
    match text.is_empty() || text == page {
        true => String::new(),
        false => format!(" lang=\"{}\"", esc(text)),
    }
}

/// What a path asks for.
#[derive(Debug, PartialEq)]
pub(crate) enum Route {
    Index,
    Kind(String),
    Entry(String),
    /// The search page; `None` is the static export's, which searches `search.json` in the page.
    Search(Option<String>),
    Status,
    /// `/api/search` and `/api/get`: the capability's JSON output.
    Api(&'static str, Value),
}

/// A response: status code, content type, body, and the headers it adds to every response's.
pub(crate) struct Response {
    pub(crate) code: u16,
    pub(crate) kind: &'static str,
    pub(crate) body: String,
    pub(crate) headers: Vec<(&'static str, String)>,
}

/// Where a page is: its language, the way from its directory up to that language's root, and
/// its path below that root (empty for a page outside the trees).
struct At {
    lang: &'static str,
    root: &'static str,
    path: String,
}

const HTML: &str = "text/html; charset=utf-8";
const JSON: &str = "application/json";

/// The language and route of a request target (path and query), or `None` for a page that does
/// not exist. A page's language is its path's first segment (`/zh-CN/index.html`); it is
/// `None` for the JSON endpoints, and for a page's path without one, which the server sends on
/// to a language.
pub(crate) fn route(target: &str) -> Option<(Option<&'static str>, Route)> {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let path = decode(&path.replace('+', "%2B"));
    let param = |name: &str| {
        query.split('&').find_map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k) == name).then(|| decode(v))
        })
    };
    let lang = LANGS.into_iter().find(|l| {
        let rest = path.strip_prefix('/').and_then(|p| p.strip_prefix(l));
        rest.is_some_and(|r| r.starts_with('/'))
    });
    let page = lang.map_or(path.as_str(), |l| &path[l.len() + 1..]);
    let route = match (lang, page) {
        (_, "/" | "/index.html") => Route::Index,
        (_, "/status.html") => Route::Status,
        (_, "/search.html") => Route::Search(Some(param("q").unwrap_or_default())),
        (None, "/api/get") => {
            let mut args = json!({ "id": param("id")? });
            if let Some(lang) = param("lang") {
                args["lang"] = json!(lang);
            }
            Route::Api("docs.get", args)
        }
        (None, "/api/search") => {
            let mut args = json!({ "query": param("query").unwrap_or_default() });
            for key in ["module", "kind", "since", "lang"] {
                if let Some(v) = param(key) {
                    args[key] = json!(v);
                }
            }
            if let Some(limit) = param("limit") {
                args["limit"] = limit.parse::<u64>().map_or(json!(limit), |n| json!(n));
            }
            Route::Api("docs.search", args)
        }
        (_, p) => {
            let page = |dir: &str| p.strip_prefix(dir)?.strip_suffix(".html");
            if let Some(kind) = page("/kind/") {
                Route::Kind(kind.to_string())
            } else {
                Route::Entry(page("/entry/")?.to_string())
            }
        }
    };
    Some((lang, route))
}

/// The language of [`LANGS`] an `Accept-Language` header prefers: its tags by quality, each
/// resolved as `lang::chain` resolves it to the first language with pages (`zh`, `zh-Hans` reach
/// `zh-CN`); English without the header or when no tag reaches one (`*`, `fr`, `zh-TW`).
pub(crate) fn pick(accept: Option<&str>) -> &'static str {
    let mut tags: Vec<(f32, &str)> = (accept.unwrap_or("").split(','))
        .filter_map(|item| {
            let mut parts = item.split(';');
            let tag = parts.next()?.trim();
            let q = parts.find_map(|p| {
                let (name, value) = p.split_once('=')?;
                name.trim().eq_ignore_ascii_case("q").then_some(value)
            });
            let q: f32 = q.map_or(Ok(1.0), |q| q.trim().parse()).ok()?;
            (q > 0.0).then_some((q, tag))
        })
        .collect();
    // Stable, so tags of one quality keep the header's order.
    tags.sort_by(|a, b| b.0.total_cmp(&a.0));
    let reached = tags.iter().find_map(|(_, tag)| {
        let chain = luna_app::lang::chain(tag, &LANGS).ok()?;
        chain.into_iter().next()
    });
    let reached = LANGS.into_iter().find(|l| reached.as_deref() == Some(*l));
    reached.unwrap_or("en")
}

/// `302` to `target` (a page's path and query without a language) in `lang`.
pub(crate) fn redirect(lang: &str, target: &str) -> Response {
    let to = format!("/{lang}{target}");
    let body = format!(
        "<!doctype html>\n<html lang=\"en\"><meta charset=\"utf-8\"><title>luna docs</title>\
         <p><a href=\"{0}\">{0}</a></p></html>\n",
        esc(&to)
    );
    let headers = vec![("Location", to), ("Vary", "Accept-Language".into())];
    Response {
        code: 302,
        kind: HTML,
        body,
        headers,
    }
}

/// The capability call a route needs in `lang`, if any. The JSON endpoints pass their own
/// `lang` parameter instead.
pub(crate) fn call(lang: &str, route: &Route) -> Option<(&'static str, Value)> {
    Some(match route {
        Route::Index => ("docs.search", json!({ "query": "", "lang": lang })),
        Route::Kind(kind) => (
            "docs.search",
            json!({ "query": "", "kind": kind, "lang": lang }),
        ),
        Route::Entry(id) => ("docs.get", json!({ "id": id, "lang": lang })),
        Route::Search(Some(q)) => (
            "docs.search",
            json!({ "query": q, "limit": 50, "lang": lang }),
        ),
        Route::Api(id, args) => (id, args.clone()),
        Route::Status | Route::Search(None) => return None,
    })
}

/// The path of `route`'s page below its language's root.
fn path(route: &Route) -> String {
    match route {
        Route::Index => "index.html".into(),
        Route::Status => "status.html".into(),
        Route::Search(None) => "search.html".into(),
        Route::Search(Some(q)) => format!("search.html?q={}", encode(q)),
        Route::Kind(kind) => format!("kind/{}.html", encode(kind)),
        Route::Entry(id) => format!("entry/{}.html", encode(id)),
        Route::Api(..) => String::new(),
    }
}

/// The response to `route` in `lang` given its call's result (`Ok(Null)` when it needs none).
pub(crate) fn render(
    lang: &'static str,
    route: &Route,
    result: Result<Value, CapError>,
) -> Response {
    let json = |code, body: Value| Response {
        code,
        kind: JSON,
        body: body.to_string(),
        headers: Vec::new(),
    };
    let at = At {
        lang,
        root: match route {
            Route::Kind(_) | Route::Entry(_) => "../",
            _ => "",
        },
        path: path(route),
    };
    let (code, out) = match (route, result) {
        (Route::Api(..), Ok(v)) => return json(200, v),
        (_, Err(e)) => {
            let code = match e.status() {
                luna_abi::status::NOT_FOUND => 404,
                luna_abi::status::INVALID => 400,
                _ => 500,
            };
            let status = luna_abi::status::name(e.status()).unwrap_or("FAILED");
            if let Route::Api(..) = route {
                return json(code, json!({ "status": status, "message": e.message() }));
            }
            let body = format!("<p>{}</p>", esc(&e.message()));
            (code, layout(&at, status, &body))
        }
        (Route::Status, _) => (200, status_page(&at)),
        (Route::Index, Ok(v)) => (200, index_page(&at, &v)),
        (Route::Kind(kind), Ok(v)) => (200, kind_page(&at, kind, &v)),
        (Route::Entry(_), Ok(v)) => (200, entry_page(&at, &v)),
        (Route::Search(q), Ok(v)) => (200, search_page(&at, q.as_deref(), &v)),
    };
    Response {
        code,
        kind: HTML,
        body: out,
        headers: vec![("Content-Language", lang.to_string())],
    }
}

/// `400`, `403`, `404`, `405` or `503` with a short HTML page.
pub(crate) fn error(code: u16, why: &str) -> Response {
    let at = At {
        lang: "en",
        root: "",
        path: String::new(),
    };
    Response {
        code,
        kind: HTML,
        body: layout(&at, why, &format!("<p>{}</p>", esc(why))),
        headers: Vec::new(),
    }
}

/// The root page of the static export, which a static host cannot negotiate: a link to each
/// language's tree.
pub(crate) fn languages() -> String {
    let mut links = String::new();
    for (lang, name) in LANGS.into_iter().zip(NAMES) {
        let _ = write!(
            links,
            "<li><a href=\"{lang}/index.html\" hreflang=\"{lang}\" lang=\"{lang}\">{name}</a></li>"
        );
    }
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>luna docs</title><style>{STYLE}</style></head><body>\
         <main><h1>luna docs</h1><ul>{links}</ul></main></body></html>\n"
    )
}

/// Every page of the site for the export: `(path, route)`, given the full listing.
pub(crate) fn all(listing: &Value) -> Vec<(String, Route)> {
    let mut pages = vec![
        ("index.html".into(), Route::Index),
        ("status.html".into(), Route::Status),
        ("search.html".into(), Route::Search(None)),
    ];
    for kind in luna_abi::docs::KINDS {
        pages.push((format!("kind/{kind}.html"), Route::Kind(kind.to_string())));
    }
    for id in hits(listing).filter_map(|h| h["id"].as_str()) {
        pages.push((format!("entry/{id}.html"), Route::Entry(id.to_string())));
    }
    pages
}

fn hits(v: &Value) -> impl Iterator<Item = &Value> {
    v["hits"].as_array().into_iter().flatten()
}

/// `%XX` and `+` decoded; invalid escapes are kept as they are.
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = || u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok();
        match (b[i], hex()) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
                continue;
            }
            (b'+', _) => out.push(b' '),
            (c, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// An id as a path segment: anything but letters, digits, `.`, `_` and `-` is `%XX`-escaped, so
/// `luna-scene::Transform` cannot read as a URL scheme.
fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"._-".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Escaped text with `` `code` `` spans as `<code>`.
fn text(s: &str) -> String {
    let mut out = String::new();
    for (i, part) in s.split('`').enumerate() {
        if i % 2 == 1 {
            let _ = write!(out, "<code>{}</code>", esc(part));
        } else {
            out.push_str(&esc(part));
        }
    }
    out
}

/// Markdown paragraphs (blank-line separated) and fenced code blocks, kept simple.
fn markdown(s: &str) -> String {
    let mut out = String::new();
    for (i, block) in s.split("```").enumerate() {
        if i % 2 == 1 {
            let code = block.split_once('\n').map_or(block, |(_, c)| c);
            let _ = write!(out, "<pre>{}</pre>", esc(code));
            continue;
        }
        for para in block.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
            let _ = write!(out, "<p>{}</p>", text(para));
        }
    }
    out
}

fn entry_link(root: &str, id: &str) -> String {
    format!(
        "<a href=\"{root}entry/{}.html\">{}</a>",
        encode(id),
        esc(id)
    )
}

const STYLE: &str = "body{font:15px/1.5 system-ui,sans-serif;margin:0;color:#1d1d1f;background:#fff}\
header{background:#20232a;padding:8px 16px}header a{color:#fff;margin-right:16px;text-decoration:none}\
header form{display:inline}main{max-width:960px;margin:0 auto;padding:8px 16px}\
code,pre{font-family:ui-monospace,monospace;font-size:13px;background:#f3f3f5;border-radius:4px}\
code{padding:1px 4px}pre{padding:8px;overflow-x:auto}table{border-collapse:collapse}\
td,th{border-bottom:1px solid #ddd;padding:4px 8px;text-align:left;vertical-align:top}\
.kind{color:#666;font-size:13px}a{color:#0b5fbf}.stale{border-left:3px solid #d9a400;padding-left:8px}\
@media(prefers-color-scheme:dark){body{background:#17181a;color:#e6e6e6}\
code,pre{background:#26282c}td,th{border-color:#333}a{color:#6ab0ff}.kind{color:#999}}";

/// A whole page at `at`: its header links the same page in each other language.
fn layout(at: &At, title: &str, body: &str) -> String {
    let (lang, root) = (at.lang, at.root);
    let mut kinds = String::new();
    for k in luna_abi::docs::KINDS {
        let _ = write!(kinds, "<a href=\"{root}kind/{k}.html\">{k}</a>");
    }
    let mut langs = String::new();
    let others = LANGS.into_iter().zip(NAMES).filter(|(l, _)| *l != lang);
    for (other, name) in others.filter(|_| !at.path.is_empty()) {
        let _ = write!(
            langs,
            "<a href=\"{root}../{other}/{}\" hreflang=\"{other}\" lang=\"{other}\">{name}</a>",
            esc(&at.path)
        );
    }
    format!(
        "<!doctype html>\n<html lang=\"{lang}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{t} · {site}</title><style>{STYLE}</style></head><body>\
         <header><a href=\"{root}index.html\"><b>{site}</b></a>{kinds}\
         <a href=\"{root}status.html\">{statuses}</a>\
         <form action=\"{root}search.html\"><input name=\"q\" placeholder=\"{search}\"></form>{langs}</header>\
         <main><h1>{t}</h1>{body}</main></body></html>\n",
        t = esc(title),
        site = tr(lang, "luna docs"),
        statuses = tr(lang, "statuses"),
        search = tr(lang, "search"),
    )
}

/// Hits as a table of links, grouped under a heading per module when `by_module`; a hit in
/// another language than the page's says so.
fn hit_table(at: &At, v: &Value, by_module: bool) -> String {
    let root = at.root;
    let mut out = String::new();
    let mut modules: Vec<&str> = hits(v).filter_map(|h| h["module"].as_str()).collect();
    modules.sort();
    modules.dedup();
    let groups: Vec<Option<&str>> = match by_module {
        true => modules.into_iter().map(Some).collect(),
        false => vec![None],
    };
    for group in groups {
        if let Some(m) = group {
            let _ = write!(out, "<h2 id=\"{0}\">{0}</h2>", esc(m));
        }
        out.push_str("<table>");
        for h in hits(v).filter(|h| group.is_none_or(|m| h["module"] == m)) {
            let s = |k: &str| h[k].as_str().unwrap_or("").to_string();
            let module = match by_module {
                true => String::new(),
                false => format!(" · {}", esc(&s("module"))),
            };
            let _ = write!(
                out,
                "<tr><td>{}</td><td{}><span class=\"kind\">{}{module}</span> {}</td></tr>",
                entry_link(root, &s("id")),
                mark(at.lang, &s("lang")),
                esc(&s("kind")),
                text(&s("summary"))
            );
        }
        out.push_str("</table>");
    }
    out
}

fn index_page(at: &At, v: &Value) -> String {
    let count = hits(v).count().to_string();
    let count = tr(at.lang, "{n} entries of the loaded modules.").replace("{n}", &count);
    let body = format!("<p>{count}</p>{}", hit_table(at, v, true));
    layout(at, tr(at.lang, "Modules"), &body)
}

fn kind_page(at: &At, kind: &str, v: &Value) -> String {
    layout(at, kind, &hit_table(at, v, true))
}

/// The static export's search over `search.json`; `{prefix}` is the heading's chrome and
/// `{lang}` the page's language.
const STATIC_SEARCH: &str = "<script>(function(){var q=new URLSearchParams(location.search).get('q');\
if(!q)return;document.querySelector('h1').textContent='{prefix}'+q;var t=q.toLowerCase().split(/\\s+/);\
fetch('search.json').then(function(r){return r.json()}).then(function(v){\
var rows=v.hits.filter(function(h){var s=(h.id+' '+h.summary).toLowerCase();\
return t.every(function(w){return s.indexOf(w)>=0})}).map(function(h){\
var a=document.createElement('a');a.href='entry/'+encodeURIComponent(h.id)+'.html';a.textContent=h.id;\
var tr=document.createElement('tr'),c=document.createElement('td');c.appendChild(a);tr.appendChild(c);\
c=document.createElement('td');c.textContent=h.kind+' · '+h.module+' '+h.summary;if(h.lang!=='{lang}')c.lang=h.lang;\
tr.appendChild(c);return tr});\
var tb=document.createElement('table');rows.forEach(function(r){tb.appendChild(r)});\
document.querySelector('main').appendChild(tb)})})()</script>";

fn search_page(at: &At, query: Option<&str>, v: &Value) -> String {
    let lang = at.lang;
    match query {
        Some(q) => {
            let total = v["total"].as_u64().unwrap_or(0).to_string();
            let total = tr(lang, "{n} matches.").replace("{n}", &total);
            let body = format!("<p>{total}</p>{}", hit_table(at, v, false));
            layout(at, &format!("{}{q}", tr(lang, "Search: ")), &body)
        }
        None => {
            let script = STATIC_SEARCH.replace("{prefix}", tr(lang, "Search: "));
            layout(at, tr(lang, "Search"), &script.replace("{lang}", lang))
        }
    }
}

fn status_page(at: &At) -> String {
    let lang = at.lang;
    let abi: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../luna-abi/abi.json"
    )))
    .expect("abi.json is JSON");
    let mut body = format!(
        "<p>{}</p><table><tr><th>{}</th><th>{}</th><th>{}</th></tr>",
        tr(
            lang,
            "Every error in the engine is one of these statuses: capability errors, host and C \
         function results, the agent link."
        ),
        tr(lang, "code"),
        tr(lang, "name"),
        tr(lang, "meaning"),
    );
    // The meanings are the status table's, in English.
    let en = mark(lang, "en");
    for s in abi["status"].as_array().into_iter().flatten() {
        let name = s["name"].as_str().unwrap_or("");
        let _ = write!(
            body,
            "<tr id=\"{0}\"><td>{1}</td><td><code>{0}</code></td><td{en}>{2}</td></tr>",
            esc(name),
            s["code"],
            esc(s["meaning"].as_str().unwrap_or(""))
        );
    }
    body.push_str("</table>");
    layout(at, tr(lang, "Statuses"), &body)
}

/// A table of fields or parameters under `title`; `l` marks its text's language.
fn fields_table(title: &str, fields: &Value, l: &str) -> String {
    let Some(list) = fields.as_array().filter(|v| !v.is_empty()) else {
        return String::new();
    };
    let mut out = format!("<h2>{title}</h2><table{l}>");
    for f in list {
        let s = |k: &str| f[k].as_str().unwrap_or("");
        let unit = match s("unit") {
            "" => String::new(),
            u => format!(" ({})", esc(u)),
        };
        let _ = write!(
            out,
            "<tr><td><code>{}</code></td><td><code>{}</code>{unit}</td><td>{}</td></tr>",
            esc(s("name")),
            esc(s("type")),
            text(s("summary"))
        );
    }
    out + "</table>"
}

/// An entry's page. On a page in another language than the entry's, the entry's text says which
/// it is in; a stale translation has a note linking the English page, and an entry of a module
/// that is disabled or not loaded a note saying so.
fn entry_page(at: &At, v: &Value) -> String {
    let e = &v["entry"];
    let s = |k: &str| e[k].as_str().unwrap_or("");
    let (lang, root) = (at.lang, at.root);
    // The entry's text is in its language; what has no translation is English.
    let (l, en) = (mark(lang, s("lang")), mark(lang, "en"));
    let mut b = String::new();
    if e["stale"] == true {
        let _ = write!(
            b,
            "<p class=\"stale\">{} <a href=\"{root}../en/{}\" hreflang=\"en\">{}</a></p>",
            tr(lang, "This translation is older than the current English."),
            esc(&at.path),
            tr(lang, "Read the English")
        );
    }
    let state = match (&v["enabled"], &v["loaded"]) {
        (_, Value::Bool(false)) => {
            Some("This module is not loaded: add it to the project and build it.")
        }
        (Value::Bool(false), _) => Some("This module is disabled: enable it with module.enable."),
        _ => None,
    };
    if let Some(note) = state {
        let _ = write!(b, "<p class=\"stale\">{}</p>", tr(lang, note));
    }
    let m = esc(v["module"].as_str().unwrap_or(""));
    let of = tr(lang, "{kind} of {module}").replace("{kind}", &esc(s("kind")));
    let of = of.replace(
        "{module}",
        &format!("<a href=\"{root}index.html#{m}\">{m}</a>"),
    );
    let _ = write!(
        b,
        "<p class=\"kind\">{of}</p><p{l}>{}</p>",
        text(s("summary"))
    );
    if let Some(why) = e["deprecated"].as_str() {
        let _ = write!(
            b,
            "<p><b>{}</b> <span{en}>{}</span></p>",
            tr(lang, "Deprecated:"),
            text(why)
        );
    }
    if !s("since").is_empty() {
        let since = tr(lang, "since {version}").replace("{version}", &esc(s("since")));
        let _ = write!(b, "<p class=\"kind\">{since}</p>");
    }
    if !s("goal").is_empty() {
        let _ = write!(
            b,
            "<h2>{}</h2><p{l}>{}</p>",
            tr(lang, "Goal"),
            text(s("goal"))
        );
    }
    if let Some(steps) = e["steps"].as_array() {
        let _ = write!(b, "<h2>{}</h2><ol{l}>", tr(lang, "Steps"));
        for step in steps.iter().filter_map(Value::as_str) {
            let _ = write!(b, "<li>{}</li>", text(step));
        }
        b.push_str("</ol>");
    }
    let details = markdown(s("details"));
    if !details.is_empty() {
        let _ = write!(b, "<div{l}>{details}</div>");
    }
    b.push_str(&fields_table(tr(lang, "Parameters"), &e["params"], &l));
    b.push_str(&fields_table(tr(lang, "Fields"), &e["fields"], &l));
    if !s("returns").is_empty() {
        let _ = write!(
            b,
            "<h2>{}</h2><p{l}>{}</p>",
            tr(lang, "Returns"),
            text(s("returns"))
        );
    }
    if let Some(errors) = e["errors"].as_array() {
        let _ = write!(b, "<h2>{}</h2><table{l}>", tr(lang, "Errors"));
        for err in errors {
            let status = err["status"].as_str().unwrap_or("");
            let _ = write!(
                b,
                "<tr><td><a href=\"{root}status.html#{0}\">{0}</a></td><td>{1}</td></tr>",
                esc(status),
                text(err["when"].as_str().unwrap_or(""))
            );
        }
        b.push_str("</table>");
    }
    // A capability's descriptor is code-facing, in English; its description and examples are
    // the entry's details and examples above and below.
    if let Some(cap) = v.get("capability") {
        let title = cap["title"].as_str().unwrap_or("");
        let _ = write!(
            b,
            "<h2>{}<span{en}>{}</span></h2>",
            tr(lang, "Capability: "),
            esc(title)
        );
        let schema = serde_json::to_string_pretty(&cap["input_schema"]).unwrap_or_default();
        let _ = write!(
            b,
            "<h3>{}</h3><pre>{}</pre>",
            tr(lang, "Input"),
            esc(&schema)
        );
    }
    if let Some(examples) = e["examples"].as_array() {
        let _ = write!(b, "<h2>{}</h2>", tr(lang, "Examples"));
        for x in examples {
            let title = x["title"].as_str().unwrap_or("");
            if !title.is_empty() {
                let _ = write!(b, "<h3{l}>{}</h3>", esc(title));
            }
            let _ = write!(b, "<pre>{}</pre>", esc(x["code"].as_str().unwrap_or("")));
        }
    }
    if let Some(refs) = v["refs"].as_array() {
        let _ = write!(b, "<h2>{}</h2><table>", tr(lang, "Uses"));
        for r in refs {
            let _ = write!(
                b,
                "<tr><td>{}</td><td{}>{}</td></tr>",
                entry_link(root, r["id"].as_str().unwrap_or("")),
                mark(lang, r["lang"].as_str().unwrap_or("")),
                text(r["summary"].as_str().unwrap_or(""))
            );
        }
        b.push_str("</table>");
    }
    if let Some(see) = e["see_also"].as_array() {
        let _ = write!(b, "<h2>{}</h2><ul>", tr(lang, "See also"));
        for id in see.iter().filter_map(Value::as_str) {
            let _ = write!(b, "<li>{}</li>", entry_link(root, id));
        }
        b.push_str("</ul>");
    }
    layout(at, s("id"), &b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_map_to_routes() {
        assert_eq!(route("/"), Some((None, Route::Index)));
        assert_eq!(route("/en/"), Some((Some("en"), Route::Index)));
        assert_eq!(
            route("/zh-CN/entry/luna-scene%3A%3ATransform.html"),
            Some((Some("zh-CN"), Route::Entry("luna-scene::Transform".into())))
        );
        assert_eq!(
            route("/en/search.html?q=spawn+entity"),
            Some((Some("en"), Route::Search(Some("spawn entity".into()))))
        );
        assert_eq!(
            route("/api/search?query=a%20b&limit=3&kind=api&lang=zh"),
            Some((
                None,
                Route::Api(
                    "docs.search",
                    json!({ "query": "a b", "limit": 3, "kind": "api", "lang": "zh" })
                )
            ))
        );
        assert_eq!(route("/api/get"), None);
        assert_eq!(route("/en/api/get?id=x"), None);
        assert_eq!(route("/fr/index.html"), None);
        assert_eq!(route("/en"), None);
        assert_eq!(route("/nowhere"), None);
        assert_eq!(encode("luna-scene::Transform"), "luna-scene%3A%3ATransform");
        assert_eq!(decode("%zz%41"), "%zzA");
    }
}
