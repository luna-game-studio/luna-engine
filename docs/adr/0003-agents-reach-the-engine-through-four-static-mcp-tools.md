# Agents reach the engine through four static MCP tools served by a native bridge

Every engine feature is a Capability (R6.1), there will be hundreds, and hot modules add and remove them while the engine runs. So capabilities are not MCP tools. The agent sees four fixed tools: `luna_search`, `luna_describe`, `luna_invoke` and `luna_read_doc`. Capabilities and doc sections are data found through one BM25 index. The tools are served by `luna-mcp`, a native process speaking MCP over stdio with `rmcp`. The engine, native or wasm in a browser tab, connects to the bridge as a WebSocket client on `127.0.0.1` and stays free of MCP and tokio.

## Considered options

- **Every capability as an MCP tool, toggled with `list_changed`**: rejected. MCP 2026-07-28 says `tools/list` must not vary per connection or as a side effect of requests, clients only see changes over a `subscriptions/listen` stream, and GitHub removed the same dynamic-toolset pattern.
- **Every capability as an MCP tool, relying on client-side tool search**: not the default. It keeps native schemas but works only on clients with deferred tool loading. It may come back as an opt-in mode.
- **MCP server inside the engine**: rejected. rmcp needs tokio and does not build for `wasm32-unknown-unknown`, and a browser page cannot listen on a port.
- **Hand-rolled MCP**: kept as a fallback. The spec is mid-migration between two eras, and rmcp already tracks both.

## Consequences

- `luna_invoke` is weakly typed at the MCP level. The bridge mitigates it: `luna_describe` returns the schema and examples, and rejected arguments come back with the engine's message and the expected `input_schema`.
- Hot-plugging a module changes only the catalog the bridge caches (`catalog_changed`); the MCP tool list never changes.
- Doc search and reading work without a running engine.
- The bridge serves one engine at a time: the newest connection wins.
