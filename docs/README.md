# luna-engine documentation

luna-engine is a Rust game engine for native (Vulkan) and the browser (WebGPU). It is built on an archetype ECS, is modular and hot-pluggable, and agents operate it through MCP.

## Start here

- [Requirements](requirements.md): what the engine must do (R1–R10).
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
| Self-rendered UI (Godot 4.7 feature set), text | [design/ui.md](design/ui.md) | `luna-ui`, `luna-text` |

## Decisions (ADRs)

- [0001](adr/0001-hot-modules-speak-a-json-and-integers-c-abi.md) Hot modules speak a C ABI of integers, byte ranges and JSON, and keep no state of their own.
- [0002](adr/0002-rhi-handles-and-recorded-command-lists.md) The RHI uses handles and recorded command lists.
- [0003](adr/0003-agents-reach-the-engine-through-four-static-mcp-tools.md) Agents reach the engine through four static MCP tools.
- [0004](adr/0004-widgets-are-component-bundles-without-a-class-hierarchy.md) Widgets are bundles of POD components, not a class hierarchy.
- [0005](adr/0005-events-are-records-in-world-event-channels.md) Events are records in World event channels, not callbacks.
- [0006](adr/0006-variable-size-data-are-blobs-owned-by-entities.md) Variable-size data are blobs owned by entities.
- [0007](adr/0007-text-stack-is-parley-behind-luna-text.md) Text is parley and the fontations crates behind luna's own glyph model.
- [0008](adr/0008-ui-blends-in-srgb-encoded-space.md) UI blends in sRGB-encoded space on an encoded frame output.
- [0009](adr/0009-ui-layout-is-luna-arrangers-not-taffy.md) UI layout is luna's own placement and arrangers.

## Research notes

The evidence behind the designs, with primary-source citations: [ECS](research/ecs-archetype.md), [hot-plug modules](research/hot-plug-modules.md), [RHI over Vulkan and WebGPU](research/rhi-vulkan-webgpu.md), [virtual geometry](research/virtual-geometry.md), [MCP progressive disclosure](research/mcp-progressive-disclosure.md), [Jolt architecture](research/jolt-architecture.md), [Jolt feature inventory](research/jolt-feature-inventory.md), [physics on luna's terms](research/physics-on-luna.md) (where physics data lives and how it meets the ECS, with measured sync cost), [Godot 4.7 UI inventory](research/godot-ui-inventory.md) (every UI capability, event, styleable part and test oracle to cover for R10), [self-rendered UI architecture](research/self-rendered-ui.md), [audit of luna's current development paradigm](research/luna-architecture-audit.md) (rules each subsystem follows, inconsistencies, measured costs and gameplay gaps, with file:line evidence; input to R11), [gameplay programming paradigms](research/gameplay-paradigms.md) (Unreal, Unity, Godot, Bevy, Flecs, Overwatch, Roblox and Defold, and what fits luna), [extension and tooling paradigms across engines](research/extension-paradigms.md) (plugin units, ABI versioning, reload, permissions, per-subsystem extension points and engine MCP servers in Unreal, Unity, Godot, Bevy, Flecs, O3DE and The Machinery), [engine paradigms](research/engine-paradigms.md) (how Unreal, Unity, Godot, Bevy, Flecs, O3DE, The Machinery, Fyrox, Stride and Defold structure and constrain engine, gameplay and extension code, and what fits luna).

## For agents

Run the bridge with `cargo run -p luna-mcp`. It exposes four tools:

1. `luna_search`: find capabilities and documentation by keywords.
2. `luna_describe`: read a capability's schema and examples before invoking it.
3. `luna_invoke`: run a capability on the running engine.
4. `luna_read_doc`: read a section of these documents.

Capability ids are `<area>.<verb>` or `<area>.<group>.<verb>` (`physics.constraint.create`): `ecs.*`, `module.*`, `render.*`, `physics.*`, `platform.*`, `agent_link.*`, `ui.*` (planned, `design/ui.md`), plus whatever hot modules add.
