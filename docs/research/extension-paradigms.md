# Extension and tooling paradigms across engines

Research for issue #118, on the map "luna development paradigm and engine-wide architecture refactor" (#115). Serves R11.0 and R11.1, and touches R3 (modules), R6 (MCP), R7 (C ABI and scripting) and R9/R10 (physics and UI extension points) in `docs/requirements.md`.

Question: how do major engines let third parties extend the engine and its tooling, and what constraints do they impose? Covered: plugin units, interfaces (ABI, versioning, scripting, sandboxes), lifecycle (load, unload, reload, dependencies, permissions), editor tooling, extension points per subsystem (render, physics, UI, asset import), and MCP servers for Unity, Unreal, Godot and Blender.

Notes: researched 2026-11-08. "Derived" marks a conclusion drawn from the cited facts rather than stated by a source. Earlier notes already cover parts of this ground and are not repeated: native and wasm loading options, unload hazards and The Machinery's api_registry in [hot-plug-modules.md](hot-plug-modules.md); MCP protocol rules and progressive disclosure in [mcp-progressive-disclosure.md](mcp-progressive-disclosure.md).

(WIP: sections are being filled in.)
