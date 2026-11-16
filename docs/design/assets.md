# Assets: the luna text format, asset ids and the import pipeline

Resolves the design ticket #191 of map #190 (requirement R13). Evidence: [capability inventory](../research/assets.md) (INV, items G1–G44 for Godot, U/E/B/O/F for the other engines), the prototype that became `crates/luna-format` (slice A1), and the example files in [`assets-examples/`](assets-examples/), which follow this document line for line. Builds on paradigm §3–§6, §10, §11, §13.1 and §15, and on ADR 0006, 0011, 0012 and 0021. Decision record: ADR 0025.

*Superseded by ADR 0045 and ADR 0046:* luna's files are TOML on disk and JSON on the wire over one data model, operations are Markdown, and API descriptions and reference docs come from code ([`luna-files.md`](luna-files.md)). Ids, references, composition, the import pipeline and packaging below stand; the syntax does not.

Before packaging, every file of a luna game is written in one text format: scenes and prefabs, data assets such as materials, the import descriptions of external source files, presets, the project, packages, module manifests, module docs and API descriptions. The first section header of a file names its kind. Sources (images, models, fonts, video) are converted by importers into entities. The source and its import description are authoritative, and the converted entities are a cache that any checkout rebuilds. Packaging compiles the text into binary scenes in a pack, where the runtime finds each asset by its id.

**Example files.** Each shows one part of the design, and together they form one project rooted at `assets-examples/`:

| File | Shows |
|---|---|
| `luna.toml` | the demo's project: modules, main scene, a singleton setting, importer defaults with `when.web` |
| `demo.scene.toml` | the demo scene (once `examples/demo/assets/scene.json`, 48 KB, then 15 KB in the retired text format) as TOML: defaults left out, enums, colours, local and asset references, blobs through the physics codec |
| `sphere.lvgm.import.toml`, `cube.lvgm.import.toml`, `checker.png.import.toml` | import descriptions with nothing but an id and an importer |
| `textures/crate_albedo.png.import.toml`, `presets/props.preset.toml` | a PNG description with a preset and a setting; a preset with a `when.web` override |
| `models/ship.gltf.import.toml`, `models/ship_hull_paint.material.toml` | a glTF import with settings, an extracted material, a part replaced by a shared material, a body added to a node, a removed node |
| `materials/red.material.toml`, `materials/red_glossy.material.toml` | a material asset and its variant |
| `prefabs/crate.scene.toml`, `prefabs/crate_heavy.scene.toml` | a prefab and a variant that overrides a part |
| `scenes/warehouse.scene.toml` | prefab instances with overrides, removed parts and components, an added entity, an instance of an import's part |
| `modules/combat/module.toml`, `modules/combat/docs/` | the gameplay example's module manifest and docs: an operation (`damage_zone.md`), its components and channel (`component/`, `channel/`) and their Chinese (`zh-CN.docs.toml`) |
| `modules/combat/damage_zone.scene.toml` | the gameplay example's damage zone, translated from JSON, then from the retired text format |
| `packages/web.package.toml` | the demo's web build |

## 0. The design in twelve points

1. **One format, `.luna` files, sectioned.** A `[kind name key=value]` header line starts a section and `key = value` lines follow it. The first section's kind is the file's kind. Comments are `//` (§2).
2. **Values are typed by descriptors, not by constructors.** A number may carry a unit (`5kg`, `90deg`). Fixed arrays are tuples `(0, 1, 0)`, colours `#d93326`, enum and flag values names, symbols words, references `@file` and `&entity`, bytes `base64"…"`. A value's meaning comes from the field it is written to (§2.3, §3).
3. **Registry data is checked against component descriptors**, which gain field hints: units, enum and flag names, colour, symbol. A module that is not loaded is checked through its generated contract file. Every other kind has a schema the engine declares (§3).
4. **A scene file is a tree of entities.** The header section is the root, `[entity name parent=…]` sections are the rest, lines are component fields and blobs, and fields equal to their default are left out. Materials, input maps and themes are the same kind of file with a root component their module names (§4.1).
5. **Ids are 10 characters**: 50 random bits in lower-case Crockford base 32 (`7n6g68cgg2`). They fit a JavaScript number, like every id agents see. The odds of any collision among 100,000 assets are 4.4 × 10⁻⁶, and duplicates are detected and repaired (§5.1, §5.5).
6. **A reference carries both the id and a path hint**, `@textures/crate.png#2jcsb9g1a3`. The id wins, so moving or renaming a file breaks nothing, and the writer refreshes stale hints. `&name` names an entity of the same file and `:part` names a part of another file's asset (§5.2).
7. **Composition is expanded at load.** `from=` makes an entity an instance of another file. `[entity inst/part]` overrides a part, `-Component` and `[remove …]` take things away, and `from=` on the header makes a variant. The Registry holds plain copied rows, so the runtime never sees an override (§6).
8. **An import description is an instance of the importer's output.** It holds the importer's settings (a component the importer registers), a preset, and part sections with the composition syntax. `use=` extracts a part into a hand-maintained file (§4.2, §6.4, §7).
9. **The import cache is regenerable.** `.luna-cache/imports/<id>.scene` is the binary scene of an import, keyed by the source hash, importer and version, resolved settings and dependencies. It is never committed (§7.4).
10. **Settings resolve in one fixed order:** component default, then the project's or the package's `[importer]` defaults, then the preset, then the description. At each step, `[when tag]` sections apply for the active feature tags (§4.9, §7.2).
11. **Packaging cooks binary scenes into one `.lpk` pack per package**, indexed by id and path. The runtime mounts packs, and in development it reads text directly: the demo scene parses in 84 µs, against 142 µs for today's JSON (§9, §13).
12. **Agents read and write assets through capabilities**, because files and formats are the invoke boundary's work. They load assets through the `luna.assets.v1` API table and edit the loaded Registry data with `script.eval`. There is no new C surface (§11).

## 1. Format concepts are luna concepts

| In a file | In luna |
|---|---|
| A scene or data-asset file | a tree of entities (ADR 0021): the root and its descendants, with components, blobs and hierarchy |
| A line `Material.roughness = 0.6` | a field of a component, checked against the component's descriptor |
| A line `shape = {…}` | a blob, through the blob owner's codec (paradigm §11 "Blob codecs") |
| `&name` | an entity field pointing at an entity of the same file |
| `@path#id` | an entity field pointing at the asset entity with that id (`luna-scene::AssetId`) |
| `@path#id:part/name` | an entity below that asset, found by its `luna-scene::Name` path |
| A section's name | the entity's `luna-scene::Name` (a symbol) |
| `from=` | `luna_scene::instantiate` of the referenced file's prefab, then the section's lines as writes |
| An import description | settings (a component on a scratch entity), and an importer (an API entry) |
| An import's parts | entities below the asset entity, named by `Name` |
| A data-asset kind (`material`) | a root component a module registers for the kind |
| `[singleton luna.physics]` | the module's singleton entity (paradigm §5.1) |
| A module manifest, docs, an API description | `luna_app::ModuleManifest`, `DocEntry`, an API table description: schemas the engine owns |
| A pack entry | a binary scene: `Registry::snapshot_tree` of the asset's root (paradigm §13.1) |
| A feature tag | a symbol in the active tag set of the App or package |

## 2. The format

*Superseded by ADR 0045:* the syntax of this section (sections, lines, values, kinds by header, the canonical writer) is replaced by TOML files over one data model ([`luna-files.md`](luna-files.md) §2, §3); the diagnostics' substance stands (§13 there).

### 2.1 Lexical rules

- UTF-8. A leading byte-order mark is dropped on read and never written. Lines end with LF; CRLF is read as LF.
- **Comments** run from `//` to the end of the line. They may stand on their own line or follow a header or a line. They are not allowed inside a bracketed value that spans lines. The writer keeps every comment (§2.6).
- **Blank lines** separate sections; they carry no meaning.
- **Indentation** carries no meaning, except inside text blocks (§2.3).
- **Words** start with a letter or `_` and continue with letters, digits, `_`, `-`, `.` and `::` (`Transform`, `luna-scene::Transform`, `luna.physics`, `combat.damageable`). `true`, `false`, `none`, `inf` and `nan` are reserved.
- **Name paths** are words joined by `/` (`crate_2/lid`, `root/scene/hull`).

### 2.2 Sections and lines

A **section** starts with a header line and holds the lines up to the next header:

```
[kind name key=value key=value]
```

- `kind` is a lower-case word, decided by the file's kind (§4).
- `name` is optional: a word or a name path. What it names depends on the section kind: an entity's local name, a module, a docs entry id, a required module, a feature tag set.
- **Attributes** are `key=value` with no spaces around `=`. The value is any value of §2.3 that has no spaces outside quotes and brackets.
- The first section of a file is its **header section**. Its kind is the file's kind.

A **line** is one of:

| Form | Meaning |
|---|---|
| `key = value` | set a field |
| `key` | in an entity section: add the component `key` with its default fields (`Transform`, `Camera`) |
| `-key` | in an entity section: remove the component or blob `key` from an instanced part (§6.2) |

**Keys** are dotted paths. In entity sections the key is `Component.field` (`RigidBody.mass`), with nested fields of array elements not addressable: an array field is written whole. A key without a dot is a blob (`shape`). In schema kinds the path follows the schema's nested records (`contract.components`, `grants.registry_write`). A component name with a crate prefix keeps its dots before `::`: `example.counter_js::Counter.value` is the field `value` of `example.counter_js::Counter`.

A line's value may span lines only inside brackets or a text block.

### 2.3 Values

| Form | Example | Meaning |
|---|---|---|
| Boolean | `true`, `false` | |
| Integer | `42`, `-3`, `0xff`, `0b101`, `1_000_000` | |
| Float | `0.5`, `-1e-3`, `inf`, `-inf`, `nan` | written in the shortest form that reads back to the same `f32` or `f64` |
| Number with unit | `5kg`, `90deg`, `0.5s`, `16px`, `12m/s` | converted into the unit the field declares (§3.1) |
| None | `none` | entity 0, the empty reference |
| Word | `static`, `linear_cast`, `combat.damageable`, `luna.physics` | an enum value, a symbol, a module or entry name: whatever the field's type takes |
| String | `"Luna demo"`, `"a \"b\"\n"` | escapes `\"`, `\\`, `\n`, `\t`, `\u{1f600}` |
| Text block | see below | a multi-line string |
| Colour | `#d93326`, `#d9332680` | three or four sRGB-encoded channels, as in every paint tool; a `color(linear)` field receives them decoded to linear, a `color(srgb)` field as `n / 255`; alpha is always `n / 255` (§3.1) |
| Tuple | `(0, 1.5, -2)`, `(0, 90deg, 0)` | a fixed-size numeric array |
| List | `[&red, &green]`, `[repeat]`, `["fonts/**"]` | a sequence: entity arrays, flag sets, schema lists |
| Map | `{kind = box, half_extents = (2, 1, 2)}` | named values: a codec's blob value, schema records |
| Local reference | `&red`, `&crate_2/lid` | an entity of this file by local name or name path |
| Asset reference | `@materials/red.luna#e4k62kd2pa`, `@models/ship.gltf#w84e430t70:textures/hull_albedo`, `@"my dir/a.png"#2jcsb9g1a3` | an asset by id with a path hint, optionally a part of it (§5.2) |
| Asset id | `7n6g68cgg2` | the `id=` of a header (§5.1) |
| Bytes | `base64"AAECAw=="` | a blob's raw bytes, for the few that have no codec and no source file |

**Text blocks** hold multi-line text: docs details, example code, WGSL, binding tables. `"""` ends the line that opens one. The lines up to a line holding only `"""` are the text, and every line loses the indentation of that closing line. The text ends with a newline.

```
code = """
    luna.invoke("physics.step", { steps: 60 });
    """
```

**Words or strings.** A schema field that takes a name (a module, an entry id, a field type) accepts a word or a string, and the writer writes a word when the text is one. A field that takes prose (a summary, a keyword, a path) is always a string.

**Units.** Length `mm`, `cm`, `m`, `km`; mass `g`, `kg`; time `ms`, `s`, `min`; angle `rad`, `deg`, `turn`; screen `px`; velocities `m/s`, `rad/s`, `deg/s`; ratio `%` (1% = 0.01). A unit may be written only on a field that declares a unit of the same dimension. A tuple's elements may carry units one by one.

### 2.4 Kinds

| Kind | File | Id | Header name and attributes | Body | Schema |
|---|---|---|---|---|---|
| `scene` | any `*.luna` | yes | `id`, `from` | entity sections (§4.1) | descriptors |
| data kinds: `material`, `input`, `theme`, and kinds modules register | any `*.luna` | yes | `id`, `from` | entity sections; the root holds the kind's component | descriptors |
| `import` | `<source file name>.import.toml` beside the source (F3) | yes | `id`, `importer`, `preset` | settings, entries (§4.2) | settings descriptor |
| `preset` | `<name>.preset.toml` (F3) | yes | `id`, `importer` | settings (§4.3) | settings descriptor |
| `project` | `project.luna` at the project root | no | | fields, `[singleton]`, `[importer]` (§4.4) | engine |
| `package` | any `*.luna`, conventionally `packages/<name>.luna` | no | name | fields, `[importer]`, `[singleton]` (§4.8) | engine |
| `module` | `<stem>.luna` beside a native library or a script's entry file | no | module name | manifest fields, `[requires]` (§4.5) | engine (`ModuleManifest`) |
| `docs` | `docs/*.luna` of a module | no | | `[entry]`, `[example]` (§4.6) | engine (`DocEntry`) |
| `api` | `api/<table>.luna` and `<table>.lock.luna` | no | table name, `minor` | `[function]` (§4.7) | engine |
| `contract`, `index` | generated under `.luna-cache/` | no | | (§3.4, §7.4) | engine |

`[when tags]` sections may follow a section of the project, package, import, preset and module kinds (§4.9). Entity files and docs have none.

### 2.5 Format version

A file is format version 1 unless its header section carries `format=<n>`. The writer writes `format=` only for versions above 1, so every file today has none. A reader rejects a version it does not know, with a message naming it. Component layouts need no version: fields are matched by name, and missing ones take their default (paradigm §10.7).

### 2.6 The canonical writer

Every save, by an agent, a tool or a future editor, goes through one writer, so two saves of the same data produce the same bytes and a change shows as a small diff:

- **Layout.** One blank line between sections, none inside one. `key = value` has single spaces around `=`, and attributes `key=value` have none. Files end with one newline. A line longer than 100 characters whose value is a non-empty tuple, list or map is written with one element per line, indented four spaces, each followed by a comma, and the closing bracket on its own line. Strings are never broken. A text block's lines are indented four spaces.
- **Comments.** Comment lines stay attached to the section or line after them, and a trailing comment stays on its line. Comments after a file's last line stay at its end. Editing the Registry and saving keeps every comment whose section or line still exists.
- **Entity sections.** The root first, then entities in pre-order of the hierarchy, so siblings keep their order. In a section, components come in order of their full names, then blobs by full name. Fields come in descriptor order. A component with every field at its default is a bare `Component` line.
- **What is left out.** A field equal to the component's default, or for an instance's part equal to the prefab's value (§6). Outputs, transient and managed components, `Hierarchy`, `Name` (it is the section's name) and `PrefabInstance` (it is `from=`).
- **Values.** Floats in their shortest round-trip form. An enum as its name and flags as a list of names (bits without a name as a number in the list). A colour field as `#rrggbb` (or `#rrggbbaa` when alpha is not 1) when the value is exactly what some `#hex` reads as for that field (after the sRGB decode for a linear field), else as a tuple. A field with a unit gets the declared unit's suffix (`5000kg`), except in tuples. Short component and blob names are used where the name is unique among the descriptors the project knows, otherwise full names. Asset references always carry both path and id, and the path is the asset's current path.
- **Names.** An entity keeps its `Name`. An entity without one gets the lower-cased short name of its first component and a counter (`camera_1`; `entity_1` for an entity without components), unique in the file.
- **Schema kinds.** Fields come in the schema's order, then sections in file order.

`luna-format`'s writer implements the layout and comment rules. Its tests check that every example file is already in canonical form.

### 2.7 Diagnostics

Errors carry the file, line and column of the token at fault (`scenes/warehouse.luna:14:21: RigidBody has no field "mas"; did you mean "mass"?`). An unknown component, field, enum value or kind lists the nearest names. Agents get the same as a list of `{path, line, col, message}` (§11).

**As built (A1).** `crates/luna-format` (dependency: `serde` only; native and wasm32) holds §2 and §3.5:

- **API.** `parse(text) -> Result<Document, Error>`, `write(&Document) -> String`, `Value::parse_one` and `Value::to_text` for one value (the codecs' currency), `Value::float(f32)`, `Value::number(f32, unit)`, `Value::number_in(unit)`, `Document::resolve(&tags)`, `from_document::<T>`, `to_document(&T, kind)`. `Error { line, col, message }` prints as `line:col: message`.
- **One error per parse.** The parser stops at the first error rather than collecting a list; checks against descriptors (A4) may collect several.
- **Lines.** `Line { comments, key, op, comment, span }` with `Op::Set(Value)`, `Op::Add` (a bare key) and `Op::Remove` (`-key`), so a value exists exactly when the line sets one. Spans are the 1-based line and column (in characters) where the header or line starts.
- **Ids are words.** An asset id is `Value::Word` (a 10-character id that starts with a letter is a word anyway). The `id=` attribute is always read as an id, so an id such as `0x12345678` or one of ten digits is never a number. A reference's id is the 10-character string; A2 adds the id type.
- **`[when a b]`.** Only `when` sections take several names; `Section::name` holds them joined by single spaces. `resolve` applies an active `[when]` to the last section before it that is not a `[when]`: each line replaces the line with its key, or is added.
- **Scalars as written.** Floats keep their text, so a file reads back unchanged and an `f32` field parses the text itself (`from_document` does) instead of rounding twice through `f64`. Integers are written in decimal (`0xff` becomes `255`), numbers with units from their `f64` (`1e3kg` becomes `1000kg`), colours in lower case.
- **Float form.** `Value::float` writes the shortest digits that read back to the same `f32`: plain between 1e-5 and 1e16 and with an exponent outside (`1e-7`, `3.4028235e38`), whole numbers without `.0` (`1`, `5000`), and `-0.0`, `inf`, `-inf`, `nan`. The shortest length alone would write `5000` as `5e3`.
- **Units.** `number_in(unit)` converts into the unit it is given, the one the field declares (`0.5s` in `ms` is 500), as §2.3 and §3.1 say; a number without a unit is taken as already in that unit. A unit of another dimension is an error naming both dimensions.
- **Measured** pinned on the build machine (release, best of 20): the demo scene parses in 74 µs and writes in 11 µs; a 10,000-entity scene (1.6 MB) parses in 8.4 ms and writes in 1.3 ms (gate: 100 µs and 10 ms, `tests/speed.rs`).

## 3. Types

### 3.1 Field hints on component descriptors

A field's scalar kind and count are not enough to read `static` or `5kg`. `luna-ecs::FieldDesc` gains a `hint`:

| Hint | Field kinds | Text accepts | Writer writes |
|---|---|---|---|
| `unit(<u>)` | floats (and integers, rounded) | a number, with or without a unit of the same dimension | the number with `<u>` |
| `values(name = n, …)` | integers | a name or a number | the name; a number without a name |
| `flags(name = bit, …)` | integers | a list of names and numbers, or a number | a list of names |
| `color(linear)`, `color(srgb)` | 3 or 4 floats | `#hex` (sRGB-encoded, decoded for a linear field) or a tuple (stored as written) | `#hex` when exact, else a tuple |
| `symbol` | `u32` | a word or string (interned) | the symbol's name as a word or string |

The `component!` macro takes them as field attributes (`#[unit(kg)] pub mass: f32`, `#[values(static = 0, kinematic = 1, dynamic = 2)] pub motion_type: u32`). JSON descriptors (C, hot modules, scripts) take a `hint` object per field, and `ecs.component.list` shows them. A doc entry's field `unit` must agree with the hint, which `check_docs` checks. `symbol` replaces the "fields holding symbols are `u32`" gap of paradigm §5.2, and reflection shows such fields to agents as strings.

The engine components the examples use get these hints (slice A3): `RigidBody` (`mass` kg, `motion_type`, `motion_quality` values, `allowed_dofs`, `events` flags), `Velocity` (`linear` m/s, `angular` rad/s), `Transform` (`translation` m), `Material` (`base_color`, `emissive` color(linear)), `PointLight` (`color` color(linear), `range` m), `DirectionalLight` (`color` color(linear)); UI colours are `color(srgb)`, since the UI blends in sRGB-encoded space (ADR 0008), `Camera` (`fov_y` rad, `near` m), `luna-logic::Timer` (`flags`: `repeat`, `paused`, `steps`, `done`), `luna-scene::Name` (`name` symbol), and each importer's settings component (§8).

**As built (A3).** `luna_ecs::FieldDesc::hint` is a `FieldHint`: `None`, `Unit(Unit)`, `Values(Vec<(String, u64)>)`, `Flags(Vec<(String, u64)>)`, `Color { linear }` or `Symbol`. `Unit` is the closed set of §2.3 with `name()` and `from_name()`; converting between units of a dimension is left to the reader (A4). Registration refuses a hint that does not fit its field (`InvalidDescriptor`, `INVALID`): a unit on anything but integers and floats, values or flags on anything but integers, names that are not words (`[A-Za-z_][A-Za-z0-9_]*`, not `true false none inf nan`) or repeat, numbers that do not ascend or do not fit the kind, flags that are not one bit, a colour on anything but 3 or 4 floats, a symbol on anything but `u32`. A flag's number is its mask (`contacts = 1`, `no_triggers = 2`), not a bit index. Hints are part of the layout (`same_layout`), so registering again with other hints is `CONFLICT` for non-owners and a migration for the owner; the Registry snapshot (format 2) stores them. In JSON (`luna_app::reflect::describe`, `parse_descriptor`, so C, hot modules, scripts, `ecs.component.list` and contract modules), a field carries `hint` only when it has one: `{unit: "kg"}`, `{values: {static: 0, …}}`, `{flags: {contacts: 1, …}}`, `{color: "linear" | "srgb"}` or `{symbol: true}`; JSON objects are unordered, so a parsed hint sorts its names by number. Scripts write `hint(f32, { unit: "kg" })` in `component()` fields; hot modules set `luna_abi::Field::hint` to the JSON text. `luna_app::reflect::read(registry, desc, bytes)` and `write(registry, …)` read `values` fields as names and `symbol` fields as the symbol's name (a number without a name stays a number) and take names or numbers; flags fields stay numbers in JSON. `check_docs` reports a doc field `unit` that is not the field's unit hint. API table layouts carry no hints (a hint changes no byte), so `luna.physics.query.v1` still describes `Velocity` without them. Hinted, beyond the list above: `luna-ecs::Time` and `FixedTime` (seconds), `Character` and `CharacterInput`, `ContactEvent` and `TriggerEvent` (`kind` values, `relative_speed` m/s), and the raycast example's `Probe` (m). Not done here: `luna-scene::Name` does not exist yet and gets its `symbol` hint with A2; UI colours are not hinted yet; importer settings come with A7. `Timer.remaining` and `period` have no unit, as `damage_zone.luna` writes them bare. A binary tree (`Registry::snapshot_tree`) still carries no symbol names, so a `symbol` field does not survive a tree load into another Registry; A2 or A4 must save the names a tree's symbol fields use and remap them on load, which the hint now makes possible.

### 3.2 Resolving names

- A component is named by its full name (`luna-scene::Transform`) or by the part after `::` when exactly one known component has it. Blob names work the same way (`shape` for `luna-physics-module::shape`).
- "Known" means registered in the Registry, or listed in a contract file of a module of the project (§3.4). A short name that becomes ambiguous because a module was added is an error naming the candidates. `asset.check` with `fix` rewrites such names to full ones.
- An unknown component, field, enum value or blob is an error, never ignored. A field removed from a component therefore breaks the files that set it, until they are fixed. The engine is in development, so there is no compatibility rule for it.

### 3.3 Defaults

A component's missing fields take the descriptor's default (paradigm §10.7), the same rule `ecs.spawn` follows. A bare `Component` line adds the default value.

### 3.4 Contract files

*Superseded by ADR 0045:* contract files are JSON, `.luna-cache/contracts/<module>.json` ([`luna-files.md`](luna-files.md) §10.1).

To check a file whose components belong to a module that is not loaded (a native module not built for this machine, a script module whose host is off, an offline `asset.check`), `luna.assets` writes each module's data contract to `.luna-cache/contracts/<module>.luna` whenever the module loads. The file has kind `contract` and holds:

- one `[component <full name>]` section per component, giving size, alignment, flags, and fields as `{name, kind, count, offset, default, hint}` maps;
- the module's blob names and which of them have a codec;
- the data kinds and importers it registers, with their settings components.

These files are generated and never edited. Names resolve against loaded descriptors first, then against contract files. A blob whose codec's module is not loaded can be checked for syntax only. Loading a scene still needs the modules whose components it holds, as today.

**As built (A11).** `crates/luna-scene/src/contract.rs`:

- **When.** `ModuleContext::on_module_enabled(f)` (new in `luna-app`) calls `f(&mut Registry, &ModuleExports)` once the module's `load` succeeds for every module enabled then, itself included, and after that for each module enabled later, until it unloads. `luna.assets` follows it natively: it writes `<root>/.luna-cache/contracts/<module>.luna` from what the module registered (`ModuleExports::owned`), only when the text differs from the file, under a temporary name and renamed. Nothing is written when the root is not an existing directory. The web build writes and reads none: it has no files and loads every module its scenes need. `.luna-cache/` is in `.gitignore`; the demo writes below `examples/demo/assets/`.
- **The file.** `[contract <module>]` with `blobs = […]` and `codecs = […]` (the blobs among them that have a codec), then a `[component <full name> size=… align=… flags=[…]]` section per component, sorted by name, with `fields = [{name, kind, count, offset, default, hint}, …]`; `default` is written as a scene file writes the field (`70kg`, `virtual`, `#ffffff`, `none`), except that a `symbol` field's default is its number, and `hint` is a map in the shape of `reflect::describe`'s (`{unit = kg}`, `{values = {virtual = 0, rigid = 1}}`), present only when the field has one. Then `[kind <kind> component=…]` for each data kind whose component the module owns, and `[importer <table> version=… extensions=[…]]` for each importer table among the module's `provides.apis`. Importers have no settings component until A7, which adds `settings=` here. The reader goes through `reflect::parse_descriptor` for the layout and the scene reader's field rules for defaults, so a file it cannot read is skipped with a message and written again at the module's next load.
- **The Registry side.** Codecs moved into Registry data, which the contract writer needs: `luna.scene.codec.v2` `register` writes blob `luna-scene::codecs` (`blob codec` per line) on the `luna.scene` singleton instead of a registry the module kept. On load, `luna.assets` lists the contract files below its root in blob `luna-scene::contracts` of its singleton (`<module> component <name> <map>`, `<module> blob <name>`, `<module> codec <name>`, `<module> kind <kind> <component>`), and drops a module's lines when the module is enabled: from then on the Registry holds its descriptors, which stay registered when it unloads. So in an App where every module of a scene is loaded the list is empty and the reader's cost is unchanged (the demo scene reads in 274 µs, against 273 µs without contract files, both after A5; pinned on the build machine). Both singletons are now made by their modules' loads, so a codec or kind registered during another module's load does not make that module their owner, and both have doc entries. An App with `luna.scene` therefore spawns one entity more, and the physics and hair capability-check fixtures name their entities one higher.
- **Resolution.** `read_scene` and `write_scene` take the contract list from the Registry, so `scene.load`, `scene.save` and A6's `asset.check` share it with no new parameter. A component, blob or data kind that the Registry does not know resolves against the list, and a contract component is registered in the reader's scratch Registry from its contract descriptor, so fields, units, values, flags and colours are checked as for a loaded one. A short name is ambiguous when a loaded descriptor and a contract both have it; the writer writes the full name then. A blob with a codec in a contract and no registered blob in the Registry is checked for syntax only and left out of the binary scene; a blob that is registered but whose codec is not passed is still an error, so a load never drops data silently.
- **Not done here.** There is no `asset.check` yet (A6): the tests and the acceptance check call `read_scene` against an App of only `luna.scene` and `luna.assets`, after one run of the demo's App with `luna.logic` and `game.combat` added (`examples/demo/tests/contracts.rs`). The examples checked that way are `scene.luna` and `modules/combat/damage_zone.luna`. The materials need the `material` kind, which A6 has `luna.renderer` register in its load, so it reaches the renderer's contract file. Files with `from=` (A5) need their prefabs as entities of the Registry (`find`), and an App without the prefabs' modules cannot load them; checking those offline needs the reader to expand a prefab from its file against the contracts, which belongs with A6's `asset.check`, the first caller that reads referenced files. Import descriptions and presets wait for A7, project and package files for A9. Channels are not in contract files, since no file holds events.

### 3.5 Schema kinds

*Superseded by ADR 0045:* schema kinds are read from TOML by `luna_data::from_item` ([`luna-files.md`](luna-files.md) §3.3).

`project`, `package`, `module`, `docs`, `api`, `contract` and `index` have schemas the engine owns, written as Rust types with serde derives (`ModuleManifest`, `DocEntry` and the rest, which keep `deny_unknown_fields`). `luna-format` provides a serde deserializer and serializer over a document:

- a header section's lines are the record's fields;
- a section kind adds one element to the list field of that name or its plural (`[requires]` to `requires`, `[entry]` to `entry`, `[function]` to `functions`);
- the section's name fills the element's `name` (or `id`) field, and its attributes and lines fill the other fields;
- an `[example]` section belongs to the last `[entry]` before it, and a `[when]` section to the last section before it.

Settings kinds (`import`, `preset`, `[importer]`, `[singleton]`) are Registry data and are checked against descriptors (§3.1).

**As built (A1).** `from_document` reads a section as a record: the name fills `name` (or `id` when the type has no `name`), attributes and lines fill the other fields, and the lines `a.b = …` make the nested record `a`. A section whose kind is a list field's name, or that name without a final `s`, adds an element, and the sections after it whose kinds are no field of the record belong to that element. That one rule puts `[example]` under `[entry]`. Unknown fields, unknown section kinds, wrong types and missing fields are errors at the line or section where they occur. Resolve `[when]` sections first: an unresolved one is an unknown section.

`to_document` writes fields in their order as lines (nested records as dotted keys, `None` left out), a `name` or `id` field holding a name path as the section's name, and a string ending in a newline as a text block. Whether a list of records is written as sections or inline as a list of maps is decided by the element type: a type whose serde name is a lower-case word (`#[serde(rename = "requires")]`) is a section kind, and its list becomes sections of that kind after the record's own lines. Serde names never reach JSON, so the same types still serialize there unchanged. Every other field is a line of its own and every string a string, unless the schema type marks it (A10, below). The reader accepts both forms.

**As built (A10): marks.** `#[serde(serialize_with = "luna_format::attr")]` puts a field in its section's header (`[requires luna.physics version="^0.1"]`), `luna_format::word` writes the field's strings, or those of its list, as words when they are words and not `true`, `false`, `none`, `inf` or `nan` (`contract.components = [luna-example-gameplay::Health]`), and `luna_format::attr_word` does both (`[example lang=eval]`). Each wraps the value in a newtype struct with a reserved serde name (`$luna_format::attr`, `$luna_format::word`) that the writer recognizes; serde_json and other formats serialize the value itself, so the types' JSON is unchanged. A list of records whose element type is a section kind but which is empty writes `x = []`, since an empty list has no element to name the kind; the schema types skip their empty lists.

## 4. Kinds

### 4.1 Entity files: scenes and data assets

*Superseded by ADR 0045:* entity files are `<name>.scene.toml` and `<name>.<kind>.toml`, a kind table and `[[entity]]` tables ([`luna-files.md`](luna-files.md) §4). As built (F2), `prefabs/crate.scene.toml`:

```toml
[scene]
id = "q5p7tre7gk"
RigidBody = { shape = "&crate_shape", mass = 20 }
MeshInstance = { mesh = "@cube.lvgm#14xjzccnr6", material = "&wood" }
Transform = { scale = [0.5, 0.5, 0.5] }

[[entity]]
name = "crate_shape"
shape = { kind = "box", half_extents = [0.5, 0.5, 0.5] }
```

- The kind table (`[scene]`, or a data kind's `[material]`) is the **root entity**, whose local name is `root`. Every other entity is an `[[entity]]` table with a `name`, a child of `root` unless `parent = "<name or name path>"` says otherwise. A parent's table comes before its children's.
- Local names are any non-empty string without `/`, `:` or `#`, unique in the file. Loading gives each entity `luna-scene::Name`.
- An entry named by a path, `name = "<instance>/<part>"`, addresses an entity inside an instance, and `removed = true` on it removes one (§6).
- A **data kind** is an entity file whose root must hold a component a module names for it. The modules of this map register `material` (`luna-renderer::Material`, by `luna.renderer`), `input` (`luna-platform-module::ActionSet`, by `luna.platform`) and `theme` (`luna-ui::UiTheme`, by `luna.ui`). A game registers its own the same way, through `luna.assets.v1` `register_kind { kind, component }`, for loot tables, dialogue and the like. A kind adds a check and a name for tools; loading is the same for every entity file.

**How an entity file loads** depends on how it is reached:

| Reached by | Becomes |
|---|---|
| `scene.load` of its JSON form or path | a new tree of live entities each time, attached under the given parent |
| a reference `"@file#id"` in an entity field | the **asset entity**, loaded once per id and shared. A data kind's tree is live (a material renders). A `scene`'s tree is tagged `Prefab`, so queries skip it and spawners instantiate it (paradigm §11.2) |
| `from = "@file#id"` | an instance: the file is loaded as a prefab (as above) and copied (§6) |

A scene may hold its materials as entities of its own tree, as the demo does (the `[[entity]]` named `red`). Every load of the scene then makes its own materials. Such a material moves to a file of its own (kind `material`) when several scenes share it (§6.4).

### 4.2 Import descriptions

*Superseded by ADR 0045:* `<source>.import.toml` ([`luna-files.md`](luna-files.md) §5). As built (F3), `models/ship.gltf.import.toml`, its comments left out:

```toml
[import]
id = "w84e430t70"
importer = "luna.render_import.gltf"
GltfImport.scale = 0.01 # exported in centimetres
GltfImport.cameras = false

[import.when.web]
GltfImport = { max_texture_size = 1024 }

[[entity]]
name = "root/materials/hull_paint"
use = "@models/ship_hull_paint.material.toml#shjzn0f7en"

[[entity]]
name = "root/scene/hull"
RigidBody = { shape = "&hull_shape", motion_type = "static", layer = 0 }

[[entity]]
name = "hull_shape"
parent = "root/scene/hull"
shape = { kind = "box", half_extents = [4, 1.5, 12] }

[[entity]]
name = "root/scene/rigging_helpers"
removed = true
```

- An import description sits beside its source as `<source file name>.import.toml` (`checker.png.import.toml`). Its kind table `[import]` holds `id`, the asset's id (§5.1), `importer`, which names the importer (§7.1) and is always written, so registering another importer for the extension never silently changes an asset, and `preset = "@….preset.toml#id"`, a preset (§4.3).
- **The settings** are the kind table's other key: the importer's settings component, by its full or short name, as one inline table or dotted lines (§7.2). Any other key is an error naming the settings component.
- **`when` tables** of the kind table (`[import.when.web]`, `[import.when."web+debug"]`) override its settings for builds with those tags, the one naming more tags winning; an entry takes none, since entries are Registry data.
- **Entries** treat the import's output as a variant whose root is `root` (§7.3), with the composition keys of §6. An entry named `root/<part>` overrides component fields of a part after every import, `use = "@…"` on it replaces the part with an asset (§6.4), `removed = true` drops it, and an entry with a plain name and `parent = "root/<part>"` adds an entity.
- The description holds only what a person decided. Hashes, output lists and importer versions live in the cache (§7.4), so the committed file changes only when someone changes a setting, and `Asset.key` hashes the entries' model, so a comment or a layout change imports nothing again.

A source file without a description gets one when it is first imported natively, with a new id, the extension's default importer and no settings: `[import]`, `id` and `importer`, in the canonical layout. A file whose extension has no importer and no description is not an asset: a package can still ship it raw by `include_paths` (§4.8).

### 4.3 Presets

*Superseded by ADR 0045:* `<name>.preset.toml` ([`luna-files.md`](luna-files.md) §5). As built (F3), `presets/props.preset.toml`:

```toml
# Import settings shared by prop textures: at most 1024 texels a side, 512 in the web build.
[preset]
id = "6x7v05xdyj"
importer = "luna.render_import.image"
ImageImport = { max_size = 1024 }

[preset.when.web]
ImageImport = { max_size = 512 }
```

A preset holds the settings of one importer and their `when` tables, and nothing else. Descriptions name it with `preset = "@presets/props.preset.toml#6x7v05xdyj"`. It is an asset with an id, so it can be moved and renamed like any file.

### 4.4 The project

*Superseded by ADR 0045:* `luna.toml` ([`luna-files.md`](luna-files.md) §6).

`project.luna` marks the **project root**, the directory every asset path is relative to. It replaces the Rust code that assembles an App today (`luna-demo/src/lib.rs` `app`).

| Field | Meaning |
|---|---|
| `name`, `version` | strings |
| `main_scene` | the scene loaded at start |
| `modules` | static modules and plugins linked into the binary, by name, in load order |
| `module_dirs` | directories below which native and script module manifests (`kind module`) are found and loaded |
| `tags` | feature tags active in development, in addition to the built-in ones |
| `cpu` | the x86-64 level native module libraries are built for: `baseline` (the default) or `x86-64-v3` (compiled-scripts §7.7) |

| Section | Meaning |
|---|---|
| `[singleton <module>]` | component lines written to that module's singleton entity when the module loads (`ScriptSettings.eval = 1`). Module settings are Registry data (paradigm §3.4), so project settings are singleton components. |
| `[importer <importer> preset=@…]` | the project's default settings for an importer (§7.2) |
| `[module <name>]` | one of the game's own modules: `path`, its manifest from the root, and `form`, `compiled`, `jit` or `interpreted` (the default) in a release build; a debug build runs `jit` unless a `[when]` names the form. It loads before `module_dirs`, which no longer looks for it (compiled-scripts §7.7) |
| `[when <tags>]` | overrides for the section before it (§4.9) |

`luna::run_project(path)` builds the App from the project: it adds the listed modules, loads the module manifests below `module_dirs`, mounts the asset root (or the packs of a packaged build), applies the singleton sections, and loads `main_scene`.

**As built (A9): the project.** `crates/luna/src/project.rs`; tests in `crates/luna/tests/project.rs` and `crates/luna-scene/tests/assets.rs`.

- **`luna::Project`** is the schema type of the header (`name`, `version`, `main_scene` as the reference's text, `modules`, `module_dirs`, `tags`; `deny_unknown_fields`), with `root` (the directory of the file) and `files` (below). `Project::from_text(text, tags)` reads it with `[when]` sections applied for `tags` and the file's own `tags`; a section other than `[singleton <module>]` or `[importer <importer>]` after the header is an error at its line. `Project::open(path)` reads the file for the build's built-in tags. The runner keeps the text: `luna.assets` reads the two section kinds from it (below).
- **The module table.** `luna::modules()` names the engine's static modules (`luna.scene`, `luna.assets`, `luna.logic`, `luna.platform`, `luna.renderer`, `luna.render_import`, `luna.physics`, `luna.physics_hair`, `luna.ui`, `luna.ui_import`, `luna.video`, `luna.script`, `luna.agent_link`), each entry adding its module or enabling it again; the C API's `luna_app_add_module` uses the same table (so it gained the modules C could not add by name, and `luna.physics_hair` by name no longer adds an offscreen renderer: `luna_physics_hair_add_module` still does). A game passes its own entries (`&[("demo", &add_demo)]`, `luna::Linked`), looked up before the engine's, so a game may also replace one (the demo's tests give `luna.renderer` an offscreen config). A name in neither is an error listing every linked name.
- **`Project::app(&linked)`** adds the project's `tags` to the App, then `luna.scene` and `luna.assets` (over `root`, with the project's text) first whatever their place in `modules` (design fix: A6 had the demo order them by hand so that modules loading later register their data kinds; a project's order no longer matters, and a project that lists `luna.platform` first still has kind `input`), then each listed module not added yet, then the module manifests below `module_dirs`, then `main_scene`. Manifests are the `.luna` files of kind `module` below each directory, sorted by path: one with `<stem>.ts` or `.js` beside it is a script module (`luna_script::load`), else the library `<prefix><stem>.<ext>` or `<stem>.<ext>` beside it is loaded (`App::load_hot_module`), else it is an error; while some load, the others are tried again, so one may require another found after it. `main_scene` must be `@path#id`; its path is the index's for the id, else the hint, and it loads as a new live tree through `scene.load { path }`.
- **`Project::run(&linked, natives)`** builds the App, adds `natives` (the linked module crates of a web build, `App::add_linked_modules`), the agent link (natively on `LUNA_MCP_PORT` when set) and natively the docs server (`DocsHttp::from_env`), and runs it on the platform loop; `luna::run_project(path, &linked)` is `Project::open(path)?.run(&linked, &[])`. `luna::run_web` is gone.
- **In the browser** nothing is read from files: a project built with `Project::from_text` gets `files`, the project files the binary carries by path, and then reads `module_dirs` (script modules through `luna_script::load_files`) and `main_scene` (`scene.load { scene }`) from them. A12 replaced this list with the web pack (`Project::packs`). Native modules in the browser are the linked crates given to `run`.
- **Singletons.** `AssetsModule::with_project(text)` keeps the project's text in blob `luna-scene::project` of its singleton and, through `ModuleContext::on_module_enabled`, writes the lines of each `[singleton <module>]` section to that module's singleton each time the module loads (`luna.scene` and `luna.assets` included): fields over the rows the singleton holds, or a component's default, components by full or short name. A section with a wrong line writes nothing and logs each error as `project.luna:line:col: …`; a module without a singleton is logged too.
- **Importer defaults.** Settings resolution step 2 is the project's `[importer <name>]` sections: a `preset=@…` attribute's lines, then the section's lines, each read alone first so their errors name their file, before the description's preset and lines. A package replaces them in A12.
- **The demo** is `examples/demo/assets/project.luna`, the example project byte for byte, with the counter script module in `assets/modules/counter/` (moved from `luna-script/examples/counter`). Its one entry, `demo`, adds the plugin and imports the sources the binary carries (the cooked meshes, the texture and the font, as before), so the main scene finds them. Natively the project is the file below the crate (`CARGO_MANIFEST_DIR`), whatever the working directory, so the demo always reads its files and caches its imports there; the browser build carries `scene.luna` and the counter module's files. The catalog test lists the counter module's three capabilities, which `run` always added.

### 4.5 Module manifests

*Superseded by ADR 0045 and ADR 0046:* `module.toml`, keeping only what is read before code runs ([`luna-files.md`](luna-files.md) §7).

```
[module game.combat]
version = "0.1.0"
abi = "2.5"
contract.components = [
    luna-example-gameplay::Health,
    luna-example-gameplay::DamageZone,
    luna-example-gameplay::Inside,
]
contract.channels = [luna-example-gameplay::HitEvent]
docs = "docs"

[requires luna.physics version="^0.1"]

[requires luna.logic version="^0.1"]
```

The fields are those of `ModuleManifest` (paradigm §10.1), with the same names and in its order: `version`, `abi`, `build`, `determinism`, `provides.labels`, `provides.apis` and `uses.apis` (lists of `{name, minor}` maps), `contract.*`, `grants.*`, `limits.*`, `docs`. Each `[requires <module> version=…]` section is one entry of `requires`. A native module's manifest is `<stem>.luna` beside its library, and a script module's is `<stem>.luna` beside its entry file. Static modules return their manifest from `Module::manifest` and have no file. `[when]` sections select per-platform values (grants a platform build needs, limits), as Godot's `.gdextension` selects libraries by feature tags (INV G37). The library itself is still found by its stem beside the manifest.

### 4.6 Module docs

*Superseded by ADR 0046:* operations are Markdown with TOML front matter and reference entries come from declarations ([`luna-files.md`](luna-files.md) §8).

```
[docs]

[entry luna-example-gameplay::Health kind=component]
summary = "Health of a damageable entity; never below zero."
fields = [{name = current, type = f32}, {name = max, type = f32}]

[entry op.combat.damage_zone kind=operation]
summary = "Place a damage zone that hurts damageable entities standing in it each time its timer fires."
goal = "…"
steps = [
    "…",
]

[example lang=eval title="A 4 x 2 x 4 zone dealing 5 damage every half second"]
code = """
    luna.invoke("physics.step", { steps: 60 });
    """
```

The structured docs of paradigm §15.1 move from `docs/*.toml` to `docs/*.luna`, with the fields of `DocEntry`. An `[entry <id> kind=…]` section is one entry, and the `[example]` sections after it are its examples, with `code` in a text block. `check_docs`, `docs.search`, `docs.get`, `luna.docs_http` and `luna-mcp` read the parsed entries as today. Examples that load scenes use the text form, preferably in `lang=eval` examples (R12.4), where a TypeScript template literal holds it.

### 4.7 API descriptions

*Superseded by ADR 0046:* tables are declared in code; descriptions are generated JSON and locks `api/<table>.lock.json` ([`luna-files.md`](luna-files.md) §9).

`crates/*/api/<table>.json` and its `.lock.json` become `api/<table>.luna` and `<table>.lock.luna`:

- the header is `[api <table> minor=<n>]`;
- each entry is a `[function <name> since=<n> thread=<class>]` section with `doc`, `status`, `input` and `output` (layouts as maps of fields).

The append-only check (`crates/luna-abi/tests/abi_append_only.rs`) compares the parsed descriptions as before. `crates/luna-abi/abi.json`, the host ABI, stays JSON. It belongs to the core, which has no manifest (paradigm §2.1). It is the input of code generators and the C header check, and no game ships it.

**As built (A10).** Manifests, docs and API descriptions are `.luna` files read through the serde bridge into the types they had; a one-off conversion test checked every new file against the TOML or JSON it replaced (32 doc files, 12 manifests, 58 API descriptions and locks), and those files are gone.

- **Manifests.** `ModuleManifest::from_text` reads kind `module` (a file whose first section is not `[module <name>]` is refused), after resolving `[when]` sections for the built-in tags of the build (`native` or `web`, the OS, `debug` or `release`). Errors are `line:col: message`, so an unknown key names its line. `to_text` writes the canonical form and leaves out every line equal to the default manifest's and every empty list; a contract that lists nothing stays `contract.components = []`, since it still limits what the module may register. `Requirement` is the section kind `requires` with `version` an attribute; `provides.labels`, `provides.apis` and `uses.apis` names, `contract.*` and `grants.registry_write`, `send` and `invoke` are words. Hot modules read `<stem>.luna` beside the library, script modules `<stem>.luna` beside `<stem>.ts` or `.js`, and `luna_module!(M, manifest = "<stem>.luna", docs = [...])` embeds both kinds of file. C's `luna_module_begin_manifest` takes the same fields in JSON (`requires` as `[{name, version}]`). `luna-app`'s `tests/manifest.rs` reads `modules/combat/combat.luna` and writes it back unchanged but for its comments; the hot gameplay module's manifest is the same file.
- **Docs.** `parse_doc_file` reads kind `docs` into `{entry: Vec<DocEntry>}`; `DocEntry` is the section kind `entry` (its `kind` an attribute) and `DocExample` the section kind `example` (`lang` and `title` attributes, in that order); field `name` and `type`, `refs`, `see_also` and `errors[].status` are words. A string ending in a newline is a text block, so example code, details and WGSL keep their lines; a multi-line string without a final newline stays a quoted string with `\n`.
- **API descriptions.** A function's layouts are dotted lines (`input.name = counter.v1::Ref`, `input.fields = [{name = entity, offset = 0, kind = entity, count = 1}]`), the writer's form for nested records, rather than one map per layout; the reader takes either. `ApiDesc::parse` reads the text form, and also the JSON form, which the host ABI's `provide_api` documents and C callers give (`abi.json` is append-only, so its doc stays). `ApiDesc::description()` is the JSON form agents and scripts see, `ApiDesc::to_text()` the canonical file. A script's `api.provide(name)` reads `api/<name>.luna` and gets the JSON description back. The append-only test reads each `.luna` pair, checks it is in canonical form, and compares the JSON forms as before.
- **`toml`.** No crate of the workspace uses it, `crates/luna-capi/cbindgen.toml` became a `cbindgen::Config` in the header test, and no `*.toml` but `Cargo.toml` and `clippy.toml` is left under `crates/`. `toml` stays in `Cargo.lock` only because cbindgen, the header test's dev-dependency, needs it unconditionally; dropping it would mean dropping the generated-header check.

### 4.8 Packages

*Superseded by ADR 0045:* `<name>.package.toml`, named by its file ([`luna-files.md`](luna-files.md) §6).

A package describes one build, Godot's export preset (INV G38):

| Field | Meaning |
|---|---|
| header name | the package name (`web`) |
| `platform` | `linux`, `windows`, `macos` or `web`; adds the tags `native` or `web` and the platform's tag |
| `profile` | `debug` or `release`; adds that tag |
| `tags` | custom tags |
| `include` | references to roots beyond `main_scene` |
| `include_paths` | globs of files to ship: assets with their references, or raw files (fonts named by path from code, script sources) |
| `exclude_paths` | globs never shipped |
| `docs` | ship module docs (agents in a packaged build) |
| `output` | the pack's path, relative to the project root (design fix, A12: the example's `../web/pkg/demo.lpk` is right for the demo only from there) |

`[importer]` sections replace the project's importer defaults for this build (§7.2). `[singleton]` sections add to the project's.

### 4.9 Feature tags and `[when]`

*Superseded by ADR 0045:* `when` sub-tables, the override naming more tags winning ([`luna-files.md`](luna-files.md) §2.6). The tags themselves stand.

A `[when <tag> <tag> …]` section overrides the section right before it when all its tags are active. Several may follow one section, and later ones win.

- **Built-in tags:** `native` or `web`; `linux`, `windows` or `macos`; `debug` or `release`.
- **Custom tags** come from the project's `tags` (development) and the package's `tags` (a build).

Tags are resolved when a file is read: at load in development, or when cooking. The Registry only ever holds resolved values. Entity files have no `[when]`, because a save from the Registry could not write the overrides back. A platform-specific scene is a separate file, chosen by a project or package field.

**As built (A9): tags.** The App holds the active set: `App::tags()` and `luna_app::tags(registry)` are `luna_app::builtin_tags()` (`native` or `web`; `linux`, `windows` or `macos` when the build is one of them, so the browser has none; `debug` or `release`) followed by the tags `App::add_tags` added (the project's `tags`), kept as blob `luna-app::tags` on the `luna.core` singleton, one per line. `Document::resolve` takes any string slice. Module manifests (`ModuleManifest::from_text(text, tags)`; hot, linked and script modules are read for the App's tags), import descriptions, presets and the project's sections follow the App's tags; `Project::from_text` takes the tags it is given plus the file's own. A `[when a b]` applies when every tag is active, in file order, so a later one wins.

### 4.10 Generated kinds

*Superseded by ADR 0045:* generated files are JSON ([`luna-files.md`](luna-files.md) §10).

`contract` (§3.4) and `index` (§7.4) are written by `luna.assets` under `.luna-cache/`, in the same format so people and agents can read them. They are never edited by hand.

**As built (A4).** `crates/luna-scene/src/text.rs`:

- **API.** `luna_scene::read_scene(registry, &Document, codecs) -> Result<Vec<u8>, Vec<luna_format::Error>>` builds the binary scene (`Registry::snapshot_tree` of a scratch Registry) and returns every error it finds, each at its line and column (a field's column points at the field name). `write_scene(registry, root, codecs) -> Result<Document, String>` saves the tree with `luna_scene::save` and writes the document from that. `scene.load { scene: text | bytes, parent? }` parses, reads and loads; INVALID lists the errors one per line. `scene.save { root, binary? }` returns `luna_format::write` of the document, or the bytes.
- **Reading.** The header is the root, named `root`; `[entity name parent=…]` sections are children of `root` unless `parent` names an entity of the file. Every entity gets `Name` (the root `root`), and `id=` becomes the root's `AssetId`. Section names are words; a name path, `-key`, `[remove]`, `from=` and `use=` are errors until composition (A5). Component names resolve full or short (`Names`), against the Registry's registered descriptors; an unknown one lists the nearest by edit distance, an ambiguous one names every candidate. Blob names resolve the same way against the Registry's blob names and the codecs. `MANAGED` components are refused. Values follow §3.1: `f32` from the float's text, units through `Value::number_in` (integers rounded), `values` and `flags` by name (a flag list may hold numbers), `symbol` from a word or string, colours by hex or tuple (`#hex` sRGB-decoded on a linear field, `n / 255` on an sRGB one, alpha `n / 255`), arrays as tuples or lists of their exact length. `&name` is an entity of the file; `@path#id:part` goes into `asset_refs` (a reference without `#id` is an error until A6). A blob with a codec reads everything but `base64` bytes through it; one without takes a string, a text block or bytes.
- **Writing.** As §2.6, with these choices: a component is written when the entity holds it, except outputs, transient and managed ones, `Name`, `AssetId`, `PrefabInstance`, and `Prefab` below the root. An entity field is written when its bytes differ from the default or it holds an asset reference. The header's kind is the first registered data kind whose component the root holds, else `scene`. A blob without a codec is written as a string (a text block when it ends with a newline) when it is UTF-8 without control characters other than newline and tab, else as `base64` bytes. Short names are used where unique among the Registry's descriptors and blob names. Generated names are the lower-cased short name of the first written component, or `entity`, with the first free `_<n>`; an entity whose `Name` is taken, or is no word, gets one too (`lid_1`).
- **Path hints.** `asset_refs` records gained the path hint: `(component, field, element, id, path, part)`. The reader stores the path a file wrote; `save` takes it from the referenced asset's `luna-scene::Asset.path`, a new `symbol` field that `asset.import` fills with the resolved source path, and leaves it empty for an asset without one, which the writer writes as `@""#id`. A6 replaces the field with the index's paths.
- **Data kinds.** `luna.assets.v1` exists with its first entry, `register_kind { kind, component }` (symbols, `exclusive`). The kinds are Registry data: blob `luna-scene::kinds` on the `luna.assets` singleton, one `kind component` per line, which the reader and writer of `luna.scene` read. No module registers a kind yet; `material`, `input` and `theme` come with A6.
- **Codecs.** `luna.scene.codec.v2` keeps v1's entries; the value text goes through blob `luna-scene::value`. The physics codec converts the value to the JSON its shape and path readers take (lengths with units in metres) and writes maps with `kind` first, the other keys sorted.
- **Outputs are never in a file.** The damage zone example held `Inside`, the combat module's output, as a bare line, which the writer leaves out like every output, so the zone could not be saved and loaded again. The fix is in the module, not the format: `game.combat.track` (in all four implementations) treats a sensor with `DamageZone` as a zone and adds its `Inside` when a body first enters, and `damage_zone.luna` (here and in the gameplay crate) no longer holds `Inside`. A module whose behaviour needs an output on an entity adds it itself.
- **Comments.** A save from the Registry writes none, since the Registry holds none; keeping a file's comments when it is saved again belongs with saving to a path (A6). The round-trip tests of the demo scene and the damage zone compare against the files without their comment lines.
- **Migration.** The demo's `assets/scene.luna` is `assets-examples/scene.luna` with the A2 path-derived ids (`1ctbmfes5h`, `7ghcpr4c0r`, `sr6meme7sz`), and the gameplay example's `damage_zone.luna` is `modules/combat/damage_zone.luna`; tests check both. Before `scene.json` was deleted, the Registry loaded from it and from the text matched entity by entity (every component's fields, blobs, and references by tree index or asset id). The docs example of `op.combat.damage_zone` stays `lang=invoke` with the scene as text, as `modules/combat/docs/combat.luna` now shows: `script.eval` may invoke a mutating capability only when its grants name the area, and doc examples run without grants. UI colour fields (`UiModulate`, the style boxes, label settings, widget colours) are `color(srgb)`.
- **Measured** on the build machine (release, pinned, best of 20): the demo scene, parse plus `read_scene`, in 257 µs (gate 400 µs, `examples/demo/tests/scene_text.rs`).

## 5. Ids and references

### 5.1 Asset ids

- **Shape.** 50 random bits, written as 10 characters of lower-case Crockford base 32 (`0123456789abcdefghjkmnpqrstvwxyz`, no `i l o u`), most significant first: `7n6g68cgg2`. In the Registry, `luna-scene::AssetId { id: u64 }` holds the value (below 2^50), so agents and `JSON.parse` read it exactly, as they do entity ids (paradigm §4).
- **Where it lives.** In the header of every asset file (`scene`, data kinds, `preset`) and of every import description. The project, packages, module files and generated files have none, since nothing references them by id, and neither does text handed straight to `scene.load`.
- **Creation.** Only tools create ids (a new description, `asset.save` of a new file, `asset.create`, `luna-asset id`), from the operating system's random source. They redraw while the id is in the project's index, and never draw 0, which marks "no id" in packs. Simulation never creates ids, so determinism is untouched.
- **Odds.** 4.4 × 10⁻⁸ for any collision among 10,000 independently drawn ids, 4.4 × 10⁻⁶ among 100,000. Merging 10,000 assets into a project of 100,000 has a collision chance of 8.9 × 10⁻⁷ (INV §4.2).
- **Why 50 bits.** 64 bits (13 characters) would not fit a JavaScript number. 40 bits (8 characters) gives a 1 in 220 chance of a collision among 100,000 independently drawn ids. Base 32 rather than 58 or 62 because ids name cache files, which must not differ only by case.

### 5.2 References

*Superseded by ADR 0045:* references are strings with these sigils; the path-only form is built ([`luna-files.md`](luna-files.md) §4.3).

| Written | Resolves to |
|---|---|
| `&name` | the entity of this file with that local name |
| `&inst/part/…` | an entity inside instance `inst` of this file, by its prefab's names (`&root/…` in variants and import descriptions) |
| `@path#id` | the asset entity with that id |
| `@path#id:part/…` | the entity below that asset whose `Name` path from the asset's root is `part/…`: an import's part (`:textures/hull_albedo`), a prefab's entity (`:lid`) |
| `@path` (no id) | the asset at that path, accepted from people and agents; the writer adds the id |
| `none` | entity 0 |

**Resolution.** The id is looked up in the project's index (development) or the mounted packs (a build). A known id wins whatever the path hint says. An unknown id falls back to the hint, with a warning, and the writer then writes the found asset's id. A path is relative to the project root, uses `/`, and is quoted when it holds characters outside words (`@"my dir/a.png"#…`).

**Where references go.** References are values of entity fields. A blob holds bytes, so a reference inside a blob is out of scope. Entity fields are not typed by what they point at. A material reference in a mesh field is a valid entity that the renderer treats as no mesh (paradigm §16.1 rules).

**Binary form.** In a binary scene (the import cache, a pack), an entity field pointing outside the tree at an asset is stored in the blob `luna-scene::asset_refs` as `(component, field, element, id, part)` records. This replaces today's `luna-scene::guid_refs`. Loading points each field at the asset entity, loading it first if needed.

### 5.3 Local names

Entity names exist for references and for diffs. `luna-scene::Name { name: symbol }` keeps them in the Registry, so a scene saved after a load keeps the names it was loaded with, and an instance's parts can be found by path. Names are unique among siblings below an instance root and unique in a file. They need not be unique in the Registry.

**As built (A2).**

- **The id type.** `luna_format::AssetId` (`crates/luna-format/src/id.rs`): `parse` (exactly 10 characters of `0123456789abcdefghjkmnpqrstvwxyz`, most significant first; anything else, upper case included, is an error), `Display`, `from_bits` (none at 2^50 or above), `bits`, and `new_random(taken)`, which draws again while `taken(bits)` is true and never draws 0. The parser's id check is `AssetId::parse`. Draws hash with a fresh `std` `RandomState`, whose keys the standard library seeds from the operating system's random source, so no dependency was added (shortcut: wasm32-unknown-unknown has no such seed and repeats its draws between page loads; no tool draws ids in the browser yet).
- **The Registry side.** `luna-scene::AssetId { id: u64 }` and `luna-scene::Name { #[symbol] name: u32 }` are registered by `luna.scene` and listed in its contract, so contract modules and `script.describe` show them. `luna_scene::AssetId` prints as the 10 characters. `Guid`, `asset_guid` and `luna-scene::guid_refs` are deleted. Nothing checks yet that `Name`s are unique among siblings; the first child with a name wins a path lookup.
- **Path-derived ids.** Until descriptions carry ids (A6), `luna_scene::path_asset_id(path)` is the asset id of an imported file: the top 50 bits of the FNV-1a 128 hash of the path resolved inside the asset root (marked shortcut: moving a file changes its id). `asset.import` returns `{asset, id, cached}` with `id` as text, and rich text finds images and fonts through it. The demo's ids are `sphere.lvgm` `1ctbmfes5h`, `cube.lvgm` `7ghcpr4c0r`, `checker.png` `sr6meme7sz`, `fonts/Inter_Regular.woff2` `dft8zxpkbx`.
- **`asset_refs`.** `luna_scene::save` writes, on each entity whose entity fields point outside the tree at an entity with `AssetId` or below one along `Name`s, blob `luna-scene::asset_refs`: a `u32` count, then per record the component name, the field name, the element (`u32`), the id (`u64`) and the part path (`/`-joined names, empty for the asset itself), little-endian, names as a `u32` length and UTF-8. Names rather than ids because a binary scene loads into Registries that number components differently. Loading resolves each record against the entities with `AssetId` that queries see, then down the children by `Name`, and fails, spawning nothing, when one matches nothing; references outside the tree to anything else are cleared. The JSON scenes A4 deletes take `"7n6g68cgg2"` or `"7n6g68cgg2:lid/hinge"` in an entity field.
- **Instances.** `instantiate` is `snapshot_tree` + `load_remapped`, then each entity field the snapshot cleared is pointed at what the original's field points at, so a copy keeps every reference outside the prefab (§6.1), with or without an id.
- **Symbols in binary trees.** The gap A3 found is closed in `luna-ecs`: `Registry::snapshot_tree` stores, as the tree's symbol table, the names its `symbol` fields hold (dotted parents first), the fields hold indices into it, and `Registry::load_remapped` interns the names and rewrites `symbol` fields to the loading Registry's ids. An id without a name becomes `u32::MAX`. So `Name` survives a binary scene loaded into another Registry, and so does every other symbol field.
- **For A4 and A6.** References resolve against entities queries see, so an asset tree tagged `Prefab` (a `scene` reached by reference, §4.1) is not found yet; A6's `load { id }` should look ids up in its own index instead of querying. `AssetId` and `Name` are ordinary components, so A4's writer must leave `Name` out of the lines (it is the section name, §2.6) and write `AssetId` as the header's `id=`.

### 5.4 Moves, renames and repair

- An entity file carries its id inside, so moving it moves the id. A source and its description move together, and tools (`asset.move`, a future editor) always move both.
- A move done outside the tools is repaired by the native **scan** (§7.4). An entity file found at a new path keeps its id, and the index records the new path. A source that lost its description is matched with an orphaned description by its content hash, recorded in the index, and the description is moved beside it. A source with no match gets a new description and id.
- References keep working through the id. Their path hints are stale until the file holding them is saved again or `asset.check { fix: true }` rewrites them. Unreal's redirector files are not needed (INV E2).

### 5.5 Collisions

A scan that finds two files claiming one id keeps the id for the file whose path sorts first by bytes. It gives the other file a new id and rewrites every reference to the old id whose path hint names that other file. It reports both files and every rewrite. A reference whose hint names neither file stays with the first, and is reported.

**As built (A6): the asset database.** `crates/luna-scene/src/index.rs` (the index and the scan), `src/database.rs` (the database, loading, saving), `src/assets.rs` (the module, `luna.assets.v1`, the capabilities).

- **The database.** `AssetsModule::new(root)` is the project root. The module keeps one `Database { root, index, imported, loaded, importers }` per Registry, owned by its entries and capabilities and found from the Registry through a `luna_app::ModuleCache`, so code that holds only the Registry reaches it: `luna_scene::find(registry, id)`, `find_path(registry, path)`, `asset_path(registry, id)`, `load_asset(registry, id, hint)` and `load_path(registry, path)`. `loaded` maps ids to the asset entities loaded or imported; it is private to the database and written through `record_loaded` and `forget_loaded` only. Three places record: an entity found holding the id counts as loaded (`holder`); a new asset of an entity file or a pack counts as loaded before its references resolve and is forgotten when one fails (`resolve_new`); an import's asset entity counts as loaded before the output is loaded into it, and stays so when the import fails (`import`). `imported` holds sources imported without a description (path-derived or given ids), which have no index entry.
- **Scan and index.** Natively the module scans when it loads and on `asset.check` without `path` and `text`: it walks the root (skipping `target/` and every dot-directory, `.luna-cache/` among them), keeps an index entry whose size and modification time (nanoseconds) are unchanged, and reads and hashes the rest (FNV-1a 128 over the bytes, `.luna` headers parsed for kind and id from the first `[` line). The index starts from `.luna-cache/index.luna` when the module has none in memory, so a new session rehashes nothing that did not change. It is written as kind `index`, one `[file path="…" id=… kind=… size=… mtime=… hash="…"]` section per file (sources have no kind; a source's id is its description's), through a temporary name and a rename, and only when the root exists. In the browser nothing is scanned. Sources are every file that is not `.luna`: whether an importer takes them is A7's to decide.
- **Repairs** follow §5.4 and §5.5 as written. An orphaned description is matched by the hash its source had in the previous index (the one in memory, or the file); it moves beside the first source without a description with that hash. A duplicate's header is rewritten in place (`id=` replaced, nothing else touched) and the references whose hint names it are rewritten through the parser and writer. Repairs are logged as warnings and returned by `asset.check`.
- **Resolution.** `luna_scene::load` (and so `scene.load`) resolves each `asset_refs` record with `load_asset(id, hint)`: an entity in `loaded`; else any entity holding that `AssetId`, `Prefab` or not (so an asset made without the database, as in tests, is found); else the file the index names, loaded; else, with a warning, the file at the hint. `save` takes path hints from `asset_path`, so the writer writes where the project has the asset now; an asset the database does not know gets `@""#id`. `Asset.path` is gone. Composition (A5): every read of a file (`scene.load`, `load`, `asset.save` and `asset.check`) goes through `database::read_doc`, which first loads the assets the file's `from=` and `use=` attributes name with `load_asset` (so a variant's base, and its base, load recursively) and then gives `read_scene` a `find` that asks the database and falls back to `assets_by_id`. A5's composition tests load their prefabs from files of a fresh project (`asset.save`, then `load_path`) instead of tagging hand-made entities.
- **Loading.** An entity file is parsed, read with `read_scene` and the codecs (found from the Registry, below), spawned without resolving its references, given `Asset`, tagged `Prefab` on every entity for a `scene`, entered in `loaded`, and only then resolved, recursively; so files that reference each other load, and a failed resolution despawns the file's tree. A file without `id=` is no asset. A source, or a description's path, is imported (A2's `asset.import` path, below).
- **`Asset`** is `{ kind: symbol, importer: symbol, version, key: [u32; 4], state }`: `kind` the file's kind (`import` for sources), `importer` `u32::MAX` and `version` 0 for entity files, `key` the FNV-1a 128 hash of the file's or source's bytes until A7 makes it the import key.
- **Codecs from the Registry.** An API entry (`load`) has only the Registry, but `read_scene` needs the codec tables. `luna-app` gained `luna_app::provided_api(registry, name)`: the App's provider list is shared with a `ModuleCache` keyed by its Registry, like `App::api` without the dependency rule, for tables a module cannot name in its manifest (codecs, importers). `luna.scene` keeps its codec registry in a `ModuleCache` too, and `luna_scene::codecs(registry)` builds `Codecs` from both.
- **`luna.assets.v1`** is at minor 1: `register_kind` (0), `find { id, path }` and `find_path { path }` (chunk), `load { id, path }` and `load_path { path }` (exclusive), with inputs `luna-scene::AssetKey { id: u64, path: symbol }` (`u32::MAX` for no hint; the hint applies when the id is unknown) and `AssetPath { path }`, and output `AssetEntity { asset }`. `load` returns `NOT_FOUND` when no file has the id or path and `FAILED` otherwise, the reason in the log. `mount` comes with packs (A12).
- **Data kinds: a design fix.** §4.1 had modules register their kinds through `register_kind`, but `luna.platform`, `luna.renderer` and `luna.ui` load without `luna.assets` in most Apps, and a `uses` of `luna.assets.v1` would make them depend on it. `luna_scene::register_kind(registry, kind, component)` (the entry calls it) is a contract function they call from `load`; it registers nothing while `luna.assets` is not loaded, since nothing reads data files then. So `luna.assets` loads before them: the demo now adds `luna.scene` and `luna.assets` before `luna.platform`. `material` is `luna-renderer::Material`, `input` `luna-platform-module::ActionSet`, `theme` `luna-ui::UiTheme`.
- **Capabilities** (§11): `asset.list { kind?, under? }` → `[{id, path, kind, state}]` with `state` `ready`, `failed` or `unloaded`; `asset.get { id | path }` → `{path, id, kind, text, references, referenced_by}` (a source's text is its description's; `referenced_by` searches the `.luna` files for `#id` before parsing them); `asset.save { path, text }` → `{path, id}`, INVALID with one `path:line:col: message` per line, since a `CapError` carries text; `asset.check { path?, text?, fix? }` → `{errors, fixed, repairs, hashed}` (stale path hints are errors until fixed; with `text` and `fix` the fixed `text` comes back); `asset.move { from, to }` → `{moved, rewritten}`; `asset.remove { path }` → `{removed, dangling}`; `asset.create { entity, path }` → `{path, id, asset}`. `asset.check` is `Mutating` (it may write fixes and repairs), `asset.remove` `Destructive`. The checks are syntax, `read_scene` for `scene` and registered data kinds, and an unknown kind; settings kinds wait for A7 and offline contracts for A11. `check` joined `testing::VERBS`. The file writers fail in the browser.
- **Ids and saving.** A saved file of a kind with ids keeps the id of the file it replaces, else takes the text's `id=` unless another file has it, else draws one that the index does not hold. `scene.save { root, path }` writes the Registry's tree through the same path and puts the replaced file's comments back on the header, the sections with the same kind and name, the lines with the same key, and the file's end; it returns `{path, id}`. `scene.load { path }` reads a project file as a new live tree each time. Extraction (`asset.create`) writes the tree, loads it as the shared asset, points every entity field of the tree the entity was in at the asset (or its part, matched in pre-order) and despawns the extracted entities.
- **Imports.** `asset.import { path, bytes?, source?, id? }` takes the id from `<path>.luna` when the index has it, else `id`, else the path (CONFLICT when `id` and the description disagree). The demo's descriptions (`sphere.lvgm.luna`, `cube.lvgm.luna`, `checker.png.luna`, the examples' files, and `fonts/Inter_Regular.woff2.luna`) are embedded and their ids passed as `id`, since the browser has no project files; its scene is now `assets-examples/scene.luna` byte for byte. Rich text finds images and fonts with `find_path`, and follows a missing one by path.
- **Contract files (A11).** The importer registry is the database's `importers`, so the contract file A11 writes when a module is enabled lists the importers from there. Kinds registered from a module's `load` reach its contract file, which needs `luna.assets` loaded first, as above. `asset.check` reads through `read_scene`, so names resolve against contract files too; expanding `from=` prefabs whose modules are not loaded (offline) is not done: such a file's base loads only with its modules.
- **Not built.** No `luna-asset` tool, no reimport or watch (A7), and an id drawn for a new file in the browser (A2's shortcut) is never needed since nothing there writes files.

## 6. Composition

*Superseded by ADR 0045:* the semantics stand; the keys are `from`, `parent`, `without`, `removed` and `use` in `[[entity]]` tables ([`luna-files.md`](luna-files.md) §4.2, §4.5).

All composition is expanded when a file loads. The Registry holds plain rows and blobs, with `PrefabInstance { prefab }` on instance roots and `Name` on every entity, so `scene.save` can write the compact form back.

### 6.1 Instances and overrides

```toml
[[entity]]
name = "crate_2"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
Transform = { translation = [0, 0.5, 0] }

[[entity]]
name = "crate_2/lid"
MeshInstance = { material = "@materials/red_glossy.material.toml#34ymbsdj8c" }
```

- `from` on an entry makes the entity an instance: the referenced file is loaded as a prefab (§4.1) and copied with `instantiate`. The copy's root takes the entry's name, and its other entities keep their prefab names.
- The entry's components and blobs are writes to the instance root.
- Entries named `<inst>/<part path>` write to entities inside the instance. A name with `/` always addresses an existing entity, and a typo is an error, never a new entity.
- An entry with `parent = "<inst>/<part>"` adds an entity inside an instance.
- `from` may name a part of another asset (`"@models/ship.gltf#w84e430t70:scene"`).
- Instances nest. A prefab holding instances is flattened when it is loaded, and its instances' parts are addressed by longer paths (`crate_1/bolt/head`).
- `instantiate` keeps references that point outside the copied tree pointing at the same entities, since the copy lives in the same Registry. Today's GUID detour, which clears references to entities without a GUID, goes away.

### 6.2 Removal

- `without = ["Component", "blob"]` on an instance, a part or a variant's kind table removes those components and blobs from the copy.
- An entry `name = "<inst>/<part>"` with `removed = true` despawns that part and its subtree.
- Godot cannot express either (INV G8). Unity can (INV U6).

### 6.3 Variants

`from` on a file's kind table makes the whole file a variant:

```toml
[scene]
id = "8fmkxebgn4"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
RigidBody = { mass = 80 }

[[entity]]
name = "root/lid"
MeshInstance = { material = "&iron" }
```

The root is an instance of the base, named `root`. Its parts are addressed as `root/<part>`, and the file's own entities are added as usual. A data asset's variant works the same way (`[material]` with `from = "@materials/red.material.toml#e4k62kd2pa"`). A variant is flattened when it loads. Its asset entity is an ordinary tree, and a change to the base reaches the variant at its next load. Edits do not propagate into instances already in a running Registry (ADR 0021).

### 6.4 Embedded, external and extracted

- An entity of a file's tree is **embedded**: every load or instance copies it.
- An entity in a file of its own is **external**: references share one asset entity.
- **Extraction** moves an entity into its own file. `asset.create { entity, path }` writes the entity's subtree as a new data-asset file with a new id, and rewrites the references to it in the file being edited as `@path#id`.
- For an import's part, extraction also appends the entry `[[entity]]`, `name = "root/<part>"`, `use = "@path#id"` to the description, an edit that leaves the rest of the file byte for byte (F3).
- `use` on an entry replaces that part: the part is dropped, and every reference to it, inside the file or from other files through `:part`, reaches the named asset instead. Importing again does not touch the extracted file, and that is the point: it is now hand-maintained (INV G27).

### 6.5 What is not here

No templates, macros, includes or named constants. Nothing in the inventory needs them, prefabs and variants cover reuse, and a value taken from a constant could not be written back by a save from the Registry, which only knows the value.

**As built (A5).** `crates/luna-scene/src/text.rs` and `scene.rs`; tests in `crates/luna-scene/tests/compose.rs` and, against the engine's components, `examples/demo/tests/composition.rs`.

- **Finding prefabs.** `read_scene(registry, doc, codecs, find)` gained `find: &dyn Fn(u64) -> Option<Entity>`, the asset entity of an id in `registry`. The reader only reads `registry`, so every asset a file names by `from=` must be loaded before it is read; `scene.load` finds them among the Registry's entities with `AssetId`, `Prefab`-tagged ones included (`assets_by_id`), and so does the load of `asset_refs`, which before missed prefab assets (§5.3 "For A4 and A6"). A6 replaces both with its index: its `load { id }` loads the ids a file's `from=` names (recursively) before reading it, and `find` becomes the index lookup. The examples' acceptance test loads `red`, `red_glossy`, `crate` and `crate_heavy` in that order, with bare entities standing in for the cube, the texture and the ship's `scene` part.
- **Reading.** A `from=` section copies the prefab into the scratch Registry (`save` of the prefab, so references to other assets and to the rest of the prefab's asset stay `asset_refs` records), drops `Prefab` from the copies and `AssetId` and `Asset` from the copy's root, names the root after the section, and records `PrefabInstance.prefab` as an `asset_refs` record, so the loaded instance points at the prefab. Every copied entity is known to the rest of the file by its path (`crate_1/lid`, nested ones by longer paths): in section names, `parent=` and `&` references. A section whose name holds `/` writes to a copied entity, starting from its row; a path that names no copied entity is an error. Its entity fields replace their old records. `-key` resolves as a component, else as a blob, is allowed only on copied entities, and is an error when the entity does not hold it. `[remove]` and `use=` apply after every section's lines: `use=` turns every entity field of the tree that points at the part into a record of the named asset, then the part and its subtree are dropped; `[remove]` drops the subtree. `[remove]` sections hold no attributes and no lines. A data kind's root check sees components a variant copied.
- **Writing.** An entity whose `PrefabInstance` points at a live entity that `save` records as an asset or an asset's part is an instance; the prefab is copied into the writer's scratch Registry and matched by `Name` path, the first child with a name winning, as everywhere. Fields are compared as written values, so entity fields compare by the local names of both sides (`&crate_1/wood` against the prefab's `&wood` seen as its counterpart's name). An instance root gets `from=` before `parent=` (and after `id=` on a header); a part gets a section only when it has lines; a missing part gets `[remove]` after the last entity of its instance's subtree, inner instances first; an entity without a counterpart is written as the file's own, with `parent=` naming the part path. `luna-scene::Asset` is never written (it is the database's record of the file), and `Prefab` on a variant's root is not written, since copies drop it.
- **Not written back: `use=`.** A part replaced with `use=` is gone from the Registry, so a save writes `[remove inst/part]` and the redirected fields as overrides. The Registry loads the same, but the file no longer says the part was replaced, which matters for import descriptions, where other files reach the part through `:part`. Import descriptions are written by tools rather than saved from the Registry, so A7 keeps their `use=` sections as written.
- **`instantiate`** copies `Name` (it always did, through the tree's symbol table) and now drops `AssetId` and `Asset` from the copy's root, so an instance never answers for the asset's id. `save` no longer records `Hierarchy` links as asset references: a part saved alone (`from=@…:scene`) has a parent in its asset, which became a record and broke the hierarchy at load.

## 7. The import pipeline

### 7.1 Importers

An importer is an API table of any module, Rust, native or script, registered with `luna.assets.importer.v2` `register { extension, importer, version, settings }`:

- `extension` and `importer` (the table name) are symbols, as in v1.
- `settings` names the importer's settings component (a symbol, `u32::MAX` for none: symbol 0 is the first name a Registry interns).
- `version` invalidates cached imports when it is raised.

The importer table has two entries:

- **0 `import { asset, source, settings }`** (exclusive). The source bytes are in blob `luna-scene::source` of `source`, and the source's dependencies are children of `source` (§7.7). The resolved settings component is on `settings`. The importer writes the imported form onto `asset` and spawns parts below it.
- **1 `scan { source }`** (optional, exclusive; it takes the same `Import` input, with `settings` and without `asset`). It writes into blob `luna-scene::deps` of `source` the files and assets the import needs, one per line: `file <path>` or `asset <path>`, relative to the source.

The importer's name in files is its table name without the `.v<n>` suffix (`luna.render_import.image`). v1 and its `register` entry are deleted. Several extensions may share one importer. When two modules register one extension, the later registration is the default for new descriptions; existing descriptions name their importer.

### 7.2 Settings and presets

An import's settings are one component value, the importer's settings component, resolved in this order. Each step overrides fields the earlier ones set:

1. the component's default;
2. the `[importer <name>]` section of the package being cooked, or the project's when no package is;
3. the description's preset;
4. the description's own settings.

At steps 2–4, `[when]` sections follow their section and apply for the active tags; in a description or a preset (F3), the `when` tables of its kind table resolve in that file before its settings merge over the earlier steps'. The importer receives the result on a scratch entity. Two imports with the same resolved value share a cache entry. A per-build budget (a smaller web texture) is a `[when web]` in the project's or a preset's section, or a package `[importer]` default. It is not a cap over per-file values, since a description that chose a size chose it on purpose.

### 7.3 Parts

An importer that produces more than one entity spawns them below the asset entity, with `luna-scene::Name`, grouped by what they are:

- `scene`: the node tree, which the importer tags `Prefab`, since it exists to be instanced;
- `meshes/<name>`, `materials/<name>`, `textures/<name>`.

The glTF importer (§8) makes all four. A single-entity import (a PNG, an LVGM mesh) writes onto the asset entity itself and has no parts.

After every import, and when the import comes from the cache, `luna.assets` applies the description's entries as a variant's are applied: overrides, `use` replacements, added entities, removals. Overrides on parts are Registry data checked against descriptors. They can add components the importer knows nothing about (a `RigidBody` on a glTF node), which is how per-node physics, collision shapes and similar post-processing are expressed without scripts (INV G28).

### 7.4 The cache and the index

```
<project root>/
  luna.toml
  .luna-cache/                    never committed; any checkout rebuilds it
    index.json                    path → id, kind, content hash, mtime, size
    imports/<id>.scene            the import's binary scene, its key in the header
    contracts/<module>.json       the module's data contract (§3.4)
```

- **Key.** The FNV-1a 128 hash of: the source's hash, the importer name and version, the resolved settings value (bytes), and the keys or content hashes of every dependency (§7.7). The snapshot format number is part of it too. A cache file whose key differs from the computed one is imported again into the same asset entity, so every reference to it survives, as today (paradigm §11.3).
- **Writes.** A cache file is written to a temporary name and renamed, so a crash never leaves half an entry (INV B3).
- **Index.** A scan of the project root takes each luna file's kind from its name and its id from its kind table, and records every file's size, mtime and content hash. It skips `.luna-cache/`, `target/` and dot-directories. A warm scan only stats files and rehashes those whose size or mtime changed. Natively the scan runs when `luna.assets` loads and on `asset.check`.
- **The Registry side.** The asset entity holds `luna-scene::AssetId`, `Name` and `luna-scene::Asset { kind, importer, version, key: [u32; 4], state }`. `kind` is a symbol (`import`, `scene`, `material`, …), `importer` is `u32::MAX` for entity files, and `state` is `READY` or `FAILED`. `Guid` and the path hash are gone.

### 7.5 Loading

Natively, platform reads finish at once (`AssetRequest::poll`), so loading runs where it is called: in a capability, an exclusive API entry, or an exclusive system. `luna.assets.v1` `load { id }`:

1. returns the asset entity if one with that `AssetId` exists, reloading its payload first when it is unloaded ([`residency.md`](residency.md) §5);
2. otherwise reads the file (an entity file: parse, check, load as §4.1 describes; an import: description, settings, key, cache or importer, parts);
3. resolves the file's references recursively.

The asset entity is created before its references are resolved, so reference cycles between files terminate. A tree `scene.load` or `instantiate` spawns reloads, before the call returns, every unloaded asset it reaches, through the assets it names as well (a material file's texture) ([`residency.md`](residency.md) §5.2, §13).

### 7.6 Reimport and hot reload

- `asset.import { path, force? }` re-imports one asset; `force` ignores the cache.
- Natively, with `luna-scene::AssetSettings.watch_ms` above 0 on the `luna.assets` singleton (500 in debug builds, 0 in release), the system `luna.assets.watch` (`Last`) stats the files behind loaded assets every `watch_ms`: sources, descriptions, presets, dependencies, entity files.
- A changed import is imported again into the same entities. A changed data asset or prefab is read again into the same root: rows are replaced, entities of the old tree without a counterpart are despawned, and new ones are spawned.
- Instances already copied from a prefab do not change (ADR 0021). The cost is one `stat` per loaded file per interval, and no other work while nothing changes.

### 7.7 Dependencies

An importer whose source names other files (glTF's `.bin` buffers and images) lists them in its `scan` entry:

- `file <path>`: the pipeline reads the file and hands it to `import` as a child of `source` with `Name` = the path and blob `luna-scene::source`.
- `asset <path>`: the pipeline loads that asset (an image that is its own asset) and hands its entity as the child instead, so the import references a shared texture rather than embedding a copy.

Dependencies' hashes or keys enter the import's key. An asset dependency is imported first (INV G30).

### 7.8 Batch import and the `luna-asset` tool

`luna-asset` (a binary of the `luna` crate) builds a headless App from `luna.toml` (the null renderer backend, no window) and runs:

| Command | What it does |
|---|---|
| `check [fix]` | parse and check every file; with `fix`, rewrite path hints, ambiguous short names and non-canonical layout |
| `import` | import every asset whose cache entry is stale |
| `pack <package>` | cook a package (§9) |
| `id` | print a new id |

CI runs `luna-asset check` and `luna-asset pack`. Agents get the same operations as capabilities (§11).

### 7.9 In the browser

The browser has no file system to scan and some importers do not build there (the OBJ builder). A web build therefore loads **packs**: `luna.assets` fetches the package's pack at startup, before the main scene loads, and every load after that reads from memory.

Text is still accepted where it is handed over directly: `scene.load` of text, `asset.save` in memory, and agents' `script.eval`. In development, the web loop is "save, `luna-asset pack web`, reload the page"; cache hits make re-cooking a scene a matter of milliseconds. Browser hot reload of text files is out of scope.

**As built (A7): the import pipeline.** `crates/luna-scene/src/import.rs` (descriptions, settings, dependencies, the key, parts, the watch system), `src/cache.rs`, `scene.rs` (`load_into`) and `text.rs` (`read_parts`); tests in `crates/luna-scene/tests/assets.rs`.

- **Registration.** `luna.assets.importer.v2` `register` takes `luna-scene::ImporterName { extension, importer, version, settings }`, `settings` the symbol of the settings component or `u32::MAX` for none (design fix: §7.1 had 0, but symbol 0 is the first name a Registry interns). The registry keeps every (extension, table) registration; the last for an extension is its default, and a description's `importer=` finds the last registration of the table with that name. `luna-scene::Import` is `{ asset, source, settings }` (24 bytes); `scan` gets the same input without `asset`, so it sees the settings too. The input grew, so the importer tables became `luna.render_import.mesh.v2`, `image.v2`, `lvgm.v2` and `luna.ui_import.font.v2` (versions still 1), and the v1 tables and `luna.assets.importer.v1` are deleted.
- **Descriptions** are read from `<path>.luna` on every `asset.import` (natively; the browser reads no files and imports with the `id` argument). `[when]` sections resolve for `luna_app::builtin_tags()` (made public; A9 adds the project's tags). The header takes `id`, `importer` and `preset` only, and its lines must name the settings component (full or short name), else INVALID at the line; a description without `importer=` takes the extension's default. A source without a description gets `[import id=… importer=…]` written beside it when the root is an existing directory (the id from the `id` argument, else drawn new), and the index is refreshed; elsewhere its id is kept in memory only. `path_asset_id` and path-derived ids are gone.
- **Settings.** The preset is found by id in the index, else by its path hint, must be kind `preset` with the same `importer=`, and is read alone first so its errors name its file. The preset's lines and then the description's are read by `read_scene` as one `[scene]` section; the root it spawns is the scratch settings entity, given the component's default when no line names it. The project's and package's `[importer]` step waits for A9.
- **Running.** The importer writes onto a fresh entity, not the asset; its tree is saved (`save`, so references leaving it become `asset_refs`), despawned and cached. The output, imported or from the cache, gets the part sections and is then loaded into the asset entity in place by `load_into`: entities are matched by `Name` path, matched ones take the new rows and blobs, old ones without a counterpart are despawned, new ones are attached, entity fields are repointed and asset references resolved. So every import, cache hit and reimport writes into the same entities and references to the asset and its parts survive. Components and blobs the new tree lacks stay (shortcut, marked in the code: the UI's rich text keeps its copy of a texture's texels on the asset entity, which removing them broke).
- **Key and cache.** The key (`import::cache_key`, a function of these inputs alone) is FNV-1a 128 over the source's hash, the table name and version, the settings component's name and row bytes, each dependency line with its file's hash or its asset's `Asset.key`, and `luna_ecs::SNAPSHOT_FORMAT` (made public). `Asset.key` (`import::asset_key`) hashes that key again with the model's hash of the description's entries (F3; the canonical text of the part sections before it), so a changed entry applies again without importing and a comment changes nothing; the cache entry holds the plain key, since it holds the output before parts. An entry is `LUNAIMPT`, the key (`u128`, little-endian) and the binary scene, written by `database::write_whole` (a temporary name, then a rename) only when the root is a directory; only `<id>.scene` is read, so a leftover temporary file is ignored. When the asset already holds the same `Asset` (key, importer, version, `READY`; `import::is_current`, never true for a cook), or the cache holds the key, no importer runs and `cached` is true; `force` skips both.
- **Parts.** `read_parts` reads the description's sections after the header as a variant whose header is `[scene from=@#<id>]`, its `find` giving the output just loaded, so A5's machinery applies unchanged (`root/…` paths, overrides, `use=`, added entities, `[remove]`); the root's `PrefabInstance` and its record are dropped. The parts `use=` replaced are kept per import (`Database::used`), and `resolve_refs` follows a reference to such a part, or below it, to the replacing asset, so `@a.txt#…:hello` from another file reaches the extracted file. The pipeline never writes descriptions after creating them, so `use=` stays as written.
- **Dependencies.** A `file` line's file is read and attached to `source` as a child named by the path as written, holding blob `luna-scene::source`; an `asset` line's source is imported (so a stale dependency imports first) or its entity file loaded, and the asset entity is attached under `source` for the call and detached after. A cycle of `asset` dependencies is INVALID, naming its files (`a.txt -> b.txt -> a.txt`; A8): `database::enter_import` adds a source to those being imported and returns a guard that takes it out again when it drops, however the import ends.
- **Failure.** An importer error, a part section error or a failed load marks the asset entity (spawned if new) `FAILED`, caches nothing and returns the error; the next import runs again.
- **Watch.** `luna-scene::AssetSettings { watch_ms }` (unit `ms`) is on the `luna.assets` singleton: 500 in native debug builds, 0 in release builds and in the browser. The exclusive system `luna.assets.watch` (`Last`) keeps, per loaded asset, its files (an import's source, description, preset and dependencies; an entity file itself) with their size and time when it loaded, and every `watch_ms` imports again, or reads again in place through `load_file` and `load_into`, the assets whose files changed. A failed retry is logged once per change. With `watch_ms = 0` it reads one component and returns: 18 ns per frame more than an App without `luna.assets` (gate `the_watch_system_costs_nothing_when_off`, ≤ 100 ns; release, pinned on the build machine).
- **Others.** An entity file's `Asset.importer` is now `u32::MAX`, as A6 documented. Contract files write `settings=<component>` in an `[importer]` section. `luna.render_import` registers `ImageImport { max_size #[unit(px)], flip_y }` (flip, then scale down until the longer side is `max_size`; A8 replaced repeated halving, which landed below the limit) and `MeshImport { scale }` (positions scaled before building). The demo has `video/clip.ogv.luna` (`c3x8w2m5qa`, `luna.video.ogv`, used from A8); it still passes its descriptions' ids, since the browser has no files, and natively below an existing root it imports through the descriptions, its second start reading every asset from the cache (`examples/demo/tests/imports.rs`).

## 8. Source formats in this map

| Source | Importer | Settings component | State |
|---|---|---|---|
| `.png` | `luna.render_import.image` | `luna-renderer::ImageImport { max_size: u32 #[unit(px)], flip_y: bool }` (0 = no limit) | built; settings added |
| `.jpg`, `.jpeg` | `luna.render_import.image` | same | built (A8): the `image` crate's JPEG decoder (`zune-jpeg`) |
| `.svg` | `luna.render_import.svg` | `luna-renderer::SvgImport { width, height: u32 #[unit(px)] }` (0 = the document's size) | built (A8): rasterized with resvg (already used by `luna-ui`) |
| `.obj` | `luna.render_import.mesh` | `luna-renderer::MeshImport { scale: f32 }` | built (native only); settings added |
| `.lvgm` | `luna.render_import.lvgm` | none | built |
| `.gltf`, `.glb` | `luna.render_import.gltf` | `luna-renderer::GltfImport { scale: f32, cameras: bool, lights: bool, max_texture_size: u32 #[unit(px)] }` | built (A8): meshes (built into virtual geometry, native only, like OBJ), metallic-roughness materials, images, the node tree as the `scene` part with `Transform`, `MeshInstance`, `Camera` and lights. Uses the `gltf` crate (a new dependency) |
| `.ttf`, `.otf`, `.ttc`, `.otc`, `.woff`, `.woff2` | `luna.ui_import.font` | none | built |
| `.ogv` | `luna.video.ogv` | none | built (A8): `VideoStream` and its Ogg blob, as `luna.video` builds them today |

**As built (A8).** `crates/luna-renderer/src/import.rs`, `src/import/gltf.rs`, `src/import/svg.rs`, `crates/luna-video/src/module.rs`; tests in `crates/luna-renderer/tests/import.rs` and `gltf.rs`, `crates/luna-video/tests/import.rs`, `examples/demo/tests/ship.rs` and `ui_panel.rs`. The test model is a stand-in for the examples' ship (`crates/luna-renderer/tests/assets/gen.py` writes `ship.gltf`, `ship.bin`, `ship.glb` and `flag.png`).

- **Tables.** New tables start at v1: `luna.render_import.svg.v1`, `luna.render_import.gltf.v1` (entry 0 `import`, entry 1 `scan`) and `luna.video.ogv.v1`. `luna.render_import.image.v2` takes `png`, `jpg` and `jpeg` (version 2: `max_size` changed its output); the JPEG decoder is the `image` crate's (`zune-jpeg`), PNG still goes through `png`, and the bytes' first two say which.
- **`max_size` scales to fit.** The image (and an embedded glTF image under `max_texture_size`) is scaled down, keeping its aspect ratio, until its longer side is the limit, each texel the mean of the texels it covers weighted by the overlap (rows, then columns): 3000 px under 2048 becomes 2048, not 750.
- **SVG.** `SvgImport { width, height }`: both 0 take the document's size, one 0 keeps the document's aspect ratio. resvg without its text feature, as in `luna-ui`, so text in a document is not drawn. Works in the browser.
- **glTF.** The `gltf` crate (1.4, default features off; `names`, `utils`, `KHR_lights_punctual`) is a native-only dependency; in the browser the importer returns FAILED. The scan lists each external buffer as `file` and each external image as `asset` (once each, percent-decoded; data URIs are inside); the import matches the source's children to those lines by order. Parts, below the asset in this order and only when non-empty: `textures/<name>` (images in a buffer view or a data URI, decoded as the image importer does, scaled to `max_texture_size`), `materials/<name>` (base colour, metallic and roughness factors, emissive, and the base colour, metallic-roughness and normal textures; an external image's texture is the image's own asset), `meshes/<name>` (a glTF mesh's triangle primitives as one virtual geometry mesh, positions times `scale`, missing normals computed from the faces, missing UVs zero; each distinct material a cluster slot), and `scene` (the default scene, else the first; every entity tagged `Prefab`, `scene` itself with an identity `Transform`). Nodes get `Transform` (translations times `scale`), `MeshInstance`, a perspective `Camera` with `active = 0` when `cameras` (orthographic cameras are left out: luna has none), and with `lights` a `DirectionalLight` (direction the node's scene rotation applied to -Z, `illuminance` the intensity) or a `PointLight` (spot lights too, without their cone; a light without a range gets `sqrt(100 * intensity)`, ranges times `scale`). Names are the file's, made words (other characters become `_`, a leading digit gets `_`) and unique among their siblings or group with `_<n>`; unnamed items are `texture_<i>`, `material_<i>`, `mesh_<i>`, `node_<i>` by their glTF index.
- **Design fix: `MaterialSlots` replaces the `luna-renderer::slots` blob.** §5.2 had importers write a material's slot list as entity bits in a blob, but an import's output is saved to a binary scene and loaded again, and a blob's bytes are not remapped, so the list pointed at the scratch entities. The slots are now Registry data: `luna-renderer::MaterialSlots { materials: [Option<Entity>; 16] }`. An instance whose `MeshInstance.material` names an entity holding it draws cluster slot `s` with `materials[s]` (none: the default material); the list wins over a `Material` on the same entity. Its references save, cache, load, instance and follow `use=` like any entity field. The glTF importer puts it on a mesh part whose primitives use several materials and points the nodes' `MeshInstance.material` at the mesh; a mesh with one material points at the material. `set_material_slots` and the blob are deleted. Shortcut (marked in the code): a mesh's materials past the 16th draw with the 16th.
- **Extracting an import's part.** `asset.create` of an entity below an import's asset (found by `Asset.kind = import` up the ancestors) also appends `[entity root/<part> use=@path#id]` to the import's description and imports it again, so the file replaces the part from then on (§6.4). The part's path becomes that section's name, so every name on it must be a word of the format: a part that was renamed to something else (`Left Door`) is refused as INVALID before the file is written, the references rewritten or the entity despawned. The glTF importer names its parts with words (`Left Door` in the source is the part `Left_Door`). The test extracts the ship's `materials/flag`, edits the file by hand, imports with `force` and again in a new session, and the hand-edited values stay.
- **Parts that name their own import.** `ship_hull_paint.luna` names `@models/ship.gltf#w84e430t70:textures/hull_albedo`, the import whose `use=` loads it. On a first import the file's early load (before the parts are applied) cannot find the part yet and logs a warning; the `use=` record then resolves when the output is loaded into the asset, where the part exists. `examples/demo/tests/ship.rs` applies `ship.gltf.luna` unchanged to the stand-in model, imports it again with `force` and in a new session, and checks the body on `scene/hull`, the removed `rigging_helpers`, `cameras = false` and both replaced materials.
- **OGV.** `luna.video` provides `luna.video.ogv.v1` and registers it when `luna.assets` loaded before it (through `provided_api`, so `luna.video` does not depend on `luna.assets`). The import writes the file as blob `luna-video::ogg` with `VideoStream` and `UiVideoStream`, the same `describe` the streams system uses; INVALID for a file that does not parse. The demo's clip is in its asset list now: the UI panel's video player plays the imported asset (`DemoUi.video`'s stream is pointed at it after the imports), and the demo has five cached imports.
- **Asset dependency cycles** are INVALID (§7.7, A7's note above): `luna.assets` keeps the chain of sources being imported and refuses one already in it.

Deferred, with reasons:

- **Audio** has no module yet.
- **Animation and skins** from glTF: luna has no animation.
- **KTX2 and Basis** textures: the renderer takes RGBA8 only.
- **WGSL shader files**: shaders are blobs written by code today, and a `.wgsl` importer is a few lines once a render pass is authored as a file.
- **FBX and `.blend`**: proprietary or unstable formats; convert to glTF.

## 9. Packaging

### 9.1 Cooking

`luna-asset pack <package>` cooks one package:

1. It builds the headless App with the package's tags active.
2. It starts from the roots: the project's `main_scene`, the package's `include`, and the assets matched by `include_paths`.
3. It loads each root as §7.5 does and follows references, collecting every asset reached.
4. For each asset it writes one **entry**: the binary scene of the asset's root (`luna_scene::save`, with `asset_refs` for references to other assets).
5. Raw files from `include_paths` (script sources, files read by path) become entries keyed by path.
6. It writes the project file in canonical text, the module manifests of native and script modules, and their docs when the package lists docs languages (`docs = [en]`), as text entries.

Sources, import descriptions, presets and settings never ship.

### 9.2 The pack

*Superseded by ADR 0045:* the pack's text entries are the data model as JSON (`luna.json`, `module.json`, `docs/<module>.json`; [`luna-files.md`](luna-files.md) §10.4); the container stands.

```
offset 0   "LUNAPACK", u32 format (1), u32 flags
           entry data, each entry 8-byte aligned
index      u32 count, then per entry, sorted by (id, path):
             u64 id (0 for raw and text entries), u32 kind (string), u32 path (string),
             u64 offset, u64 size, u32 flags (bit 0 reserved for compression)
           u32 entry numbers sorted by path
strings    the string table
trailer    u64 index offset
```

The index sits at the end, so cooking streams entries out first. Entries are stored uncompressed in format 1: the web server compresses transfers, and native packs are memory-mapped, so the OS page cache holds what reloads read ([`residency.md`](residency.md) §5.1). Compression is a flag a later format can use.

### 9.3 At runtime

- `luna.assets.v1` `mount { source }` adds a pack (the bytes in blob `luna-scene::source` of `source`, which the platform read or fetched). Later mounts win for the same id or path, so a patch or mod pack overrides the base (INV G40).
- A packaged native build maps its pack instead of reading it; the browser keeps the bytes it fetched. A load reads its entry where the pack holds it and copies it once into the Registry ([`residency.md`](residency.md) §5.1).
- `find { id }` looks the id up by binary search in each mount, newest first, then loads the entry with `Registry::load_remapped` and resolves its `asset_refs`.
- `find_path { path }` uses the path column, so code that names assets by path (rich text fonts) works in packaged builds too.

### 9.4 Per platform

Cooking runs every importer with the package's tags, so `[when web]` settings take effect and importers may write a platform's form (smaller textures today, compressed formats later). The import cache is shared: an asset whose resolved settings are the same on two platforms is imported once.

**As built (A12): packaging.** `crates/luna-scene/src/pack.rs` (the pack), `src/cook.rs` (packages and cooking), `src/database.rs` (mounts), `src/import.rs` (cooking an import); `crates/luna/src/tool.rs` and `src/bin/luna-asset.rs` (the tool), `src/project.rs` (packaged projects). Tests in `crates/luna-scene/tests/pack.rs` and `tests/assets.rs`, `crates/luna/tests/asset_tool.rs`, `examples/demo/tests/web_pack.rs`.

- **The pack** is §9.2 as written. A string reference is a `u32` byte offset into the string table, each string a `u32` length and UTF-8; data offsets are 8-byte aligned; an entry's kind is its file's kind (`scene`, a data kind, `import`; `project`, `module`, `api`, `docs` for text entries) or `raw`. `luna_scene::write_pack(Vec<PackEntry>)` sorts and writes; `Pack::read(bytes)` checks the magic, the format (1), that the index, every string and every entry's data lie inside the file (data between the header and the index), that entries are sorted by `(id, path)` without duplicates and the path list is sorted by path, and keeps the index in memory over the shared bytes; `get(id)`, `get_path(path)` and `entries()` read it. A pack that fails any check is refused whole.
- **Packages.** `luna_scene::Package` (re-exported as `luna::Package`; in `luna-scene` rather than `luna` because `asset.pack` cooks from `luna.assets`) is the header's schema (`name`, `platform`, `profile` required; `tags`, `include`, `include_paths`, `exclude_paths`, `docs`, `output`). `Package::from_text` refuses another platform than `linux`, `windows`, `macos` or `web`, another profile than `debug` or `release`, and sections other than `[importer <name>]` and `[singleton <module>]`; `[when]` sections resolve for the package's own tags, `feature_tags()`: `web`, or `native` and the OS; the profile; `tags`.
- **Cooking.** `luna_scene::cook(registry, &package) -> Cooked { pack, imported }` runs in the App that loaded the project, not a fresh one: it makes the package's tags the App's whole active set for the cook (`luna_app::set_tags`, new; the tags blob now holds the whole set once an App changed it, built-in ones included, so a web cook on Linux has no `native`, `linux` or `debug`) and puts the App's back after, and its `[importer]` sections replace the project's for the settings of every import (`Database::package`). Roots are the project's `main_scene` (read from the project text `luna.assets` keeps), `include`, and what `include_paths` globs match among the index's files (`*` and `?` within a path segment, `**` across them, `**/` also none): an entity file with an id or a source with a description is an asset root, another source a `raw` entry, descriptions, presets and schema files nothing. `exclude_paths` win over everything, references included. An entity file's entry is `read_doc` of it, exactly what `scene.load { path }` spawns; an import's is the importer's output, from the import cache when the key matches (else the importer runs and the cache is written), with its part sections applied, made without touching the loaded asset entity, so cooking for another platform never changes the running Registry's assets. The closure follows each entry's `asset_refs` records (and a part a description replaced with `use=` to the replacing asset). Text entries: `project.luna` canonical, holding the header with its `[when]` sections and the `[singleton]` sections of the project and the package (importer defaults are for cooking only); below the project's `module_dirs`, every manifest and API description, `docs` files when `docs` lists languages, and `.ts` and `.js` sources raw. `imported` lists the sources whose importer ran: none on a re-run over an unchanged project. Shortcut, marked in the code: a source imported from bytes the binary carries (the demo's meshes) has no file to import again, so its loaded asset ships as loaded (`save`) whatever the package's settings. The import cache holds one entry per id, so cooking for another platform's settings replaces the development entry, and the next native start imports that asset again.
- **Mounting.** `luna.assets.v1` is at minor 2 with `mount { source }` (entry 5, input `luna-scene::Mount { source }`, `INVALID` for a pack `Pack::read` refuses, before anything loads); `luna_scene::mount(registry, bytes)` is the same in Rust and `AssetsModule::with_packs` mounts at load, scanning nothing then. Mounts win over the project's files and newer ones over older: `asset_path`, `find_path` and the database's id and path lookups ask them first, `load` and `load_path` spawn a mounted entry as `load_file` spawns a file (its `AssetId`; an `Asset` of its kind unless the entry holds one; `Prefab` on every entity of a `scene`; references resolved), `scene.load { path }` of a mounted asset loads its binary scene as a new live tree and of a text entry reads its text, and `asset.list` lists mounted assets. Not done: a reference to a part an import's `use=` replaced is followed only in an App that imported it (`Database::used`); a pack does not carry that map.
- **`asset.pack { package }`** finds the `.luna` file of kind `package` whose header names `package`, cooks it and writes the pack to `output` (through a temporary file), returning `{output, entries, imported}`; FAILED in the browser. `pack` joined `testing::VERBS`.
- **Packaged projects.** `luna::Project::from_pack(bytes)` reads the pack's `project.luna` for the build's built-in tags, with `packs` in place of the deleted `files` and no root; `Project::open` of a `.lpk` file does the same, so `run_project("game.lpk", …)` runs a packaged native build. The App mounts the packs instead of scanning, and module manifests and script sources below `module_dirs` come from them (`luna_script::load_files`).
- **The tool.** `luna::asset_tool(args, project, linked)` builds the project's App with `luna.renderer` on the null backend (offscreen, 1 x 1) and without its main scene, and runs `check [fix]` (`asset.check`; each error to stderr as `path:line:col: message`, exit 1 when there are any), `import` (`asset.import` of every `import` asset, printing those whose importer ran), `pack <package>` (`asset.pack`) or `id` (a new id that no listed asset has). `--project <file>` picks the project; a bad command line exits 2. The `luna-asset` binary is it with no game modules and `project.luna` in the working directory. Design fix: a project that lists a game's own static modules needs them in the tool, so a game runs the tool from its own binary; the demo's is `luna-demo asset <command>` (`luna_demo::asset_tool`), which imports the generated meshes as the demo does.
- **The demo** has `assets/packages/web.luna`, the example byte for byte. `build_web.sh` runs `luna-demo asset pack web` after the wasm build; `web/index.html` fetches `pkg/demo.lpk` while the module initialises and calls the wasm export `start(pack)` (no longer `#[wasm_bindgen(start)]`), which runs `Project::from_pack`. The browser build embeds no sources any more; the `demo` entry loads the picture, font and clip its UI panel names by path with `load_path`, from the pack in the browser. The pack has 12 entries (the scene, five imports, the font licence raw, the project, the counter module's manifest, source, test and docs). `browser_smoke.py` checks with `asset.list` that those assets are the pack's and loaded.

**As built (R3): the mapped pack.** `Pack` keeps its bytes behind one shared handle that clones share: `Pack::map(path)` maps a pack file natively (`memmap2`), and `Pack::read(bytes)` keeps the bytes it is given without copying them (the browser's fetched pack). `Project::open` of a `.lpk` maps it, so the process holds the index and the project text and the OS page cache holds the rest; a pack must not be rewritten while it is in use (`asset.pack` writes a new file and renames it over the old one, which leaves a mapping of the old one as it was). A load from a mount reads the entry in place, after the database's lock is released, and `load_into` moves blobs onto their target instead of copying them, so each payload byte is copied once from the pack into the Registry ([`residency.md`](residency.md) §13).

## 10. The Registry side

| Item | Kind | Owner |
|---|---|---|
| `luna-scene::AssetId { id: u64 }` | component (replaces `Guid`) | `luna.scene` |
| `luna-scene::Name { name: u32 #[symbol] }` | component | `luna.scene` |
| `luna-scene::PrefabInstance { prefab }` | component (kept) | `luna.scene` |
| `luna-scene::Asset { kind, importer, version, key: [u32; 4], state }` | component (changed) | `luna.assets` |
| `luna-scene::AssetSettings { watch_ms: u32 #[unit(ms)] }` | singleton component; residency adds `ram_budget_mb`, `idle_ms`, `sweep_ms`, `reload_mb` ([`residency.md`](residency.md) §4) | `luna.assets` |
| `luna-scene::asset_refs` | blob (replaces `guid_refs`) | `luna.scene` |
| `luna-scene::value` | blob: one value in the text form, exchanged with codecs (replaces `luna-scene::json`) | `luna.scene` |
| `luna-scene::deps` | blob: an importer's scan output | `luna.assets` |
| `luna-scene::keep_chars` | blob on an import's settings entity: the characters (UTF-8) a cook has a font importer cut the font to | `luna.assets` |
| `luna-scene::lacking_chars` | blob on the asset: the characters asked for that a cut font lacks, written by its importer | `luna.assets` |
| `luna-scene::import_error` | blob on the asset: why an importer failed, which the import's error gives after the source's path | `luna.assets` |
| `luna.scene.codec.v2` | API: `register { blob, codec }`; codec entries 0 decode the value text into the blob, 1 encode it | `luna.scene` |
| `luna.assets.importer.v2` | API: `register { extension, importer, version, settings }` | `luna.assets` |
| `luna.assets.v1` | API: `find { id } → entity` (chunk), `find_path { path: symbol } → entity` (chunk), `load { id } → entity`, `load_path { path } → entity`, `mount { source }`, `register_kind { kind, component }` (exclusive) | `luna.assets` |

Blob codecs exchange the value text of §2.3 rather than JSON, so a codec writes `{kind = box, half_extents = (2, 1, 2)}` with its fields in the order it chooses, and scenes contain no JSON. `luna-physics-module` moves its shape and path codecs to v2.

`scene.load { scene: text | bytes | path, parent? }` and `scene.save { root, path?, binary? }` work on text. Saving without a path returns the text (or the binary scene with `binary`), and with a path writes the file, keeping its id. The path forms need the asset database (A6). The binary `scene` blob entries of `luna.scene.v1` are unchanged.

## 11. Agents and C

*Superseded by ADR 0045:* `scene.load`, `asset.get`, `asset.save` and `asset.check` take and return the data model as JSON ([`luna-files.md`](luna-files.md) §11).

Assets are files and formats, which paradigm §15.1 assigns to capabilities. The data they become is Registry data, which agents reach with `script.eval` (R6.1).

| Capability | Does |
|---|---|
| `asset.list { kind?, under? }` | ids, paths, kinds and states from the index or packs |
| `asset.stats` | what loaded imports hold in RAM, per payload blob, by residency state, and the unload and reload counters ([`residency.md`](residency.md) §8) |
| `asset.get { id \| path }` | the file's canonical text, its kind, its references and what references it |
| `asset.save { path, text }` | parse, check, write in canonical form; a new file gets an id; errors as `{path, line, col, message}` lists (`INVALID`) |
| `asset.check { path?, text?, fix? }` | diagnostics without writing (with `fix`, rewrite hints, names and layout) |
| `asset.move { from, to }` | move a file with its description; rewrite path hints in the project |
| `asset.remove { path }` | delete a file and its description; report references left dangling |
| `asset.import { path, force? }` | import now (kept, now through descriptions) |
| `asset.create { entity, path }` | extraction (§6.4) |
| `asset.pack { package }` | cook (native only) |

`check` and `pack` join the verb list (paradigm §15.2): nothing else says "validate without effect" or "cook into a pack". Each capability has a doc entry with an `eval` example such as `luna.invoke("asset.save", { path: "materials/blue.luna", text })`.

In eval, `luna.api("luna.assets.v1")` loads and finds assets by id, so scripts and agents get the asset entity and edit its components like any other data. In the browser, `asset.save`, `move`, `remove` and `pack` return `FAILED` ("no project files in the browser").

C gets no new functions: `luna_api_call` reaches `luna.assets.v1`, and capabilities are invoked as today.

## 12. Migration

No compatibility layer: each old form is converted once and its code deleted (the engine is in development).

| Today | Becomes | Slice |
|---|---|---|
| `luna_scene::from_json`, `to_json`, `scene.load {scene: json}` | the text reader and writer, `scene.load {scene: text}` | A4 |
| `examples/demo/assets/scene.json` | `scene.luna` (as in `assets-examples/scene.luna`), and `sphere.lvgm.luna`, `cube.lvgm.luna`, `checker.png.luna`, `fonts/Inter_Regular.woff2.luna`, `video/clip.ogv.luna` | A4, A7 |
| `examples/gameplay/damage_zone.json` | `damage_zone.luna` | A4 |
| JSON scenes inside tests, docs examples, `combat.test.ts`, `browser_smoke.py`, `luna-mcp` tests, C tests | the text form | A4 |
| `luna-scene::Guid`, path-hash ids, `guid_refs`, `asset_guid` (also in `luna-ui` rich text) | `AssetId` and descriptions, `asset_refs`, `luna.assets.v1` `find_path` | A2, A6 |
| `luna-scene::json` blob, `luna.scene.codec.v1` | `luna-scene::value`, `codec.v2` | A4 |
| `luna.assets.importer.v1` | `importer.v2` | A7 |
| `ModuleManifest::from_toml`, `<stem>.toml` sidecars (hot and script modules, examples) | `from_text`, `<stem>.luna` | A10 |
| `crates/*/docs/*.toml` and hot modules' `docs/*.toml` (45 files) | `docs/*.luna` | A10 |
| `crates/*/api/*.json` and locks (58 files) | `api/*.luna` | A10 |
| the `toml` dependency | removed | A10 |
| the demo's `app()` assembling modules in Rust | `project.luna` and `luna::run_project` | A9 |
| the web demo importing in the browser | the demo's `web` pack | A12 |

## 13. Measurements

From INV §4. The prototype parses the demo scene (15.4 KB of text, 48 KB as JSON) in 84 µs, against serde_json's 142 µs, and a 9,901-entity scene in 8.3 ms against 15.7 ms. The writer takes 46 µs and 4.5 ms. That is fast enough to load text directly in development and to save on every edit. The binary pack is for shipping, not for speed in development.

## 14. What this design does not do

- No editor (map #190's scope); the format is shaped so one can be built (canonical writer, kept comments, names).
- No signal connections, metadata, templates or constants; no post-import scripts (INV §3).
- No references inside blobs; no typed entity references.
- No streaming or partial loading of packs; no compression or encryption.
- No unloading: [`residency.md`](residency.md) turns imports nothing uses into stubs and reads them back.
- No text loading or hot reload in the browser (§7.9).
- No localization remaps. *Superseded by #437:* a language's string table remaps assets with baked text, and a switch reloads the remapped assets in use through the residency reload path ([`localization.md`](localization.md) §8).

## 15. Slices

Drafts in [`assets-slices/`](assets-slices/). The parser, the writer and the id scheme come first.

| Slice | Contents | Depends on |
|---|---|---|
| A1 | `luna-format`: parser, document, values, canonical writer, diagnostics, serde bridge | — |
| A2 | Asset ids and names: the id type, `AssetId` and `Name`, `Guid` replaced | A1 |
| A3 | Field hints on component descriptors, and on the engine components the format uses | — |
| A4 | Scene files: entity sections against descriptors, codecs v2, `scene.load`/`save` on text, JSON scenes migrated | A1, A2, A3 |
| A5 | Composition: instances, part overrides, removal, variants, `use=`, the writer's diff against prefabs | A4 |
| A6 | The asset database: project root, scan and index, shared data assets, kinds, moves and collisions, `luna.assets.v1`, asset capabilities | A4 |
| A7 | The import pipeline: descriptions, `importer.v2` with settings, presets, cache, parts, dependencies, hot reload, existing importers moved | A5, A6 |
| A8 | New source formats: glTF and GLB, JPEG, SVG, OGV | A7 |
| A9 | The project file, feature tags and `[when]`, `luna::run_project`, the demo run from its project | A6, A7 |
| A10 | Module files in the format: manifests, docs, API descriptions; `toml` removed | A1 |
| A11 | Contract files and offline checking | A4 |
| A12 | Packaging: packages, cooking, the pack, mounting, the `luna-asset` tool, the web demo on a pack | A7, A9 |
