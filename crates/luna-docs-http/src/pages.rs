//! The docs site: which capability call each path needs, and the HTML made from its result. The
//! server and the static export share it, so both write the same pages.

use std::fmt::Write;

use luna_app::CapError;
use serde_json::{Value, json};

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

/// A response: status code, content type and body.
pub(crate) type Response = (u16, &'static str, String);

const HTML: &str = "text/html; charset=utf-8";
const JSON: &str = "application/json";

/// The route of a request target (path and query), or `None` for a page that does not exist.
pub(crate) fn route(target: &str) -> Option<Route> {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let path = decode(&path.replace('+', "%2B"));
    let param = |name: &str| {
        query.split('&').find_map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k) == name).then(|| decode(v))
        })
    };
    let route = match path.as_str() {
        "/" | "/index.html" => Route::Index,
        "/status.html" => Route::Status,
        "/search.html" => Route::Search(Some(param("q").unwrap_or_default())),
        "/api/get" => Route::Api("docs.get", json!({ "id": param("id")? })),
        "/api/search" => {
            let mut args = json!({ "query": param("query").unwrap_or_default() });
            for key in ["module", "kind", "since"] {
                if let Some(v) = param(key) {
                    args[key] = json!(v);
                }
            }
            if let Some(limit) = param("limit") {
                args["limit"] = limit.parse::<u64>().map_or(json!(limit), |n| json!(n));
            }
            Route::Api("docs.search", args)
        }
        p => {
            let page = |dir: &str| p.strip_prefix(dir)?.strip_suffix(".html");
            if let Some(kind) = page("/kind/") {
                Route::Kind(kind.to_string())
            } else {
                Route::Entry(page("/entry/")?.to_string())
            }
        }
    };
    Some(route)
}

/// The capability call a route needs, if any.
pub(crate) fn call(route: &Route) -> Option<(&'static str, Value)> {
    Some(match route {
        Route::Index => ("docs.search", json!({ "query": "" })),
        Route::Kind(kind) => ("docs.search", json!({ "query": "", "kind": kind })),
        Route::Entry(id) => ("docs.get", json!({ "id": id })),
        Route::Search(Some(q)) => ("docs.search", json!({ "query": q, "limit": 50 })),
        Route::Api(id, args) => (id, args.clone()),
        Route::Status | Route::Search(None) => return None,
    })
}

/// The response to `route` given its call's result (`Ok(Null)` when it needs none).
pub(crate) fn render(route: &Route, result: Result<Value, CapError>) -> Response {
    let out = match (route, result) {
        (Route::Api(..), Ok(v)) => return (200, JSON, v.to_string()),
        (_, Err(e)) => {
            let code = match e.status() {
                luna_abi::status::NOT_FOUND => 404,
                luna_abi::status::INVALID => 400,
                _ => 500,
            };
            let status = luna_abi::status::name(e.status()).unwrap_or("FAILED");
            if let Route::Api(..) = route {
                let body = json!({ "status": status, "message": e.message() });
                return (code, JSON, body.to_string());
            }
            let root = match route {
                Route::Kind(_) | Route::Entry(_) => "../",
                _ => "",
            };
            let body = format!("<p>{}</p>", esc(&e.message()));
            return (code, HTML, layout(root, status, &body));
        }
        (Route::Status, _) => status_page(),
        (Route::Index, Ok(v)) => index_page(&v),
        (Route::Kind(kind), Ok(v)) => kind_page(kind, &v),
        (Route::Entry(_), Ok(v)) => entry_page(&v),
        (Route::Search(q), Ok(v)) => search_page(q.as_deref(), &v),
    };
    (200, HTML, out)
}

/// `400`, `403`, `404`, `405` or `503` with a short HTML page.
pub(crate) fn error(code: u16, why: &str) -> Response {
    (code, HTML, layout("", why, &format!("<p>{}</p>", esc(why))))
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
.kind{color:#666;font-size:13px}a{color:#0b5fbf}\
@media(prefers-color-scheme:dark){body{background:#17181a;color:#e6e6e6}\
code,pre{background:#26282c}td,th{border-color:#333}a{color:#6ab0ff}.kind{color:#999}}";

/// A whole page; `root` leads from the page's directory to the site root.
fn layout(root: &str, title: &str, body: &str) -> String {
    let mut kinds = String::new();
    for k in luna_abi::docs::KINDS {
        let _ = write!(kinds, "<a href=\"{root}kind/{k}.html\">{k}</a>");
    }
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{t} · luna docs</title><style>{STYLE}</style></head><body>\
         <header><a href=\"{root}index.html\"><b>luna docs</b></a>{kinds}\
         <a href=\"{root}status.html\">statuses</a>\
         <form action=\"{root}search.html\"><input name=\"q\" placeholder=\"search\"></form></header>\
         <main><h1>{t}</h1>{body}</main></body></html>\n",
        t = esc(title)
    )
}

/// Hits as a table of links, grouped under a heading per module when `by_module`.
fn hit_table(root: &str, v: &Value, by_module: bool) -> String {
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
                "<tr><td>{}</td><td><span class=\"kind\">{}{module}</span> {}</td></tr>",
                entry_link(root, &s("id")),
                esc(&s("kind")),
                text(&s("summary"))
            );
        }
        out.push_str("</table>");
    }
    out
}

fn index_page(v: &Value) -> String {
    let count = hits(v).count();
    let body = format!(
        "<p>{count} entries of the loaded modules.</p>{}",
        hit_table("", v, true)
    );
    layout("", "Modules", &body)
}

fn kind_page(kind: &str, v: &Value) -> String {
    layout("../", kind, &hit_table("../", v, true))
}

const STATIC_SEARCH: &str = "<script>(function(){var q=new URLSearchParams(location.search).get('q');\
if(!q)return;document.querySelector('h1').textContent='Search: '+q;var t=q.toLowerCase().split(/\\s+/);\
fetch('search.json').then(function(r){return r.json()}).then(function(v){\
var rows=v.hits.filter(function(h){var s=(h.id+' '+h.summary).toLowerCase();\
return t.every(function(w){return s.indexOf(w)>=0})}).map(function(h){\
var a=document.createElement('a');a.href='entry/'+encodeURIComponent(h.id)+'.html';a.textContent=h.id;\
var tr=document.createElement('tr'),c=document.createElement('td');c.appendChild(a);tr.appendChild(c);\
c=document.createElement('td');c.textContent=h.kind+' · '+h.module+' '+h.summary;tr.appendChild(c);return tr});\
var tb=document.createElement('table');rows.forEach(function(r){tb.appendChild(r)});\
document.querySelector('main').appendChild(tb)})})()</script>";

fn search_page(query: Option<&str>, v: &Value) -> String {
    match query {
        Some(q) => {
            let total = v["total"].as_u64().unwrap_or(0);
            let body = format!("<p>{total} matches.</p>{}", hit_table("", v, false));
            layout("", &format!("Search: {q}"), &body)
        }
        None => layout("", "Search", STATIC_SEARCH),
    }
}

fn status_page() -> String {
    let abi: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../luna-abi/abi.json"
    )))
    .expect("abi.json is JSON");
    let mut body = String::from(
        "<p>Every error in the engine is one of these statuses: capability errors, host and C \
         function results, the agent link.</p><table><tr><th>code</th><th>name</th><th>meaning</th></tr>",
    );
    for s in abi["status"].as_array().into_iter().flatten() {
        let name = s["name"].as_str().unwrap_or("");
        let _ = write!(
            body,
            "<tr id=\"{0}\"><td>{1}</td><td><code>{0}</code></td><td>{2}</td></tr>",
            esc(name),
            s["code"],
            esc(s["meaning"].as_str().unwrap_or(""))
        );
    }
    body.push_str("</table>");
    layout("", "Statuses", &body)
}

fn fields_table(title: &str, fields: &Value) -> String {
    let Some(list) = fields.as_array().filter(|l| !l.is_empty()) else {
        return String::new();
    };
    let mut out = format!("<h2>{title}</h2><table>");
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

fn entry_page(v: &Value) -> String {
    let e = &v["entry"];
    let s = |k: &str| e[k].as_str().unwrap_or("");
    let root = "../";
    let mut b = format!(
        "<p class=\"kind\">{} of <a href=\"{root}index.html#{m}\">{m}</a></p><p>{}</p>",
        esc(s("kind")),
        text(s("summary")),
        m = esc(v["module"].as_str().unwrap_or(""))
    );
    if let Some(why) = e["deprecated"].as_str() {
        let _ = write!(b, "<p><b>Deprecated:</b> {}</p>", text(why));
    }
    if !s("since").is_empty() {
        let _ = write!(b, "<p class=\"kind\">since {}</p>", esc(s("since")));
    }
    if !s("goal").is_empty() {
        let _ = write!(b, "<h2>Goal</h2><p>{}</p>", text(s("goal")));
    }
    if let Some(steps) = e["steps"].as_array() {
        b.push_str("<h2>Steps</h2><ol>");
        for step in steps.iter().filter_map(Value::as_str) {
            let _ = write!(b, "<li>{}</li>", text(step));
        }
        b.push_str("</ol>");
    }
    b.push_str(&markdown(s("details")));
    b.push_str(&fields_table("Parameters", &e["params"]));
    b.push_str(&fields_table("Fields", &e["fields"]));
    if !s("returns").is_empty() {
        let _ = write!(b, "<h2>Returns</h2><p>{}</p>", text(s("returns")));
    }
    if let Some(errors) = e["errors"].as_array() {
        b.push_str("<h2>Errors</h2><table>");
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
    if let Some(cap) = v.get("capability") {
        let title = cap["title"].as_str().unwrap_or("");
        let _ = write!(b, "<h2>Capability: {}</h2>", esc(title));
        b.push_str(&markdown(cap["description"].as_str().unwrap_or("")));
        let schema = serde_json::to_string_pretty(&cap["input_schema"]).unwrap_or_default();
        let _ = write!(b, "<h3>Input</h3><pre>{}</pre>", esc(&schema));
        if let Some(examples) = cap["examples"].as_array().filter(|x| !x.is_empty()) {
            b.push_str("<h3>Examples</h3>");
            for x in examples {
                let _ = write!(b, "<pre>{}</pre>", esc(&x.to_string()));
            }
        }
    }
    if let Some(examples) = e["examples"].as_array() {
        b.push_str("<h2>Examples</h2>");
        for x in examples {
            let title = x["title"].as_str().unwrap_or("");
            if !title.is_empty() {
                let _ = write!(b, "<h3>{}</h3>", esc(title));
            }
            let _ = write!(b, "<pre>{}</pre>", esc(x["code"].as_str().unwrap_or("")));
        }
    }
    if let Some(refs) = v["refs"].as_array() {
        b.push_str("<h2>Uses</h2><table>");
        for r in refs {
            let _ = write!(
                b,
                "<tr><td>{}</td><td>{}</td></tr>",
                entry_link(root, r["id"].as_str().unwrap_or("")),
                text(r["summary"].as_str().unwrap_or(""))
            );
        }
        b.push_str("</table>");
    }
    if let Some(see) = e["see_also"].as_array() {
        b.push_str("<h2>See also</h2><ul>");
        for id in see.iter().filter_map(Value::as_str) {
            let _ = write!(b, "<li>{}</li>", entry_link(root, id));
        }
        b.push_str("</ul>");
    }
    layout(root, s("id"), &b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_map_to_routes() {
        assert_eq!(route("/"), Some(Route::Index));
        assert_eq!(
            route("/entry/luna-scene%3A%3ATransform.html"),
            Some(Route::Entry("luna-scene::Transform".into()))
        );
        assert_eq!(
            route("/search.html?q=spawn+entity"),
            Some(Route::Search(Some("spawn entity".into())))
        );
        assert_eq!(
            route("/api/search?query=a%20b&limit=3&kind=api"),
            Some(Route::Api(
                "docs.search",
                json!({ "query": "a b", "limit": 3, "kind": "api" })
            ))
        );
        assert_eq!(route("/api/get"), None);
        assert_eq!(route("/nowhere"), None);
        assert_eq!(encode("luna-scene::Transform"), "luna-scene%3A%3ATransform");
        assert_eq!(decode("%zz%41"), "%zzA");
    }
}
