# Architecture: layers and crates

Resolves the map ticket "Engine layering and crate layout". Requirements: `docs/requirements.md`.

## Layers

```
            games / examples (luna-demo native + web)
   ┌──────────────────────────────────────────────────────────┐
   │ peripheral modules (hot-pluggable)                       │
   │   gameplay modules, debug tools, agent link, cdylib/wasm │
   ├──────────────────────────────────────────────────────────┤
   │ engine modules (static, can be enabled/disabled live)    │
   │   luna.renderer (deferred, GPU-driven, virtual geometry) │
   │   luna.physics, luna.physics_hair, luna.platform         │
   │   luna.ui (self-rendered UI; planned, design/ui.md)      │
   ├──────────────────────────────────────────────────────────┤
   │ core (static, never unloaded)                            │
   │   luna-app: App, ModuleManager, Plugin, HostApi,         │
   │             CapabilityRegistry, hot module loaders       │
   │   luna-render-graph   luna-rhi (+vulkan, +webgpu)        │
   │   luna-platform       luna-ecs        luna-abi           │
   └──────────────────────────────────────────────────────────┘
   side: luna-capi (C ABI cdylib)   luna-mcp (native bridge binary)
         luna-vgeo (cluster DAG format + offline builder)
         luna-physics, luna-physics-hair (no ECS)
         luna-text (fonts, shaping, text layout; no ECS)
```

## Crates

All crates live under `crates/`. `tools/jolt-reference` (C++ probes that print the Jolt values luna-physics and luna-physics-hair pin in tests) is not a crate.

| Crate | Role | Depends on | wasm32 |
|---|---|---|---|
| `luna-abi` | `#[repr(C)]` vocabulary shared by host, hot modules and C: status codes, entity/component ids, component descriptors, chunk views, the `LunaHostV1` table, module export macro | — | yes |
| `luna-ecs` | World, entities, component registry, archetype tables, queries, row-range parallel-for, commands, resources, sequential schedule | rayon | yes (serial) |
| `luna-platform` | Cross-platform API: event loop + window (winit), input state, time, file IO, logging | winit | yes |
| `luna-rhi` | RHI API (handles, descriptors, recorded command lists, capabilities) + `Backend` trait + backends behind features `vulkan` (ash) and `webgpu` (wgpu) + a `null` backend for tests | ash, wgpu, naga | yes (webgpu) |
| `luna-render-graph` | Declarative passes and virtual resources; compiles order, culling, barriers, transient allocation; records into an RHI command list | luna-rhi | yes |
| `luna-app` | App (World + Schedule + modules), Module and Plugin model, ModuleManager with ownership tracking, HostApi implementation, CapabilityRegistry, native dylib loader (libloading) and wasm module loader (wasmi) | luna-ecs, luna-abi | yes |
| `luna-vgeo` | Virtual geometry asset format (POD, GPU layout) and the offline cluster LOD DAG builder (`builder` feature, native only, meshopt) | meshopt (optional) | format only |
| `luna-renderer` | Engine module `luna.renderer`: ECS scene extraction, GPU scene buffers, GPU-driven deferred pipeline as render graph passes | luna-app, luna-render-graph, luna-vgeo, luna-platform | yes |
| `luna-physics` | Rigid body physics modeled on Jolt (shapes, broadphase, contacts, solver, islands, sleeping, CCD); no ECS | glam, rayon | yes (serial) |
| `luna-physics-hair` | GPU hair: Cosserat rod guide strands simulated in WGSL compute, colliding with luna-physics bodies | luna-physics, luna-rhi | yes |
| `luna-physics-module` | Engine modules `luna.physics` (bodies, constraints, soft bodies, characters, ragdolls, vehicles, transform sync, fixed step, debug draw, `physics.*` capabilities) and `luna.physics_hair` (grooms on the GPU) | luna-physics, luna-physics-hair, luna-app, luna-renderer (`Transform`, debug lines, meshes), luna-rhi, luna-platform | yes |
| `luna-text` (planned) | Fonts and fallback, shaping and paragraph layout (parley), luna's glyph-run model, carets, multi-caret text buffer with undo, rich-text document and BBCode, glyph rasterization (gray, LCD, colour, MSDF) into CPU atlas pages; no ECS, no RHI | parley, skrifa, zeno, etagere, fdsm | yes |
| `luna-ui` | Engine module `luna.ui` (built so far: tree, placement, `ui.tree` / `get` / `set` / `spawn` / `reparent`): widgets as POD component bundles, blobs and the `ui` event channel, layout (placement + arrangers), themes and style boxes, input routing, focus, drag and drop, embedded windows, draw lists and atlases on the renderer's device (`RenderUi`, drawn by the renderer's `ui` pass), AccessKit tree, `ui.*` capabilities; see `docs/design/ui.md` | luna-app, luna-text, luna-renderer, luna-platform, resvg, accesskit | yes |
| `luna-agent-link` | Peripheral module: WebSocket client from the engine to the MCP bridge, runs capability invocations between frames | luna-app | yes |
| `luna-mcp` | Native binary: MCP server over stdio (rmcp), four meta tools, BM25 doc index, WebSocket server for engine links | rmcp, tokio | no |
| `luna-capi` | `cdylib` + `staticlib` C ABI over World, modules, capabilities, physics and UI; header generated to `include/luna.h` | luna-app, luna-physics-module, luna-ui | no |
| `luna` | Facade: re-exports the engine crates, `PlatformModule` (`luna.platform`), `run`/`step` (publish `Input`, `Time` and the window's logical size to UI screen roots, run the schedule, serve agent requests), `MainWindow`, `AppExit` | luna-ecs, luna-app, luna-platform, luna-agent-link, luna-renderer, luna-ui | yes |
| `luna-example-hot-counter` | Example hot module (cdylib and wasm) used by the hot-reload tests; features `v2` and `wide` change its code and component layout | luna-abi | yes |
| `luna-demo` | Demo scene (spheres and a box pyramid driven by physics, lights, fly camera) as a native binary and a wasm cdylib; see `docs/demo.md` | luna, luna-physics-module, luna-vgeo (builder at build time) | yes |

## Rules

- Lower layers never depend on higher layers. `luna-ecs`, `luna-abi`, `luna-platform` and `luna-rhi` do not know about each other's internals; `luna-app` wires ECS and ABI together.
- Hot modules (cdylib or wasm) depend only on `luna-abi`. They never link engine crates; everything goes through the host table.
- The engine never depends on MCP or tokio. Capabilities are plain data plus a handler `Fn(&mut App, serde_json::Value) -> Result<Value, CapError>`.
- Every crate builds for `wasm32-unknown-unknown` except `luna-mcp`, `luna-capi` and `luna-vgeo/builder`.

## Core vs peripheral

- Core (never unloaded, restart to change): ECS, platform, RHI and backends, render graph, module manager + host API, capability registry.
- Static engine modules (`luna.renderer`, `luna.physics`, `luna.physics_hair`, `luna.platform`, and `luna.ui` once built) are Rust `Module` implementations linked into the binary; they can be disabled and re-enabled at runtime, which unregisters and re-registers everything they own.
- Hot modules (peripheral) are loaded from files at runtime: native `cdylib` via libloading, wasm via wasmi on both targets. They can be loaded, unloaded and reloaded while the engine keeps running.
