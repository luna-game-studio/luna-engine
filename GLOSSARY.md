# luna-engine

A Rust game engine for native (Vulkan) and the browser (WebGPU), built on an archetype ECS, modular and hot-pluggable, operable by agents through MCP.

## ECS

**Registry**:
The container of all observable state of one running game: entities, components, blobs, event channels, symbols and the hierarchy, all described by descriptors.
_Avoid_: World, Scene

**Entity**:
A 64-bit id (index + generation) naming a row of components in the Registry; the one handle that crosses module boundaries, also for shared resources such as meshes, shapes and fonts.
_Avoid_: Object, actor, handle, asset id

**Component**:
A named POD value type with a layout descriptor, stored per entity.
_Avoid_: Property, attribute

**Component Descriptor**:
The name, size, alignment and field list that describe a Component's layout to Rust, C, hot modules and scripts.
_Avoid_: Type info, schema

**Table**:
The storage for all entities that have exactly the same set of Components, one column per Component.
_Avoid_: Archetype (when meaning the storage), chunk

**Chunk**:
A contiguous range of rows of one Table handed to a single task during iteration.
_Avoid_: Batch, block

**System**:
A function the Schedule runs at a stage, over the data it declared it reads and writes.

**Declared Access**:
The stage, labels, ordering constraints and the components, singletons, blobs, channels and API tables a System says it touches.
_Avoid_: System params, dependencies (for data)

**Label**:
A named order point a Module exports so other Modules' Systems can run before or after it.
_Avoid_: System set, phase (for a label)

**Stage**:
One fixed step of the frame's pipeline (`First`, `PreUpdate`, `Fixed`, `Update`, `PostUpdate`, `Render`, `Last`) with a stated contract of what is valid when it starts.
_Avoid_: Tick group, schedule (for one stage)

**Singleton**:
An Entity registered under a name that holds a Module's settings and global state as Components.
_Avoid_: Resource, global, autoload

**Symbol**:
A small integer naming an interned string in the Registry's symbol table, used for tags, kinds, actions and state names. Symbol 0 is the empty name.
_Avoid_: Interned id, name id

**Hierarchy**:
The ordered parent and child links between Entities that the Registry maintains; despawning a parent despawns its subtree.
_Avoid_: Scene graph, parenting (as a noun)

**Change Log**:
A bounded, per-Component (or per-Blob-name) record of which Entities were inserted, written or removed, read with a cursor by readers whose work follows changes.
_Avoid_: Dirty list, change events

**Change Feed**:
The set of Change Logs one reader follows, with its place in each: a poll returns the Entities changed since the last one, each once, or says the reader must look at every Entity again because it was not following them yet or a log dropped entries it had not read.
_Avoid_: Change tracker, dirty set, listener

**Write Marking**:
Stamping only the rows a System actually wrote, so change ticks and Change Logs show real changes.
_Avoid_: Dirty flag

**Blob**:
Variable-size bytes an Entity holds under a registered name beside its Components, freed with the Entity.
_Avoid_: Blob handle, buffer, attachment

**Event Channel**:
A named, bounded, ordered log of POD event records in the Registry, read with cursors.
_Avoid_: Signal, message queue, observer

**Event Cursor**:
A reader's position in an Event Channel; reading returns the records after it, or reports that the reader missed some.

**Intent**:
An Event Channel record by which simulation code asks for a side effect (a sound, an effect, a UI message) that one presentation System carries out once.
_Avoid_: Command (for this), request event

**Snapshot**:
The Registry's reflected data written as bytes, restored either exactly (same Entity ids) or remapped (new ids); the one primitive for save games, rollback, replay and scenes.
_Avoid_: Savegame (for the format), serialization

## Modules

**Core**:
The ECS, the schedule, the module host and the ABI: the only engine code that is not a Module and cannot be disabled.
_Avoid_: Engine module (for the core), kernel

**Module**:
The unit of everything outside the Core, engine features, gameplay and extensions alike: a manifest, a Data Contract, Systems, Capabilities and API Tables under one lifecycle. An extension is a Module someone else wrote.
_Avoid_: Subsystem, feature, extension (as a separate unit), plugin (for a single unit)

**Library**:
A crate that does not touch the Registry (`luna-physics`, `luna-rhi`, `luna-text`); a Module wraps it, and its types stay inside that Module.
_Avoid_: Engine module (for a library)

**Plugin**:
A named set of Modules that is enabled or disabled together.
_Avoid_: Package, bundle

**Manifest**:
What the host reads about a Module before running its code and that its code does not say: name, version, ABI, entry file or library, requirements, provided and used API Tables, Grants, limits, determinism, docs directory and the Components it opens to the `gpu` Grant. A hot or script Module's is its `module.toml`.
_Avoid_: Module descriptor

**Data Contract**:
The Components, Event Channels, Blob names, Labels and Singleton a Module registers and owns; the host records it as the Module's owned data when it loads, and it stays in the Registry when the Module's code goes.
_Avoid_: Schema (for a module's data), public types

**Static Module**:
A Module whose build is static: compiled into the engine binary, disabled and re-enabled while running, new code only after a restart.

**Hot Module**:
A Module whose build is native: a shared library loaded from a file at runtime through the Host API, and loaded, unloaded and reloaded while running. There are no wasm Hot Modules; scripts are the flexible, cross-platform extension.
_Avoid_: DLL plugin, mod

**Tooling Module**:
A Module only tools use (an editor's, a build's), marked `tooling = true` in its Manifest: it loads like any other while developing, but a pack leaves it out of the game and refuses a packed Module that requires it.
_Avoid_: Dev dependency, editor-only plugin

**Host API**:
The versioned, append-only function table through which a Hot Module reaches the Core; the C API is generated from the same description. The Script Host calls the Core directly for interpreted code and serves a Module Library's calls through the same table, with the same checks.
_Avoid_: Engine API (for the host table)

**API Table**:
A versioned set of functions a Module provides for other Modules' per-frame calls, brokered by the host and reached the same way from every build; declared in the code that provides it (`api!` in Rust, `api()` in TypeScript), which generates its JSON description.
_Avoid_: Service, interface, singleton (for this)

**API Lock**:
`api/<table>.lock.json`: an API Table's description at the last release, written by a test on request, which the table may only grow from.
_Avoid_: Lock file (alone), snapshot (for this)

**Module Cache**:
Private state a Module keeps for speed (a physics side world, GPU objects, layout arrays) that the Registry can always rebuild.
_Avoid_: Module state, side store (except when quoting research)

**State Blob**:
A Blob on a Module's Singleton that the Module writes when it unloads and reads when it loads, to continue exactly where its Module Cache left off.
_Avoid_: Physics Snapshot, save hook

**Grant**:
A permission a Module requests in its Manifest and the App's policy gives (writing another Module's data, using the GPU, invoking capabilities, controlling Modules, file IO).
_Avoid_: Capability (reserved for agent operations), privilege

**Fault**:
The state of a Module whose code panicked, trapped, returned an error status or exceeded a limit; the host unloads it and suspends the Modules that depend on it.
_Avoid_: Crash, error (for this state)

**Invoke Boundary**:
The point after the last stage of a frame where the host runs queued capability invocations and module enable, disable, load and reload.

## Scripting

**Script Module**:
A Module written in JavaScript (by hand, or compiled by the author's own tool from TypeScript or another language; luna loads only the `.js` files and their source maps): an entry file exporting `load`, a sidecar Manifest and the files beside them, loaded at runtime by the Script Host and reloaded live; the cross-platform way to extend luna, and on the web the only way to add code at runtime.
_Avoid_: Script (for a whole module), behaviour, mod

**Script Host**:
The Module `luna.script`, which adds Script Modules as Modules that require it and runs them and `script.eval` on a JavaScript Engine, and links each Module Library a Script Module brings.
_Avoid_: Script engine (for the Module), VM (for the Module)

**JavaScript Engine**:
What runs a Script Module's JavaScript inside the Script Host: luna-js, luna's own, modeled on official QuickJS, for every script natively and for Sandboxed Modules and `script.eval` on the web; the browser's own for trusted Script Modules on the web.
_Avoid_: VM, Backend (an RHI term), luna's engine (that is luna)

**Linked Module**:
A Module written for the shared-library path whose code is compiled into the engine's binary and registered at startup with the same Manifest and checks; how such Modules run on the web.
_Avoid_: Static module (that is a Rust Module), built-in plugin

**Contract Module**:
The generated JavaScript module, named after a Module, through which a Script Module imports that Module's Components, Event Channels and API Tables.
_Avoid_: Bindings module, typings

**Generated Declarations**:
The TypeScript declarations (`.d.ts`) luna writes for its runtime and for each Module's Contract Module and Rust part, from what the code registers; luna's whole TypeScript support, read by authors' tools to check TypeScript against luna.
_Avoid_: Typings, type stubs

**Trusted Module**:
A Module the App's policy runs without a sandbox (static, native and linked Modules, and Script Modules while the policy trusts them; only then is a Script Module's Module Library opened); its Grants are still checked at every boundary.
_Avoid_: Privileged module, unsafe module

**Sandboxed Module**:
A Script Module the App's policy does not trust: it runs with Fuel, a memory cap and a stack limit, and with fewer Grants by default. `script.eval` always runs sandboxed.
_Avoid_: Untrusted module (for the running state), guest

**Fuel**:
The per-frame work budget of a Sandboxed Module; running out is `LIMIT` and faults the Module. A safety net against runaway code, not a gameplay budget.
_Avoid_: Gas, instruction budget

**Script Realm**:
The separate JavaScript global object a trusted Script Module runs in on the web, one per load, from which non-deterministic globals are removed.
_Avoid_: Sandbox (it is not one), iframe (for the concept)

**Replica**:
A second JavaScript context of a Script Module on another worker thread, for the chunks of its parallel Systems; it repeats the Module's registrations without registering anything.
_Avoid_: Worker module, clone

**Script Test**:
A `test_*` export of a Script Module's `*.test.js` file: it drives a fresh App holding the Module through the Registry and the Module's Contract Module, and runs against the Module on every JavaScript engine the build has.
_Avoid_: Unit test (for these)

**Compiled Form**:
A Script Module run with its Module Library: the functions the compiler could type run as Rust, the rest of the Module, its registration included, on the Module's interpreter. The project chooses it per build; the other form is the interpreted one, the source alone.
_Avoid_: AOT module, native script

**Module Library**:
The one Rust crate of a Script Module: the Rust `luna-tsc` generated from its JavaScript and, in a Mixed Module, hand-written Rust, under one `luna_module!`; a shared library natively, linked into the engine's wasm module on the web.
_Avoid_: Script DLL, plugin library

**Mixed Module**:
A Module whose code is both JavaScript and hand-written Rust in one crate, with one Manifest, one Data Contract, calls both ways and one reload.
_Avoid_: Hybrid module, two-part module

**Fallback**:
A function of a Module in the Compiled Form that runs interpreted, reported with its reason and position by the build and by `script.describe`.
_Avoid_: Deopt, slow path

**Fingerprint**:
The hash of a function's source text, the declarations it reads and the Fingerprints of the Module functions it calls; a compiled body is linked at load only where it still matches the loaded source.
_Avoid_: Version (for a function), checksum

**Checked Entry**:
How interpreted code calls a compiled function: the arguments are converted by type, and when one is not of the compiled type the function's interpreted body runs instead.
_Avoid_: Wrapper, guard

**Trampoline**:
How compiled code calls a function that runs interpreted: a host call nested in the current call into the Module's interpreter context.
_Avoid_: Callback, bridge

**Module Cell**:
A captured binding that compiled code reads and other code writes after it is initialised: a typed slot in a block the Script Host owns per load, reset by reload.
_Avoid_: Global, static (for these)

**Typed Tier**:
The Script Host's JIT: at load it compiles the functions the compiler can type into machine code natively or WebAssembly on the web, linked by Fingerprint as a Module Library is. It never speculates; untyped code stays interpreted, and Sandboxed Modules never use it.
_Avoid_: Baseline JIT, compile on save

## Scenes and gameplay

**Scene**:
A set of Entities with Components, Blobs and Hierarchy stored as data (a Luna File to author, a Snapshot to load and ship), holding no code.
_Avoid_: Level, map (for the data format)

**Prefab**:
A Scene kept in the Registry with the `Prefab` tag, copied with its internal references remapped each time it is instantiated; what a scene file becomes when another file references or instances it.
_Avoid_: Template, blueprint, archetype

**Asset**:
An Entity loaded from a file of the project, an imported source or a data file, shared by everything that references it and identified across files and sessions by its Asset Id.
_Avoid_: Resource (for an asset), asset handle

**Importer**:
An API table registered for file extensions, a version and a settings Component, whose entry turns a source file into an Asset's Components, Blobs and Asset Parts.
_Avoid_: Loader, asset processor

**Luna File**:
A file luna reads before packaging, its kind in its name: TOML for data (`luna.toml`, `module.toml`, `<name>.<kind>.toml`, `<source>.import.toml`) and Markdown for an Operation.
_Avoid_: Resource file, config file, `.luna` file (retired)

**Data Model**:
The tree every Luna File holds and every tool sends: tables, arrays, strings, integers, floats and booleans, without null or dates; key order means nothing and order lives in arrays. A TOML file and its JSON form are one Data Model.
_Avoid_: Document, AST (for this)

**Kind Table**:
The top-level table of a Luna File named for its kind (`[scene]`, `[material]`, `[import]`, `[module]`): the file's own fields and, in an entity file, the root Entity's Components.
_Avoid_: Header, Section (retired)

**Entity Entry**:
One `[[entity]]` table of an entity file or Import Description: an Entity of the file, a Prefab Instance, or a change to an Asset Part, named by its Local Name path.
_Avoid_: Section (retired), node

**Asset Id**:
The 10-character, 50-bit random id an Asset's file carries in its Kind Table (`id`), which references use so that moving or renaming the file breaks nothing.
_Avoid_: GUID, UID, uuid

**Local Name**:
An entity's name in its file (`luna-scene::Name`, a symbol), unique in the file: an Entity Entry's `name`, which `&name` refers to, and the steps of a path to a part of an Asset.
_Avoid_: Label, tag, id (for this)

**Asset Reference**:
The string `"@path#id"` in a Luna File, optionally `:part` after it: the id decides, the path is a hint the writer keeps current. `"@path"` alone resolves through the index and gets its id at the next tool save.

**Import Description**:
The Luna File beside a source file (`checker.png.import.toml`) holding the Asset Id, the Importer, a Preset, settings and Asset Part overrides; with the source it is the authoritative Asset.
_Avoid_: Meta file, import file

**Import Cache**:
The binary Scenes of imported Assets under `.luna-cache/`, keyed by source, Importer version, settings and dependencies, and rebuilt by any checkout.
_Avoid_: Library, imported assets (for the cache)

**Asset Part**:
An Entity below an Asset's root (one an Importer made, or one of a Prefab's), addressed by its Local Name path (`materials/hull_paint`, `crate_2/lid`).
_Avoid_: Sub-asset, sub-resource

**Extraction**:
Moving an Entity, or an import's Asset Part, into a Luna File of its own, after which references reach that file's Asset and reimports leave it alone.

**Preset**:
A Luna File (`<name>.preset.toml`) of Importer settings that Import Descriptions name.

**Prefab Instance**:
An Entity made by copying a Prefab (`from` in an Entity Entry), whose Asset Parts the file can override, remove or add to.

**Variant**:
A Luna File whose Kind Table has `from`: its root is an Instance of another file plus overrides, flattened when it loads.
_Avoid_: Inherited scene, subclass

**Field Hint**:
What a Component Descriptor says about a field beyond its kind: a unit, enum or flag names, a colour, a Symbol.

**Contract File**:
A generated JSON file (`.luna-cache/contracts/<module>.json`) holding a Module's Component Descriptors, its Capabilities' descriptors and the path of its docs directory, so files are checked, and docs found, while the Module is not loaded.

**Feature Tag**:
A name (`web`, `release`, a custom one) whose `when` sub-tables apply only while it is active (the one naming more tags wins); an App's active set is the built-in ones plus those its Project adds.

**Project**:
The Luna File `luna.toml` describing a game: its Modules (its own ones with their manifest and the form each takes per build), its module directories, its main Scene, Singleton settings and Importer defaults; its directory is the project root every Asset path is relative to.
_Avoid_: Game config, manifest (for this)

**Package**:
A Luna File (`<name>.package.toml`, named by its file) describing one build: platform, profile, Feature Tags, what to include and the Importer defaults.
_Avoid_: Export preset

**Pack**:
The `.lpk` file a Package cooks: binary Scenes of Assets by Asset Id and path, raw files by path, and the Project, Module manifests and Operations as JSON by path, which the runtime mounts.
_Avoid_: Bundle, archive

**Tag**:
A Symbol with a dotted name attached to an Entity through its tag set, for frequently changing gameplay labels.
_Avoid_: Group, marker (for this; a zero-sized Component is a marker)

**State Machine**:
A Component naming an Entity's current state as a Symbol, driven by transition data on a definition Entity.
_Avoid_: FSM object, coroutine

**Determinism Class**:
What a Module promises about repeating its results: none, the same for any thread count, or the same across platforms.

## Agent access

**Capability**:
A named, schema-described operation a Module exposes to agents, invoked with JSON arguments.
_Avoid_: Tool (reserved for the four MCP tools), command, endpoint

**Capability Catalog**:
The set of Capabilities currently registered by enabled Modules.

**MCP Bridge**:
The native process that speaks MCP to the agent and forwards Capability invocations to a running engine.

**Engine Link**:
The WebSocket connection a running engine opens to the MCP Bridge; the Bridge fetches the Capability Catalog and invokes Capabilities over it.

**Doc Entry**:
One structured description of a code id (a Capability, Component, Event Channel, Singleton, API Table entry, host or C function), or an Operation. A Capability's and a Singleton's are generated from their declarations. Every other one is a Markdown file in its Module's docs directory, joined with the structure its declaration says. Served by the engine for its Module, and while the Module is not loaded, from the docs directory its Contract File names.
_Avoid_: Doc section (the markdown design docs are for people)

**Operation**:
A Doc Entry that guides a task, written as a Markdown file in its Module's `docs/` with TOML front matter: its goal, the steps, the entries it uses and an example.
_Avoid_: Recipe, tutorial

**Translation**:
A Doc Entry's text in a language other than English, an entry of its docs directory's Translation Table and never in code, with the hash of the English it was made from. Where it leaves a field out, the reader gets the English.
_Avoid_: Localization (that is a game's text for its players), translation file, locale file

**Translation Table**:
One docs directory's Translations into one Language, a file per Language holding an entry per Doc Entry id; not an Asset.
_Avoid_: Translation file, catalog, String Table (that holds a game's Messages)

**Stale Translation**:
A Translation, or a Message in a Language other than English, whose English has changed since it was made: still served, marked as stale, and reported until someone updates it.
_Avoid_: Outdated translation, fuzzy entry

## Rendering

**RHI**:
The engine's graphics API over the Vulkan and WebGPU backends.

**Backend**:
One implementation of the RHI (null, WebGPU, Vulkan) behind the `Backend` trait.
_Avoid_: Driver, API (for an implementation)

**Handle**:
A Copy 64-bit id (slot index + generation) naming a GPU object owned by the Backend.
_Avoid_: Resource id, pointer

**Command List**:
The recorded, backend-agnostic sequence of GPU commands handed to the Backend at submit.
_Avoid_: Command buffer (the backend-native object)

**Capabilities**:
The features and limits a device negotiated with its adapter, which upper layers branch on.
_Avoid_: Caps (in prose), feature set

**Render Graph**:
A per-frame description of passes and the resources they read and write, from which order and synchronization are derived.

**Render Slot**:
A named point in the renderer's frame where passes other Modules describe as data run (`simulate`, `post_process`, `overlay`, `ui`).
_Avoid_: Injection point, hook

**Pass**:
One node of the Render Graph: a render, compute or transfer step that declares its resource accesses and records commands.
_Avoid_: Node, job

**Transient Resource**:
A buffer or texture the Render Graph allocates for one frame from a pool; its contents start undefined.

**Imported Resource**:
A buffer or texture that outlives the frame (swapchain image, GPU scene buffers), handed to the Render Graph with its initial and final states.
_Avoid_: External resource, persistent resource

**Cluster**:
A small patch of up to 128 triangles, the unit of culling and LOD selection in virtual geometry.
_Avoid_: Meshlet (except when quoting other engines)

**Cluster Group**:
A set of adjacent Clusters simplified together to produce the next coarser LOD level.

**Visibility Buffer**:
A screen-sized 32-bit target holding the visible cluster and triangle per pixel, resolved into material data later.

**Dynamic Mesh**:
A triangle mesh whose vertices change every frame (a soft body): an entity with a `DynamicMesh` component and vertex and index blobs, drawn into the G-buffer with the cluster geometry. It casts shadows into the cascades and the atlas tiles and writes its own motion from last frame's vertices. Its material's blend holds: a cutout one is kept or dropped whole, and one that blends or adds is drawn by the forward pass instead, ordered among the see-through triangles as a whole by its middle, casting no shadow.

**Setting Group**:
One component of a view's look parameters: `BloomSettings`, `ExposureSettings`, `ToneMappingSettings`, `ColorGradingSettings`, `CameraArtifactsSettings`, `DepthOfFieldSettings`, `MotionBlurSettings`, `AntialiasingSettings`, `AmbientOcclusionSettings` or `ReflectionSettings`. Each setting `x` has a bool `override_x` beside it, so a holder changes only what it means to change. On the `luna.renderer` singleton the groups are the project's look and the overrides are ignored; on a volume entity a group is that volume's contribution. The sky, the fog, a light's shadow and the renderer's own switches (`RenderSettings`) are not in any group, and no volume blends them.
_Avoid_: Post FX settings block, override mask, post-process material, effects list

**Override**:
The `override_<setting>` bool of a Setting Group on a volume: true blends that setting into the views the volume reaches, false leaves it as it was. Written and stored by its name, like any field.
_Avoid_: Override bit, mask

**Post FX Volume**:
An entity with a box and a blend weight whose Setting Groups blend into every view whose eye stands inside the box or within its blend radius, in priority order: the way art direction reaches a camera.
_Avoid_: Zone, trigger (for the effect)

**Grading Table**:
A colour lookup table an image editor makes, stored as an ordinary `Texture`: N slices of N x N side by side, red across a slice, green down it and blue from slice to slice, indexed by and holding colours encoded for the screen. The tone map looks each tone-mapped colour up in it and mixes the result in by `grading_lut_weight`; a volume replaces the table and blends the weight.
_Avoid_: 3D LUT (it is a 2D strip), colour cube

**Screen-Space Reflection**:
What a shiny surface shows of the scene, found by marching its reflected view ray through the depth buffer and sampling the lit image at the crossing. It replaces the surface's Environment Specular by how confident the hit is, which falls to nothing at `reflection_distance` and towards `reflection_roughness`; where it finds nothing the environment stays. Cannot show what is off screen or behind the camera.
_Avoid_: Mirror (that is the exact case), env map

**Temporal Anti-Aliasing**:
`antialiasing` mode 2: each frame's projection is turned by a fraction of a pixel, and the frame is blended with the previous one after reprojecting it with the motion vectors, so eight jittered samples average into one image. The history is the target's size: a frame drawn at a smaller Render Scale is scaled up as it is resolved, its jittered samples falling in other texels of the history from frame to frame, so the history holds detail finer than one frame's pixels. The history is clamped to the new frame's neighbourhood, so it never smears a ghost behind a silhouette, and it loses its weight as a pixel's motion in one frame grows from a fiftieth to a fifth of the view's height, so a pan keeps it.
_Avoid_: TAA pass (it is a mode), accumulation buffer

**Motion Blur**:
A smear along each pixel's motion vector, nine weighted taps in the HDR image after depth of field: the motion per second of the scene's clock times the shutter time `motion_blur` in seconds, so its length does not follow the frame rate, up to `motion_blur_max` of the frame's height. Taps whose surface is nearer than the pixel's own are skipped, so a moving foreground does not drag the background over itself.
_Avoid_: Camera blur, trail

**Motion Vector**:
Where a pixel's surface was in the previous frame, as `current_ndc - previous_ndc`: the texture a temporal effect reprojects its history with. Written by one compute pass from the visibility buffer, the depth buffer and the instances' previous transforms, then over their own pixels by the dynamic meshes from their vertices of the frame before and by the strands from their positions and transform of the frame before; a sky pixel is a point infinitely far, which moves when the camera turns.
_Avoid_: Velocity buffer (in prose), optical flow

**Ambient Occlusion**:
How much of the hemisphere above an opaque surface nearby geometry leaves open, estimated once a view per pixel from the depth buffer and the normals within `ao_radius` (held to a tenth of the frame's height, and fading out where it spans under 2% of it), filtered over each surface into a one-channel target that the lighting pass reads; geometry further in front of the surface than that radius does not count. It multiplies indirect light only, so it can never darken a surface the sun reaches, and a see-through surface takes none: the depth it is found in holds only the opaque surfaces.
_Avoid_: Contact shadow (a light's shadow at small scale, found by a short ray towards the light through the depth buffer; this renderer has none, and occlusion never dims direct light), SSAO (the technique, not the term)

**Indirect Light**:
What a lit surface receives from the rest of the scene rather than from a light, at the radiance the Sky is drawn with: the share the surface scatters, `indirect`, which mixes the prefiltered sky's irradiance in the surface's own direction with a ground bounce of the sky and is the one function the lighting pass, the forward pass and the strands all call, and in the lighting and forward passes the share it reflects, the Environment Specular. A probe the surface stands in replaces the sky in both by how much of the probe there is (not for strands, which take the sky), and ambient occlusion multiplies both.
_Avoid_: Ambient (it is a colour and a direction now), GI term

**Sun**:
The one directional light a frame's sky, fog and lens flare follow: the brightest directional light, whatever its shadow settings, and of two as bright the one with the lower entity id. The cascades are drawn from the sun alone, while it casts a shadow (its `cast_shadows` on and its `shadow_strength` above 0); a sun that casts none leaves the frame without cascades, and no other directional light casts in its place.
_Avoid_: First directional light, main light
**Environment Specular**:
What a surface reflects of its environment, in the lighting pass for every opaque surface and in the forward pass for every lit see-through one: the sky along its mirror direction, blurred by its roughness from the Prefiltered Sky, or the probe it stands in, weighted by the share of the environment its BRDF reflects (an analytic fit, so a metal reflects in its own colour). The light it reflects is not also scattered. Screen-Space Reflection replaces it where it finds something on screen.
_Avoid_: Reflection fallback (it is not what a missed ray falls back to; it is there first), IBL, specular ambient

**Directional Shadow Map**:
The depth what can shadow a view casts from the sun, drawn once per cascade and tested in the lighting pass, so a surface the light cannot reach is lit only by the rest of the frame. Its casters are culled from the sun's own view, once a frame for each camera view and only in a frame that redraws the maps, so a caster outside the frame, facing away from the eye or hidden behind another surface casts too; the maps are kept while nothing they were drawn from changes, a camera moving inside a texel of the nearest cascade included. Dynamic meshes, strands and the debug overlay's casters, which are in no cluster list, are drawn into it after the cluster casters. Its settings are the sun's own fields: the shadow fades out over the last `shadow_fade` of `shadow_distance` and ends there, and there is none while `cast_shadows` is off or `shadow_strength` is 0.
_Avoid_: Shadow atlas (the cascade maps are each view's own, one per cascade; the Shadow Atlas is the local lights')

**Shadow Atlas**:
One depth texture the renderer owns and every view reads, cut into tiles of equal size, each holding one view of one local light's shadow: a spot takes one, and a point light six, one face down each axis, as a block of three by two. A spot or point light that casts and that a view sees holds its tiles while it ranks among the budget's lights by how large its reach looks from the nearest view, and keeps the same tiles, so what is drawn there is kept between frames and drawn again only when its light or the geometry changed. The casters left out are counted.
_Avoid_: Shadow pool, spot shadow map (there is no map per light; a light holds a tile)

**Cascade**:
One of the slices of the sun's `shadow_distance` the directional shadow map is drawn for, four by default (`RenderSettings::shadow_cascades`), each ending at half of where the next one ends, so four end at an eighth, a quarter, a half and all of it, each with its own transform so the near ones get the resolution the far ones cannot. A cascade's map is fitted to a sphere around its slice of the view and moves a whole texel at a time, so its texels lie still on the world while the camera moves and turns. A surface takes the first cascade that reaches it and fades into the next over `shadow_blend` of that cascade's own range, so the boundary between two cascades is a fade and not a line.
_Avoid_: Shadow level, shadow stage

**Decal**:
A box in the world that paints a Material onto the opaque surfaces inside it, drawn into the G-buffer by a pass of its own after the surfaces and before the lighting, so the paint lands before the light and the decal takes the scene's shading rather than ignoring it. Its channels say what it writes (albedo, normal, roughness and metalness, emission, which adds light), its order where it lands among overlapping decals, and a receiver opts out with `NoDecals`.
_Avoid_: Stamp, projector (the term is Decal; it does project, along its box's own axis, and is tested per pixel), deferred texture

**Probe**:
A sphere or a box that captures the scene around it from its centre, one face a frame, so the reflection and the indirect light of a surface inside it are taken from it rather than from the sky. A reflection is read where the reflected ray leaves its volume, so a box that fits a room shows each wall where it is; the band over which it fades into a neighbour, its intensity and when it is captured again are its own. Until its capture lands, and while every capture slot is taken, it shows its colour stand-in.
_Avoid_: Reflection capture, envmap, IBL probe

**Fog**:
The scene's one height fog, a component whose density thins exponentially above a height of its own, and which every view's rays pass through on their way to the sky, an opaque surface, a see-through one or a strand alike, all fogged by one function. Its light is its own colour plus the sun and the lamps scattered towards the eye, each where it reaches the air the ray crosses.
_Avoid_: Distance fog (the fog is also a height fog), volumetric fog (that is a froxel volume, which is not built), atmosphere (the sky's own scattering)

**Sky**:
The scene's `Sky` component, what is drawn where no surface is: a horizon-to-zenith gradient, an atmosphere scattering the Sun's light, the Sun's disc and a drifting cloud layer. One per scene, the lowest entity's; a scene with none has the default one. It lights every surface at the radiance it is drawn with, through the Prefiltered Sky, which holds all of it but the disc.
_Avoid_: Skybox, sky light, environment map

**Prefiltered Sky**:
The sky rendered into six cube faces with a mip chain, each mip the sky averaged over a lobe that widens until the last is the irradiance over pi.
Indirect light reads that last mip around the surface's own normal, and the Environment Specular reads it along the mirror direction at the place along the chain the roughness stands for, mixed from the two mips around that place.
_Avoid_: Skybox, env cubemap, specular probe

**Blend**:
How a material's surface covers what is behind it, a named value on the material: opaque, drawn whole whatever its alpha; cutout, each fragment drawn whole or dropped by the material's alpha cutoff; blend, laid over what is behind by its alpha, in depth order; add, its light times its alpha added to what is behind, which it never darkens. Nothing else makes a surface see-through: no alpha, in a colour or in an image, chooses it.
_Avoid_: Alpha mode (glTF's name, which the importer maps to it), transparency (the ordering and blending of what blends)

**Shading**:
How light reaches a material's surface, a named value on the material that holds for any blend: lit, by the sun under its shadow, the point and spot lights and the sky; unlit, showing exactly its base colour and emission and nothing the scene contributes; transmitting, lit, and every light also arriving through the surface from its far side, under that side's shadow.
_Avoid_: Translucency, lighting mode, glass mode

**Render Scale**:
The fraction of the target's own size a view is drawn at. Under temporal antialiasing the temporal resolve scales the frame back up into its history, which is the target's size, and the passes after it work at that size; otherwise a filter pass after the tonemap, antialiasing and the debug overlay does, and every pass that reads its sources by pixel index runs at the smaller size, so that pass is the one place the two sizes meet.
_Avoid_: Resolution scaling, upscale factor

**Eye Adaptation**:
The shift in exposure a view applies because its luminance differs from the value it is settling towards, measured on the GPU as the mean log luminance of that view's own frame and eased towards over time; each view (the main one, and every camera with a target) keeps its own, and only its first measurement is taken whole. It multiplies the scene before the bloom threshold, apart from the artist's `exposure`, which multiplies after the bloom is added, and `auto_exposure` is how much of it a view takes.
_Avoid_: Auto exposure (Flax's name for the same thing; the engine says eye adaptation), tonemap exposure

**Bloom**:
The light that spreads past an edge because the frame's brightest pixels are blurred into it, added between the post-process slot and the tonemap. Its threshold is a level of the scene as the adapted eye sees it, not of the display and not of the scene's raw light, so a scene the eye has adapted to blooms the same however bright it is.
_Avoid_: Glow, glare

**Post FX**:
The settings one view renders with (`PostFx`, one of each Setting Group): the singleton's groups folded with every volume that reaches that view's eye, computed per view each frame. Every effect reads it and never the volumes.
_Avoid_: Settings stack (in prose), post FX block

## Resources

**Runtime Resource**:
A runtime form the engine derives from authored data or code — a GPU texture, parsed geometry, a decoded video frame — as opposed to the Asset it came from.
_Avoid_: Asset (for a runtime form), loaded asset

**Resource Cache**:
A bounded map from a key to a Runtime Resource, with references, least-recently-used order, a byte budget and idle eviction; its entries are not Registry data.
_Avoid_: Asset cache, pool, allocator

**VRAM Cache**:
The one Resource Cache per Registry that accounts what every Consumer holds on the GPU under one budget and one least-recently-used order; it holds keys and bytes, and each Consumer keeps and frees its own GPU objects.
_Avoid_: Texture cache, the renderer's cache

**Consumer**:
A module's use of the VRAM Cache, named in every key it holds (`luna-renderer.textures`, `luna-ui.textures`, a script's name); a sweep hands each Consumer back its own evicted entries to free.
_Avoid_: Owner, client

**Resource Reference**:
`luna_resource::ResourceRef`, a slot index and generation naming a Resource Cache entry; a stale reference fails instead of reaching reused data.
_Avoid_: Handle, pointer, id (for a resource)

**Pin**:
A reference a consumer holds while it uses a Runtime Resource; a pinned entry is never evicted. The renderer pins a material texture in the frames that draw it, not while a material names it, and a UI texture in the frames whose UI batches sample it.
_Avoid_: Lock, retain, lease

**Idle Eviction**:
Removing an unpinned Resource Cache entry that nothing used for the cache's idle time, on top of the least-recently-used eviction a byte budget causes. For a material texture, used means drawn.
_Avoid_: Timeout, expiry, garbage collection

**Cache Budget**:
The bytes a Resource Cache may hold before it evicts least recently used unpinned entries; 0 means no limit.
_Avoid_: Limit, quota, capacity

**Asset Residency**:
Whether an Asset's payload, the Blobs its import put on its tree, is in the Registry. An import nothing uses lets its payload go after an idle time or under a RAM budget and reads it back from the Pack or the Import Cache when it is used again: a load or a spawned tree that reaches it at once, a field pointed at it within `reload_mb` a frame. Scenes, Prefabs and data Assets stay loaded.
_Avoid_: Streaming, asset cache, loaded/unloaded (for an entity's existence)

**Stub**:
An Asset whose payload was dropped: its Entities, rows and the Blobs code wrote on it stay, `Asset.state` is `UNLOADED`, and everything that named it still names it, so a reload writes the payload back into the same Entities.
_Avoid_: Placeholder (for the Asset; a placeholder is what a consumer shows meanwhile), proxy, null asset

**Warm Asset**:
A resident Asset that the last mark found nothing using; it stays for the idle time unless the RAM budget needs its bytes first, and costs nothing when it comes back.
_Avoid_: Cached asset, warm cache

**Mark**:
The pass on the sweep interval that finds the Assets in use: from every live Entity outside an Asset's tree (an Entity holding `Asset` and its descendants) through Entity fields and declared entity-list Blobs, and from a reached Asset through its own fields; an Asset whose tree holds a declared holding Blob is in use too. A hold is any Entity whose field names the Asset (`luna-scene::Preload`).
_Avoid_: Reference count, garbage collection

## Physics

**Body**:
A simulated object of the physics world: shape, motion type (static, kinematic, dynamic), pose and velocities. An entity gets a rigid one through a `RigidBody` component; soft bodies, ragdoll parts and characters are bodies too, made by the `luna.physics` module for their own entities.
_Avoid_: Collider, actor

**Soft Body**:
A Body made of vertices held together by constraints (cloth, rope, pressurized volumes), simulated with XPBD.
_Avoid_: Deformable, cloth body

**Groom**:
The hair of one entity: guide strands simulated on the GPU by `luna.physics_hair` and the render strands that follow them.
_Avoid_: Hair system, hair asset

**Strand**:
One hair: a chain of vertices from a root on the scalp. The renderer draws strands as camera-facing ribbons straight from GPU buffers named by a `StrandSet` entity.

**Fixed Step**:
One run of the `Fixed` stage, advancing gameplay simulation and physics by a constant duration (default 1/60 s); a frame runs as many as its time adds up to.
_Avoid_: Tick, physics frame

**Ragdoll**:
A body per skeleton joint, held together by constraints, that can be posed, follow an animation through kinematics or constraint motors, or go limp.
_Avoid_: Rig

**Saved State**:
What the simulation changes (poses, velocities, sleep timers, cached contacts, constraint impulses, gravity) recorded as bytes, so a world with the same bodies and constraints can roll back to it and repeat the run bit for bit. Settings, shapes and the set of bodies are not part of it.
_Avoid_: Savegame, checkpoint

## Platform

**Input Event**:
One thing the user did (a key, typed text, an IME composition step, a pointer, touch or gamepad change), in the order it happened; each one is a record of the `InputEvent` channel, next to the held state in the input singletons (`KeyboardState`, `PointerState`, `GamepadState`).
_Avoid_: Message, signal

**Input Action**:
A named intent (`ui_accept`, `jump`) with bindings to keys, mouse buttons and gamepad inputs and a deadzone, pressed while any binding is held; an `Action` entity, grouped with others under an Action Set.
_Avoid_: Shortcut (when meaning the action), keybinding

**Action Set**:
An `ActionSet` entity whose children are Input Actions (`ui`, `gameplay`); a disabled set presses none of them.

**Step Input**:
An Input Action's state for one fixed step: held state and the presses and releases since the previous step, so each press reaches exactly one step.

**Binding**:
One input of an Input Action, written as text: `cmd+shift+z`, `code:KeyW`, `mouse:Left`, `pad:south`, `pad:left_x-`.

**Command Modifier**:
The shortcut modifier of the platform: Meta (Command) on Apple systems, Ctrl elsewhere.
_Avoid_: Cmd-or-Ctrl

**Platform Services**:
What the OS or browser offers a UI beyond the window: clipboard (text and pictures), cursor shape and per-shape pictures, IME with surrounding text, virtual keyboard, opening URIs, dropped files, plus a queue for injected input. Headless they live in memory.
_Avoid_: Display server

**Preedit**:
The text an IME is still composing, drawn at the caret until it is committed or cancelled.
_Avoid_: Composition string, marked text

**Text Bridge**:
The hidden `<textarea>` the browser build focuses while a text field wants text, so IME composition, mobile keyboards and paste events reach the engine.

## UI

**UI Node**:
An Entity that is part of a UI tree: it has a parent, ordered children and a rect.
_Avoid_: Control (except when quoting Godot), element, view

**UI Root**:
The top of one UI tree drawn to one target: the screen, an embedded Window, an offscreen texture or a world-space panel.
_Avoid_: Canvas, viewport (except when quoting Godot)

**Widget**:
A UI Node with the Components of a Widget Kind, such as a button or a tree view.
_Avoid_: Control, gadget

**Widget Kind**:
A named bundle of Components (and the Systems keyed by them) that makes a UI Node behave as one kind of Widget, defined by an Entity whose Components are the bundle's starting values.
_Avoid_: Widget class, widget type

**Part**:
A UI Node that belongs to another Widget's inside (the scroll bars of a scroll container), not arranged by its parent but reachable and styleable.
_Avoid_: Internal child, sub-control

**Placement**:
How a UI Node positions itself in its parent: anchors, offsets, grow direction, size flags, stretch ratio, minimum and maximum size.
_Avoid_: Layout params, constraints

**Arranger**:
The Component that makes a UI Node lay out its children by one fixed algorithm (box, grid, flow, split, …).
_Avoid_: Container (except when quoting Godot), layout manager

**Window**:
A UI Root drawn as an overlay above the screen and other Windows: a dialog, popup, menu or tooltip. Always embedded in the engine's surface.
_Avoid_: Subwindow, native window

**Popup**:
A Window that closes itself when the user cancels or interacts outside it.

**Focus Owner**:
The UI Node that receives key events in a Window.
_Avoid_: Active widget, key focus

**Hover Chain**:
The UI Node under the pointer and the ancestors that count as hovered with it.

**Pointer Capture**:
The UI Node that keeps receiving a pointer's events from a press until the last button is released.
_Avoid_: Mouse focus, grab

**Mouse Filter**:
A UI Node's rule for pointer events: stop them, pass them on to its parent, or ignore them.

**Unhandled Input**:
An Input Event no UI Node handled, passed on to the game in the `luna-ui::UnhandledInput` channel.

**Shortcut**:
An Entity holding key chords that trigger a Widget wherever the Focus Owner allows it.

**Drag Payload**:
The typed data a drag carries from its source to a drop target.

**Preview Layer**:
The screen root above every other root that shows a drag's preview node and never takes input.

**Theme**:
An Entity holding styling items (colours, constants, fonts, font sizes, icons, Style Boxes) keyed by Theme Type and item name.
_Avoid_: Skin, stylesheet

**Theme Type**:
The name a Widget's styling items are looked up under (`Button`), with a chain of more general types behind it.

**Variation**:
A Theme Type declared as a variant of another, used by Widgets that want a different look of the same kind (`FlatButton`).

**Style Box**:
An Entity describing a styled rectangle (flat with corners, borders and shadow; nine-patch texture; line; empty) and its content margins.
_Avoid_: Panel style, border image

**UI Primitive**:
One fixed-size drawing instance (box, glyph, image, triangle, …) in the UI's GPU pool.
_Avoid_: Draw command, quad

**Glyph Atlas**:
A texture page holding rasterized glyphs (coverage, colour or MSDF) that text is drawn from.
_Avoid_: Font texture, glyph cache

## Localization

**Localization**:
Making a game's player-visible text, numbers, fonts and pictures with baked text follow the player's Language.
_Avoid_: i18n (the module's name only), internationalization, translation (a Doc Entry's text in another language)

**Language**:
One of the languages a game ships, named by a BCP 47 tag (`en`, `zh-CN`); English is always one and comes first.
_Avoid_: Locale, culture, POSIX names (`zh_CN`)

**Active Language**:
The Language a running game shows its text in: the player's own when the game has it, else English, until the game, the player or an agent changes it.
_Avoid_: Current locale

**String Table**:
One Language's Messages for a project or a Module, a file per Language; not an Asset.
_Avoid_: Catalog, translation file, locale file

**Message**:
A piece of player-visible text named by a Message Id, with named placeholders and, when it counts something, one form per plural category.
_Avoid_: String, label text, translation

**Message Id**:
The dotted name code and UI use for a Message (`ui.dialog.ok`) instead of its text; a Module's start with its own prefix.
_Avoid_: Translation key, source string

**Fallback Chain**:
The Languages a lookup tries in order: the one asked for, its more general forms that the game ships, then English. Traditional Chinese never falls back to Simplified.
_Avoid_: Locale fallback

**Text Binding**:
A UI element's link to a Message and its arguments, so what it shows, its tooltip and its accessibility name follow the Active Language.
_Avoid_: Auto-translate, localized string

**Pseudo-locale**:
The built-in Language `en-XA`: English accented, lengthened and bracketed, to show where layouts break before any translation exists.
_Avoid_: Fake language, test locale

**Language Font**:
A font a project names for a Language or a script, held while the game runs and cut to the packed text's characters unless the project keeps it whole.
_Avoid_: Locale font

**Asset Remap**:
A Language's replacement of one Asset by another (a title picture with baked text), shown while that Language is active without changing what names the Asset.
_Avoid_: Localized asset, locale variant
