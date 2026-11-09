# Architecture: core, modules and crates

Resolves the map ticket "Engine layering and crate layout"; reshaped by the development paradigm (`docs/design/paradigm.md`, ADR 0010). Requirements: `docs/requirements.md`.

## Layers

```
                 games / examples (luna-demo native + web)
   ┌───────────────────────────────────────────────────────────────┐
   │ modules: one contract, any build (static, native, wasm)       │
   │   engine features  luna.renderer  luna.physics  luna.ui       │
   │                    luna.physics_hair  luna.platform           │
   │                    luna.agent_link  luna.scene  luna.assets   │
   │                    luna.logic                                 │
   │   gameplay         demo.*, game.*                             │
   │   extensions       third-party modules, script hosts, scripts │
   ├───────────────────────────────────────────────────────────────┤
   │ core (not a module, restart to change)                        │
   │   luna-ecs   World, schedule                                  │
   │   luna-app   module host, capability catalog, API broker,     │
   │              invoke boundary, native and wasm loaders         │
   │   luna-abi   ABI description, status table, hot-module SDK    │
   └───────────────────────────────────────────────────────────────┘
   libraries wrapped by modules (no World): luna-rhi, luna-render-graph,
     luna-platform, luna-physics, luna-physics-hair, luna-text, luna-vgeo
   side: luna-capi (C surface of the core and of API tables)
         luna-mcp (native bridge binary)   luna (runner, default plugin)
```

Engine features, gameplay and extensions are not tiers: they are modules under the same manifest, ABI, lifecycle and rules, and differ only in their build, grants and restart properties (`docs/design/paradigm.md` §2).

## Crates

All crates live under `crates/`. `tools/jolt-reference` (C++ probes that print the Jolt values luna-physics and luna-physics-hair pin in tests) is not a crate. "Planned" marks crates and changes that refactor tickets of `docs/design/paradigm.md` §20 introduce.

| Crate | Kind | Role | Depends on | wasm32 |
|---|---|---|---|---|
| `luna-ecs` | core | World, entities, component registry, archetype tables, queries, row-range parallel-for, commands, change ticks and logs, blobs, event channels, symbols, singleton entities, the hierarchy with linked despawn, sequential schedule; planned: snapshots, `SystemDesc` and the fixed-step group | rayon | yes (serial) |
| `luna-app` | core | App (World + schedule + modules), Module and Plugin model with ownership tracking, the host side of the hot-module ABI, capability catalog, native dylib loader (libloading) and wasm loader (wasmi), manifests and resolution, the API broker, the invoke boundary; planned: grants and wasm limits | luna-ecs, luna-abi | yes |
| `luna-abi` | core | `#[repr(C)]` vocabulary shared by host, hot modules and C: status codes, ids, component descriptors, chunk views, the host table generated from `abi.json` (the append-only description of every host and C function, checked against `abi.lock.json`), the module export macro | — | yes |
| `luna-capi` | core surface | `cdylib` + `staticlib` C ABI over the World, modules, capabilities, physics, platform and UI; header generated to `include/luna.h`; planned: generated from `abi.json` and API table descriptions | luna-app, luna-physics-module, luna-ui | no |
| `luna-platform` | library | cross-platform API: event loop + window (winit), input state, time, file IO, platform services, logging | winit | yes |
| `luna-platform-module` (planned) | module | `luna.platform`, moved out of the facade: input as singletons and a channel, actions as entities, services as an API table | luna-app, luna-platform | yes |
| `luna-rhi` | library | RHI API (handles, descriptors, recorded command lists, capabilities) + `Backend` trait + backends behind features `vulkan` (ash) and `webgpu` (wgpu) + a `null` backend for tests | ash, wgpu, naga | yes (webgpu) |
| `luna-render-graph` | library | declarative passes and virtual resources; compiles order, culling, barriers, transient allocation; records into an RHI command list | luna-rhi | yes |
| `luna-vgeo` | library | virtual geometry asset format (POD, GPU layout) and the offline cluster LOD DAG builder (`builder` feature, native only, meshopt) | meshopt (optional) | format only |
| `luna-renderer` | module | `luna.renderer`: ECS scene extraction, GPU scene buffers, GPU-driven deferred pipeline as render-graph passes; planned: render assets as entities, render slots with GPU data as entities | luna-app, luna-render-graph, luna-vgeo, luna-platform | yes |
| `luna-scene` | module | `luna.scene` (`Transform`, `GlobalTransform`, propagation, visibility, interpolation; built in R11-16; scenes and prefabs, R11-32) and `luna.assets` (assets, importer registry, R11-35) | luna-app | yes |
| `luna-logic` | module | `luna.logic`: timers, state machines, app states, tags, seeded randomness (paradigm §12, as built R11-18) | luna-app | yes |
| `luna-physics` | library | rigid body physics modeled on Jolt (shapes, broadphase, contacts, solver, islands, sleeping, CCD, constraints, characters, vehicles, soft bodies, ragdolls, state); no ECS | glam, rayon | yes (serial) |
| `luna-physics-hair` | library | GPU hair: Cosserat rod guide strands in WGSL compute, colliding with luna-physics bodies | luna-physics, luna-rhi | yes |
| `luna-physics-module` | module | `luna.physics` (bodies, constraints, soft bodies, characters, ragdolls, vehicles, transform sync, fixed step, debug draw, `physics.*` capabilities) and `luna.physics_hair` (grooms on the GPU); planned: the World describes physics (ADR 0018) | luna-physics, luna-physics-hair, luna-app, luna-renderer (debug lines, meshes), luna-scene (`Transform`), luna-rhi, luna-platform | yes |
| `luna-text` | library | fonts and fallback, shaping and paragraph layout (parley), luna's glyph-run model, carets, text buffer, glyph rasterization into CPU atlas pages; no ECS, no RHI; not yet used by another crate | parley_engine, skrifa, zeno, etagere, fdsm | yes |
| `luna-ui` | module | `luna.ui` (built so far: tree, placement, `ui.tree.get`, `ui.get`, `ui.set`, `ui.spawn`, `ui.parent.set`); the full design is `docs/design/ui.md` | luna-app, luna-ecs, luna-platform-module (the `Window` component; planned: luna-text, the renderer's and platform module's `contract` features, resvg, accesskit) | yes |
| `luna-agent-link` | module | `luna.agent_link`: WebSocket client from the engine to the MCP bridge; its `First` system queues requests at the invoke boundary, its `Last` system sends the results | luna-app | yes |
| `luna-mcp` | bridge | native binary: MCP server over stdio (rmcp), four tools, BM25 doc index, WebSocket server for engine links | rmcp, tokio | no |
| `luna-platform-module` | module | `luna.platform`: publishes the runner's frame in `First` (`Time`, `luna-ecs::Time`, the `Window`, `KeyboardState`, `PointerState` and `GamepadState` singletons, the `InputEvent` channel, `Action` entities) and each action's `StepInput` in `Fixed`, platform services and input as `platform.*` capabilities | luna-ecs, luna-app, luna-platform | yes |
| `luna` | runner | re-exports, the default plugin, `run` / `step`: hands each frame to `luna.platform` and runs `App::update` (the schedule, then the invoke boundary); it calls no module's functions (paradigm §9.7) | luna-ecs, luna-app, luna-platform, luna-platform-module, luna-agent-link, luna-renderer, luna-ui | yes |
| `luna-example-hot-counter` | example module | hot module (cdylib and wasm) used by the hot-reload tests; features `v2` and `wide` change its code and component layout | luna-abi | yes |
| `luna-demo` | game | demo scene (physics bodies, joints, characters, vehicle, cloth, ragdoll, hair, lights, fly camera) as a native binary and a wasm cdylib; see `docs/demo.md` | luna, luna-physics-module, luna-vgeo (builder at build time) | yes |

## Rules

- **Core and modules.** The core is `luna-ecs`, `luna-app` and `luna-abi`. Everything that registers components, systems or capabilities is a module with a manifest (`docs/design/paradigm.md` §2, §10).
- **Libraries do not know the World.** `luna-rhi`, `luna-render-graph`, `luna-platform`, `luna-physics`, `luna-physics-hair`, `luna-text` and `luna-vgeo` never depend on `luna-ecs` or `luna-app`; their types stay inside the module that wraps them.
- **Modules meet through data, API tables and capabilities.** A module crate depends on another module crate only through its `contract` feature (components, record types, names, API facades); never on its systems or internals (enforced by R11-44's paradigm test).
- **Hot modules depend only on `luna-abi`.** Everything goes through the host table or wasm imports.
- **The engine never depends on MCP or tokio.** Capabilities are data plus a handler; the agent link is a module.
- **Every crate builds for `wasm32-unknown-unknown`** except `luna-mcp`, `luna-capi` and `luna-vgeo/builder`.

## Restart and reload

- The core changes only with a process restart.
- Every module can be disabled and re-enabled while running; disabling removes its systems, capabilities and API tables, keeps its World data and drops its cache.
- Modules built `native` or `wasm` also reload new code while running; `static` modules need a restart for new code (`docs/design/paradigm.md` §10.6).
