+++
id = "luna_agent_link_add_module"
summary = "Adds and enables the `luna.agent_link` module, which connects to the MCP bridge at `ws://127.0.0.1:<port>`."
+++

Adds and enables the `luna.agent_link` module, which connects to the MCP bridge at `ws://127.0.0.1:<port>` (`port` 0: the default, 7710) and reconnects whenever it is not there; enables it again if it was disabled. Every `luna_app_update` then answers the bridge's requests: they run after the frame, and their replies are sent the frame after.

## Params

- `app`: The App.
- `port`: The bridge's port; 0 for 7710.
