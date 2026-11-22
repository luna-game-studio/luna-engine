# MCP capability layer and bridge (`luna-mcp`)

Resolves the map ticket "MCP capability layer". Evidence: `docs/research/mcp-progressive-disclosure.md` (§6). Requirements R6.1–R6.4. Decision record: `docs/adr/0003-agents-reach-the-engine-through-four-static-mcp-tools.md`.

> **Paradigm (R11).** Built (R11-03): capability ids take their verb from a closed list, descriptors carry `module`, `since`, `deprecated` and `aliases`, and the bridge uses `luna-app`'s descriptor type (`docs/design/paradigm.md` §15.2). Errors carry the status name of the one status table (§15.3; R11-02), and the agent link is an ordinary module served through the invoke boundary (§10.5; R11-21). Built (R11-45): search and docs come from the engine's structured doc store through `docs.search` and `docs.get`; the bridge no longer reads `docs/`.

## Shape

```
agent ──stdio, MCP (both eras, rmcp)──> luna-mcp ──ws://127.0.0.1:7710, JSON-RPC──> engine
                                                                                     (native process,
                                                                                      or wasm in a tab;
                                                                                      doc store, catalog)
```

- The agent only ever sees four static tools. Capabilities are data behind them.
- The engine owns its Capability Catalog (`luna-app`) and never links MCP or tokio. It reaches the bridge as a WebSocket **client** (`luna-agent-link`), because a browser page cannot listen.
- `luna-mcp` is a native binary and library. It speaks MCP over stdio with `rmcp` 3.8 (dual-era: `initialize` for 2025-11-25 clients, `server/discover` + per-request `_meta` for 2026-07-28 clients), and runs the engine link server. It keeps no docs of its own: `luna_search`, `luna_describe` and `luna_read_doc` run the engine's `docs.search` and `docs.get` capabilities through the link, so every tool needs a connected engine.

## Capability descriptor (engine side)

`luna-app` owns the registry and the descriptor type (`luna_app::CapabilityDesc`, with `to_json` / `from_json`); the bridge uses the same type. This is the JSON shape every Capability has in the catalog. Ids are `<area>.<verb>`, or `<area>.<group>.<verb>` when an area has groups of related capabilities (`physics.state.save`), matching `^[a-z0-9_]+(\.[a-z0-9_]+){1,2}$`, unique and stable; the verb comes from a closed list and the area is the module's (`docs/design/paradigm.md` §15.2, checked by `check_capabilities`).

```json
{
  "id": "physics.step",
  "title": "Step physics",
  "summary": "Run whole fixed steps now, paused or not, and write the results to the entities.",
  "description": "Markdown: when and how to use it, limits.",
  "keywords": ["advance", "single step"],
  "input_schema": {"type": "object", "properties": {"steps": {"type": "integer", "minimum": 1, "maximum": 600, "default": 1}}},
  "output_schema": {"type": "object", "properties": {"steps": {"type": "integer"}, "total_steps": {"type": "integer"}}},
  "effects": "mutating",
  "idempotent": false,
  "examples": [{"args": {"steps": 60}, "note": "advance one second at 60 Hz"}],
  "docs": ["doc:design/physics.md#implementation-notes-ecs-module-capabilities-c-api"],
  "module": "luna.physics",
  "since": "0.1.0",
  "deprecated": null,
  "aliases": []
}
```

| Field | Required | Meaning |
|---|---|---|
| `id`, `title`, `summary` | yes | `summary` is one line, at most 120 chars; it is what search hits show |
| `description` | no (`""`) | markdown, shown by `luna_describe` |
| `keywords` | no (`[]`) | extra search terms |
| `input_schema` | yes | JSON Schema 2020-12, an object schema |
| `output_schema` | no | JSON Schema of the result |
| `effects` | yes | `"read_only"`, `"mutating"` or `"destructive"` |
| `idempotent` | no (`false`) | calling twice with the same args has the same effect as once |
| `examples` | no (`[]`) | 1–3 `{args, note}`; `args` must validate against `input_schema` |
| `docs` | no (`[]`) | related doc ids (`doc:<path>#<slug>`) |
| `module` | filled in | the module that registered it; the registry sets it |
| `since` | no (`""`) | the module version that added it; empty when not recorded |
| `deprecated` | no (`null`) | why it is deprecated and what replaces it |
| `aliases` | no (`[]`) | former ids; invoking or describing one reaches this capability. An alias cannot be another capability's id or alias |

The handler side stays engine-internal: `fn(&mut App, serde_json::Value) -> Result<Value, CapError>`. The bridge parses entries with `CapabilityDesc::from_json` (`id` and `effects` required, the rest defaulted), skips (and logs) an entry that does not parse, and keeps the rest.

## Engine link protocol

JSON-RPC 2.0, one message per WebSocket text frame. The engine connects to `ws://127.0.0.1:<port>`.

| Direction | Message | Params | Result |
|---|---|---|---|
| engine → bridge | notification `hello` | `{engine_version, target: "native"\|"web", catalog_version}` | — |
| bridge → engine | request `catalog` | `{}` | `{version: u64, capabilities: [CapabilityDesc]}` |
| bridge → engine | request `invoke` | `{id, args}` | `{value}` (the capability output) or a JSON-RPC error |
| engine → bridge | notification `catalog_changed` | `{version}` | — |
| engine → bridge | notification `file_changed` | `{message}` or `{lost}` | — |

- On `hello` the connection becomes the current engine. The newest `hello` wins: the older link is sent a Close frame. The bridge then requests `catalog`.
- On `catalog_changed` (from the current engine) the bridge requests `catalog` again. Module load, unload, reload, enable and disable send it.
- The bridge saves `file_changed` notices from its current engine for the next `luna_invoke` reply. It keeps the most recent 128 notices and reports the number of older notices dropped by the engine's event channel or by the bridge.
- `invoke` errors are `{code, message, data?}`. Codes: `-32602` arguments rejected (message is the deserializer's text, e.g. ``missing field `entity` ``), `-32601` unknown capability, any other code for a failure inside the capability.
- The engine queues `invoke` requests and runs them between frames on the thread that owns the Registry. The bridge waits 30 s, then reports a timeout; it keeps serving other calls meanwhile.
- When the current engine disconnects, the catalog is cleared and in-flight invocations fail with "disconnected".

### Engine side (`luna-agent-link`)

- A static module `luna.agent_link` (`AgentLink { port }`, `Default` = 7710 or the page's `?luna_mcp=`). Enabling it opens the link; disabling it closes it. It registers `agent_link.get` (`{connected, url}`).
- Any host that calls `App::update` serves agents. `luna.agent_link.receive` (`First`) drains the transport and sends `hello` on a new connection. It queues `catalog` with `luna_app::catalog_async` and `invoke` with `luna_app::invoke_async_from`, remembering each ticket with its connection and JSON-RPC id. The host runs the requests after `Last` and gives each result to the link through `ModuleContext::on_queued_result`. At the end of that boundary, the link reads `luna-app::ProjectFileChanged` and sends those notices before sending the queued replies. It sends `catalog_changed` when the version on the `luna.core` singleton changes. An unknown method or a missing capability id receives an immediate error.
- `invoke` error mapping follows the one status table (`luna_abi::status`, paradigm §15.3) through `protocol::rpc_error`: `INVALID` (`CapError::InvalidArgs`) → `-32602`, an unknown capability (`CapError::Unknown`) → `-32601`, `PANIC` → `-32603`, every other status (`NOT_FOUND`, `WRONG_PHASE`, `DENIED`, `CONFLICT`, `LIMIT`, `FAILED`) → `-32000`; each error carries the handler's message and the status name as `data.status`. An unknown method is `-32601` with status `NOT_FOUND`, a request without a capability id `-32602` with `INVALID`.
- Every (re)connect sends `hello`. Replies are tagged with the connection they answer and dropped if that connection has closed, so a newer connection never sees them.
- Native: a background thread runs a blocking `tungstenite` client and exchanges messages with the module's systems over channels; it reconnects with backoff from 100 ms doubling to 5 s and stops when the module is disabled. Web: the browser `WebSocket`, whose callbacks push into a queue the `First` system drains; it reconnects with the same backoff through `setTimeout`.

### Port and Origin

- Default port **7710**; `luna-mcp --port <n>` changes it (`0` picks a free port). A web build reads `?luna_mcp=<port>` from its page URL and otherwise uses 7710. A native engine takes the same override from its own config.
- The server binds `127.0.0.1` only.
- Handshakes with an `Origin` header must match the allowlist, else HTTP 403. Defaults: `http://localhost:*`, `http://127.0.0.1:*`, `https://localhost:*`, `https://127.0.0.1:*` (`:*` = any port). `--allow-origin <origin>` adds more. Native engines send no `Origin` and are accepted. This keeps arbitrary websites from driving the engine.
- Serve the web build from localhost: Chrome's Local Network Access then never prompts.

## The four MCP tools

*Designed by #439, built by slice F15 of [`luna-files.md`](luna-files.md):* `lang` on `luna_search` and `luna_read_doc`, and `lang` and `stale` in what they return ("The docs' language" below).

`tools/list` is static, in this order, with `ttlMs: 3600000` and `cacheScope: "public"`. No `listChanged` is advertised. Tool-level failures the agent can fix are results with `isError: true` and an actionable message; only an unknown tool name is a JSON-RPC error (`-32602`).

### `luna_search`

Annotations: `readOnlyHint: true`, `openWorldHint: false`.

```json
{"type":"object","additionalProperties":false,"required":["query"],"properties":{
  "query":{"type":"string","description":"Keywords or a short phrase."},
  "kind":{"type":"string","enum":["any","capability","doc"],"default":"any"},
  "module":{"type":"string","description":"Only entries of this module, or capabilities of this area, e.g. 'luna.renderer' or 'render'."},
  "limit":{"type":"integer","minimum":1,"maximum":25,"default":8},
  "lang":{"type":"string","description":"Language to read hits in, a BCP 47 tag: 'en' or 'zh-CN' ('zh', 'zh-Hans', 'zh-SG' reach 'zh-CN'). Entries without a translation come in English. Default: the bridge's LUNA_DOCS_LANG, else 'en'."}}}
```

- Runs `docs.search` on the engine (`kind: "capability"` asks for capability entries, `"doc"` for every other kind), with `lang`.
- Output (`outputSchema` declared): `{hits: [{id, kind: "capability"|"doc", title, summary, score, lang, stale?}], total}`. A capability hit's id is the capability id; any other entry's id is `doc:<entry id>` (`doc:luna-scene::Transform`). `lang` is the language the hit's summary is in (`zh-CN` or `en`), `stale` is true when that translation was made from an older English. `total` counts matches before `limit`. Hits never carry schemas. The text block has one line per hit: `<id> [<kind>] <title> — <summary>`, with ` [stale]` after a stale one.
- A query matches English and Chinese text whatever `lang` is, so `延迟渲染` finds the deferred-rendering operation in English hits too ("Docs" below).
- Without an engine: an `isError` result with the no-engine message.

### `luna_describe`

Annotations: `readOnlyHint: true`, `openWorldHint: false`. Input `{"id": string}` (required, no other fields).

- Runs `docs.get` on the engine and returns the capability descriptor it carries as JSON in `structuredContent` (and as text). A former id (alias) reaches the renamed capability. It takes no `lang`: a descriptor is code-facing and stays English; its doc entry in Chinese is `luna_read_doc`'s.
- Unknown id: `isError` with the engine's message naming the three closest entry ids. A `doc:` id, or an entry that is not a capability, points to `luna_read_doc`. No engine: the no-engine message.

### `luna_invoke`

Annotations: `readOnlyHint: false`, `destructiveHint: true`, `idempotentHint: false`, `openWorldHint: false`. Per-capability effects are in `luna_describe`.

```json
{"type":"object","additionalProperties":false,"required":["id","args"],"properties":{
  "id":{"type":"string","description":"Capability id from luna_search/luna_describe."},
  "args":{"type":"object","description":"Arguments matching the capability's input_schema."}}}
```

- Result: the capability output. An object output is `structuredContent`; any other value is a text block.
- Additional text blocks describe changes detected by native file watches and saves by the editor or engine. An agent can read the same changes through `luna-app::ProjectFileChanged` in eval. Saves invoked through the MCP link are omitted, including saves nested in eval.
- `isError` results: no engine connected; unknown id (with the three closest ids); arguments rejected (the engine's message plus the capability's `input_schema`); timeout; disconnect; capability failure.

### `luna_read_doc`

Annotations: `readOnlyHint: true`, `openWorldHint: false`.

```json
{"type":"object","additionalProperties":false,"required":["id"],"properties":{
  "id":{"type":"string","description":"Doc id from luna_search, e.g. 'doc:luna-scene::Transform'."},
  "offset":{"type":"integer","minimum":0,"default":0},
  "max_chars":{"type":"integer","minimum":100,"maximum":50000,"default":8000},
  "lang":{"type":"string","description":"Language to read the entry in, a BCP 47 tag: 'en' or 'zh-CN'. Fields without a translation come in English. Default: the bridge's LUNA_DOCS_LANG, else 'en'."}}}
```

- Runs `docs.get` with the id (the `doc:` prefix may be omitted) and `lang`, and renders the entry as markdown: `# <id> (<kind>, module <module>)`, the summary, details, goal, numbered steps, parameters, fields, returns, errors, examples, since, deprecation and see-also; an operation ends with `## Uses`, one line per entry it references, each in the language asked for. A translated entry's heading ends with its language (`(component, module game.combat, zh-CN)`); a stale one has the line `> Translated from an older English text; read it with lang "en" for the current one.` under it. The headings and that note stay English: they are the page's structure, not the entry's text.
- Offsets count characters. A cut page ends with `[truncated: chars A..B of N; call luna_read_doc with offset=B to continue]`.
- Unknown id: `isError` with the engine's message naming the three closest ids.

### The docs' language

*Designed by #439* ([`luna-files.md`](luna-files.md) §8.7.7; slice F15): `luna_search` and `luna_read_doc` take `lang`, English by default. The bridge reads `LUNA_DOCS_LANG` when it starts (`luna-mcp`'s `main` hands it to `Bridge::with_lang`) and passes it as the `lang` of every call that sets none, so a client configured for Chinese sets it in the server's environment (`"env": {"LUNA_DOCS_LANG": "zh-CN"}`); a value the engine refuses fails each such call with the engine's message and the variable's name (`write the language as a BCP 47 tag: zh-CN (from LUNA_DOCS_LANG=zh_CN)`), and a call's own `lang` still wins. An empty `LUNA_DOCS_LANG=` is no default. `luna_describe` passes none. Nothing else chooses the language: agents' clients send none, MCP has no language field (SEP-2792, which proposes one, is open; when clients send it, it would sit between `lang` and the variable), and Chinese changes what a model reads, so it is opt-in. `script.describe`, `luna_describe` and every schema stay English.

### The agent loop: scripting the engine

The tools stay four; scripting is two capabilities of `luna.script` that `luna_invoke` runs (`docs/design/scripting.md` §8). An agent that needs more than one call's worth of work:

1. `luna_search` for the module, component, channel or API table (or the guide `op.script.agent`).
2. `luna_invoke` of `script.describe` with `module`, `component`, `channel` or `api`: the TypeScript declarations of that contract module or item, headed by its import line, with each item's doc summary and `eval` examples; with no argument, `luna.d.ts`, whose `EvalLuna` is what the code gets as `luna`.
3. `luna_invoke` of `script.eval` with `code`, the body of an async function: it imports contract modules (`import { Transform } from "luna.scene"`), reads and writes through `luna.registry` (writes apply at once), calls API tables through `luna.api(name)` and capabilities through `luna.invoke(id, args)` across every area except recursive eval, and returns `{ value, logs }`. Frames run between evals, so "do, step, look" is two evals with time between them.

`script.eval` is refused until the App sets `luna-script::ScriptSettings.eval` to 1; the demo does. The server instructions point agents at this loop. `crates/luna-mcp/tests/tools.rs` runs `script.eval` through the bridge; `mcp_smoke.py` and `browser_smoke.py` drive the demo through eval (S10).

### The catalog moves to eval (S9)

Capabilities whose work eval does through `luna.registry` or an API table are deprecated: their `deprecated` text names the eval code and their doc entry holds it as a `lang = "eval"` example, which `examples/fps-and-replay/tests/catalog.rs` runs on the demo App. 56 of the demo App's capabilities are deprecated (the core's `ecs` data capabilities, the renderer's settings, material and builders, `scene.instantiate`, thirty `physics.*`, six `ui.*` and the two `platform.actions.*`); the rest stay, and eval reaches them through `luna.invoke` (the list and the reasons: `docs/design/scripting.md` §8.5). S10 removed them (next section). The four tools are unchanged.

### The catalog after the move (S10)

The deprecated capabilities are gone, with their handlers, schemas and doc entries; their eval examples sit on the doc entries of the components, channels and API entries they use, and `examples/fps-and-replay/tests/catalog.rs` runs every `lang = "eval"` example of every entry on the demo App. The physics settings, pause, debug drawing and collision group filters became Registry data on the `luna.physics` singleton, so their five capabilities went too (`docs/design/physics.md`). The demo App's catalog went from 114 capabilities (58 kept, 56 deprecated) before S10 to 53 after: `the_catalog_holds_only_the_keep_list` checks it equals `KEEP` in that test (`docs/design/scripting.md` §8.6 lists them). Agents and both smokes drive the engine through `script.eval`; the four tools are unchanged.

### No engine connected

The message is: `no engine connected; open the game page or start the native engine (bridge listening on ws://127.0.0.1:<port>)`.

### Server instructions

The instructions cover search, the first invoke of an id, reading doc entries, scripting the engine and checking files named in change notices. Every tool needs a connected engine.

## Docs

*Amended by ADR 0046:* reference entries come from the modules' declarations and operations from Markdown; the store also serves modules that are loaded but not enabled, and not loaded (from their contract files), with `enabled` on every hit ([`luna-files.md`](luna-files.md) §8.3).

*Amended by ADR 0048 (2026-11-14):* components, channels, API entries, and host and C functions come from Markdown files in the modules' docs directories, one per entry. Descriptions of fields and params, where written, are indexed under "params and fields". Their structure comes from the declarations and `abi.json`. Only capabilities and singletons are generated from their declarations. A module that is not loaded is served from the docs directory its contract file names ([`luna-files.md`](luna-files.md) §8.2, §8.3).

*Amended by #439:* entries have Chinese translations beside their English, in one table per docs directory and language since ADR 0049 ([`luna-files.md`](luna-files.md) §8.7.1). The index holds a document per entry and language, with the average length counted per language (Chinese bigrams do not lengthen the English average) and document frequency over both; a query is scored against both languages, and the hits of one entry merge into one (its best score), served in the language `lang` asks for with `lang` and `stale` on each. The golden query `延迟渲染` reaches `op.render.deferred` through that operation's Chinese translation, which holds the Chinese keywords English entries no longer carry ([`luna-files.md`](luna-files.md) §8.7.4).

The engine serves the structured docs of its loaded modules (`docs/design/modules.md` "Structured docs"); the bridge only forwards. Search is BM25 in `luna-app` (k1 = 1.2, b = 0.75) over the entries of the enabled modules, a capability's generated from its descriptor, rebuilt when a module's docs or the catalog change. Field boosts: id 3, capability title 3, keywords 2, summary 2, params and fields 1.5, details, goal, steps and the capability description 1. An operation's score counts 1.5 times, so a task guide comes before a C or host function matching the same words (T1 added the host function `spawn_entity`, which outranked `op.ecs.edit_entities` for `spawn entity` without it). The tokenizer lowercases, splits on anything not a letter or digit and at camelCase and acronym boundaries, and turns CJK runs into overlapping bigrams; no stemming. An exact id or title match ranks first; a deprecated entry (its entry's or its capability's `deprecated` set) ranks after every other hit, so what replaces it comes first (S9). An empty query lists every entry that passes the filters, in id order and without a limit. People browse the same store over HTTP through `luna.docs_http` (`docs/design/modules.md` "Structured docs").

Golden queries (`examples/fps-and-replay/tests/demo.rs`, against the demo App's store): `spawn entity` → `op.ecs.edit_entities` in the top three (S10: before it was the removed `ecs.spawn`; the C function `luna_commands_spawn` may rank above it); `debug view` → `luna-renderer::RenderSettings` (S9: before it was `render.debug_view.set`, removed in S10); `hot reload module` → `op.module.hot_reload` in the top five; `延迟渲染` → `op.render.deferred`; `drop a rigid body` → `op.physics.drop_body` (S9: before it was `physics.body.create`, removed in S10). `crates/luna-agent-link/tests/link.rs` runs search, read and describe through a real bridge and engine.

## Deferred

- MCP resources (`luna://doc/{id}`, `luna://capability/{id}`): not served. Docs are reachable through `luna_read_doc`, which every client can call.
- Docs without an engine: the human design docs stay markdown under `docs/` for people; agents read the structured docs of a running engine.
- JSON Schema validation in the bridge: the engine validates by deserializing; the bridge adds the schema to the error.
- Several engines at once: one current engine. An explicit `engine` argument can be added later.
- An opt-in mode exposing every capability as a native MCP tool, for clients with tool search.
