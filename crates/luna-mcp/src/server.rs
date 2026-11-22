//! The MCP side: four static tools over the engine link. Search and docs are served by the
//! connected engine's `docs.search` and `docs.get`.

use std::sync::Arc;

use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData,
    Implementation, JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities,
    ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServerHandler};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::link::{EngineLink, InvokeError};

const INSTRUCTIONS: &str = "luna-engine exposes its features (ECS, modules, rendering, assets, ...) as \
capabilities of a running engine, and serves the structured docs of its loaded modules. Always call \
luna_search first to find capability ids, components, functions and operation guides. Call luna_describe \
before the first luna_invoke of a capability id to get its input schema and examples. Use luna_read_doc to \
read a doc entry (`doc:<id>`) from a search hit. To read or change many things at once, script the engine: \
luna_invoke `script.describe` for the TypeScript declarations of a module, component or API table, then \
`script.eval` with JavaScript code (guide: `doc:op.script.agent`). When a luna_invoke reply reports \
file changes, read those files again before editing from an older copy. Every tool needs a connected engine.";

/// The kinds of doc entries, as the engine's `docs.search` takes them.
const KINDS: [&str; 10] = [
    "api",
    "component",
    "singleton",
    "channel",
    "blob",
    "symbols",
    "capability",
    "c_function",
    "host_function",
    "operation",
];

const DEFAULT_LIMIT: usize = 8;
const MAX_LIMIT: usize = 25;
const DEFAULT_MAX_CHARS: usize = 8000;
const MAX_CHARS: usize = 50_000;
const LIST_TTL_MS: u64 = 3_600_000;

pub struct Bridge {
    link: EngineLink,
    /// The `lang` of docs calls that set none: `LUNA_DOCS_LANG`, read when the bridge starts.
    lang: Option<String>,
}

/// Tool results the agent reads; protocol errors are only for unknown tools.
type ToolResult = Result<CallToolResult, ErrorData>;

impl Bridge {
    pub fn new(link: EngineLink) -> Self {
        Bridge { link, lang: None }
    }

    /// Serves docs in `lang` to calls that set none (`LUNA_DOCS_LANG`); English without it, or
    /// when it is empty, as `LUNA_DOCS_LANG=` is.
    pub fn with_lang(mut self, lang: Option<String>) -> Self {
        self.lang = lang.filter(|l| !l.is_empty());
        self
    }

    pub fn link(&self) -> &EngineLink {
        &self.link
    }

    /// The static tool list, in a fixed order.
    pub fn tools() -> Vec<Tool> {
        vec![
            tool(
                "luna_search",
                "Search the connected engine's capabilities and doc entries (components, functions, \
                 operation guides, ...) by keywords. Returns short hits (id, kind, title, summary); follow up \
                 with luna_describe (capability) or luna_read_doc (doc).",
                json!({"type": "object", "additionalProperties": false, "required": ["query"], "properties": {
                    "query": {"type": "string", "description": "Keywords or a short phrase, e.g. 'spawn entity', 'gbuffer format', 'hot reload module', '延迟渲染'."},
                    "kind": {"type": "string", "enum": ["any", "capability", "doc"], "default": "any"},
                    "module": {"type": "string", "description": "Only entries of this module, or capabilities of this area, e.g. 'luna.renderer' or 'render'."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "default": DEFAULT_LIMIT},
                    "lang": {"type": "string", "description": "Language to read hits in, a BCP 47 tag: 'en' or 'zh-CN' ('zh', 'zh-Hans', 'zh-SG' reach 'zh-CN'). Entries without a translation come in English. Default: the bridge's LUNA_DOCS_LANG, else 'en'."}
                }}),
                ToolAnnotations::new().read_only(true).open_world(false),
            )
            .with_raw_output_schema(object(json!({"type": "object", "required": ["hits", "total"], "properties": {
                "hits": {"type": "array", "items": {"type": "object", "required": ["id", "kind", "title", "summary", "score", "lang"], "properties": {
                    "id": {"type": "string"},
                    "kind": {"type": "string", "enum": ["capability", "doc"]},
                    "title": {"type": "string"},
                    "summary": {"type": "string"},
                    "score": {"type": "number"},
                    "lang": {"type": "string", "description": "The language the summary is in: 'en' or a translation's."},
                    "stale": {"type": "boolean", "description": "Present and true when that translation was made from an older English text."},
                    "module": {"type": "string", "description": "The module the entry belongs to."},
                    "enabled": {"type": "boolean", "description": "False when that module is disabled or not loaded: enable it before using the entry (module.enable)."},
                    "loaded": {"type": "boolean", "description": "False when that module is not in the engine at all: add it to the project and build it first."}
                }}},
                "total": {"type": "integer", "description": "Matches before the limit."},
                "note": {"type": "string", "description": "Present when capabilities could not be searched."}
            }}))),
            tool(
                "luna_describe",
                "Full contract of one capability: description, input_schema, output_schema, effects, \
                 idempotent, examples and related doc ids. Call before the first luna_invoke of an id.",
                json!({"type": "object", "additionalProperties": false, "required": ["id"], "properties": {
                    "id": {"type": "string", "description": "Capability id from luna_search, e.g. 'script.eval'."}
                }}),
                ToolAnnotations::new().read_only(true).open_world(false),
            ),
            tool(
                "luna_invoke",
                "Run a capability on the connected engine with arguments matching its input_schema \
                 (see luna_describe). Returns the capability's output.",
                json!({"type": "object", "additionalProperties": false, "required": ["id", "args"], "properties": {
                    "id": {"type": "string", "description": "Capability id from luna_search/luna_describe."},
                    "args": {"type": "object", "description": "Arguments matching the capability's input_schema (see luna_describe)."}
                }}),
                ToolAnnotations::new().read_only(false).destructive(true).idempotent(false).open_world(false),
            ),
            tool(
                "luna_read_doc",
                "Read a doc entry ('doc:<id>') as markdown; an operation guide comes with the entries it \
                 uses. Long text is paged: pass the offset from the truncation note to continue.",
                json!({"type": "object", "additionalProperties": false, "required": ["id"], "properties": {
                    "id": {"type": "string", "description": "Doc id from luna_search, e.g. 'doc:luna-scene::Transform'."},
                    "offset": {"type": "integer", "minimum": 0, "default": 0, "description": "Character offset to start at."},
                    "max_chars": {"type": "integer", "minimum": 100, "maximum": MAX_CHARS, "default": DEFAULT_MAX_CHARS},
                    "lang": {"type": "string", "description": "Language to read the entry in, a BCP 47 tag: 'en' or 'zh-CN'. Fields without a translation come in English. Default: the bridge's LUNA_DOCS_LANG, else 'en'."}
                }}),
                ToolAnnotations::new().read_only(true).open_world(false),
            ),
        ]
    }

    pub async fn call(&self, name: &str, args: Value) -> ToolResult {
        match name {
            "luna_search" => Ok(match parse::<SearchArgs>(args) {
                Ok(a) => self.search(a).await,
                Err(e) => e,
            }),
            "luna_describe" => Ok(match parse::<IdArgs>(args) {
                Ok(a) => self.describe(a).await,
                Err(e) => e,
            }),
            "luna_invoke" => Ok(match parse::<InvokeArgs>(args) {
                Ok(a) => self.invoke(a).await,
                Err(e) => e,
            }),
            "luna_read_doc" => Ok(match parse::<ReadDocArgs>(args) {
                Ok(a) => self.read_doc(a).await,
                Err(e) => e,
            }),
            _ => Err(ErrorData::invalid_params(
                format!("unknown tool {name}"),
                None,
            )),
        }
    }

    fn no_engine(&self) -> String {
        format!(
            "no engine connected; open the game page or start the native engine \
             (bridge listening on ws://127.0.0.1:{})",
            self.link.local_addr().port()
        )
    }

    /// `args` with `lang`, the call's or else the bridge's, and whether it is the bridge's.
    fn lang(&self, mut args: Value, lang: Option<String>) -> (Value, bool) {
        let from_bridge = lang.is_none() && self.lang.is_some();
        if let Some(lang) = lang.or_else(|| self.lang.clone()) {
            args["lang"] = json!(lang);
        }
        (args, from_bridge)
    }

    /// Runs one of the engine's `docs.*` capabilities; failures are tool errors for the agent.
    /// With `bridge_lang`, arguments the engine refuses name `LUNA_DOCS_LANG`, which set `lang`.
    async fn docs(
        &self,
        id: &str,
        args: Value,
        bridge_lang: bool,
    ) -> Result<Value, CallToolResult> {
        match self.link.invoke(id, args).await {
            Ok(v) => Ok(v),
            Err(InvokeError::NoEngine) => Err(error(self.no_engine())),
            Err(InvokeError::Engine {
                code: -32602,
                message,
                ..
            }) if bridge_lang => {
                let lang = self.lang.as_deref().unwrap_or("");
                Err(error(format!("{message} (from LUNA_DOCS_LANG={lang})")))
            }
            Err(InvokeError::Engine { message, .. }) => Err(error(message)),
            Err(e) => Err(error(format!("{id} failed: {e}"))),
        }
    }

    async fn search(&self, a: SearchArgs) -> CallToolResult {
        let kinds: Vec<&str> = match a.kind.as_deref().unwrap_or("any") {
            "any" => vec![],
            "capability" => vec!["capability"],
            "doc" => KINDS.into_iter().filter(|k| *k != "capability").collect(),
            other => {
                return error(format!(
                    "kind must be any, capability or doc, not {other:?}"
                ));
            }
        };
        let limit = a.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let mut args = json!({"query": a.query, "limit": limit});
        if !kinds.is_empty() {
            args["kind"] = json!(kinds);
        }
        if let Some(m) = a.module {
            args["module"] = json!(m);
        }
        let (args, bridge_lang) = self.lang(args, a.lang);
        let found = match self.docs("docs.search", args, bridge_lang).await {
            Ok(v) => v,
            Err(e) => return e,
        };
        let hits: Vec<Value> = found["hits"]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|h| {
                let (id, kind) = match h["kind"].as_str() {
                    Some("capability") => {
                        (h["id"].as_str().unwrap_or("").to_string(), "capability")
                    }
                    _ => (format!("doc:{}", h["id"].as_str().unwrap_or("")), "doc"),
                };
                let mut hit = json!({"id": id, "kind": kind, "module": h["module"], "title": h["title"],
                                     "summary": h["summary"], "score": h["score"], "lang": h["lang"],
                                     "enabled": h["enabled"], "loaded": h["loaded"]});
                if h["stale"] == true {
                    hit["stale"] = json!(true);
                }
                hit
            })
            .collect();
        let total = found["total"].as_u64().unwrap_or(hits.len() as u64);
        let mut text: String = hits
            .iter()
            .map(|h| {
                let s = |k: &str| h[k].as_str().unwrap_or("").to_string();
                let stale = if h["stale"] == true { " [stale]" } else { "" };
                let state = match (&h["enabled"], &h["loaded"]) {
                    (_, Value::Bool(false)) => " [not loaded]",
                    (Value::Bool(false), _) => " [disabled]",
                    _ => "",
                };
                format!(
                    "{} [{}] {} — {}{stale}{state}\n",
                    s("id"),
                    s("kind"),
                    s("title"),
                    s("summary")
                )
            })
            .collect();
        text.push_str(&format!("({} of {total} matches)", hits.len()));
        let mut result = CallToolResult::structured(json!({"hits": hits, "total": total}));
        result.content = vec![ContentBlock::text(text)];
        result
    }

    async fn describe(&self, a: IdArgs) -> CallToolResult {
        if a.id.starts_with("doc:") {
            return error(format!("{} is a doc id; read it with luna_read_doc", a.id));
        }
        match self.docs("docs.get", json!({"id": a.id}), false).await {
            Ok(got) => match got.get("capability") {
                Some(c) => CallToolResult::structured(c.clone()),
                None => error(format!(
                    "{} is a doc entry, not a capability; read it with luna_read_doc",
                    a.id
                )),
            },
            Err(e) => e,
        }
    }

    async fn invoke(&self, a: InvokeArgs) -> CallToolResult {
        let (result, changes) = self.link.invoke_with_file_changes(&a.id, a.args).await;
        let mut response = match result {
            Ok(value) if value.is_object() => CallToolResult::structured(value),
            Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
            Err(InvokeError::NoEngine) => error(self.no_engine()),
            Err(e @ InvokeError::Timeout(_)) => error(format!(
                "{} failed: {e}. It may be paused or busy; the invocation may still complete.",
                a.id
            )),
            Err(e @ InvokeError::Engine { code: -32602, .. }) => {
                let catalog = self.link.catalog();
                let desc = catalog.as_ref().and_then(|c| {
                    c.capabilities
                        .iter()
                        .find(|c| c.id == a.id || c.aliases.contains(&a.id))
                });
                error(format!(
                    "{} rejected its arguments: {e}\nexpected input_schema: {}",
                    a.id,
                    desc.map_or(Value::Null, |d| d.input_schema.clone())
                ))
            }
            Err(e) => error(format!("{} failed: {e}", a.id)),
        };
        response
            .content
            .extend(changes.into_iter().map(ContentBlock::text));
        response
    }

    async fn read_doc(&self, a: ReadDocArgs) -> CallToolResult {
        let id = a.id.strip_prefix("doc:").unwrap_or(&a.id);
        let (args, bridge_lang) = self.lang(json!({"id": id}), a.lang);
        let text = match self.docs("docs.get", args, bridge_lang).await {
            Ok(got) => markdown(&got),
            Err(e) => return e,
        };
        let total = text.chars().count();
        let offset = a.offset.unwrap_or(0).min(total);
        let max = a
            .max_chars
            .unwrap_or(DEFAULT_MAX_CHARS)
            .clamp(100, MAX_CHARS);
        let mut page: String = text.chars().skip(offset).take(max).collect();
        let end = offset + page.chars().count();
        if end < total {
            page.push_str(&format!(
                "\n\n[truncated: chars {offset}..{end} of {total}; call luna_read_doc with offset={end} to continue]"
            ));
        }
        CallToolResult::success(vec![ContentBlock::text(page)])
    }
}

/// A `docs.get` result as markdown: the entry, then the entries an operation uses. A
/// translation's heading names its language, and a stale one has a note under it, as does an
/// entry of a module that is disabled or not loaded; the headings stay English, being the
/// page's structure.
fn markdown(got: &Value) -> String {
    let e = &got["entry"];
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let lang = match s(&e["lang"]).as_str() {
        "" | "en" => String::new(),
        lang => format!(", {lang}"),
    };
    let stale = match e["stale"] == true {
        true => {
            "> Translated from an older English text; read it with lang \"en\" for the current one.\n\n"
        }
        false => "",
    };
    let module = s(&got["module"]);
    let state = match (&got["enabled"], &got["loaded"]) {
        (_, Value::Bool(false)) => format!(
            "> Module {module} is not loaded: add it to the project and build it first.\n\n"
        ),
        (Value::Bool(false), _) => {
            format!("> Module {module} is disabled: enable it with module.enable first.\n\n")
        }
        _ => String::new(),
    };
    let mut out = format!(
        "# {} ({}, module {module}{lang})\n\n{stale}{state}{}\n",
        s(&e["id"]),
        s(&e["kind"]),
        s(&e["summary"])
    );
    for (key, title) in [("details", ""), ("goal", "Goal")] {
        if !s(&e[key]).is_empty() {
            let head = if title.is_empty() {
                String::new()
            } else {
                format!("## {title}\n\n")
            };
            out.push_str(&format!("\n{head}{}\n", s(&e[key])));
        }
    }
    let steps = list(&e["steps"]);
    if !steps.is_empty() {
        out.push_str("\n## Steps\n\n");
        for (i, step) in steps.iter().enumerate() {
            out.push_str(&format!("{}. {}\n", i + 1, s(step)));
        }
    }
    for (key, title) in [("params", "Parameters"), ("fields", "Fields")] {
        let fields = list(&e[key]);
        if !fields.is_empty() {
            out.push_str(&format!("\n## {title}\n\n"));
            for f in fields {
                let ty = [s(&f["type"]), s(&f["unit"])]
                    .into_iter()
                    .filter(|t| !t.is_empty());
                let ty = ty.collect::<Vec<_>>().join(", ");
                let ty = if ty.is_empty() {
                    ty
                } else {
                    format!(" ({ty})")
                };
                let summary = s(&f["summary"]);
                let summary = if summary.is_empty() {
                    summary
                } else {
                    format!(": {summary}")
                };
                out.push_str(&format!("- `{}`{ty}{summary}\n", s(&f["name"])));
            }
        }
    }
    if !s(&e["returns"]).is_empty() {
        out.push_str(&format!("\n## Returns\n\n{}\n", s(&e["returns"])));
    }
    let errors = list(&e["errors"]);
    if !errors.is_empty() {
        out.push_str("\n## Errors\n\n");
        for x in errors {
            out.push_str(&format!("- `{}`: {}\n", s(&x["status"]), s(&x["when"])));
        }
    }
    let examples = list(&e["examples"]);
    if !examples.is_empty() {
        out.push_str("\n## Examples\n");
        for x in examples {
            out.push_str(&format!(
                "\n{}\n```{}\n{}\n```\n",
                s(&x["title"]),
                s(&x["lang"]),
                s(&x["code"])
            ));
        }
    }
    let mut notes = Vec::new();
    if !s(&e["since"]).is_empty() {
        notes.push(format!("Since {}.", s(&e["since"])));
    }
    if !s(&e["deprecated"]).is_empty() {
        notes.push(format!("Deprecated: {}", s(&e["deprecated"])));
    }
    let see: Vec<String> = list(&e["see_also"])
        .iter()
        .map(|v| format!("`{}`", s(v)))
        .collect();
    if !see.is_empty() {
        notes.push(format!("See also {}.", see.join(", ")));
    }
    if got.get("capability").is_some() {
        notes.push(format!(
            "Call luna_describe with `{}` for its input schema.",
            s(&e["id"])
        ));
    }
    if !notes.is_empty() {
        out.push_str(&format!("\n{}\n", notes.join(" ")));
    }
    let refs = list(&got["refs"]);
    if !refs.is_empty() {
        out.push_str("\n## Uses\n");
        for r in refs {
            out.push_str(&format!(
                "\n- `{}` ({}): {}\n",
                s(&r["id"]),
                s(&r["kind"]),
                s(&r["summary"])
            ));
        }
    }
    out
}

impl ServerHandler for Bridge {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("luna-mcp", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(Self::tools())
            .with_ttl_ms(LIST_TTL_MS)
            .with_cache_scope(CacheScope::Public))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = Value::Object(request.arguments.unwrap_or_default());
        self.call(&request.name, args).await.map(Into::into)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    query: String,
    kind: Option<String>,
    module: Option<String>,
    limit: Option<usize>,
    lang: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdArgs {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InvokeArgs {
    id: String,
    args: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadDocArgs {
    id: String,
    offset: Option<usize>,
    max_chars: Option<usize>,
    lang: Option<String>,
}

fn parse<T: DeserializeOwned>(args: Value) -> Result<T, CallToolResult> {
    serde_json::from_value(args).map_err(|e| error(format!("invalid arguments: {e}")))
}

fn error(message: String) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message)])
}

fn tool(
    name: &'static str,
    description: &'static str,
    schema: Value,
    annotations: ToolAnnotations,
) -> Tool {
    Tool::new(name, description, object(schema)).with_annotations(annotations)
}

fn object(schema: Value) -> Arc<JsonObject> {
    match schema {
        Value::Object(map) => Arc::new(map),
        _ => unreachable!("tool schemas are objects"),
    }
}
