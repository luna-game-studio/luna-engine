# MCP server design for luna-engine: protocol, SDK, progressive disclosure, browser bridge

Research for issue #6. Covers requirements R6.1–R6.4 (`docs/requirements.md`), and touches R1.2 (wasm32 target), R3.2 (hot-plug) and R7 (C ABI).
Sources checked 2026-11-05. Each claim links to its source. Where a statement is my inference, it says so.

## TL;DR

- The current MCP revision is **2026-07-28**. It is a **breaking, stateless redesign**. There is no `initialize` handshake. Every request carries its version and capabilities in `_meta`. Servers MUST implement `server/discover`. Protocol sessions are gone. List changes are delivered over `subscriptions/listen`. Every result carries `resultType` ([changelog](https://modelcontextprotocol.io/specification/2026-07-28/changelog)).
- The new revision says `tools/list` **"MUST NOT vary per-connection or as a side effect of other requests on the connection"** ([tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)). That rules out the "call `enable_toolset`, then get `list_changed`" pattern done per agent. GitHub also deleted its dynamic-toolset meta tools ([commit 0f0506d, PR #2512](https://github.com/github/github-mcp-server/commit/0f0506d2fd72ef2f5cb7a7b07b8186053d166782)).
- Clients are mid-migration. Claude Code runs a v1 runtime (legacy) and a v2 runtime (2026-07-28, which probes servers) ([Claude Code MCP docs](https://code.claude.com/docs/en/mcp)). So a server should be **dual-era**.
- `rmcp` 3.8.0 (official Rust SDK) supports both 2025-11-25 and 2026-07-28 ([rmcp `src/model.rs`](https://docs.rs/crate/rmcp/3.8.0/source/src/model.rs)). It hard-depends on tokio, and its server features do not build for `wasm32-unknown-unknown` as is (measured below).
- **Recommendation:** use a fixed set of four meta tools, served by a native `luna-mcp` bridge process built on `rmcp`. The bridge reaches the engine, native or in a browser tab, over a localhost WebSocket. The engine side stays MCP-free and wasm-friendly. Docs and capability schemas share one keyword-search (BM25) index.

## 1. MCP 2026-07-28: what the spec offers

### 1.1 Versioning and statelessness

- The version string is a date. "Current" is `2026-07-28`; `2025-11-25` and earlier are "legacy" (handshake-based) ([versioning](https://modelcontextprotocol.io/specification/versioning), [basic/versioning](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning)).
- Every request MUST carry `_meta["io.modelcontextprotocol/protocolVersion"]` and `_meta["io.modelcontextprotocol/clientCapabilities"]`. `clientInfo` is SHOULD. If a required field is missing, the server returns `-32602` ([basic](https://modelcontextprotocol.io/specification/2026-07-28/basic/index)).
- If the server doesn't support the requested version, it returns `UnsupportedProtocolVersionError`: code `-32022`, `data: {supported, requested}` ([basic/versioning](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning)).
- "Servers MUST NOT rely on prior requests over the same connection to establish context". Cross-call state uses explicit handles passed as tool arguments ([basic](https://modelcontextprotocol.io/specification/2026-07-28/basic/index), [tools § Stateful Tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)).
- **Dual-era servers** MAY serve both eras. They pick legacy semantics when the first message is `initialize`, and modern semantics when a request carries modern `_meta` ([basic/versioning § compatibility matrix](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning)).
- Removed: `ping`, `logging/setLevel`, and server→client requests. Sampling, elicitation and roots now go through `InputRequiredResult` (MRTR). Roots, Sampling and Logging are deprecated ([changelog](https://modelcontextprotocol.io/specification/2026-07-28/changelog)).
- Every result carries `resultType: "complete" | "input_required"`. Clients treat a missing value as `"complete"` ([basic](https://modelcontextprotocol.io/specification/2026-07-28/basic/index)).
- Error-code ranges: `-32000..-32019` is legacy, and `-32020..-32099` is reserved for the spec. App-defined codes go outside `-32768..-32000` ([basic § error codes](https://modelcontextprotocol.io/specification/2026-07-28/basic/index)).

### 1.2 JSON-RPC message shapes

Request ids MUST NOT be null. Notifications have no id. A result must contain `resultType` ([basic](https://modelcontextprotocol.io/specification/2026-07-28/basic/index)).

`server/discover` (MUST implement) ([server/discover](https://modelcontextprotocol.io/specification/2026-07-28/server/discover)):

```json
→ {"jsonrpc":"2.0","id":"d1","method":"server/discover","params":{"_meta":{
     "io.modelcontextprotocol/protocolVersion":"2026-07-28",
     "io.modelcontextprotocol/clientInfo":{"name":"C","version":"1"},
     "io.modelcontextprotocol/clientCapabilities":{}}}}
← {"jsonrpc":"2.0","id":"d1","result":{"resultType":"complete",
     "supportedVersions":["2026-07-28"],"capabilities":{"tools":{},"resources":{}},
     "_meta":{"io.modelcontextprotocol/serverInfo":{"name":"S","version":"1"}},
     "instructions":"...","ttlMs":3600000,"cacheScope":"public"}}
```

Legacy `initialize` (2025-11-25). The client sends `{"method":"initialize","params":{"protocolVersion","capabilities","clientInfo"}}`. The server replies with `{protocolVersion, capabilities, serverInfo, instructions?}`. The client then sends `notifications/initialized`. The server answers with the requested version if it supports it, and otherwise with its latest ([2025-11-25 lifecycle](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)).

`tools/list` / `tools/call` ([tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)). `_meta` is omitted in these examples, as the spec does:

```json
→ {"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"cursor":"opt"}}
← {"jsonrpc":"2.0","id":1,"result":{"resultType":"complete","tools":[{"name":"get_weather",
     "title":"...","description":"...","inputSchema":{"type":"object","properties":{...},"required":[...]}}],
     "nextCursor":"...","ttlMs":300000,"cacheScope":"public"}}
→ {"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_weather","arguments":{"location":"NY"}}}
← {"jsonrpc":"2.0","id":2,"result":{"resultType":"complete",
     "content":[{"type":"text","text":"..."}],"structuredContent":{...},"isError":false}}
```

### 1.3 Tools

- **Fields:** `name`, `title?`, `description`, `icons?`, `inputSchema` (JSON Schema, default dialect 2020-12, MUST be an object schema), `outputSchema?`, and `annotations?` ([tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)).
- **Names:** SHOULD be 1–128 characters from `[A-Za-z0-9_.-]` and unique per server ([tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)).
- **Schemas:** `inputSchema` and `outputSchema` may use any 2020-12 keyword. `structuredContent` may be any JSON value. A tool with an `outputSchema` MUST return conforming `structuredContent`, and SHOULD also return the serialized JSON as a text block ([changelog #10](https://modelcontextprotocol.io/specification/2026-07-28/changelog), [tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)).
- **`$ref`:** network `$ref`s MUST NOT be auto-dereferenced ([basic § `$ref`](https://modelcontextprotocol.io/specification/2026-07-28/basic/index)).
- **`ToolAnnotations`:** `title`, `readOnlyHint` (default false), `destructiveHint` (default true), `idempotentHint` (default false) and `openWorldHint` (default true) ([schema.ts](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/schema/2026-07-28/schema.ts) L1912-1954). Clients MUST treat annotations as untrusted unless the server is trusted ([tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)).
- **Errors:** an unknown tool or malformed request is a JSON-RPC error (`-32602`). A failure the model can fix goes in the result as `isError: true` with an actionable message ([tools § Error Handling](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)).
- **Ordering:** servers SHOULD return tools in a deterministic order, to help client caching and LLM prompt-cache hits ([changelog minor #3](https://modelcontextprotocol.io/specification/2026-07-28/changelog)).
- **Cache hints:** `tools/list`, `prompts/list`, `resources/list`, `resources/read` and `resources/templates/list` results MUST carry `ttlMs` and `cacheScope` ([schema.ts `CacheableResult`](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/schema/2026-07-28/schema.ts), [changelog minor #5](https://modelcontextprotocol.io/specification/2026-07-28/changelog)).

### 1.4 Resources, templates, prompts

- **`resources/list`:** returns `{uri, name, title?, description?, mimeType?, size?, icons?, annotations?}` ([resources](https://modelcontextprotocol.io/specification/2026-07-28/server/resources)).
- **`resources/read`:** returns `contents[]` with `text` or base64 `blob`.
- **`resources/templates/list`:** returns `{uriTemplate (RFC 6570), name, ...}`.
- **Custom schemes:** allowed if they follow RFC 3986.
- **Not found:** return `-32602`, and never an empty `contents` array.
- **Annotations:** `audience`, `priority` (0–1) and `lastModified`. All from [resources](https://modelcontextprotocol.io/specification/2026-07-28/server/resources).
- **Resources are application-driven.** The host decides how they reach the model ([resources § User Interaction Model](https://modelcontextprotocol.io/specification/2026-07-28/server/resources)). So the model cannot be assumed to read resources on its own. This matters for the doc design in §5.
- **Prompts:** `prompts/list` and `prompts/get` return `{description?, messages[]}` ([schema.ts](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/schema/2026-07-28/schema.ts) L1567, L1622).
- **Skills extension:** `io.modelcontextprotocol/skills` (SEP-2640, Final) serves Agent Skills (`skill://name/SKILL.md`) via `skills/list`, `skills/get` and `resources/read`. Frontmatter comes first and the body loads on demand. SDK and host support is "still being implemented" ([skills overview](https://modelcontextprotocol.io/extensions/skills/overview)).

### 1.5 `list_changed`, subscriptions, pagination

- **Capability flags:** `tools: {listChanged}`, `resources: {listChanged, subscribe}` and `prompts: {listChanged}` ([schema.ts `ServerCapabilities`](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/schema/2026-07-28/schema.ts)).
- **Delivery:** in 2026-07-28, `notifications/tools/list_changed` is sent only on a `subscriptions/listen` stream that the client opened with `{"notifications":{"toolsListChanged":true}}`.
- **Acknowledgement:** the server MUST first send `notifications/subscriptions/acknowledged`, echoing the subset it honours. Every notification carries `_meta["io.modelcontextprotocol/subscriptionId"]`, equal to the listen request's id ([subscriptions](https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/subscriptions)).
- **Client support:** Claude Code's v2 runtime holds that stream open and refreshes lists on `list_changed` ([Claude Code MCP docs](https://code.claude.com/docs/en/mcp)).
- **Pagination:** an opaque `cursor`/`nextCursor`, with page size chosen by the server. It applies to `tools/list`, `resources/list`, `resources/templates/list` and `prompts/list`. An invalid cursor gets `-32602`, and `""` is a valid cursor ([pagination](https://modelcontextprotocol.io/specification/2026-07-28/server/utilities/pagination)).

### 1.6 Transports

- **stdio:**
  - The client launches the server. Messages are newline-delimited JSON-RPC on stdin/stdout, and MUST NOT contain embedded newlines. The server MUST NOT write anything but MCP messages to stdout; logs go to stderr.
  - The server MUST NOT write JSON-RPC *requests*. Cancellation is `notifications/cancelled`. The server SHOULD exit on stdin EOF.
  - The same framing is recommended for custom byte-stream transports (TCP, Unix sockets).
  - Sources: [stdio](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio), [transports § Custom](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/index).
- **Streamable HTTP:**
  - One POST endpoint. The reply is `application/json` or a request-scoped SSE stream.
  - Required headers: `MCP-Protocol-Version`, `Mcp-Method`, and `Mcp-Name` (for call/read/get).
  - Gone: the GET stream, sessions and `Last-Event-ID`.
  - The server MUST validate `Origin` (403 if invalid), SHOULD bind to 127.0.0.1 when local, and returns `-32020 HeaderMismatch` on header/body mismatch ([streamable-http](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http)).

## 2. Official Rust SDK `rmcp`

Facts from `cargo search rmcp` and `cargo info rmcp`, run 2026-11-05, plus the crate source:

- **Version:** `rmcp = "3.8.0"`, released 2026-10-23, Apache-2.0, MSRV 1.88, repo `modelcontextprotocol/rust-sdk` (`CHANGELOG.md` in the crate).
- **Protocol versions:** `ProtocolVersion::LATEST = V_2026_07_28` and `LATEST_WITH_INITIALIZE = V_2025_11_25`. Both are in the supported list (`src/model.rs` L167-207). Recent releases are mostly 2026-07-28 and dual-era lifecycle fixes, for example "keep discover lifecycle bootstrap-neutral" (#1248) and "reject requests to 2026-07-28 clients" (#1326) (`CHANGELOG.md` 3.5.1–3.6.0). The SDK is current but still settling.
- **Feature flags:**
  - Default is `[base64, macros, server]`; `server = [transport-async-rw, schemars, pastey, uuid]`.
  - stdio server needs `transport-io`.
  - Other features: `transport-streamable-http-server`, `client`, `auth`, `elicitation`, and `local` (non-`Send` handlers) (`cargo info rmcp`, [crate README](https://github.com/modelcontextprotocol/rust-sdk/blob/main/crates/rmcp/README.md)).
- **tokio is mandatory:** `[dependencies.tokio]` is non-optional with features `sync, macros, rt, time`. `transport-io` adds `io-std` and `net` (`Cargo.toml` of rmcp 3.8.0).
- **Measured footprint:** a probe crate with `default-features=false, features=["server","macros","transport-io"]` resolves **69 unique crates**. Direct deps are chrono, futures, indexmap, libc, schemars, serde_json, thiserror, tokio, tokio-util, tracing and uuid (`cargo tree`, scratch crate).
- **wasm32:** `cargo check --target wasm32-unknown-unknown` on that probe **fails** in `uuid` ("specify a source of randomness"). rmcp cannot run inside the browser build without extra feature work. The bridge design below doesn't need it there.
- **Server API:**
  - The `#[tool]`, `#[tool_router]` and `#[tool_handler]` macros derive `inputSchema` and `outputSchema` from `schemars` types. `Calculator.serve(stdio()).await?` starts a stdio server ([rust-sdk README § Tools](https://github.com/modelcontextprotocol/rust-sdk/blob/main/README.md)).
  - Without macros, implement `ServerHandler`: `get_info`, `discover`, `initialize`, `list_tools`, `call_tool`, `list_resources`, `list_resource_templates`, `read_resource`, `subscribe`, … (`src/handler/server.rs` L299-549).
  - Runtime routes: `ToolRoute::new_dyn`, plus `ToolRouter::{add_route, remove_route, enable_route, disable_route}` (`src/handler/server/router/tool.rs` L197, L436-483).
  - `notify_tool_list_changed()` sends on a subscription (`src/service/server.rs` L253).

## 3. Hand-rolled minimal stdio server: exactly what must be implemented

A server with a static tool set and read-only resources, compliant with both eras:

| Method | Era | Must? | Notes |
|---|---|---|---|
| `server/discover` | modern | MUST ([discover](https://modelcontextprotocol.io/specification/2026-07-28/server/discover)) | versions, capabilities, `serverInfo`, `instructions`, cache hints |
| `_meta` validation | modern | MUST ([basic](https://modelcontextprotocol.io/specification/2026-07-28/basic/index)) | `-32602` when required keys are missing; `-32022` for an unknown version |
| `initialize` | legacy | needed for v1 clients ([lifecycle](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)) | after it, serve the legacy shape for this stdio process |
| `notifications/initialized` | legacy | accept, ignore | |
| `ping` | legacy | answer `{}` ([2025-11-25 lifecycle](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)) | removed in modern |
| `tools/list`, `tools/call` | both | MUST if `tools` is declared ([tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)) | |
| `resources/list`, `resources/templates/list`, `resources/read` | both | MUST if `resources` is declared ([resources](https://modelcontextprotocol.io/specification/2026-07-28/server/resources)) | |
| `subscriptions/listen` | modern | only needed if `listChanged`/`subscribe` is advertised ([subscriptions](https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/subscriptions)) | with a static tool list, advertise nothing; answer with an ack of an empty filter |
| `notifications/cancelled` | both | accept; SHOULD stop work ([stdio](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio)) | |
| anything else | both | `-32601` | |

My estimate: about 400–600 lines of Rust plus tests, using serde_json only. The hard part is not the method table. A pending `tools/call` that waits on a browser tab must not block the stdin reader, so the server needs concurrency (threads plus channels, or async). The other cost is tracking era-specific result shapes as the spec churns. rmcp has already shipped fixes for both kinds of problem (`CHANGELOG.md` #1248, #1262, #1263, #1326).

## 4. Keeping tool context small with hundreds of capabilities

### 4.1 Published guidance

- **Anthropic, "Code execution with MCP" (2025-11-04):**
  - The problem: "Most MCP clients load all tool definitions upfront", and intermediate results pass through the model.
  - The fix: present tools as code files read on demand, optionally with a `search_tools` tool that has a detail-level parameter. Reported saving: 150k → 2k tokens.
  - The cost: sandboxing and infrastructure ([anthropic.com/engineering/code-execution-with-mcp](https://www.anthropic.com/engineering/code-execution-with-mcp)).
- **Anthropic, "Advanced tool use" (2025-11-24):**
  - Tool Search with `defer_loading` cut about 77k → 8.7k tokens (85%). MCP-eval accuracy rose from 49→74% (Opus 4) and 79.5→88.1% (Opus 4.5).
  - "Keep your three to five most-used tools always loaded, defer the rest."
  - Programmatic tool calling cut tokens by 37% ([anthropic.com/engineering/advanced-tool-use](https://www.anthropic.com/engineering/advanced-tool-use)).
- **Claude tool search tool docs:**
  - Selection accuracy "degrades once you exceed 30–50 available tools".
  - Search covers names, descriptions, argument names and argument descriptions, and returns 5 tools by default.
  - Custom search can return `tool_reference` blocks.
  - Advice: use namespaced names and keyword-rich descriptions, and list tool categories in the system prompt ([platform.claude.com tool-search-tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-search-tool)).
- **Anthropic, "Writing effective tools for agents" (2025-09-11):**
  - Prefer a few consolidated, workflow-level tools; namespace them.
  - Return high-signal fields. Offer `response_format` concise/detailed.
  - Paginate or truncate with sensible defaults. Claude Code caps tool output at 25k tokens.
  - Write actionable error messages ([anthropic.com/engineering/writing-tools-for-agents](https://www.anthropic.com/engineering/writing-tools-for-agents)).
- **Claude Code (the client):**
  - Tool search is **on by default**. Only tool names and server instructions load at start.
  - Server `instructions` should say what tasks the server handles and when to search.
  - Limits: instructions and upfront tool descriptions are cut at 4,096 characters; deferred tool descriptions at 16,384.
  - `_meta["anthropic/alwaysLoad"]` pins a tool to load upfront.
  - Output: a warning at 10k tokens and a 25k-token cap ([code.claude.com/docs/en/mcp](https://code.claude.com/docs/en/mcp)).
- **Cloudflare "Code Mode" (2025-09-26):** convert MCP tools into a TypeScript API and have the LLM write code against it, run in isolates with pre-authorized bindings ([blog.cloudflare.com/code-mode](https://blog.cloudflare.com/code-mode/)).
- **MCP Progressive Disclosure WG** (chartered 2026-06-18, a WG since 2026-09-21):
  - It is exploring grouping, tool search and code mode as *extensions*, with no spec yet ([charter](https://modelcontextprotocol.io/community/working-groups/progressive-disclosure)).
  - Accepted direction (2026-10-27): stateless `group/list` and `group/get`. Explicitly *not* `activate`/`load`, because those "would imply a transition" ([decisions.md](https://github.com/modelcontextprotocol/progressive-disclosure-wg/blob/main/docs/decisions.md)).
  - Its "Limits of tool search" note finds that server-side `search_tools` + `execute_tool` turns the real tools into data behind a weakly-typed executor. The provider can then validate only the executor's schema. The note also finds that the model "must know when to search" ([limits-of-tool-search.md](https://github.com/modelcontextprotocol/progressive-disclosure-wg/blob/main/docs/limits-of-tool-search.md)).
- **GitHub MCP server:** removed `enable_toolset`, `list_available_toolsets`, `get_toolset_tools` and `--dynamic-toolsets` as "a path no longer in active use" ([commit 0f0506d](https://github.com/github/github-mcp-server/commit/0f0506d2fd72ef2f5cb7a7b07b8186053d166782)).

### 4.2 Assessment of the three patterns for luna

| Pattern | Fit | Why |
|---|---|---|
| **Fixed meta tools** (search, describe, invoke) | **Chosen** | Satisfies R6.2 on every client, including clients without tool search. `tools/list` stays static and spec-clean, and hot-plugging a module (R3.2) never touches it. The cost is weak typing on `invoke` (WG note); mitigated in §6.2. |
| Toolsets enabled on demand + `list_changed` | Rejected | Per-agent enabling is a side effect of requests, which conflicts with the 2026-07-28 rule on `tools/list` ([tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)). Clients only receive the change if they hold a `subscriptions/listen` stream, and GitHub abandoned the pattern. |
| Every capability as a native tool + client tool search | Not as default | Keeps native schemas, but depends on the client: Claude Code does it ([docs](https://code.claude.com/docs/en/mcp)), while many APIs lack deferred search ([limits-of-tool-search.md](https://github.com/modelcontextprotocol/progressive-disclosure-wg/blob/main/docs/limits-of-tool-search.md)). Could become an opt-in flag later. |
| Code mode | Later, maybe | Needs a sandboxed script runtime. R7.2's future scripting module could host it; out of scope now. |

## 5. Doc query design

These findings drive the design in §6.4:

- Index **the same fields that Claude's tool search indexes**: names, descriptions, argument names and argument descriptions ([tool-search-tool](https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-search-tool)).
- Return few, short hits, and make the model fetch details: progressive disclosure, plus "many small and targeted searches" ([writing-tools-for-agents](https://www.anthropic.com/engineering/writing-tools-for-agents)).
- Model access to resources depends on the host (§1.4), so docs must also be readable **through a tool**, not only as MCP resources.
- `docs/requirements.md` is written in Chinese, so the tokenizer must handle CJK as well as English (`docs/requirements.md`).

## 6. Recommendations for luna-engine

### 6.1 Architecture and SDK choice

```
agent ──stdio (MCP, dual-era)──> luna-mcp (native bin, tokio + rmcp)
                                   │  docs index (built from docs/**/*.md)
                                   │  capability index (from engine catalog)
                                   └─ws://127.0.0.1:PORT (engine link, JSON-RPC)──> engine
                                                                (native process, or wasm in a browser tab)
```

- **Use `rmcp`, but only inside the native `luna-mcp` bridge binary.**
  - Use `rmcp = { version = "3.8", default-features = false, features = ["server", "transport-io"] }` and implement `ServerHandler` by hand. Macros add little, because the four tools are fixed and capability schemas are data.
  - Why rmcp: the bridge needs async I/O anyway (stdin, WebSocket and timeouts, e.g. `tokio-tungstenite` 0.30), so rmcp's tokio dependency costs almost nothing extra. It also gives dual-era support and keeps up with the spec, which is churning (§2).
  - Fallback: if rmcp churn ever blocks us, §3 lists the exact method set for hand-rolling it.
- **The engine crates never depend on MCP or tokio.** They expose a capability registry built on `serde_json::Value`. It compiles for wasm32 and can be tested without any transport (R8.2).
- **The engine is always reached through the bridge**, native or browser alike. The engine is the WebSocket *client*, because a browser page can't listen. One code path means one set of tests.

### 6.2 The meta-tool set (static `tools/list`, deterministic order)

Every tool name has the `luna_` prefix. The names stay within the spec's character set, and use underscores rather than dots, because underscores are more widely accepted by LLM providers' tool-name rules (my inference). Every listed result also carries `ttlMs` and `cacheScope: "public"`.

1. **`luna_search`**: find capabilities and doc sections.
   - Annotations: `readOnlyHint: true`, `openWorldHint: false`.
   ```json
   {"type":"object","additionalProperties":false,"required":["query"],"properties":{
     "query":{"type":"string","description":"Keywords or a short phrase, e.g. 'spawn entity', 'gbuffer format', 'hot reload module'."},
     "kind":{"type":"string","enum":["any","capability","doc"],"default":"any"},
     "module":{"type":"string","description":"Restrict to one module id, e.g. 'render'."},
     "limit":{"type":"integer","minimum":1,"maximum":25,"default":8}}}
   ```
   - outputSchema: `{hits: [{id, kind, title, summary, score}], total}`. Hits never include schemas. The text block holds one line per hit.
2. **`luna_describe`**: the full contract of one capability.
   - Annotations: `readOnlyHint: true`.
   - Input: `{"id": string}`, required. Example: `"render.set_debug_view"`.
   - Output:
     - `id`, `title`, `description` (markdown);
     - `inputSchema`, `outputSchema?`;
     - `effects` (`"read_only" | "mutating" | "destructive"`), `idempotent`;
     - `examples: [{args, note}]`, 1–3 of them, following the "Tool Use Examples" guidance ([advanced-tool-use](https://www.anthropic.com/engineering/advanced-tool-use));
     - `docs: [doc ids]`.
   - Unknown id: `isError` with the three closest ids.
3. **`luna_invoke`**: run a capability.
   - Annotations: `destructiveHint: true`, `idempotentHint: false`. These are honest for a generic executor; per-capability effects are in `describe`.
   ```json
   {"type":"object","additionalProperties":false,"required":["id","args"],"properties":{
     "id":{"type":"string","description":"Capability id from luna_search/luna_describe."},
     "args":{"type":"object","description":"Arguments matching the capability's inputSchema (see luna_describe)."}}}
   ```
   - Result: `structuredContent` = the capability's output. Engine-side failures, bad args or a missing engine return `isError: true` with an actionable message. On bad args, the message includes the failing path and the expected schema fragment. This mitigates the WG's weak-typing concern.
4. **`luna_read_doc`**: read one doc section or file.
   - Annotations: `readOnlyHint: true`.
   - Input: `{"id": string, "max_chars"?: integer, default 8000}`. Example: `"doc:design/ecs.md#archetype-storage"`.
   - Long sections are truncated, with a "continue at offset" hint. This respects Claude Code's 25k-token output cap ([docs](https://code.claude.com/docs/en/mcp)).

The server `instructions` field should be under 1,000 characters (Claude Code cuts at 4,096; [docs](https://code.claude.com/docs/en/mcp)). It should say: "luna-engine exposes hundreds of engine capabilities (ECS, modules, rendering, assets…). Always `luna_search` first, `luna_describe` before the first `luna_invoke` of an id, and use `luna_read_doc` for design docs."

Also expose docs as resources, for hosts that surface them:

- resource template `luna://doc/{path}`
- resource template `luna://capability/{id}` (returns the `describe` JSON)
- `resources/list` contains only the top-level doc files

Advertise no `listChanged` anywhere, because the tool list is static. That means `subscriptions/listen` gets only an empty-filter acknowledgement.

### 6.3 How modules register capabilities (R6.1, R6.4)

Capabilities are part of the module contract and live in the engine core, MCP-agnostic:

```rust
pub struct CapabilityDesc {
    pub id: &'static str,            // "<module_id>.<verb_noun>", unique, stable
    pub title: &'static str,
    pub summary: &'static str,       // one line, <=120 chars; shown in search hits
    pub description: &'static str,   // markdown, when/how to use, limits
    pub keywords: &'static [&'static str],
    pub input_schema: serde_json::Value,   // JSON Schema 2020-12, object
    pub output_schema: Option<serde_json::Value>,
    pub effects: Effects,            // ReadOnly | Mutating | Destructive
    pub idempotent: bool,
    pub examples: &'static [(&'static str /*args json*/, &'static str /*note*/)],
    pub docs: &'static [&'static str],     // doc ids
}
pub type CapabilityFn = fn(&mut World, serde_json::Value) -> Result<serde_json::Value, CapError>;
// Module::register(&self, reg: &mut ModuleRegistrar) { reg.capability(desc, handler); ... }
```

- **Ownership.** The registry keys entries by module. Unloading or reloading a module removes or replaces its entries, and bumps a `catalog_version`. No MCP-level change is needed, because the meta tools are static.
- **Schemas.** Write them inline with `serde_json::json!`, or optionally generate them with `schemars` 1.x from the args struct. The handler deserializes with serde, and serde's error text becomes the `isError` message.
- **C ABI and scripts (R7).** The same contract maps to `extern "C" fn(world: *mut World, args_json: *const c_char, out: *mut LunaBuf) -> i32`. JSON at the boundary keeps capabilities ABI-stable and script-friendly.
- **Development rule (R6.4)** is a shared test helper that every module calls in its tests:
  - each capability has a non-empty summary, a valid object `input_schema`, at least one example, and an `effects` value;
  - each example deserializes against the schema and runs on a test `World`;
  - ids are unique and match `^[a-z0-9_]+\.[a-z0-9_]+$`.

### 6.4 Doc query design (R6.3)

- **Corpus.** The bridge builds the corpus at startup from two sources:
  - `docs/**/*.md` (and later per-module `docs/`), split at H2 and H3 headings into sections. Each section's id is `doc:<path>#<slug>`, its title is the heading breadcrumb, and its body is the section text.
  - The engine catalog from `catalog`: id, title, summary, description, keywords, and parameter names and descriptions walked from `input_schema`. This is the same field set Claude's tool search uses.
- **Index.** A hand-written BM25 index, about 150 lines, with no `tantivy`:
  - Field boosts: id and title ×3, keywords and summary ×2, parameters ×1.5, body ×1.
  - An exact id or exact title match short-circuits to rank 1.
- **Tokenizer:**
  - lowercase, and split on non-alphanumerics, `.`, `_` and camelCase, so `render.set_debug_view` matches "debug view";
  - CJK runs become overlapping character bigrams, because the requirements are in Chinese;
  - no stemming at first; add a small English suffix-stripper only if tests show misses.
- **Output budget.** Each hit has `{id, kind, title, summary or a ≤160-char snippet, score}`, with a default limit of 8. That is roughly 1k tokens worst case (my estimate), and it never includes schemas.
- **Freshness.** The bridge re-fetches the catalog when the engine sends `catalog_changed`. Docs are read once per bridge start.
- **Tests.** Golden queries ("spawn entity" → `ecs.spawn`; "延迟渲染" → the deferred-rendering doc section) are part of the bridge's test suite.

### 6.5 Browser bridge (R1.2 + R6)

- **Process model.** The agent launches `luna-mcp` over stdio, which is the canonical MCP transport ([stdio](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio)). `luna-mcp` listens on `ws://127.0.0.1:<port>`, and the engine connects as a client:
  - wasm uses `web_sys::WebSocket`;
  - native uses `tungstenite`.
  - Prior art: Playwright MCP's `--extension` mode also bridges an MCP server to an already-open browser ([microsoft/playwright-mcp](https://github.com/microsoft/playwright-mcp)).
- **Engine link protocol.** JSON-RPC 2.0, one message per WebSocket text frame:
  - engine → bridge, notification `hello {engine_version, target: "web"|"native", catalog_version}`;
  - bridge → engine, request `catalog` → `{version, capabilities: [CapabilityDesc minus handler]}`;
  - bridge → engine, request `invoke {id, args}` → `{value}` or JSON-RPC error `{code, message, data}`;
  - engine → bridge, notification `catalog_changed {version}`.
  - The engine queues `invoke` requests and runs them between frames on the thread that owns the `World`; browser wasm is single-threaded. The bridge applies a timeout (default 30 s). On timeout it returns `isError: true`, and stdin keeps being served.
- **Browser constraints:**
  - Chrome Local Network Access gates loopback WebSocket connections from public origins behind a `loopback-network` permission prompt. A page served from `http://localhost` triggers no LNA check.
  - `ws://` to `localhost` or `127.0.0.1` from an `https://` page is exempt from mixed-content blocking.
  - LNA permissions require a secure context ([Chrome LNA guide](https://developer.chrome.com/docs/modern-web-guidance/guides/security/local-network-access)).
  - So the dev workflow is: serve the wasm build from localhost, and LNA never prompts.
- **Security.** Copy the Streamable-HTTP rules ([streamable-http § Security](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http)): bind to 127.0.0.1 only, and reject WebSocket handshakes whose `Origin` is not on an allowlist (default `http://localhost:*`, `http://127.0.0.1:*`; configurable). This stops arbitrary websites from driving the engine.
- **No engine connected.** `luna_search` and `luna_read_doc` still work over the docs. `luna_invoke` and capability hits return `isError: "no engine connected; open the game page or start the native engine (bridge listening on ws://127.0.0.1:PORT)"`.
- **Multiple tabs.** Version 1: the newest `hello` wins and older links are closed. If agents need several engines at once, add an `engine` argument later, as an explicit handle per the spec's stateful-tools guidance ([tools § Stateful Tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)).

### 6.6 Open items to resolve in design docs/ADRs

- Default port and how the page learns it. Proposal: a fixed default, overridable with `?luna_mcp=PORT` in the page URL.
- Whether to add an opt-in `--expose-native-tools` mode for clients with tool search (§4.2), after measuring.
- Whether to also publish key workflows through the Skills extension once hosts support it ([skills](https://modelcontextprotocol.io/extensions/skills/overview)).
