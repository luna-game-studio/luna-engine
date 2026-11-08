//! The MCP side: four static tools over the doc index and the engine link.

use std::sync::{Arc, Mutex};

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

use crate::docs::{Index, Kind, Section};
use crate::link::{Catalog, EngineLink, InvokeError};

const INSTRUCTIONS: &str = "luna-engine exposes its features (ECS, modules, rendering, assets, ...) as \
capabilities of a running engine, plus its design docs. Always call luna_search first to find capability \
ids and doc sections. Call luna_describe before the first luna_invoke of a capability id to get its input \
schema and examples. Use luna_read_doc to read a doc section from a search hit. luna_search and \
luna_read_doc work without a running engine; luna_describe and luna_invoke need one connected.";

const DEFAULT_LIMIT: usize = 8;
const MAX_LIMIT: usize = 25;
const DEFAULT_MAX_CHARS: usize = 8000;
const MAX_CHARS: usize = 50_000;
const LIST_TTL_MS: u64 = 3_600_000;

pub struct Bridge {
    sections: Vec<Section>,
    link: EngineLink,
    /// The index and the catalog it was built from; rebuilt when the catalog changes.
    index: Mutex<(Option<Arc<Catalog>>, Arc<Index>)>,
}

/// Tool results the agent reads; protocol errors are only for unknown tools.
type ToolResult = Result<CallToolResult, ErrorData>;

impl Bridge {
    pub fn new(sections: Vec<Section>, link: EngineLink) -> Self {
        let index = Arc::new(Index::new(&sections, &[]));
        Bridge {
            sections,
            link,
            index: Mutex::new((None, index)),
        }
    }

    pub fn link(&self) -> &EngineLink {
        &self.link
    }

    /// The static tool list, in a fixed order.
    pub fn tools() -> Vec<Tool> {
        vec![
            tool(
                "luna_search",
                "Search luna-engine capabilities and doc sections by keywords. Returns short hits \
                 (id, kind, title, summary); follow up with luna_describe (capability) or luna_read_doc (doc).",
                json!({"type": "object", "additionalProperties": false, "required": ["query"], "properties": {
                    "query": {"type": "string", "description": "Keywords or a short phrase, e.g. 'spawn entity', 'gbuffer format', 'hot reload module', '延迟渲染'."},
                    "kind": {"type": "string", "enum": ["any", "capability", "doc"], "default": "any"},
                    "module": {"type": "string", "description": "Only capabilities of this module, by name or area, e.g. 'luna.renderer' or 'render'."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": MAX_LIMIT, "default": DEFAULT_LIMIT}
                }}),
                ToolAnnotations::new().read_only(true).open_world(false),
            )
            .with_raw_output_schema(object(json!({"type": "object", "required": ["hits", "total"], "properties": {
                "hits": {"type": "array", "items": {"type": "object", "required": ["id", "kind", "title", "summary", "score"], "properties": {
                    "id": {"type": "string"},
                    "kind": {"type": "string", "enum": ["capability", "doc"]},
                    "title": {"type": "string"},
                    "summary": {"type": "string"},
                    "score": {"type": "number"}
                }}},
                "total": {"type": "integer", "description": "Matches before the limit."},
                "note": {"type": "string", "description": "Present when capabilities could not be searched."}
            }}))),
            tool(
                "luna_describe",
                "Full contract of one capability: description, input_schema, output_schema, effects, \
                 idempotent, examples and related doc ids. Call before the first luna_invoke of an id.",
                json!({"type": "object", "additionalProperties": false, "required": ["id"], "properties": {
                    "id": {"type": "string", "description": "Capability id from luna_search, e.g. 'render.set_debug_view'."}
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
                "Read a doc section ('doc:<path>#<slug>') or a whole doc file ('doc:<path>') as markdown. \
                 Long text is paged: pass the offset from the truncation note to continue.",
                json!({"type": "object", "additionalProperties": false, "required": ["id"], "properties": {
                    "id": {"type": "string", "description": "Doc id from luna_search, e.g. 'doc:design/modules.md#app'."},
                    "offset": {"type": "integer", "minimum": 0, "default": 0, "description": "Character offset to start at."},
                    "max_chars": {"type": "integer", "minimum": 100, "maximum": MAX_CHARS, "default": DEFAULT_MAX_CHARS}
                }}),
                ToolAnnotations::new().read_only(true).open_world(false),
            ),
        ]
    }

    pub async fn call(&self, name: &str, args: Value) -> ToolResult {
        match name {
            "luna_search" => Ok(with_args(args, |a| self.search(a))),
            "luna_describe" => Ok(with_args(args, |a| self.describe(a))),
            "luna_invoke" => match parse::<InvokeArgs>(args) {
                Ok(a) => Ok(self.invoke(a).await),
                Err(e) => Ok(e),
            },
            "luna_read_doc" => Ok(with_args(args, |a| self.read_doc(a))),
            _ => Err(ErrorData::invalid_params(
                format!("unknown tool {name}"),
                None,
            )),
        }
    }

    fn index(&self) -> (Option<Arc<Catalog>>, Arc<Index>) {
        let catalog = self.link.catalog();
        let mut cached = self.index.lock().unwrap();
        let same = match (&cached.0, &catalog) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let caps = catalog.as_ref().map_or(&[][..], |c| &c.capabilities[..]);
            *cached = (catalog.clone(), Arc::new(Index::new(&self.sections, caps)));
        }
        (catalog, cached.1.clone())
    }

    fn no_engine(&self) -> String {
        format!(
            "no engine connected; open the game page or start the native engine \
             (bridge listening on ws://127.0.0.1:{})",
            self.link.local_addr().port()
        )
    }

    fn search(&self, a: SearchArgs) -> CallToolResult {
        let (catalog, index) = self.index();
        let kind = match a.kind.as_deref().unwrap_or("any") {
            "any" => None,
            "capability" => Some(Kind::Capability),
            "doc" => Some(Kind::Doc),
            other => {
                return error(format!(
                    "kind must be any, capability or doc, not {other:?}"
                ));
            }
        };
        let wants_capabilities = kind != Some(Kind::Doc) || a.module.is_some();
        if catalog.is_none() && (kind == Some(Kind::Capability) || a.module.is_some()) {
            return error(format!(
                "{}. Doc search still works: use kind \"doc\".",
                self.no_engine()
            ));
        }
        let hits = index.search(&a.query, kind, a.module.as_deref());
        let total = hits.len();
        let hits: Vec<_> = hits
            .into_iter()
            .take(a.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT))
            .collect();

        let mut text: String = hits
            .iter()
            .map(|h| {
                format!(
                    "{} [{}] {} — {}\n",
                    h.id,
                    kind_name(h.kind),
                    h.title,
                    h.summary
                )
            })
            .collect();
        text.push_str(&format!("({} of {total} matches)", hits.len()));
        let mut structured = json!({"hits": hits, "total": total});
        if catalog.is_none() && wants_capabilities {
            let note = format!("{}; only docs were searched", self.no_engine());
            text.push_str(&format!("\nnote: {note}"));
            structured["note"] = json!(note);
        }
        let mut result = CallToolResult::structured(structured);
        result.content = vec![ContentBlock::text(text)];
        result
    }

    fn describe(&self, a: IdArgs) -> CallToolResult {
        if a.id.starts_with("doc:") {
            return error(format!("{} is a doc id; read it with luna_read_doc", a.id));
        }
        let (catalog, index) = self.index();
        let Some(catalog) = catalog else {
            return error(self.no_engine());
        };
        match catalog
            .capabilities
            .iter()
            .find(|c| c.id == a.id || c.aliases.contains(&a.id))
        {
            Some(c) => CallToolResult::structured(c.to_json()),
            None => error(unknown(&a.id, &index, Kind::Capability)),
        }
    }

    async fn invoke(&self, a: InvokeArgs) -> CallToolResult {
        let (catalog, index) = self.index();
        let desc = catalog.as_ref().and_then(|c| {
            c.capabilities
                .iter()
                .find(|c| c.id == a.id || c.aliases.contains(&a.id))
        });
        if catalog.is_some() && desc.is_none() {
            return error(unknown(&a.id, &index, Kind::Capability));
        }
        match self.link.invoke(&a.id, a.args).await {
            Ok(value) if value.is_object() => CallToolResult::structured(value),
            Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
            Err(InvokeError::NoEngine) => error(self.no_engine()),
            Err(e @ InvokeError::Timeout(_)) => error(format!(
                "{} failed: {e}. It may be paused or busy; the invocation may still complete.",
                a.id
            )),
            Err(e @ InvokeError::Engine { code: -32602, .. }) => error(format!(
                "{} rejected its arguments: {e}\nexpected input_schema: {}",
                a.id,
                desc.map_or(Value::Null, |d| d.input_schema.clone())
            )),
            Err(e) => error(format!("{} failed: {e}", a.id)),
        }
    }

    fn read_doc(&self, a: ReadDocArgs) -> CallToolResult {
        let id = if a.id.starts_with("doc:") {
            a.id.clone()
        } else {
            format!("doc:{}", a.id)
        };
        let text = if id.contains('#') {
            self.sections
                .iter()
                .find(|s| s.id == id)
                .map(|s| s.text.clone())
        } else {
            let prefix = format!("{id}#");
            let parts: Vec<&str> = self
                .sections
                .iter()
                .filter(|s| s.id.starts_with(&prefix))
                .map(|s| s.text.as_str())
                .collect();
            (!parts.is_empty()).then(|| parts.join("\n\n"))
        };
        let Some(text) = text else {
            return error(unknown(&a.id, &self.index().1, Kind::Doc));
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
}

fn parse<T: DeserializeOwned>(args: Value) -> Result<T, CallToolResult> {
    serde_json::from_value(args).map_err(|e| error(format!("invalid arguments: {e}")))
}

fn with_args<T: DeserializeOwned>(
    args: Value,
    f: impl FnOnce(T) -> CallToolResult,
) -> CallToolResult {
    parse(args).map_or_else(|e| e, f)
}

fn error(message: String) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message)])
}

/// "unknown id" with the three closest ids of the same kind.
fn unknown(id: &str, index: &Index, kind: Kind) -> String {
    let near: Vec<String> = index
        .search(id, Some(kind), None)
        .into_iter()
        .take(3)
        .map(|h| h.id)
        .collect();
    let what = kind_name(kind);
    if near.is_empty() {
        format!("unknown {what} id {id:?}; find ids with luna_search")
    } else {
        format!("unknown {what} id {id:?}; closest: {}", near.join(", "))
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Capability => "capability",
        Kind::Doc => "doc",
    }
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
