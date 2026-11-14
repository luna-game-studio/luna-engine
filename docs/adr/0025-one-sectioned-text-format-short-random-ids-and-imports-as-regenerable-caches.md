# One sectioned text format, short random asset ids, and imports as regenerable caches

Before packaging, every file of a luna game is written in one text format, `.luna`. That covers scenes and prefabs, data assets, import descriptions, presets, the project, packages, module manifests, module docs and API descriptions. A file is sections: a `[kind name key=value]` header line followed by `key = value` lines, with `//` comments. The first header names the file's kind. Values carry no type constructors. Component descriptors gain field hints (units, enum and flag names, colour, symbol) and type them; schema kinds are typed by the engine's Rust types through serde. A scene file is a tree of entities: the header section is the root, entity sections are the rest, and fields at their default are left out. `from=` instances, part overrides, removals and variants are expanded at load, so the Registry holds plain rows.

Asset ids are 50 random bits written as 10 characters of lower-case Crockford base 32. A reference carries the id and a path hint (`@textures/crate.png#2jcsb9g1a3`), and the id wins.

A source file plus its import description (an instance of the importer's output: settings, preset, part overrides, `use=` extraction) is the authoritative asset. The imported entities are a binary scene cached under `.luna-cache/`, keyed by source, importer version, resolved settings and dependencies. Packaging cooks binary scenes into a pack indexed by id.

We chose this because:

- The human picked the sectioned style from three previews, rejected GUIDs as too long, and asked for one format with Godot-like conversion. Godot's capabilities, but not its syntax, set the coverage (`docs/research/assets.md`).
- Today's JSON scenes spell out every field. They are three times the size of the text form, and slower to parse.
- 50 bits keeps every id agents see exactly representable in JavaScript, as entity ids already are.
- Descriptors already know every field, so a typed constructor syntax would duplicate them.

## Considered options

- **Braced or indented syntax**: rejected by the human in favour of sections.
- **Keep GUIDs or 64-bit ids**: GUIDs were rejected as too long. 64 bits (13 characters) do not fit a JavaScript number. 40 bits (8 characters) collide with odds of 1 in 220 among 100,000 independently drawn ids.
- **Path-derived ids** (today's FNV hash of the path, Godot's `create_id_for_path`): rejected. Moving a file changes the id.
- **Godot-style reference tables** (`ext_resource` and `sub_resource` with file-local ids): rejected. Inline `@path#id` and `&name` references read where they are used, and every sub-resource is already an entity of the file.
- **Typed value constructors** (`Vector3(…)`, `Color(…)`): rejected. The field's descriptor gives the type, and a unit suffix gives the scale.
- **Hashes and outputs in the committed import description** (Godot's `[deps]`, Bevy's `processed_info`): rejected. They belong to the cache, so the committed file changes only when a person changes it.
- **Keep JSON for codecs and TOML for manifests and docs**: rejected. The human asked for one format for every pre-packaging file. Only the host ABI (`abi.json`) stays JSON, because it is the core's code-generation input and not part of any game.
- **Templates and constants**: rejected. A save from the Registry cannot tell which values came from them, and prefabs and variants cover reuse.

## Consequences

- `luna_scene::from_json`, `to_json`, `Guid`, `guid_refs`, `luna.scene.codec.v1`, `luna.assets.importer.v1`, `ModuleManifest::from_toml` and the `toml` dependency are removed. Every JSON scene, TOML manifest and TOML doc file is converted.
- Entities loaded from files keep their local name as `luna-scene::Name`, so a save writes the same names, and instance parts are found by name path.
- `instantiate` keeps references outside the copied tree, instead of clearing those without a GUID.
- A field removed from a component breaks the files that set it until they are fixed: unknown names are errors.
- The browser loads packs. Text and imports run natively, and in the browser only when text is handed over directly.
- `check` and `pack` join the capability verbs.

## Status

ADR 0045 supersedes the text format: files are TOML on disk and JSON on the wire over one data model, with the kind in the file name, `[[entity]]` tables, references as strings, values without unit suffixes or `#hex`, `when` sub-tables, and edits that keep comments. ADR 0046 supersedes hand-written module docs and API descriptions. What stands: asset ids and path hints, the source plus its import description as the asset with imports as regenerable caches, descriptors with field hints typing values, composition expanded at load, binary scenes in packs, and no templates or constants.
