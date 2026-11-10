# Asset text formats and import pipelines: capability inventory

Research for issue #191 (map #190, requirement R13). It lists what Godot's text formats and import pipeline can express, and what Unity, Unreal, Bevy, O3DE and Defold add. Each item is mapped to luna as **built** (exists today), **designed** (a section of [`docs/design/assets.md`](../design/assets.md), "D §n") or **out** (out of scope, with the reason).

The human fixed four things before this research: a sectioned format (a `[kind attrs]` header, then `field = value` lines), asset ids shorter than a GUID that survive moves, one format for every pre-packaging file, and Godot-like conversion (source plus import description is authoritative, the result is a regenerable cache, parts can be extracted). Godot is the reference for **capabilities only**. None of its names, layout or value constructors are reused.

Notes: researched 2026-11-09 against Godot 4.7 ("stable" docs), Unity 6, Unreal 5.7, Bevy 0.20, O3DE and Defold. Facts come from the official docs at the URLs given. **[src]** marks a fact read in Godot's engine source on GitHub because the docs are silent. "Unconfirmed" marks a claim no primary source confirmed. The numbers in §4 come from the prototype in `research/asset-text/`.

---

## TL;DR

- Godot's text formats and import pipeline let a project express nine things: files that reference each other by id and path, embedded and external sub-resources, scene instances with property overrides, inherited scenes, per-file import settings with presets and project defaults, importer versions as cache keys, extraction of imported parts into files, per-feature (platform) overrides, and export presets that pack only what ships. luna's format covers all nine, mapped onto entities, components, blobs, symbols, modules, API tables and snapshots (D §0).
- From the other engines, luna also takes three things: Unity's removed components and removed children in prefab instances, which Godot cannot express; O3DE's and Bevy's dependency-aware cache keys; and Unreal's and Unity's "the importer's output is a set of named parts with stable ids".
- Out of scope: signal connections and node groups (luna has no observers; channels and tags are data), resource-local-to-scene (prefab instances already copy rows), per-locale remaps, encryption, editor import plugins with UI, and post-import scripts. Script modules can transform an import with ordinary World edits, and the import description's part sections cover the common cases.
- Measured: the demo scene is 48,092 bytes of JSON and 15,350 bytes in the new format. The prototype parses it in 84 µs against serde_json's 142 µs for the JSON, and a 9,901-entity scene in 8.3 ms against 15.7 ms. Text can therefore load directly in development, and packs are needed only for shipping (§4).
- Asset ids: 10 characters of lower-case Crockford base 32, i.e. 50 random bits. That is 2^50 values, so an id fits a JavaScript number exactly, like every entity id. The chance of any collision among 100,000 assets is 4.4 × 10⁻⁶. Collisions can only arise when id sets made apart are merged, and they are detected and repaired (§4.2).

---

## 1. Godot

### 1.1 Text scenes and resources

| # | Capability | Godot | luna |
|---|---|---|---|
| G1 | File header with kind and format version | `[gd_scene format=3 uid=…]`, `[gd_resource type=… format=3]`; format 4 written only when a file needs it ([tscn](https://docs.godotengine.org/en/stable/engine_details/file_formats/tscn.html); **[src]** [resource_format_text.cpp](https://raw.githubusercontent.com/godotengine/godot/master/scene/resources/resource_format_text.cpp)) | **designed**: the first section names the kind; `format=` is written only from version 2 on, so every file today has none (D §2.5) |
| G2 | Load-step counts | `load_steps`, deprecated and ignored since 4.6 (tscn page) | **out**: a count that only helps a progress bar and goes stale. |
| G3 | External resources referenced by id, embedded sub-resources | `ext_resource` (type, uid, path, id) and `sub_resource` (type, id), referenced by a file-local id string (tscn page) | **designed**: no reference table. A reference to another file is written inline as `@path#id`. An embedded sub-resource is an entity of the file, referenced as `&name`. A part of another file is `@path#id:part` (D §5.2). In luna every resource is an entity, so a component field names it directly. |
| G4 | Stale path with a valid uid | a known uid wins over the stored path, and an unknown uid falls back to the path with a warning **[src]** | **designed**: same rule. The id wins, the path is a hint that resolves an unknown or duplicated id, and the writer rewrites stale hints (D §5.4) |
| G5 | Node tree with parent paths and order | `[node name= type= parent="Arm/Hand"]`, `index=` (tscn page) | **designed**: `[entity name parent=…]`. Order is file order, which is the World's sibling order. Hierarchy is core data (paradigm §6) |
| G6 | Instancing a scene with property overrides | `instance=ExtResource(…)`, with body properties as overrides (key confirmed; override semantics unconfirmed in the docs) | **designed**: `[entity crate from=@prefabs/crate.luna#id]`, whose lines override the instance root (D §6.1) |
| G7 | Editing nodes inside an instance | `[editable path="…"]` sections **[src]**, `Node.set_editable_instance` ([Node](https://docs.godotengine.org/en/stable/classes/class_node.html)) | **designed**: `[entity crate/lid]` addresses a part of an instance by name path, and needs no switch to make it editable (D §6.1) |
| G8 | Inherited scenes | can add nodes, cannot remove inherited nodes or edit sub-resources ([import configuration](https://docs.godotengine.org/en/stable/tutorials/assets_pipeline/importing_3d_scenes/import_configuration.html)) | **designed**: `from=` on a file's header makes the whole file a variant. Parts can be removed (`[remove path]`, `-Component`), which Godot cannot do (D §6.3) |
| G9 | Signal connections | `[connection signal= from= to= method=]` **[src]** | **out**: luna has no observers across modules (paradigm rule 6, ADR 0005). A reaction is a system reading a channel, so a scene holds no wiring. |
| G10 | Groups | `groups=[…]` on nodes (tscn page) | **built**: tags are symbols in `luna-logic::Tags` (paradigm §12.3), written as a component field like any other |
| G11 | Unique names in owner (`%Name`) | node property `unique_name_in_owner`; its .tscn form is unconfirmed | **designed**: every entity of a file has a unique local name (`&name`), kept at runtime as `luna-scene::Name` (D §5.3) |
| G12 | Typed value constructors | `Vector3(…)`, `Color(…)`, `NodePath(…)`, `PackedByteArray(…)`, `Transform3D(…)` (tscn page) | **designed**, without constructors: a value's type comes from the field's descriptor. Numbers carry units (`5kg`, `90deg`). Fixed arrays are tuples, colours `#rrggbb`, enums and flags names, symbols words, bytes `base64"…"` (D §2.3) |
| G13 | Metadata on objects | `metadata/…` (serialization unconfirmed) | **out**: arbitrary key-value data on an entity has no descriptor. Data a game needs goes in a component it registers. |

### 1.2 Unique ids

| # | Capability | Godot | luna |
|---|---|---|---|
| G14 | Ids that survive moves and renames | 63 random bits, regenerated until unused ([ResourceUID](https://docs.godotengine.org/en/stable/classes/class_resourceuid.html), **[src]** [resource_uid.cpp](https://raw.githubusercontent.com/godotengine/godot/master/core/io/resource_uid.cpp)) | **designed**: 50 random bits, regenerated until unused in the project (D §5.1) |
| G15 | Text form | `uid://` plus base 34 (`a`–`y`, `0`–`8`), least significant digit first, variable length, about 13 characters **[src]** | **designed**: 10 characters of lower-case Crockford base 32 (no `i l o u`), fixed length, most significant digit first. It needs no prefix because it sits after `#` in a reference (D §5.1) |
| G16 | Where ids live | in the header of text resources, in `.import` files, and in `.uid` sidecars for scripts and shaders since 4.4 ([UID changes in 4.4](https://godotengine.org/article/uid-changes-coming-to-godot-4-4/)) | **designed**: in the header of every addressable `.luna` file, and in the import description beside each source file. Script sources are module code, not assets, and need no id (D §5.1) |
| G17 | Id cache | `uid_cache.bin` in `.godot/`, filtered on export **[src]** | **designed**: the index in the import cache, rebuilt from a scan. Packs carry their own index of ids and paths (D §7.4, §9.2) |
| G18 | Collisions | `add_id` on a used id logs an error and keeps the first mapping **[src]** | **designed**: duplicates found by a scan are resolved by path order. The other file gets a new id, and references whose path hint names it are rewritten (D §5.5) |
| G19 | Stable id derived from path and content | `create_id_for_path` hashes project name, path and md5 **[src]** | **out**: a path-derived id breaks on a move, which is the problem luna's path-hash GUIDs have today (paradigm §11.3 "shortcut"). |

### 1.3 Import

| # | Capability | Godot | luna |
|---|---|---|---|
| G20 | Sidecar import description, committed | `<file>.import` with `[remap]`, `[deps]`, `[params]` ([import process](https://docs.godotengine.org/en/stable/tutorials/assets_pipeline/import_process.html); **[src]** [editor_file_system.cpp](https://raw.githubusercontent.com/godotengine/godot/master/editor/file_system/editor_file_system.cpp)) | **designed**: `<file>.luna` of kind `import`. It holds the id, the importer, an optional preset, settings, and part sections. Cache data (hashes, outputs) stays out of it, so the committed file changes only when a person changes it (D §4.2) |
| G21 | Imported output as a regenerable cache | `.godot/imported/<name>-<hash>.<ext>` plus `.md5` (import process page) | **designed**: `.luna-cache/imports/<id>.scene`, the binary scene (snapshot) of the import's entities, with its key in a header (D §7.4) |
| G22 | Reimport triggers | source or destination md5, missing outputs, importer version (`get_format_version`), invalid settings, a moved file, global settings hash **[src]**; failures not retried automatically | **designed**: a key over the source hash, importer name and version, resolved settings and dependency hashes. A failed import is retried on the next request (as today) (D §7.4) |
| G23 | Presets and project defaults per importer | Import dock presets, Project Settings → Import Defaults (import process page) | **designed**: `[importer <name>]` sections in the project or package, `preset` files, and `preset=` on a description, applied in a fixed order (D §7.2) |
| G24 | Per-file importer choice, keep or skip | "Import As", `Keep File`, `Skip File`, ignored folders (import process page) | **designed**: `importer=` in the description. A file without a description and without a registered importer is not an asset. Packages include raw files by `include_paths`. `.luna-ignore` is out (a package's `exclude_paths` and the scan's skip of dot-directories suffice) (D §4.2, §4.8) |
| G25 | Importer plugins with options, presets, order, priority, version | `EditorImportPlugin` (`_get_import_options`, `_get_preset_count`, `_get_import_order`, `_get_priority`, `_get_format_version`, `_can_import_threaded`) ([EditorImportPlugin](https://docs.godotengine.org/en/stable/classes/class_editorimportplugin.html)) | **built** (registration by extension and version, `luna.assets.importer.v1`); **designed**: a settings component as the options, preset files, and dependency-ordered imports. Priority becomes "the description names its importer". Threaded import is out: importers write the World in the exclusive class (D §7.1) |
| G26 | Several outputs per source, extra generated files | `platform_variants`, `gen_files`, `append_import_external_resource` (EditorImportPlugin page) | **designed**: an import's output is a tree of named parts below the asset entity (D §7.3). Per-platform output comes from cooking with the package's tags (D §9.4). |
| G27 | Extracting parts of a 3D import into their own files | per-material "Use External" and "Save to File", Extract Materials (not overwritten by reimports), per-mesh and per-animation save to file ([advanced import settings](https://docs.godotengine.org/en/stable/tutorials/assets_pipeline/importing_3d_scenes/advanced_import_settings.html)) | **designed**: `[entity root/materials/x use=@file#id]` replaces a part with a file's entity. `asset.create` writes the file and the `use=` line (D §6.4) |
| G28 | Per-node import options (skip, generate physics, navmesh, occluder) | advanced import settings page | **designed**: `[entity root/…]` sections on parts hold ordinary component lines applied after every import, `[remove …]` drops parts, and `[entity name parent=root/…]` adds entities (a collision shape). Navmesh and occluders are out until luna has them (D §6.1, §7.3). |
| G29 | Post-import script | `_post_import(scene)`, track filter scripts (import configuration page) | **out**: an import description is data. A transformation the part sections cannot express is an importer setting, or a script module that edits the asset after it loads (ordinary World edits). |
| G30 | Importer `import_order` (dependencies first) | `_get_import_order` | **designed**: an importer's scan step lists the assets it needs, and those import first (D §7.7) |

### 1.4 Project, plugins and export

| # | Capability | Godot | luna |
|---|---|---|---|
| G31 | Project settings file with a version | INI-style `project.godot`, `config_version`, binary `project.binary` in exports **[src]** [project_settings.cpp](https://raw.githubusercontent.com/godotengine/godot/master/core/config/project_settings.cpp) | **designed**: `project.luna` of kind `project`. Settings are component values on module singletons (`[singleton luna.physics]`), because luna's settings are World data (paradigm §3.4) (D §4.4) |
| G32 | Feature-tag overrides | `key.feature = value`; built-in tags for platform, build and architecture, custom tags from export presets ([feature tags](https://docs.godotengine.org/en/stable/tutorials/export/feature_tags.html)) | **designed**: `[when web]` sections override the section before them, with built-in and package tags (D §4.9) |
| G33 | Local override file | `override.cfg` ([ProjectSettings](https://docs.godotengine.org/en/stable/classes/class_projectsettings.html)) | **out**: a developer's local settings are a package or an untracked project tag. A second override layer adds a precedence rule for little gain. |
| G34 | Autoloads | global scenes or scripts loaded at start ([autoload](https://docs.godotengine.org/en/stable/tutorials/scripting/singletons_autoload.html)) | **built**: modules and their singleton entities (paradigm §5.1). The project lists modules (D §4.4). |
| G35 | Input map in project settings | `input/<action>` dictionaries | **built** as World data (`Action`, `ActionSet` entities, paradigm §16.5). **designed**: an input map is a data asset of kind `input` (D §4.1) |
| G36 | Editor plugin descriptor | `plugin.cfg` ([making plugins](https://docs.godotengine.org/en/stable/tutorials/plugins/editor/making_plugins.html)) | **designed**: a module manifest of kind `module`. luna has one module contract for engine, game and third-party code (paradigm §2.3), so there is no separate plugin descriptor (D §4.5) |
| G37 | Native extension descriptor with per-platform libraries | `.gdextension`: `entry_symbol`, `compatibility_minimum`/`maximum`, `reloadable`, `[libraries]` and `[dependencies]` keyed by feature tags ([gdextension file](https://docs.godotengine.org/en/4.4/tutorials/scripting/gdextension/gdextension_file.html)) | **built**: the native module manifest (`abi`, `requires`, grants). **designed**: `[when]` sections select per-platform values, and the library is found beside the manifest by its stem as today (D §4.5) |
| G38 | Export presets: per-platform options, what to include, filters, custom tags | `export_presets.cfg` ([exporting projects](https://docs.godotengine.org/en/stable/tutorials/export/exporting_projects.html)) | **designed**: a `package` file per build. It names the platform, profile, tags, include and exclude paths, and the importer defaults for that build (D §4.8) |
| G39 | Secrets kept out of the committed preset | `.godot/export_credentials.cfg` | **out** until signing or encryption exists. |
| G40 | Packs, patches, mods | PCK or ZIP; `load_resource_pack` mounts a pack, and later packs replace same-path files ([PCKs](https://docs.godotengine.org/en/stable/tutorials/export/exporting_pcks.html)) | **designed**: `.lpk` packs indexed by id. Mounting several packs is allowed, and a later pack wins for the same id (D §9.2) |
| G41 | Imported outputs replace sources in exports; text converted to binary | `.import` rewritten without `[deps]`/`[params]`, `.remap` stubs, `convert_text_resources_to_binary` **[src]** [editor_export_platform.cpp](https://raw.githubusercontent.com/godotengine/godot/master/editor/export/editor_export_platform.cpp) | **designed**: a pack holds binary scenes (snapshots) only, keyed by id. Sources, descriptions and settings never ship (D §9.1) |
| G42 | Encryption of packs | AES-256 of contents and directory **[src]** | **out**: not a requirement. A pack entry's flags leave room for it. |
| G43 | Per-locale resource remaps | Localization → Remaps ([i18n](https://docs.godotengine.org/en/stable/tutorials/i18n/internationalizing_games.html)) | **out**: luna has no localization layer for assets yet. A game can choose an asset by a locale symbol in its own data. |
| G44 | Embedded vs file resources; "local to scene" | built-in resources live in the scene file; `resource_local_to_scene` duplicates per instance ([resources](https://docs.godotengine.org/en/stable/tutorials/scripting/resources.html), [Resource](https://docs.godotengine.org/en/stable/classes/class_resource.html)) | **built and designed**: an entity inside a scene's tree is copied with every instance, which is what "local to scene" asks for (ADR 0021). An entity in its own file is shared. Moving an entity into its own file is extraction (D §6.4) |

## 2. Other engines

| # | Capability | Source | luna |
|---|---|---|---|
| U1 | Per-asset `.meta` with id and importer settings; losing it breaks references | [Unity asset metadata](https://docs.unity.com/en-us/engine/current/manual/assets-and-media/import-assets/asset-metadata) | **designed**: the import description. A source that loses its description gets it back by content hash from the cache index when it was only moved (D §5.4) |
| U2 | Scripted importers with a version, stable output ids, declared dependencies | [ScriptedImporter](https://docs.unity.com/en-us/engine/current/manual/assets-and-media/import-assets/scripted-importers) | **designed**: importers are API entries of any module (Rust, native, script) with a version. Parts are named, so their paths are their stable ids. A scan step declares dependencies (D §7.1, §7.3, §7.7) |
| U3 | Pre and post-processors, ordered | [AssetPostprocessor](https://docs.unity.com/en-us/engine/current/script-reference/unityeditor/assetpostprocessor) | **out**, like G29: part sections are the post-processing a description holds. |
| U4 | Project-wide default presets with filters | [Preset Manager](https://docs.unity.com/en-us/engine/current/manual/unity-editor/editor-settings-reference/comp-manager-group/class-preset-manager) | **designed**: `[importer]` defaults in the project and package. Filters by path are out: a preset named in each description is explicit and diffable (D §7.2) |
| U5 | Static and dynamic import dependencies in the cache key | [refreshing the asset database](https://docs.unity.com/en-us/engine/current/manual/assets-and-media/asset-database/refreshing) | **designed** (D §7.4, §7.7) |
| U6 | Prefab instances that record modifications, removed components, removed and added children; variants; nested prefabs | [YAML prefab serialization](https://docs.unity.com/en-us/engine/6000.6/manual/working-with-scenes/text-scene-format/yaml-prefab-serialization), [overrides](https://docs.unity.com/en-us/engine/current/manual/working-with-gameobjects/prefabs/override/prefab-instance-overrides), [variants](https://docs.unity.com/en-us/engine/current/manual/working-with-gameobjects/prefabs/prefab-variants) | **designed**: `from=`, part sections, `-Component`, `[remove]`, added entities with `parent=part`, variants and nesting (D §6). Apply/revert is an editor action and out of scope. |
| U7 | Load by address, robust to moves, local or remote | [Addressables](https://docs.unity3d.com/Packages/com.unity.addressables@2.3/manual/index.html) | **designed**: load by id through `luna.assets.v1`. A pack may be fetched from any URL. Remote catalogs are out (D §9.3) |
| E1 | Import pipelines as configurable stacks; reimport remembers the stack and options | [Interchange](https://dev.epicgames.com/documentation/en-us/unreal-engine/interchange-framework-in-unreal-engine), [importing with Interchange](https://dev.epicgames.com/documentation/en-us/unreal-engine/importing-assets-using-interchange-in-unreal-engine) | **designed**: one importer per description, with settings and presets kept in the committed description, so a reimport uses them. Pipeline stacks are out: a settings component plus part sections cover what luna's importers need. |
| E2 | Redirectors after moves, fixed up in bulk | [asset redirectors](https://dev.epicgames.com/documentation/en-us/unreal-engine/asset-redirectors-in-unreal-engine) | **designed**: no redirector files are needed, since references carry the id. Stale path hints are rewritten by `asset.check` with `fix` (D §5.4) |
| E3 | Per-platform cooking, iterative cooking | [cooking content](https://dev.epicgames.com/documentation/en-us/unreal-engine/cooking-content-in-unreal-engine) | **designed**: cooking runs importers with the package's tags and reuses cache entries whose key matches (D §9.4) |
| B1 | Sub-asset labels in paths (`scene.gltf#Mesh0`) | [AssetPath](https://docs.rs/bevy_asset/latest/bevy_asset/struct.AssetPath.html) | **designed**: `@path#id:part/name` (D §5.2) |
| B2 | `.meta` with loader or processor and settings, or ignore | [AssetMeta](https://docs.rs/bevy_asset/latest/bevy_asset/meta/struct.AssetMeta.html), [AssetAction](https://docs.rs/bevy_asset/latest/bevy_asset/meta/enum.AssetAction.html) | **designed** (the import description) |
| B3 | Processed-asset hashes including dependencies' hashes; crash-safe processor log | [ProcessedInfo](https://docs.rs/bevy_asset/latest/bevy_asset/meta/struct.ProcessedInfo.html), [processor](https://docs.rs/bevy_asset/latest/bevy_asset/processor/index.html) | **designed**: the cache key folds in the keys of the assets an import depends on. A cache file is written to a temporary name and renamed, so a crash leaves no half entry (D §7.4) |
| B4 | Reflection-checked scenes | [DynamicWorld](https://docs.rs/bevy/latest/bevy/world_serialization/struct.DynamicWorld.html) | **designed**: lines are checked against component descriptors, through contract files when the module is not loaded (D §3) |
| O1 | Asset processor with job, source and product dependencies; batch processing for CI | [Asset Processor](https://docs.o3de.org/docs/user-guide/assets/asset-processor/), [dependencies and identifiers](https://docs.o3de.org/docs/user-guide/assets/pipeline/asset-dependencies-and-identifiers/) | **designed**: the `luna-asset` tool runs the same pipeline headless (D §7.8) |
| O2 | Product id = source id + sub-id | same page | **designed**: asset id + part path (D §5.2) |
| O3 | `.assetinfo` scene manifest sidecar | [scene manifest](https://docs.o3de.org/docs/user-guide/assets/scene-pipeline/scene-manifest/) | **designed**, as the import description |
| O4 | Bundles from seed lists by dependency walk, per platform | [Asset Bundler](https://docs.o3de.org/docs/user-guide/packaging/asset-bundler/overview/) | **designed**: a package's roots (main scene, `include`, `include_paths`) and their references decide what is cooked (D §9.1) |
| F1 | One text format family for all component and collection files | [Defold physics shapes](https://defold.com/manuals/physics-shapes/) | **designed**: one format for every file (D §2) |
| F2 | Project file with per-platform sections and command-line overrides | [project settings](https://defold.com/manuals/project-settings/) | **designed**: `[when]` sections. Command-line overrides are out: a package or tag does it. |
| F3 | Collection proxies and factories loading content on demand; excluded content for live update | [collection proxy](https://defold.com/manuals/collection-proxy/), [factory](https://defold.com/manuals/factory/), [live update](https://defold.com/manuals/live-update/) | **designed**: load by id on request through `luna.assets.v1`, and several mounted packs. Live-update manifests are out. |

## 3. Out of scope, collected

| Capability | Why |
|---|---|
| Signal connections in scene files (G9) | luna has no observers; reactions are systems over channels (ADR 0005) |
| Free-form metadata (G13) | everything in the World has a descriptor (ADR 0011) |
| Path-derived ids (G19) | they break on moves |
| Post-import scripts and postprocessors (G29, U3) | the description stays data; scripts edit loaded assets through the World |
| Threaded imports (G25) | importers write the World in the exclusive class; heavy importers keep their decoding pure so it can move to a job later |
| Local override file, command-line overrides (G33, F2) | tags and packages already select settings |
| Encryption, credentials (G39, G42) | not a requirement |
| Per-locale remaps (G43) | no localization layer yet |
| Import pipeline stacks, path-filtered presets (E1, U4) | one importer and one preset per description is explicit and diffable |
| Templates and constants in files | nothing in the inventory asks for them. A constant would make the World differ from the file, since a save cannot tell which values came from it. Prefabs and variants cover reuse. |
| Apply and revert of overrides, editor import UI | editor actions (map #190 excludes the editor) |
| Navmesh, occluder, animation import settings | luna has no navmesh, occluders or animation yet |
| Live-update manifests and remote catalogs (U7, F3) | packs from URLs cover the web build |

## 4. Measurements and numbers

### 4.1 Size and parse speed

The prototype in `research/asset-text/` (since replaced by `crates/luna-format`) parses the format into a document of sections and lines and writes it back in canonical layout. Its tests check that every file in `docs/design/assets-examples/` parses and is already canonical. `tests/speed.rs` compares it with serde_json parsing today's demo scene into a `Value`, which is where `luna_scene::from_json` starts. Neither measurement applies descriptors. The runs are release builds on the build machine (`cargo test --release --test speed -- --ignored`), best of 20.

| Scene | Text | JSON | Text parse | JSON parse | Text write |
|---|---|---|---|---|---|
| Demo (100 entities) | 15,983 B | 43,300 B | 84 µs | 142 µs | 46 µs |
| Demo × 100 (9,901 entities) | 1.57 MB | 4.34 MB | 8.3 ms | 15.7 ms | 4.5 ms |

The committed demo scene is 48,092 bytes as JSON and 15,350 bytes as text. The table's text and JSON sizes are those of the generated stand-ins: longer names in the text, and compact JSON without indentation. The prototype reads `Vec<char>` and allocates per token, so a production parser over bytes will be faster. Even so, it parses a 10k-entity level in 8 ms. Text therefore loads directly in development, and binary packs exist for shipping, where they also drop sources and settings (D §9).

The text is a third of the JSON because the writer leaves out fields equal to the component's default (18 of `RigidBody`'s 19 fields for most demo bodies), names enums (`motion_type = static`) and uses short component names.

### 4.2 Id collision odds

Ids are drawn from 2^50 values. When n ids are drawn independently, the probability that any two are equal is about n²/2^51:

| Assets | P(any collision) |
|---|---|
| 10,000 | 4.4 × 10⁻⁸ |
| 100,000 | 4.4 × 10⁻⁶ |
| 1,000,000 | 4.4 × 10⁻⁴ |

Merging a package of m assets into a project of n has a collision chance of about n·m/2^50. For n = 100,000 and m = 10,000 that is 8.9 × 10⁻⁷. A tool that creates an id redraws it if the id is already in the project's index, so collisions arise only when sets made apart are merged (branches, packages). The scan detects them and repairs them (D §5.5).

Alternatives considered:

| Bits | Characters (base 32) | P(collision), 100,000 assets | Why not |
|---|---|---|---|
| 128 (today's GUID) | 26 (32 in hex) | ~0 | the human rejected the length |
| 64 | 13 | 2.7 × 10⁻¹⁰ | does not fit a JavaScript number, so agents and `JSON.parse` would round it |
| **50** | **10** | **4.4 × 10⁻⁶** | chosen |
| 40 | 8 | 4.5 × 10⁻³ | too likely across merged packages |

At 50 bits an id fits exactly in a double, which keeps the paradigm's rule that every id agents see survives JSON (paradigm §4, entity generations capped for the same reason). Base 32 rather than base 58 or 62 because ids also name cache files, and those must not differ only by case on case-insensitive file systems.
