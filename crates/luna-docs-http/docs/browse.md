+++
id = "op.docs_http.browse"
summary = "Browse the docs of the modules loaded right now in a web browser, served by the engine itself."
keywords = ["docs", "http", "browser", "web", "html", "static site", "export"]
refs = ["docs_http.get", "docs.search", "docs.get"]
+++

A person reads every loaded module's entries as web pages, which follow modules as they load and
unload.

1. Add the `luna.docs_http` module (`DocsHttp { port }`, or `DocsHttp::from_env()`: debug builds
   serve on a port the OS picks, release builds only with `LUNA_DOCS_PORT=<port>`).
2. Read the URL from the log line `luna.docs_http: the docs are at http://127.0.0.1:<port>/` or from
   `docs_http.get`, and open it.
3. Pages sit under their language, `en/` or `zh-CN/`: `index.html` (every entry by module),
   `kind/<kind>.html`, `entry/<id>.html`, `search.html?q=`, `status.html`. A path without one
   (`/`, `entry/<id>.html`) is sent on to the language the browser's `Accept-Language` picks,
   English when it names none of the two. A Chinese page links its English page, marks entries
   that have no translation as English and notes a translation older than its English. JSON:
   `api/search?query=` and `api/get?id=` answer like `docs.search` and `docs.get`, `lang`
   included.
4. For a browser build, which cannot listen, write the same pages as a static site with
   `cargo run -p fps-and-replay --example docs_export -- <dir>` and host the directory: a tree per
   language, `en/` and `zh-CN/`, and an `index.html` linking them.

## Example

```invoke
[{"id": "docs_http.get", "args": {}}]
```
