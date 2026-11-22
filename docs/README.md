# luna-engine documentation

luna-engine is a Rust game engine for native (Vulkan) and the browser (WebGPU). It is built on an archetype ECS, is modular and hot-pluggable, and agents operate it through MCP.

## Start here

- Play the single-level FPS and switch recorded perspectives in the killcam. [FPS and Replay](demo.md)
- [Requirements](requirements.md): what the engine must do (R1–R17).
- [Checklist](checklist.md): every requirement and Jolt capability with its status, open gaps and their owning tickets, and the final acceptance checks.
- [Development paradigm](design/paradigm.md): the rules every line of engine, gameplay and extension code follows (a minimal core, everything else a module), how each subsystem maps onto them, and the refactor tickets.
- [Architecture](design/architecture.md): the core, the modules, the libraries and their crates.
- [Glossary](../GLOSSARY.md): the project's vocabulary.
- How to write static Rust, hot native, C and JavaScript modules with API tables and capabilities. [Module authoring guide](guides/module-authoring.md)
- How to write, test and compile JavaScript modules. [Scripting guide](guides/scripting.md)
- A gameplay feature implemented in Rust, as a hot module, in C and in JavaScript, then exercised by an agent. [Gameplay guide](guides/gameplay.md)
- How to style a basic control, define a custom control and assemble controls from Rust, JavaScript, C or a prefab. [Custom widget guide](guides/custom-widgets.md)

## Design (one document per subsystem)

| Subsystem | Document | Crate |
|---|---|---|
| Development paradigm (all subsystems) | [design/paradigm.md](design/paradigm.md) | all |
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
| JavaScript modules and debug eval on native V8 and the browser | [Scripting guide](guides/scripting.md) | `luna-script` |
| JavaScript functions compiled to Rust, mixed modules, and static and shared-library linking | [design/compiled-scripts.md](design/compiled-scripts.md) | `luna-js2rs`, `luna-js-rt`, `luna-script`, `luna-abi`, `luna` |
| Standalone Rust interpreter design and migration | [design/js-engine.md](design/js-engine.md) | [luna-js](https://github.com/luna-game-studio/luna-js) |
| Assets: asset ids, references, composition, import pipeline, packaging (its text format superseded by luna's files) | [design/assets.md](design/assets.md) | `luna-scene` |
| luna's files: TOML on disk, JSON on the wire and in packs, Markdown operations and reference docs with their structure from declarations, API tables declared in code, schemas and diagnostics (replaces the assets design's syntax) | [design/luna-files.md](design/luna-files.md) | `luna-data`, `luna-scene`, `luna-app`, `luna` |
| Resources: references, the VRAM cache every consumer shares, LRU and idle eviction | [design/resources.md](design/resources.md) | `luna-resource`, `luna-renderer`, `luna-ui` |
| Asset residency: stubs, the mark, the warm tier, reloading from the pack or the import cache | [design/residency.md](design/residency.md) | `luna-scene`, `luna-ecs`, consumers |
| Game localization: per-language string tables keyed by message id, languages and fallback, `luna.i18n`, UI text bindings, fonts per language cut by the cooker, per-language asset remaps, checks and `en-XA` | [design/localization.md](design/localization.md) | `luna-i18n`, `luna-ui`, `luna-text`, `luna-scene`, `luna` |

## Decisions (ADRs)

- [0001](adr/0001-hot-modules-speak-a-json-and-integers-c-abi.md) Hot modules speak a C ABI of integers, byte ranges and JSON, and keep no state of their own (the state rule is superseded by 0011).
- [0002](adr/0002-rhi-handles-and-recorded-command-lists.md) The RHI uses handles and recorded command lists.
- [0003](adr/0003-agents-reach-the-engine-through-four-static-mcp-tools.md) Agents reach the engine through four static MCP tools.
- [0004](adr/0004-widgets-are-component-bundles-without-a-class-hierarchy.md) Widgets are bundles of POD components, not a class hierarchy.
- [0005](adr/0005-events-are-records-in-registry-event-channels.md) Events are records in Registry event channels, not callbacks.
- [0006](adr/0006-variable-size-data-are-blobs-owned-by-entities.md) Variable-size data are blobs owned by entities.
- [0007](adr/0007-text-stack-is-parley-behind-luna-text.md) Text is parley and the fontations crates behind luna's own glyph model.
- [0008](adr/0008-ui-blends-in-srgb-encoded-space.md) UI blends in sRGB-encoded space on an encoded frame output.
- [0009](adr/0009-ui-layout-is-luna-arrangers-not-taffy.md) UI layout is luna's own placement and arrangers.
- [0010](adr/0010-a-minimal-core-and-everything-else-is-a-module.md) A minimal core, and everything else is a module.
- [0011](adr/0011-the-registry-holds-only-reflected-data-and-modules-keep-caches.md) The Registry holds only reflected data; modules keep rebuildable caches.
- [0012](adr/0012-entity-is-the-one-handle-across-module-boundaries.md) `Entity` is the one handle across module boundaries.
- [0013](adr/0013-writes-are-marked-and-caches-sync-from-change-logs.md) Writes are marked; caches sync from change logs and active lists.
- [0014](adr/0014-systems-declare-access-and-order-by-labels-in-a-sequential-schedule.md) Systems declare access and order by labels in a sequential schedule.
- [0015](adr/0015-modules-call-each-other-through-versioned-api-tables.md) Modules call each other through versioned API tables brokered by the host.
- [0016](adr/0016-the-hierarchy-is-core-registry-data.md) The hierarchy is core Registry data with linked despawn.
- [0017](adr/0017-gpu-work-from-other-modules-is-data-in-render-slots.md) GPU work from other modules is data in named render slots.
- [0018](adr/0018-the-registry-describes-physics-and-the-module-simulates-in-a-side-world.md) The Registry describes physics; the module simulates in a side world.
- [0019](adr/0019-simulation-runs-in-a-fixed-step-and-snapshots-are-the-one-save-primitive.md) Simulation runs in a fixed step; the Registry snapshot is the one save primitive.
- [0020](adr/0020-one-status-table-and-one-naming-scheme-for-c-hot-modules-and-agents.md) One status table and one naming scheme for C, hot modules and agents.
- [0021](adr/0021-scenes-prefabs-and-assets-are-entities.md) Scenes, prefabs and assets are entities.
- [0022](adr/0022-script-hosts-are-modules-whose-scripts-are-modules.md) Script hosts are modules, and each script they load is a module.
- [0023](adr/0023-native-modules-are-shared-libraries-and-scripts-are-the-cross-platform-extension-path.md) Native modules are shared libraries, web modules are linked from source, and scripts are the cross-platform extension path (its V8 backend is removed, as 0044 and 0050 decided; its QuickJS-NG is superseded by 0050 and 0052).
- [0024](adr/0024-wasm-hot-modules-are-removed.md) wasm hot modules are removed; hot modules are native shared libraries.
- [0025](adr/0025-one-sectioned-text-format-short-random-ids-and-imports-as-regenerable-caches.md) One sectioned text format for every pre-packaging file, 10-character random asset ids, and imports as regenerable caches (the text format is superseded by 0045, the hand-written docs and API descriptions by 0046).
- [0027](adr/0027-runtime-resources-live-in-bounded-caches-outside-the-world.md) Runtime resources live in bounded caches outside the World, referenced by handles.
- [0028](adr/0028-grant-checks-sit-at-host-boundaries-not-on-static-modules.md) Grant checks at host boundaries. Superseded by ADR 0058.
- [0029](adr/0029-post-fx-settings-are-registry-data-folded-per-view.md) Post-process settings are Registry data, folded per view from volumes.
- [0030](adr/0030-directional-shadows-draw-the-visible-triangle-list.md) Directional shadows draw the frame's own visible triangle list (the single map is superseded by 0033, the casters by 0037).
- [0031](adr/0031-indirect-light-is-one-irradiance-term-in-the-lighting-pass.md) Indirect light is an irradiance term in the lighting pass, and ambient occlusion multiplies it.
- [0032](adr/0032-a-reflection-samples-the-lobe-and-the-frames-average-it.md) A reflection samples the surface's lobe once per frame, and the frames average it.
- [0033](adr/0033-directional-shadows-split-the-range-into-cascades.md) Directional shadows split the range into four cascades.
- [0034](adr/0034-the-scale-up-is-the-pass-after-the-tonemap.md) The scale-up is the pass after the tonemap.
- [0035](adr/0035-a-transparent-surface-reads-a-copy-of-the-scene-depth.md) A transparent surface reads a copy of the scene depth.
- [0037](adr/0037-the-suns-casters-are-culled-from-the-suns-own-view.md) The sun's casters are culled from the sun's own view (supersedes 0030's casters).
- [0038](adr/0038-local-lights-cast-into-tiles-of-one-shadow-atlas.md) Local lights cast into tiles of one shadow atlas (supersedes 0033's entry point per map and 0036's one shadowing spot).
- [0039](adr/0039-a-point-light-casts-into-six-tiles-drawn-past-their-edges.md) A point light casts into six tiles drawn past their edges.
- [0041](adr/0041-unused-imports-become-stubs-after-an-idle-time-under-a-ram-budget.md) Unused imports become stubs after an idle time, under a RAM budget; in use is reachability (amends 0021 and 0027).
- [0042](adr/0042-typescript-compiles-to-rust-per-function-and-the-rest-of-a-module-is-interpreted.md) TypeScript compiles to Rust per function, and the rest of a module is interpreted; types come from luna, never from annotations alone.
- [0043](adr/0043-a-module-is-one-crate-of-rust-and-typescript-served-through-one-host-table.md) A module is one crate of Rust and TypeScript, served through one host table; a project lists its modules with their form per build (amends 0022 and 0023).
- [0044](adr/0044-v8-is-removed-and-development-compiles-on-save.md) V8 is removed, and development compiles on save; shipped compiled modules take signed hot updates of their source (supersedes 0023's V8 backend; itself superseded by 0050 and 0051).
- [0045](adr/0045-files-are-toml-on-disk-and-json-on-the-wire-over-one-data-model.md) Files are TOML on disk and JSON on the wire over one data model, with the kind in the file name, operations in Markdown with TOML front matter, and edits that keep comments (supersedes 0025's text format).
- [0046](adr/0046-what-code-declares-is-not-written-again-in-files.md) What code declares is not written again in files: API tables declared in code with generated JSON descriptions and locks, reference docs from declarations, manifests without contract lists (supersedes 0025's hand-written docs and API descriptions; its reference docs from declarations are superseded by 0048 for every kind but capabilities and singletons).
- [0047](adr/0047-player-text-comes-from-per-language-string-tables-keyed-by-message-id.md) Player text comes from per-language string tables keyed by message id, with CLDR plurals and ICU4X numbers, BCP 47 languages falling back to English, UI bindings re-resolved on a language switch, fonts cut to the packed text, and per-language asset remaps (supersedes luna-ui's translation catalogs).
- [0048](adr/0048-reference-docs-are-written-in-doc-files-and-what-the-declaration-says-is-not-written-again.md) Reference docs are written in doc files, and what the declaration says is not written again: a Markdown file per component, channel, API entry, host and C function, with descriptions of fields and params where they help, the structure from the declaration, only capabilities and singletons generated from code (supersedes 0046's reference docs from declarations for those kinds; its translations as files are superseded by 0049).
- [0049](adr/0049-doc-translations-live-in-one-table-per-docs-directory-and-language.md) Doc translations live in one table per docs directory and language: `<lang>.docs`, an entry per quoted id with the translated fields of its English view and `source`, for operations and every reference kind, example code in no table and no hash, no translation files (supersedes 0048's translations as files).
- [0050](adr/0050-luna-runs-javascript-on-its-own-engine-modeled-on-official-quickjs.md) luna runs JavaScript on its own engine, `luna-js`, modeled on official QuickJS: oxc front end, register bytecode, reference counting with cycle removal, luna's limits equal on every target, all of ECMAScript 2026 and ECMA-402 13th edition, test262 and QuickJS as the oracle; V8 leaves first, QuickJS-NG at the switch (supersedes 0044's interpreter; amends 0022, 0023, 0042; its edition is superseded by 0054).
- [0051](adr/0051-luna-s-jit-is-a-typed-tier-that-compiles-what-the-compiler-types.md) luna's JIT is a typed tier that compiles what the compiler types, through Cranelift natively and WebAssembly on the web, linked like a module library; none on iOS and consoles, none for sandboxed code (supersedes 0044's compile on save).
- [0052](adr/0052-on-the-web-trusted-scripts-run-on-the-browser-s-engine-and-sandboxed-ones-on-luna-js.md) On the web, trusted scripts run on the browser's engine and sandboxed ones on `luna-js` in the engine's wasm module.
- [0053](adr/0053-the-compiler-reads-javascript-as-tools-emit-it.md) The compiler reads JavaScript, as tools emit it, of which TypeScript is one source (amends 0042).
- [0054](adr/0054-luna-js-is-anchored-to-ecmascript-2025.md) `luna-js` is anchored to ECMAScript 2025 (ECMA-262 16th edition and ECMA-402 12th edition), because test262 does not fully cover ES2026 yet: ES2026's seven additions are out until the baseline moves, kept out of the test262 filter and of the oracle's comparisons (supersedes 0050's edition).
- Native V8, browser JavaScript and the standalone interpreter repository. [0057](adr/0057-extract-luna-js-and-restore-native-v8.md)
- Grants apply only to sandboxed modules. [0058](adr/0058-grants-apply-only-to-sandboxed-modules.md)

## Research notes

The evidence behind the designs, with primary-source citations: [ECS](research/ecs-archetype.md), [hot-plug modules](research/hot-plug-modules.md), [RHI over Vulkan and WebGPU](research/rhi-vulkan-webgpu.md), [virtual geometry](research/virtual-geometry.md), [MCP progressive disclosure](research/mcp-progressive-disclosure.md), [Jolt architecture](research/jolt-architecture.md), [Jolt feature inventory](research/jolt-feature-inventory.md), [physics on luna's terms](research/physics-on-luna.md) (where physics data lives and how it meets the ECS, with measured sync cost), [Godot 4.7 UI inventory](research/godot-ui-inventory.md) (every UI capability, event, styleable part and test oracle to cover for R10), [self-rendered UI architecture](research/self-rendered-ui.md), [audit of luna's current development paradigm](research/luna-architecture-audit.md) (rules each subsystem follows, inconsistencies, measured costs and gameplay gaps, with file:line evidence; input to R11), [gameplay programming paradigms](research/gameplay-paradigms.md) (Unreal, Unity, Godot, Bevy, Flecs, Overwatch, Roblox and Defold, and what fits luna), [extension and tooling paradigms across engines](research/extension-paradigms.md) (plugin units, ABI versioning, reload, permissions, per-subsystem extension points and engine MCP servers in Unreal, Unity, Godot, Bevy, Flecs, O3DE and The Machinery), [engine paradigms](research/engine-paradigms.md) (how Unreal, Unity, Godot, Bevy, Flecs, O3DE, The Machinery, Fyrox, Stride and Defold structure and constrain engine, gameplay and extension code, and what fits luna), [Flax post-process effects and Unreal's volume blending](research/flax-post-fx.md) (what Flax renders and with which parameters, how both engines fold artist settings from space into one block per view, and what luna takes), [asset formats and import pipelines](research/assets.md) (what Godot's text formats and importer express, what Unity, Unreal, Bevy, O3DE and Defold add, each mapped to luna, with parse-speed and id-collision numbers), [rendering technique families](research/rendering-techniques-inventory.md) (the kinds of rendering technique Flax and Unreal ship, which of them luna renders and how far, and the ticket that owns each gap), [resource caches](research/resources.md) (how Bevy, Godot, Unreal, Unity, O3DE and Flecs store, reference, budget and evict runtime resource data, and an inventory of luna's own), [asset residency](research/asset-residency.md) (how Flax, Godot, Unreal, Unity, Bevy and O3DE unload assets and bring back ones that return, what luna's loaded assets hold in RAM, and measured load times from the importer, the import cache, a pack and a RAM copy), [the Registry's scope](research/ecs-scope.md) (whether the ECS should cover the whole engine or only gameplay, with measurements), [the engine contract for a script language](research/script-language-engine-contract.md) (what a script module must do to be a luna module, where mixed Rust and script modules and a project's several modules break today's model, today's backend numbers, how much of today's TypeScript fits a typed subset, and what moves when the TypeScript path is replaced), [script language backends](research/script-language-backends.md) (compiling a typed subset to Rust and its edit loop, the rules that keep compiled code equal to the language's interpreter, the candidates' runtimes measured on one kernel, a development JIT without V8, a fallback interpreter, and what iOS, Android, desktop, the web and consoles allow), [script language prior art](research/script-language-prior-art.md) (how Static Hermes, hopc, Porffor, HybridCLR, Shorebird, Luau, Dart, Angelscript, Godot, Verse and Mun compile, interpret, mix and reload one language, and TypeScript, C#, Lua/Luau and Python ranked as luna's script language), [luna's description files](research/luna-files-inventory.md) (what each kind of file in luna's former text format expressed, who read and wrote it, and the patterns that read badly, measured), [well-known formats for luna's files](research/luna-files-formats.md) (TOML, YAML, JSON and its relatives, Markdown with front matter, glTF and USD, and declarations in code, compared on luna's own files, with agent-accuracy evidence, parse speed, lossless edits and web size, ranked per kind), [where player-visible text lives in luna](research/luna-text-inventory.md) (every store of text a player sees, `luna-ui`'s fonts, shaping and existing translation catalogs, the demo's strings counted, and what a language switch at run time redoes, with measured relayout and CJK font costs), [localization in engines and well-known formats](research/game-localization.md) (how Godot, Unity, Unreal, Bevy, Defold, Flax and O3DE store, select, format and display translations; gettext, Fluent, ICU MessageFormat 1 and 2, XLIFF, i18next, Android and Apple string files with CLDR plurals, translator context, tool support and agents' evidence; Rust crates, measured parse speed, wasm size, fallback chains and Chinese font sizes; and what fits luna), [engine docs in two languages](research/docs-translations.md) (how MDN, Godot, Rust, Kubernetes, Vue, React and Microsoft Learn store translations, find stale ones, fall back, choose the reader's language and search, what luna's docs hold in Chinese today, the size of a full Chinese set, and both search shapes simulated on luna's entries), [a JavaScript engine of luna's own](research/js-engine.md) (ECMAScript 2026 and an ES2026 test262, official QuickJS's design, size, history, conformance and speed, the Rust engines Boa, Nova, Brimstone and quickjs-oxide against it, luna's embedding needs per option, sharing oxc and the JavaScript semantics with the compiler, a recommendation, slices and the user's decisions), [a JIT for luna's JavaScript engine](research/js-jit.md) (how V8, JavaScriptCore, SpiderMonkey, Hermes, LuaJIT, Luau, CPython and Deegen tier, each tier measured on luna's kernel, combat and agent shapes against official QuickJS, a typed tier from `luna-tsc`'s IR through Cranelift natively and WebAssembly emitted at run time on the web, what desktop, Android, iOS, the web and consoles allow, equality and determinism, cost, and the fit with each engine option).

## For agents

Run the bridge with `cargo run -p luna-mcp`. It exposes four tools:

1. `luna_search`: find capabilities and documentation by keywords.
2. `luna_describe`: read a capability's schema and examples before invoking it.
3. `luna_invoke`: run a capability on the running engine.
4. `luna_read_doc`: read a section of these documents.

Capability ids are `<area>.<verb>` or `<area>.<group>.<verb>` (`physics.state.save`), with the verb from the list in `design/paradigm.md` §15.2: `script.*`, `docs.*`, `ecs.*`, `module.*`, `schedule.*`, `render.*`, `physics.*`, `platform.*`, `ui.*`, `agent_link.*`, plus whatever hot modules add. Agents do most work through `script.eval` (`design/scripting.md` §8); the capabilities are the small set it cannot do itself.
