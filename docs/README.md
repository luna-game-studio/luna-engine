# luna-engine documentation

luna-engine is a Rust game engine for native (Vulkan) and the browser (WebGPU). It is built on an archetype ECS, is modular and hot-pluggable, and agents operate it through MCP.

## Start here

- [Requirements](requirements.md): what the engine must do (R1–R9).
- [Checklist](checklist.md): every requirement and Jolt capability with its status, open gaps and their owning tickets, and the final acceptance checks.
- [Architecture](design/architecture.md): layers, crates and what can be hot-plugged.
- [Glossary](../GLOSSARY.md): the project's vocabulary.
- [Module authoring guide](guides/module-authoring.md): how to write a static module, a hot module and its agent capabilities.

## Design (one document per subsystem)

| Subsystem | Document | Crate |
|---|---|---|
| ECS | [design/ecs.md](design/ecs.md) | `luna-ecs` |
| Modules, plugins, hot-plug, module ABI | [design/modules.md](design/modules.md) | `luna-app`, `luna-abi` |
| Cross-platform API | [design/platform.md](design/platform.md) | `luna-platform`, `luna` |
| RHI (Vulkan + WebGPU backends) | [design/rhi.md](design/rhi.md) | `luna-rhi` |
| Render graph | [design/render-graph.md](design/render-graph.md) | `luna-render-graph` |
| GPU-driven deferred renderer | [design/renderer.md](design/renderer.md) | `luna-renderer` |
| Virtual geometry assets | [design/virtual-geometry-assets.md](design/virtual-geometry-assets.md) | `luna-vgeo` |
| Virtual geometry runtime | [design/virtual-geometry-runtime.md](design/virtual-geometry-runtime.md) | `luna-renderer` |
| MCP capability layer and doc query | [design/mcp.md](design/mcp.md) | `luna-mcp`, `luna-agent-link` |
| C API and scripting readiness | [design/c-api.md](design/c-api.md) | `luna-capi` |
| Physics (Jolt-modeled rigid bodies, ECS module) | [design/physics.md](design/physics.md) | `luna-physics`, `luna-physics-hair`, `luna-physics-module` |

## Decisions (ADRs)

- [0001](adr/0001-hot-modules-speak-a-json-and-integers-c-abi.md) Hot modules speak a C ABI of integers, byte ranges and JSON, and keep no state of their own.
- [0002](adr/0002-rhi-handles-and-recorded-command-lists.md) The RHI uses handles and recorded command lists.
- [0003](adr/0003-agents-reach-the-engine-through-four-static-mcp-tools.md) Agents reach the engine through four static MCP tools.

## Research notes

<<<<<<< HEAD
The evidence behind the designs, with primary-source citations: [ECS](research/ecs-archetype.md), [hot-plug modules](research/hot-plug-modules.md), [RHI over Vulkan and WebGPU](research/rhi-vulkan-webgpu.md), [virtual geometry](research/virtual-geometry.md), [MCP progressive disclosure](research/mcp-progressive-disclosure.md), [Jolt architecture](research/jolt-architecture.md), [Jolt feature inventory](research/jolt-feature-inventory.md), [Godot 4.7 UI inventory](research/godot-ui-inventory.md) (every UI capability, event, styleable part and test oracle to cover for R10).
=======
The evidence behind the designs, with primary-source citations: [ECS](research/ecs-archetype.md), [hot-plug modules](research/hot-plug-modules.md), [RHI over Vulkan and WebGPU](research/rhi-vulkan-webgpu.md), [virtual geometry](research/virtual-geometry.md), [MCP progressive disclosure](research/mcp-progressive-disclosure.md), [Jolt architecture](research/jolt-architecture.md), [Jolt feature inventory](research/jolt-feature-inventory.md), [self-rendered UI architecture](research/self-rendered-ui.md).
>>>>>>> worktree-agent-a27c706da2283097f

## For agents

Run the bridge with `cargo run -p luna-mcp`. It exposes four tools:

1. `luna_search`: find capabilities and documentation by keywords.
2. `luna_describe`: read a capability's schema and examples before invoking it.
3. `luna_invoke`: run a capability on the running engine.
4. `luna_read_doc`: read a section of these documents.

Capability ids are `<area>.<verb>` or `<area>.<group>.<verb>` (`physics.constraint.create`): `ecs.*`, `module.*`, `render.*`, `physics.*`, `platform.*`, `agent_link.*`, plus whatever hot modules add.
