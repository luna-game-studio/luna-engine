+++
id = "op.agent_link.connect"
summary = "Connect a running engine to the MCP bridge so agents can search its docs and invoke its capabilities."
keywords = ["mcp", "agent", "bridge", "connect", "websocket", "claude"]
refs = ["agent_link.get", "luna_agent_link_add_module", "docs.search", "luna-app::ProjectFileChanged"]
+++

An agent's `luna_search`, `luna_describe`, `luna_invoke` and `luna_read_doc` reach this engine.

1. Start `luna-mcp` (it listens on ws://127.0.0.1:7710, or `--port <n>`).
2. Add the `luna.agent_link` module (`AgentLink { port }` in Rust, `luna_agent_link_add_module` in
   C; a web build reads `?luna_mcp=<port>`); every `App::update` then serves the bridge.
3. Check the connection with `agent_link.get`.

Replies to `luna_invoke` include notices for file changes detected by native watches and for
saves by other modules. Read the named files again before editing from an older copy.

## Example

```invoke
[{"id": "agent_link.get", "args": {}}]
```
