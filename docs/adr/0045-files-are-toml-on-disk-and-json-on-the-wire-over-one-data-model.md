# Files are TOML on disk and JSON on the wire, over one data model

luna's files use three well-known syntaxes, one role each. Data that people and agents write (the project, packages, module manifests, scenes, prefabs, data assets, import descriptions, presets) is TOML. Operations, the task guides of a module's docs, are Markdown with TOML front matter between `+++` lines. What tools write and send (the wire, packs, the index, contract files, build reports, API locks, schemas) is JSON. luna has no syntax of its own and no YAML.

A TOML file and its JSON form are one data model: tables, arrays, strings, integers, floats and booleans, no null and no dates. Key order means nothing; everything ordered is an array. The crate `luna-data` holds the model with each value's position, reads TOML natively and JSON everywhere, writes both, resolves feature overrides and hashes the model. The web module links no TOML parser: packs carry the model as JSON.

The kind of a file is in its name (`luna.project`, `luna.module`, `crate.scene`, `red.material`, `ship.gltf.import`, `props.preset`, `web.package`), and the file's top-level kind table must agree. An entity file is its kind table, which is the root and holds the id, `from` and the root's components, followed by `[[entity]]` tables in pre-order. Each entity table holds `name`, the composition keys (`parent`, `from`, `use`, `without`, `removed`) and its components. A component is one inline table or dotted lines. References are strings that keep their sigils (`"@path#id:part"`, `"@path"`, `"&name"`, and `""` for none). Values are in the field's declared unit, colours are arrays in the field's own space, enums and flags are names, and an `f32` field is read from the number's text. Feature tags are `when` sub-tables of the table they change; the override naming more tags wins and ties are errors.

Every tool write of an existing file is an edit through `toml_edit`: untouched keys, comments and layout stay byte for byte, and a Registry save diffs by entity name and key. New text has one canonical layout, but files need not be in it: hashes and packs use the data model. Every reader reports `path:line:col: message`, or a JSON Pointer for data on the wire. Its messages say what to write for TOML's traps. One generated JSON Schema per kind serves editors through Taplo's `.taplo.toml`.

We chose this because:

- The human made how the files read, and how well agents know the format, the priority, and the old syntax no constraint (#406).
- `.luna` was a format no agent or editor knew: one extension for every kind, no schema tooling, references and values with spellings of their own, and docs nested three quoting levels deep (`docs/research/luna-files-inventory.md`).
- TOML is the shape of `Cargo.toml`, which every agent working on a Rust engine knows. `toml_edit` round-trips every rewrite and a 1.7 MB scene byte for byte, keeping comments. Its parse cost, 20.6 ms for 10,002 entities and 2.5–3.5 times today's, is paid only in development (`docs/research/luna-files-formats.md` §3.1, §5.1).
- One model makes doc examples and agents' calls plain JSON, instead of `.luna` text escaped inside JSON. Freedom from key order is what lets one tree live in TOML, in JSON and in every parser.
- The human asked to unify as far as possible, so the front matter of operations is TOML too, read by the same reader with the same diagnostics.

## Considered options

The November 21, 2026 naming revision uses the kind as the extension of each authored Luna data file. The same TOML reader serves each type. An editor selects TOML mode for the typed extensions, and each schema is associated with its kind's extension.

- **Keep `.luna`, or a `.luna` extension holding TOML**: rejected. It hides the format from agents and editors, and a project also holds TOML that is not luna's (`Cargo.toml`, `pyproject.toml`).
- **JSON5 or JSONC on disk, one family for disk and wire**: rejected by the human, who kept TOML on disk.
- **YAML** for files or for front matter: rejected. It has the weakest crates in Rust (serde_yaml archived, yaml-rust unmaintained), its plain scalars collide with luna's sigils, and the human chose TOML front matter, so luna has no YAML crate.
- **`[entity.<name>]` keyed tables**: rejected. Sibling order would rest on key order, and names holding `/` need quoted headers.
- **A TOML parser in the browser**: rejected. It would add 161–273 KB to the web module for files that packs can carry as JSON.
- **Unit suffixes and `#hex` colours as strings**: rejected. A suffix turns every unit field into a string-or-number union in every schema, and every suffix in the repository repeated its field's own unit.

## Consequences

- Every `.luna` file of the repository is rewritten once, by throwaway converters, and `luna-format` is deleted. Nothing reads the old form after the last slice.
- `Asset.key` and pack text entries hash the model, so a comment or a layout change re-imports nothing and moves no pack byte.
- `scene.load`, `asset.save` and `asset.check` take JSON objects, and `asset.get` returns one together with the file's text.
- TOML's agent evidence is the weakest of the three formats. The diagnostics and the schemas are what answer it.
- The three `#hex` colours in the repository become arrays with long digits, and the codec tables move to `v3` because they exchange JSON.
- On GitHub, an operation's `+++` block shows as text above the rendered page.

## Status

Accepted 2026-11-14. Supersedes the text format of ADR 0025 (the sectioned `[kind name key=value]` syntax, the `.luna` extension, `//` comments, unit suffixes, `#hex`, bare words, tuples and `base64"…"` values, `[when]` sections, canonical text as what is hashed, and one format for every file before packaging). Design: `docs/design/luna-files.md`.
