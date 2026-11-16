# luna's files: TOML on disk, JSON on the wire, Markdown for docs, declarations in code

Resolves the design ticket #410 of map #406. The decisions it turns into a design are the thirteen of #409 and the human's amendment to decision 10 (operation docs take TOML front matter between `+++` lines, so luna has no YAML); the evidence is the research of #407 ([inventory](../research/luna-files-inventory.md), "INVENTORY §n", requirements R1–R20 and patterns P1–P9) and #408 ([formats](../research/luna-files-formats.md), "FORMATS §n"). It replaces the syntax of [`assets.md`](assets.md) §2 ("design §n" below) and of every kind the `.luna` format holds today, and takes the files [`compiled-scripts.md`](compiled-scripts.md) (map #396) adds. Decision records: ADR 0045 (the formats and the data model), ADR 0046 (what code declares is not written again in files), ADR 0048 (reference docs are written in doc files, which supersedes 0046's reference docs from declarations) and ADR 0049 (doc translations live in one table per docs directory and language, which supersedes 0048's translation files). Slices: [`luna-files-slices/`](luna-files-slices/) (F1–F15, §20).

§8.7 adds the Chinese translations of the engine docs, designed by #439 from its six decisions (recorded on that ticket) and the research #438 ([docs translations](../research/docs-translations.md), "TRANSLATIONS §n"); slices F6–F9 build the mechanism and F14 translates.

*Design revision of 2026-11-14.* The human decided on #406 that reference docs live in separate doc files, not in code. The prose of components, channels, API entries, and host and C functions is Markdown with `+++` TOML front matter, one entry per file in the module's docs directory, and their structure still comes from the declarations and `abi.json`. Descriptions of fields and params are written where they help. Every translation was to be a file beside its English, which the next revision replaces with tables. Only capabilities and singletons are generated from code (ADR 0048). The revision rewrites §8.2 and changes §0, §1, §3.1, §8.3–§8.7, §9, §10.1, §10.4, §12.1, §16–§20 and the slices F7–F9, F12, F14 and F15. The lead's answers of the same day (descriptions optional, host and C functions as files, a std-only build helper) are part of it. Each changed passage says so where it replaces an earlier plan.

*Design revision of 2026-11-14 (translations).* Later that day the human decided on #406 that doc translations live in a separate translation table and that every entry goes in it (ADR 0049). Every translation, an operation's and every reference kind's, is an entry of one TOML table per docs directory and language, `docs/<lang>.docs.toml`, keyed by the entry's quoted id. No `*.<lang>.md` file is a translation any more. A new slice, F7a, split from F7 by the lead, builds the tables and moves F6's 22 translations into them. The English side of the first revision stands. This revision rewrites §8.7.1, §8.7.2 and §8.7.5. It changes §0, §1, §3.1, §8.1–§8.4, §8.7.3, §8.7.4, §8.7.8–§8.7.11, §13.1 and §16–§20, adds the slice F7a, and changes the slices F7, F8, F13 and F14. Each changed passage says so with *Revised 2026-11-14 (translations)*.

The engine is in development: nothing reads the old form after the last slice, and every file of the repository is rewritten once, by throwaway converters that are not committed.

## 0. The design in twelve points

1. **Three well-known syntaxes, one role each.** TOML for data people and agents write (the project, packages, module manifests, scenes, prefabs, data assets, import descriptions, presets), Markdown for operations (with TOML front matter between `+++` lines), JSON for what tools write and send (API locks, contract files, the index, build reports, schemas, the wire, packs). No YAML and no syntax of luna's own (§3).
2. **One data model.** A TOML file and its JSON form are the same tree of tables, arrays, strings, numbers and booleans; key order means nothing, order lives in arrays. The new crate `luna-data` holds it with positions, reads TOML natively and JSON everywhere, writes both, resolves `when` tables and hashes the tree; it replaces `luna-format` (§2).
3. **The kind is in the name.** `luna.toml`, `module.toml`, `<name>.<kind>.toml` (`crate.scene.toml`, `red.material.toml`, `web.package.toml`), `<source>.import.toml`, `docs/<name>.md`, `*.lock.json`; the scan knows a file's kind without opening it, and the kind table inside must agree (§3.1).
4. **Entity files are a kind table and `[[entity]]` tables.** The kind table holds the id, `from` and the root's components; each `[[entity]]` holds `name`, the composition keys (`parent`, `from`, `use`, `without`, `removed`) and its components, one inline table or dotted lines each; CamelCase keys are components (§4).
5. **References are strings with their sigils**: `"@path#id[:part]"`, `"@path"` (resolved by the index, the id added at the next save), `"&name"`, and `""` for none (§4.3).
6. **Values are in the field's declared unit**, colours arrays in the field's own space, enums and flags names, `f32` read exactly from the number's text (§4.4).
7. **Feature tags are `when` sub-tables** of the table they change, the one naming more tags winning and ties refused, in the project, packages, manifests, import descriptions and presets (§2.6).
8. **Every tool write of an existing file is an edit** through `toml_edit`: untouched keys, comments and layout stay byte for byte; a Registry save diffs by entry name and key. New text has one canonical layout; files need not be in it, and hashes and packs use the data model (§3.4, §3.5).
9. **Module manifests keep only what is read before code runs and is not said by code**: name, version, ABI, entry file or library, requirements, provided and used API tables, grants, limits, determinism, docs directory, and the components opened to the `gpu` grant. Contract lists, labels and `build` leave the file (§7).
10. **API tables are declared in code**: Rust `api!` over `component!` or `layout!` records, TypeScript `api()` over `record()`s; sizes and offsets are computed, the description is generated JSON without doc text, and `api/<table>.lock.json` is a snapshot a test writes on request (§9).
11. **Reference docs are Markdown files, their structure from declarations** (revised 2026-11-14, ADR 0048). A component, channel, API entry, host or C function has a file of its own in its module's docs directory (`docs/component/UiTextEdit.md`, `docs/api/<table>/<entry>.md`, `docs/c_function/luna_docs_get.md`). It holds front matter like an operation's, then its details, its examples, and descriptions of its fields or params where they help. Types, units, params and statuses come from the declaration (`abi.json` for host and C functions) and are never written there. Only capabilities, whose `CapabilityDesc` MCP reads at run time, and singletons are generated from code. The docs store serves enabled modules from their files and declarations, modules that are not loaded from the docs directory their contract file names, and the browser from the pack (§8). Chinese sits beside the English in one table per docs directory and language, never in code (`crates/luna-ui/docs/zh-CN.docs.toml`). Each entry is keyed by its quoted id and marked with a hash of the English it was made from (revised 2026-11-14, ADR 0049). `lang` asks for it, English is the default, and every entry says its `lang` and whether it is `stale` (§8.7).
12. **Schemas and diagnostics**: one generated JSON Schema per kind for editors (Taplo's `.taplo.toml` associates them), the structural schema as the MCP input schema of `scene.load`, `asset.save` and `asset.check`, and `path:line:col: message` (or a JSON Pointer on the wire) for every error, with messages that say what to write for TOML's traps (§12, §13).

## 1. Concepts

| Concept | Meaning | Where |
|---|---|---|
| Data model | The tree every file of §3 holds and every tool sends: tables, arrays, strings, integers, floats (with their text), booleans; no null, no dates | `luna-data` |
| Kind | What a file is: `project`, `package`, `module`, `scene`, a data kind (`material`, …), `import`, `preset`, `operation`, `reference doc`; generated: `contract`, `index`, `report`, `update`, `lock`, `schema` | the file name (§3.1) |
| Kind table | The top-level table named for the kind (`[scene]`, `[material]`, `[import]`, `[module]`, …): the file's own fields and, in an entity file, the root's components | every TOML file |
| Entity entry | One `[[entity]]` table of an entity file or an import description: an entity of the file, an instance, or a part of an instance | §4 |
| Name path | An entry's `name` or `parent`: names joined by `/` (`crate_2/lid`, `root/scene/hull`) | §4.2 |
| Feature override | A `when.<tags>` sub-table of the table it changes | §2.6 |
| Edit | A tool's write of an existing file: the parsed document changed in place, comments and layout kept | §3.4 |
| Canonical layout | How new text is laid out; files need not be in it | §3.5 |
| Declaration | Code that registers or provides something (`component!`, `api!`, `component()`, `api()`, `CapabilityDesc`, an `abi.json` function) and says its structure: names, fields and their types and hints, records, statuses. A `CapabilityDesc` also carries the text its entry is generated from | §8, §9 |
| Operation | A Markdown doc of one task: front matter, goal, steps, examples | §8.1 |
| Reference doc | A Markdown doc of one component, channel, API entry, host or C function, in its kind's directory of the module's docs directory: front matter, details, examples, and descriptions of fields or params where they help | §8.2 |
| API lock | `api/<table>.lock.json`: the last released description of a table, a generated snapshot | §9.4 |
| Translation | A doc entry's text in another language: an entry of its docs directory's translation table for that language, under the entry's quoted id, holding the translated fields and `source`, the hash of the English it was made from | §8.7 |
| Translation table | `<lang>.docs.toml` in a docs directory: every translation of that directory's entries into one language, operations, reference docs, capabilities and singletons alike | §8.7.1 |
| Stale translation | A translation whose `source` is not the hash of its English as it is now: served marked `stale`, reported by `check_docs` | §8.7.2 |

## 2. The data model

### 2.1 Values

| Value | TOML | JSON | Notes |
|---|---|---|---|
| boolean | `true` | `true` | |
| integer | `42`, `-3`, `0xff`, `1_000_000` | `42` | `i64` |
| float | `0.5`, `-0.0`, `1e-7`, `inf`, `nan` | `0.5`; `"inf"`, `"-inf"`, `"nan"` (§2.4) | `f64` and, when read from text, the text itself (§2.3) |
| string | `"…"`, `'…'`, `"""…"""`, `'''…'''` | `"…"` | UTF-8 |
| array | `[a, b]` | `[a, b]` | the only order in the model |
| table | `[t]`, `t = { … }`, `t.k = …` | `{ … }` | keys unique; their order means nothing |

There is no null: TOML has none, and JSON `null` is refused with a message naming `""` (the empty reference) or "leave the key out" (a default). TOML dates and times are refused ("luna takes no dates; write the value as a string or a number in the field's unit"). Absent stays apart from empty: a missing key is the default, `[]` and `""` are values (R9).

### 2.2 Key order means nothing

Tables are maps. A reader takes keys in any order and writes nothing that depends on it; everything ordered is an array: entities (`[[entity]]`), a project's `modules`, a package's `include_paths`. This is what lets one tree live in TOML, in JSON, in every agent's parser and in every language's map type (decision 2). The model keeps keys in the order it read or built them only so that diagnostics come out in reading order and new text comes out in the writer's order (§3.5).

### 2.3 Positions and number text

Every key and value read from TOML carries its 1-based line and column (columns in characters), so every error names `path:line:col` (R19, INVENTORY P8: today values carry no spans and list elements get their line's). A value read from JSON carries no position; a reader names it by its JSON Pointer (`/entity/3/RigidBody/shape`), built from the path it walked.

A float read from TOML keeps the text it was written with (`toml::de::DeFloat::as_str`), so an `f32` field parses the text itself and gets the nearest `f32`, never a double rounding through `f64` (design §2.7 "Scalars as written", decision 6). A float from JSON has no text: the MCP server hands a capability its arguments already parsed into `serde_json::Value`, whose numbers are `f64`, so an `f32` field takes the `f64` rounded to `f32` (§17). A float made by code has no text either; the writers write the shortest text that reads back to the same value at the field's width (§3.5).

### 2.4 In Rust: `luna-data`

A new crate, dependencies `serde` and `serde_json` everywhere and, natively only, `toml` and `toml_edit` (§15). It replaces `luna-format` (`Document`, `Section`, `Line`, `Value`, `parse`, `write`, `from_document`, `to_document`, `AssetId`; `luna-format/src/lib.rs:16-70`), whose users move off it slice by slice and which F13 deletes.

```rust
/// A value of the data model.
pub enum Value {
    Bool(bool),
    Int(i64),
    Float(Float),
    String(String),
    Array(Vec<Item>),
    Table(Table),
}

/// A float and, when it was read from TOML, its text: an `f32` field parses the text.
pub struct Float { pub value: f64, pub text: Option<Box<str>> }

/// A value and where it was written (`Pos::NONE` when code made it or JSON sent it).
pub struct Item { pub value: Value, pub at: Pos }

/// Keys in the order read or built; that order means nothing to readers.
pub struct Table(Vec<(Key, Item)>);
pub struct Key { pub name: String, pub at: Pos }
pub struct Pos { pub line: u32, pub col: u32 }

/// One error: where (a position in a file, or a JSON Pointer) and what to write instead.
pub struct Diagnostic { pub at: Where, pub message: String }
pub enum Where { Pos(Pos), Pointer(String) }
```

| Function | Does | Where |
|---|---|---|
| `toml::parse(text) -> Result<Item, Vec<Diagnostic>>` | TOML 1.1 to the model through `toml::de::DeTable::parse_recoverable`, every syntax error with its position and a luna message for TOML's traps (§13.1) | native |
| `json::parse(text)`, `json::from_value(&serde_json::Value)` | JSON to the model, through serde_json | everywhere |
| `Item::to_json() -> serde_json::Value`, `json::write(&Item) -> String` | the wire and pack form | everywhere |
| `toml::write(&Item) -> String` | new text in the canonical layout (§3.5) | native |
| `Edit::open(text)`, `Edit::apply(&new)`, `Edit::set`, `Edit::remove`, `Edit::push_entry`, `Edit::text()` | edits through `toml_edit::DocumentMut` (§3.4) | native |
| `from_item::<T>(&Item) -> Result<T, Vec<Diagnostic>>` | serde over the model for schema kinds (`deny_unknown_fields`, positions in errors), the bridge `luna-format/src/de.rs` was | everywhere |
| `when::resolve(&Item, tags) -> Result<Item, Vec<Diagnostic>>`, `when::conflicts(&Item)` | feature overrides (§2.6) | everywhere |
| `Item::hash() -> u128` | the model's hash (§2.5) | everywhere |
| `Reference::parse(&str)`, `Reference::to_string()` | `@path#id:part`, `@path`, `&name`, `""` (§4.3) | everywhere |
| `AssetId` | moved unchanged from `luna-format/src/id.rs:10-60` | everywhere |
| `build::json(path)` | for `build.rs`: a TOML file to its JSON in `OUT_DIR`, `cargo:rerun-if-changed` printed (§7.4) | build scripts |

The `toml` and `toml_edit` parts are behind `cfg(not(target_arch = "wasm32"))` in `luna-data`'s own manifest, so no feature has to be kept off and no TOML code reaches the web module (decision 2; FORMATS §5.2: 241–273 KB saved).

**As built (F1).** `crates/luna-data`, where the table above is less precise:

- **Signatures.** `toml::write(&Table, Width) -> String`: a file's root is a table, and `Width::F32` or `Width::F64` is the width of every float the call writes. `Edit::open(text, Width)` takes the width once; then `apply(&Table)`, `set(path, &Item) -> Result<(), String>` and `remove(path) -> bool` over a path of keys and entry indices (`["entity", "3", "MeshInstance", "material"]`), and `push_entry(key, &Table) -> Result<(), String>`, which refuses a key that holds no array of tables. `set` adds a missing key at the end of its table. `AssetId::parse` returns a `Diagnostic`, whose `message` keeps today's callers compiling. `Reference::asset(path, id, part)` builds a reference and refuses a path that holds `#` or `:`. `Table` has `new`, `with_capacity`, `get`, `get_mut`, `insert`, `remove` and `iter`. Models compare equal whatever their positions, number text and key order (`Item: PartialEq`), and floats compare by their bits.
- **Number text** is `DeFloat::as_str`, which drops `_` (`1_000.5` keeps `1000.5`).
- **JSON.** `json::parse` reads into the model directly, keeping the key order, and refuses `null`, a key written twice and an integer above `i64::MAX`, each at its JSON Pointer. A syntax error is at its line and column. `json::write` and `Item::to_json` write `inf`, `-inf` and `nan` as the strings `"inf"`, `"-inf"` and `"nan"`, since JSON has no such numbers; reading keeps them as strings, and a float field of a component takes those three strings as its numbers, so a contract file's NaN default or an entity's infinite field read back as written. `Item` implements `Serialize`, so `serde_json::to_string_pretty(&item)` gives indented JSON.
- **`from_item`** reads an enum only as the name of a unit variant. serde stops at its first error, so it returns one.
- **`when`.** `when::conflicts` checks every two overrides of a table with as many tags, since a build with both their tags has both. A tie is reported even when an override with more tags also sets the key. An override that is not a table is an error.
- **Edits** match entries only by `name`: an array of tables whose entries have none is written anew. A new header or entry prints after the table before it, with a blank line.
- **The canonical writer** keeps the model's key order and takes headers from the model's shape. Top-level tables and arrays of tables become headers. A top-level table holding only tables none of which is a component (`singleton`, `importer`, a project's `module`) gets a header per name. `when` sub-tables follow their table, and a root's own keys go before its first header.
- **Tests.** `crates/luna-data/tests/demo.scene.toml` was the demo scene converted for `speed.rs`; F2 converted the scene itself, and `speed.rs` reads `examples/demo/assets/demo.scene.toml`. `write.rs` reads written text with `toml` 0.8.23, a TOML 1.0 reader from the local cargo cache, as a dev-dependency. `web_graph.rs` reads `cargo tree`, as the slice says, not `cargo metadata`.

### 2.5 Hashes over the model

Hashes that covered canonical text hash the model instead, so a comment or a layout change re-imports nothing and moves no pack byte (decision 2):

- `Item::hash()` is FNV-1a 128 (the hash the index and import keys already use, `luna-scene/src/index.rs:157-164`) over a tagged byte form: a type byte, then a boolean's byte, an integer's `i64`, a float's `f64` bits, a string's length and UTF-8, an array's length and items, a table's length and its `(key, item)` pairs sorted by key bytes. Number text does not enter it.
- An import's `Asset.key` hashes its import key with the hash of the description's entries (today the canonical text of its part sections, `luna-scene/src/import.rs:457-468`).
- Pack text entries are the model as compact JSON with keys sorted (`json::write_sorted`), so a cook of unchanged files writes the same bytes.
- A hot update's signature (compiled-scripts §10) covers the same tagged form of the update without its `signature` key.
- `Item::hash64()` is FNV-1a 64 over the same tagged form. Written as 16 lower-case hex digits it is the `source` marker of a translation (§8.7.2), and of a translated message in a game's string tables (map #433, #436 decision 9), so luna has one staleness marker. F6 adds it.

### 2.6 Feature overrides: `when`

```toml
[importer."luna.render_import.image"]
ImageImport = { max_size = 4096 }

[importer."luna.render_import.image".when.web]
ImageImport = { max_size = 2048 }

[importer."luna.render_import.image".when."web+debug"]
ImageImport = { max_size = 512 }
```

- A `when` key of a table holds sub-tables keyed by tag sets: one tag, or several joined by `+`. An override applies when every tag of its set is active, and merges into its table key by key, tables recursively, arrays and scalars replaced.
- **Specificity, not order.** Active overrides apply from fewer tags to more, so the one naming more tags wins for a key both set; two active overrides with the same number of tags that set the same key are an error naming both (`luna.toml:31:1: ImageImport.max_size is set by when.web (line 28) and when.debug (line 31) with web and debug both active; give one of them both tags (when."web+debug")`). Document order is not data (§2.2), so "later wins" cannot be the rule.
- `when::conflicts` checks every combination of the tags a file names, so `luna-asset check` reports a tie that only some builds would meet (decision 7).
- `when` is allowed in every table of the project, packages, module manifests, import descriptions and presets; it is an error in entity files (a save from the Registry could not write it back, design §4.9), and in the front matter of doc files (§8.1, §8.2, §8.7.1). Built-in and custom tags are design §4.9's.
- `when::resolve` runs where `Document::resolve` runs today (`luna-format/src/lib.rs:84-113`, called from `luna-app/src/module.rs:230`, `luna/src/project.rs:140`, `luna-scene/src/import.rs:46`, `:162`, `:248`).

## 3. Files on disk

### 3.1 Names and kinds

| Kind | File | Kind table | Id |
|---|---|---|---|
| project | `luna.toml` at the project root | `[project]` | no |
| module manifest | `module.toml` in the module's directory (beside `Cargo.toml` for a mixed module) | `[module]` | no |
| package | `<name>.package.toml`; its name is `<name>` | `[package]` | no |
| scene, prefab | `<name>.scene.toml` | `[scene]` | yes |
| data asset | `<name>.<kind>.toml` (`red.material.toml`) | `[<kind>]` | yes |
| import description | `<source file name>.import.toml` beside the source (`ship.gltf.import.toml`) | `[import]` | yes |
| preset | `<name>.preset.toml` | `[preset]` | yes |
| operation | `docs/<name>.md` in a module's docs directory | `+++` front matter | no |
| reference doc | `docs/<kind>/<name>.md` in a module's docs directory: `component/UiTextEdit.md`, `channel/HitEvent.md`, `api/<table>/<entry>.md`, `host_function/log.md`, `c_function/luna_docs_get.md` | `+++` front matter | no |
| translation table | `<lang>.docs.toml` directly in a module's docs directory (`crates/luna-ui/docs/zh-CN.docs.toml`); JSON in packs | none: its top-level tables are entry ids, quoted (§8.7.1) | no |
| string table | `strings/<lang>.strings.toml` in the project root or a module's directory (`zh-CN.strings.toml`); JSON in packs | none: its top-level tables are message ids, and `assets` remaps ([`localization.md`](localization.md) §2) | no |
| API lock | `api/<table>.lock.json` in the providing crate or module | — | no |
| generated (never committed) | `.luna-cache/index.json`, `.luna-cache/contracts/<module>.json`, `.luna-cache/modules/<module>/report.json`, `.luna-cache/schemas/<kind>.schema.json`, `.luna-cache/imports/<id>.scene` (binary, unchanged) | — | — |

- **The scan** (`luna-scene/src/index.rs:166-188`, `:223-276`) takes a `.toml` file as luna's only by these names: `luna.toml`, `module.toml`, and `<stem>.<kind>.toml` where `<kind>` is a lower-case word. Everything else (`Cargo.toml`, `rustfmt.toml`, `pyproject.toml`, `.taplo.toml`) is not luna's and is no source either. The kind comes from the name, without opening the file (R1); the id is read from the kind table when the file is hashed, which the scan does only for files whose size or time changed. A file whose kind table is missing or names another kind is an error at its first line (`red.material.toml:1:1: a material file starts with [material]; this one has [scene]`). A game's string tables (`zh-CN.strings.toml`, map #433, #436 decision 1) have no kind table and no id, because their name already says the kind and the language and every top-level table is a key. The scan lists them as luna's files and not as assets, and does not open them. The docs' translation tables (`zh-CN.docs.toml`, §8.7.1) are a second such kind, listed and never opened in the same way. *Revised 2026-11-14 (translations):* the first revision of that day had dropped them. L1 had built the scan to read `zh-CN.strings.toml` as a data asset of a kind `strings` that no module registers. F7a lists both kinds of table as this bullet says (§17 item 42), telling them by their name's ending (*As built (F7a)*, §8.7).
- **Data kinds are registered at run time** (`luna_scene::register_kind`, `luna-scene/src/assets.rs:275`), after the scan ran (`luna.assets` loads first, design §5.5 A6). The index records the word as the kind; `asset.check` reports a word that is no kind it knows (`foo.bar.toml:1:1: no file kind is named "bar"; kinds: scene, material, input, theme, import, preset, package`).
- **References name files by their paths**, so `@materials/red.material.toml#e4k62kd2pa`; a reference to an imported source names the source (`@models/ship.gltf#w84e430t70`), not its description. Path hints go stale on a rename and the writer refreshes them as today (design §5.4).
- **`.luna` is retired.** No reader takes it. *As built (F13)* (#432): `luna-format` is deleted. A `.luna` file left in a project is a source, so no asset, and the scan logs once, when it first reads the file or reads it changed, the name its text has now: `` `scenes/old.luna` is in a text format luna no longer reads, so it is no asset; its text belongs in `scenes/old.scene.toml` `` (`luna.toml` for a project, `module.toml` for a manifest, else `<stem>.<kind>.toml` by the kind its header line names). `asset.check`, `asset.save`, `asset.get`, the scan's repairs and the cook read TOML only, and `api`, `contract` and `index` are no file kinds. A docs directory reads Markdown files and translation tables only, and `check_docs` no longer looks for `.luna` files there.

### 3.2 TOML as luna uses it

- The reader takes **TOML 1.1** (multi-line inline tables and trailing commas, which agents write; FORMATS §3.1); the writer emits **TOML 1.0**, so tools that know only 1.0 read every file luna writes (decision 8; every rewrite of FORMATS §4 is also 1.0).
- A component or blob is **one inline table or dotted lines, never both** (`Transform = { … }` or `Transform.scale = …`); TOML itself refuses the mix, and luna's message says which form to keep (§13.1).
- Keys holding `.`, `::`, `/`, `+` or spaces are quoted: `"luna-scene::Transform" = {}`, `[singleton."luna.script"]`, `when."web+debug"`, `"luna.scene" = "*"`.
- Comments are `#`, on their own line or after a value. They are the file's: luna writes none, and keeps every one an edit does not remove (§3.4).

### 3.3 The reader

- `luna_data::toml::parse` reads with `toml::de::DeTable::parse_recoverable` (`toml-1.1.4/src/de/parser/detable.rs:32`), which keeps a byte span on every key and value and the text of every integer and float (`DeInteger::as_str`, `DeFloat::as_str`, `devalue.rs:43`, `:98`) and returns every syntax error it can recover from, not only the first (today the parser stops at the first, design §2.7 A1). Spans become line and column through one line table per file.
- Loads never use `toml_edit`: FORMATS §5.1 measured `DeTable` with spans at 20.6 ms for 10,002 entities against 28.3 ms for `toml_edit::Document` and 36.8 ms for `DocumentMut`.
- Schema kinds (project, package, manifest, front matter) are read by `from_item::<T>` into their Rust types, whose serde attributes stay (`deny_unknown_fields`, defaults); an unknown key names its line and the nearest known keys. Entity files and settings are read against component descriptors (§4).

### 3.4 Edits: what a tool's write keeps

Every tool write of an existing file is an edit of its document through `toml_edit::DocumentMut` (decision 8), which keeps "comments, spaces and relative order" and gives back a parsed file byte for byte (FORMATS §3.1, §5.1):

- **Untouched** keys, values, entries, comments, blank lines and layout stay byte for byte.
- **A changed value** is replaced in place; the key's decoration (the comment lines above it, its trailing comment) stays. Inside an inline table only the changed field's value is replaced.
- **A removed key or entry** leaves with the comments attached to it (`toml_edit` keeps comment lines above a key or `[[entity]]` header in that item's decoration).
- **A new key or entry** goes to its canonical place (§3.5): after the last kept key or entry that comes before it there, in the form of §3.5.
- **Values compare as numbers**: a value whose text reads as the new value at the field's width (`0.50` for `0.5`, `20` for `20.0`, an `f32` field's text that parses to the same `f32`) is kept as written.

**A Registry save** (`scene.save { root, path }`, `asset.save` of a loaded asset, `asset.create`; `luna-scene/src/database.rs:701-781`) writes the tree to the model as today's writer does (§4.6), then diffs it against the file's current document: the kind table key by key; `[[entity]]` tables matched by `name` (their name path), kept tables edited key by key, unmatched old ones removed, new ones inserted, the array then put in the new pre-order by moving the kept tables with their decoration. A comment therefore stays on the entity and the line it was written on whatever else moves (R18), which today's `keep_comments` (`database.rs:758-781`) approximates by re-attaching comments to a rewritten file. A save to a path with no file writes new text.

**Other tool edits** change only what they are about: path hints (`refresh_hints`, `database.rs:681-699`, and `index::edit_file`, `index.rs:405-418`), an id repair (`index.rs:277-354`: the `id` value only), `use` entries appended by extraction (`text.rs:36-46`), an id added to a path-only reference, a created import description. `asset.check { fix }` fixes hints, ambiguous short names and path-only references; it no longer rewrites layout, since files need not be canonical (design §7.8 `check fix` loses "non-canonical layout").

### 3.5 The canonical layout of new text

Used for every file a tool creates and every key or entry an edit adds:

- **Order.** The kind table first; then other top-level tables by name (`[importer."…"]`, `[module."…"]`, `[requires]`, `[singleton."…"]`), each followed by its `when` sub-tables in tag-set order; then `[[entity]]` tables in pre-order. In a kind table: `id`, `from`, `without`, then the schema's own fields in its declared order, then components by full name, then blobs by full name. In an entry: `name`, `parent`, `from`, `use`, `without`, `removed`, components by full name, blobs by full name. Fields in descriptor order.
- **Form.** A component or blob value is an inline table while its line is at most 100 characters, else dotted lines (`Material.base_color = […]`, one per field); a component at all its defaults is `Camera = {}`. An array longer than the line goes one element per line, indented four spaces, each followed by a comma. Strings are basic strings (`"…"`); a string holding newlines (a blob's text, a shader) is a multi-line literal string (`'''`) unless it holds `'''`, then a multi-line basic string. Keys are bare when they can be and quoted otherwise.
- **Numbers.** An `f32` field's value in the shortest text that reads back to the same `f32`, an `f64` field's likewise, an integer-valued float as an integer (`[0, 0.5, 0]`), negative zero as `-0.0`, and `inf`, `-inf`, `nan`. Integers in decimal.
- **Spacing.** One blank line before every table header but the first, none inside a table, one newline at the end, no comments.

`luna_data::toml::write` writes a model in the order its tables hold their keys; the scene writer (§4.6) builds them in this order. Files need not be in this layout: checks check content, and hashes and packs use the model (§2.5), so a hand-formatted file is never rewritten to be canonical (decision 8).

## 4. Entity files: scenes, prefabs and data assets

### 4.1 Shape

```toml
# A warehouse floor with crates and the ship: prefab instances, overrides on their parts,
# removed parts and components, and an entity added inside an instance.
[scene]
id = "sjmvgtf2de"
Transform = {}

[[entity]]
name = "floor"
RigidBody = { shape = "&floor_shape", motion_type = "static", layer = 0 }
MeshInstance = { mesh = "@cube.lvgm#14xjzccnr6", material = "&concrete" }
Transform = { translation = [0, -0.5, 0], scale = [20, 0.5, 30] }

[[entity]]
name = "floor_shape"
shape = { kind = "box", half_extents = [20, 0.5, 30] }

[[entity]]
name = "concrete"
Material = { base_color = [0.5, 0.5, 0.48, 1], roughness = 0.95 }

[[entity]]
name = "crate_1"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
Transform = { translation = [-2, 0.5, 0] }

# A label added under the first crate's lid.
[[entity]]
name = "label"
parent = "crate_1/lid"
MeshInstance.mesh = "@cube.lvgm#14xjzccnr6"
MeshInstance.material = "@materials/red.material.toml#e4k62kd2pa"
Transform = { translation = [0, 0.6, 0], scale = [0.3, 0.05, 0.3] }

# Only the lid of this one is painted.
[[entity]]
name = "crate_2"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
Transform = { translation = [0, 0.5, 0] }

[[entity]]
name = "crate_2/lid"
MeshInstance = { material = "@materials/red_glossy.material.toml#34ymbsdj8c" }

# A prop: no body, and no lid.
[[entity]]
name = "crate_3"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
without = ["RigidBody"]
Transform = { translation = [2, 0.5, 0] }

[[entity]]
name = "crate_3/lid"
removed = true

[[entity]]
name = "heavy"
from = "@prefabs/crate_heavy.scene.toml#8fmkxebgn4"
Transform = { translation = [0, 0.5, 3] }

[[entity]]
name = "ship"
from = "@models/ship.gltf#w84e430t70:scene"
Transform = { translation = [0, 0, -20] }
```

`docs/design/assets-examples/scenes/warehouse.luna`, converted (`warehouse.scene.toml`): 61 lines against 49. Its JSON form, the object `scene.load` takes and `asset.get` returns, is the same tree: `{"scene": {"id": "sjmvgtf2de", "Transform": {}}, "entity": [{"name": "floor", "RigidBody": {…}, …}, …]}`.

- **The kind table** (`[scene]`, or a data kind's `[material]`) is the root entity, named `root`. It holds the header keys (`id`, and for a variant `from` and `without`) and the root's components and blobs (decision 3).
- **`[[entity]]` tables** are the other entities, in pre-order (a parent before its children, siblings in order): an array of tables is TOML's ordered list, so sibling order rests on no key order (§2.2). A `[[entity]]` whose `parent` names an entity written after it is an error (`parent = "lid" names an entity written later; write the parent first`).
- **A data kind** (`material`, `input`, `theme`, and kinds modules register) is an entity file whose root holds the component the kind names (design §4.1); its kind table is named for the kind and its file is `<name>.<kind>.toml`.

### 4.2 Keys

| Key | On | Meaning |
|---|---|---|
| `id = "q5p7tre7gk"` | kind table | the asset's id (design §5.1); tools add it, a file handed to `scene.load` may leave it out |
| `name = "lid"` | entry | the entity's local name, kept as `luna-scene::Name`; required, unique in the file |
| `name = "crate_2/lid"` | entry | a name path with `/` addresses a part of an instance in the file: the entry's components replace the part's fields it sets, the rest stay; a path that names no part is an error, never a new entity |
| `parent = "crate_1/lid"` | entry with a plain name | adds the entity under that entity or part; absent, under the root |
| `from = "@…"` | entry | the entity is an instance of that asset (a prefab, a data asset or an import's part) |
| `from = "@…"` | kind table | the file is a variant of that asset; its root is the copy's root, its parts `root/<part>` |
| `without = ["RigidBody", "shape"]` | an instance, a part, a variant's kind table | takes those components or blobs off the copy |
| `removed = true` | a part | drops the part and its subtree; the entry holds nothing else |
| `use = "@…"` | a part | replaces the part by that asset; references to the part (in the file, or from other files through `:part`) reach the asset; the entry holds nothing else |
| `Transform = { … }` | any table above | a component: a key whose last `::` segment starts with an upper-case letter (`Transform`, `"luna-scene::Transform"`) |
| `shape = { … }` | any table above | a blob: any other key that is not a structural key |

- **Components and blobs** are named by their full name or by the part after `::` when it is unique among the descriptors the Registry and the contract files know (design §3.2); an ambiguous short name names every candidate. A full name is quoted (`"luna-scene::Transform" = {}`).
- **Blob names** may not be `id`, `name`, `parent`, `from`, `use`, `without`, `removed`, `when`, `importer` or `preset`; `register_blob` refuses them (decision 3).
- **Names** are any non-empty string without `/`, `:` or `#`, not starting with `&` or `@`: `/` joins name paths and `:`/`#` delimit references (§4.3). They no longer need to be words, so a part renamed to `Left Door` can be extracted (design §8 refuses it, because a section name had to be a word).
- **No templates, constants or includes** (design §6.5 stands).

### 4.3 References

| Written | Resolves to |
|---|---|
| `"&floor_shape"` | the entity of this file with that name; `"&root"` is the root |
| `"&crate_2/lid"`, `"&root/lid"` | an entity inside an instance of this file (a variant's or an import's parts start at `root`) |
| `"@cube.lvgm#14xjzccnr6"` | the asset with that id; the path is a hint the writer keeps current |
| `"@models/ship.gltf#w84e430t70:textures/hull_albedo"` | the entity below that asset at that name path |
| `"@prefabs/crate.scene.toml"`, `"@models/ship.gltf:scene"` | the asset at that path, through the index natively and `find_path` in a pack; the next tool save of the file writes its id (design §5.2's path-only form, never built until now: `luna-scene/src/text.rs:65-68` refuses it today) |
| `""` | none: entity 0 |

- A reference is a string, and its sigil is read only where a reference belongs: entity fields, `from`, `use`, `preset`, a project's `main_scene` and a package's `include` (decision 4). A string field or a blob string holding `"@x"` is a string. `name` and `parent` take name paths without a sigil.
- **The path** runs from after `@` to the first `#` or `:`, so asset paths may not hold `#` or `:` (a file named so is reported by the scan and cannot be referenced). An id is 10 characters of lower-case Crockford base 32 (`AssetId::parse`).
- **Finding referrers** stays a text search for `#<id>` before parsing (`referencing`, `luna-scene/src/assets.rs:672-685`); `references` and the hint refresh read every string that parses as `@path#id` with an id the index has, which an id's 50 random bits make unambiguous.
- In a binary scene nothing changes: `luna-scene::asset_refs` records (design §5.2).

### 4.4 Values

Field values are typed by the component's descriptor (design §3.1), now without spellings of their own (decision 6):

| Field | Written | Not written |
|---|---|---|
| a float with `unit(kg)` | `mass = 20` (in the declared unit) | `20kg`, `"20kg"`: a number carries no unit; the unit is in the schema, the editor's hover and the docs |
| `f32` | the shortest text that reads back to the same `f32`; integer-valued as integers | |
| a fixed array, vector, quaternion | an array of the exact length: `translation = [0, 0.5, 0]` | a tuple form |
| `color(linear)`, `color(srgb)` | an array of 3 or 4 numbers in the field's own space | `#hex`: a linear field's `#d93326` is `[0.69387174, 0.033104766, 0.019382361, 1]` |
| `values(…)` (an enum) | a name as a string, `motion_type = "static"`; a number without a name stays a number | a bare word |
| `flags(…)` | an array of names, `flags = ["repeat"]`; a bit without a name as a number in it | |
| `symbol` | a string | |
| an entity field | a reference (§4.3) | `none` |
| a blob through a codec | the codec's value in the model: `shape = { kind = "box", half_extents = [0.5, 0.5, 0.5] }` | |
| a blob without a codec | a string (text, a shader), in a multi-line string when long | `base64"…"` |

- **Bytes without a codec** were `base64"…"` (design §2.3) and no file in the repository holds one. A blob that holds bytes that are not UTF-8 text is written as `{ base64 = "…" }`, a one-key table no codec can be confused with, since such a blob has no codec. Decision 6 says "base64 strings": a bare string cannot be both a text blob and bytes, so the table marks which (§17).
- **Codecs take the model as JSON.** `luna.scene.codec.v2` hands a codec the value text of design §2.3 in blob `luna-scene::value` (`luna-scene/src/scene.rs:16-21`), and the physics codec converts that text to the JSON its readers take and back (`to_json`, `to_text`, `luna-physics-module/src/codec.rs:75-120`). `luna.scene.codec.v3` hands the value as JSON in the same blob and takes JSON back; the physics codec drops its conversion (`luna.physics.codec.v3`). The bump follows A4's from v1 to v2: the table's meaning changed.
- **Defaults are left out**, absent stays apart from empty (R9): a missing key is the field's default (or, on a part, the prefab's value); `[]` and `""` are values.

### 4.5 Composition, prefabs and variants

The semantics of design §6 stand; only the spelling changes. The crate prefab and its variant (`docs/design/assets-examples/prefabs/`):

```toml
# A wooden crate: a dynamic box with a lid on top. Scenes place copies of it with `from`;
# each copy gets its own shape and material entities, since they are part of its tree.
[scene]
id = "q5p7tre7gk"
RigidBody = { shape = "&crate_shape", mass = 20 }
MeshInstance = { mesh = "@cube.lvgm#14xjzccnr6", material = "&wood" }
Transform = { scale = [0.5, 0.5, 0.5] }

[[entity]]
name = "crate_shape"
shape = { kind = "box", half_extents = [0.5, 0.5, 0.5] }

[[entity]]
name = "wood"
Material = { roughness = 0.8, base_color_tex = "@textures/crate_albedo.png#2jcsb9g1a3" }

[[entity]]
name = "lid"
MeshInstance = { mesh = "@cube.lvgm#14xjzccnr6", material = "&wood" }
Transform = { translation = [0, 1.1, 0], scale = [1.05, 0.1, 1.05] }
```

```toml
# A variant of the crate: four times the mass and an iron lid. Loading it loads
# crate.scene.toml, copies it and applies these keys, so the Registry holds a plain tree.
[scene]
id = "8fmkxebgn4"
from = "@prefabs/crate.scene.toml#q5p7tre7gk"
RigidBody = { mass = 80 }

[[entity]]
name = "root/lid"
MeshInstance = { material = "&iron" }

[[entity]]
name = "iron"
Material.base_color = [0.10224173, 0.114435375, 0.13286832, 1]
Material.metallic = 0.9
Material.roughness = 0.4
```

A data asset and its variant (`docs/design/assets-examples/materials/`):

```toml
# The project's red paint. Everything that names this file shares one material entity.
[material]
id = "e4k62kd2pa"
Material = { base_color = [0.69387174, 0.033104766, 0.019382361, 1], roughness = 0.6 }
```

```toml
# red.material.toml with a clear coat. Fields not set here come from red.material.toml when
# this file loads, so a change to red's colour reaches the glossy paint too.
[material]
id = "34ymbsdj8c"
from = "@materials/red.material.toml#e4k62kd2pa"
Material = { metallic = 0.25, roughness = 0.15 }
```

The gameplay example's damage zone (`examples/gameplay/damage_zone.luna`; the design examples hold a copy at `modules/combat/damage_zone.luna`, which `examples/demo/tests/contracts.rs:12` reads), as a file and as the JSON an `invoke` doc example sends:

```toml
# A damage zone: a static sensor that hurts what stands in it each time its repeating timer
# fires, every half second, with a 4 x 2 x 4 box as its shape.
[scene]
id = "56b0vwtj4b"
DamageZone = { damage = 5 }
Timer = { remaining = 0.5, period = 0.5, flags = ["repeat"] }
RigidBody = { shape = "&zone_shape", motion_type = "static", layer = 0, sensor = true }
Transform = {}

[[entity]]
name = "zone_shape"
shape = { kind = "box", half_extents = [2, 1, 2] }
```

```json
{ "scene": { "DamageZone": { "damage": 5 }, "Timer": { "remaining": 0.5, "period": 0.5, "flags": ["repeat"] },
             "RigidBody": { "shape": "&zone_shape", "motion_type": "static", "layer": 0, "sensor": true },
             "Transform": {} },
  "entity": [{ "name": "zone_shape", "shape": { "kind": "box", "half_extents": [2, 1, 2] } }] }
```

The demo scene (`examples/demo/assets/scene.luna`, 582 lines and 100 entities) becomes `demo.scene.toml` (a scene named `scene` would be `scene.scene.toml`); its head:

```toml
# The demo scene: a field of high-poly spheres on a ground slab, those on the diagonal
# checker-textured, next to a pyramid of boxes that two thrown balls knock over, lit by a
# sun and four coloured lamps. Its meshes and texture are imported assets.
[scene]
id = "4nqfxpn5nv"
Looks.sphere = "@sphere.lvgm#kna1gt9a62"
Looks.cube = "@cube.lvgm#14xjzccnr6"
Looks.materials = ["&red", "&orange", "&green", "&blue", "&purple"]
Looks.cloth = "&cloth"
Looks.tire = "&tire"

[[entity]]
name = "red"
Material = { base_color = [0.85, 0.2, 0.15, 1], roughness = 0.6 }

# … the other paints, the ground, the shapes …

[[entity]]
name = "ball_0_0"
RigidBody = { shape = "&ball_shape" }
MeshInstance = { mesh = "@sphere.lvgm#kna1gt9a62", material = "&paint_0_0" }
Transform = { translation = [-6, 1, -6] }
```

What it costs and saves, against the `.luna` form: a `[[entity]]` header and a `name` line per entity, and quotes on strings and references (FORMATS §4.7: the warehouse 1,546 bytes and 51 quote characters against 1,400 and 1; 21% punctuation against 15%); the `Component.` prefix on every field line, 29.5% of today's scene text (INVENTORY P3), is written once per component; unit suffixes (20 numbers in the repository, decision 6) become plain numbers and the 3 `#hex` colours arrays.

### 4.6 The reader and the writer

`luna-scene/src/text.rs` (1,591 lines) keeps its structure and changes its input and output:

- **`read_scene(registry, &Item, codecs, find) -> Result<Vec<u8>, Vec<Diagnostic>>`** (today over a `luna_format::Document`, `text.rs:200-210`): the kind table instead of the header section, `[[entity]]` tables instead of `[entity …]` and `[remove …]` sections, the composition keys of §4.2 instead of section attributes and `-key` lines (`text.rs:352-369`, `:559-590`, `:632-680`), values per §4.4 (`read_field`, `text.rs:803-886`, and `scalar`, `:948-1018`, lose units, `#hex`, words and `base64"…"`, and read references from strings). Every error it finds comes back, each at its key's position or its JSON Pointer. `read_parts` (`text.rs:215-244`) reads an import description's entries the same way.
- **`write_scene(registry, root, codecs) -> Result<Item, String>`** (`text.rs:1124-1442`) builds the model in the order of §3.5 (it already chooses names, leaves out defaults and diffs instances against their prefabs, design §4.10 A4, §6 A5); `luna_data::toml::write` turns it into new text and `luna_data::Edit` into an edit of an existing file (§3.4).
- **Contract files** read and write field defaults with the same field functions (`luna-scene/src/contract.rs:14`, `:183-240`), so they move to JSON with this slice (§10.1).

**As built (F2).** Where the code departs from §3 and §4, or says more:

- **One entity reader for every kind, `.luna` ones included.** Import descriptions, presets and the project's singletons stay `.luna` until F3 and F4, and their component lines and part sections are turned into the model (`luna-scene/src/luna_text.rs`: `Component.field = value` lines as `{ Component = { field = value } }`, a bare `Component` as `{}`, `-key` as `without`, `[entity …]` and `[remove …]` sections as entries), so `read_scene`, `read_parts` and the singletons' writer read only the model.
- **The writer's numbers.** `write_scene` gives an `f32` field the `f64` of its shortest text (`0.2`, not `0.20000000298023224`), so JSON on the wire shows what a file shows; an `f64` field carries its shortest text. In `luna-data`, a float built by code with `text` keeps that text in `toml::write`, and `Edit` compares such a float at `f64` width, so a file of `f32` fields keeps an `f64` field's digits. The reader takes an `f32` from the float's text only when the `f64` it parsed to lies exactly halfway between two `f32`s, the one case where rounding twice differs from rounding the text.
- **Errors are at the key.** A diagnostic about a key (`parent`, a component, a field, `[paint]` in a file of another kind) points at the key's position, the value's when the key has none; `parent = "lid" names an entity written later` is at the `parent` key (5:1, not 5:10).
- **`register_blob` panics** on a name whose part after `::` is a structural key (`luna_ecs::STRUCTURAL_KEYS`), since it returns a `BlobId` and has no error to give; the one blob so named, `luna-ui::name`, is now `luna-ui::node_name`.
- **New text from data is put in canonical order** (`text::canonical`): JSON objects reach the engine with their keys sorted (`serde_json` without `preserve_order`), so `asset.save { data }` orders the kind table first and the entries last, structural keys first, components and blobs by full name and fields in descriptor order before writing a new file or adding keys to an old one; names the Registry does not know keep their order after the others.
- **Codecs and bytes.** `luna.scene.codec.v3`'s `encode` writes nothing for bytes it has no value for, and the writer then writes `{ base64 = "…" }`; the reader takes a `{ base64 = "…" }` value as the blob's bytes before any codec, so a physics shape that is no primitive (a mesh shape) round-trips although the blob has a codec. `luna.physics.codec.v3` writes its numbers as the shortest decimals of their `f32`.
- **`scene.save` without `path`** returns the entity file as a JSON object; with `path` it edits that file (§3.4) and returns `{path, id}`. Integer-valued floats come back as JSON floats (`1.0`).
- **`asset.get`** returns `text` as written for every file and `data` only for entity files; `.luna` kinds have no model until their slices.
- **The scan** indexes `<stem>.<kind>.toml` files beside the `.luna` kinds still on disk; the index lists both until F13.
- **Path-only references** resolve through the index (`database::id_by_path`) when the file loads; the next tool save writes the id, since the writer writes `@path#id`.
- **Contract files** list kinds as `{"kind", "component"}` and importers as `{"table", "version", "extensions", "settings"}`; a field's default is a value of the model (`100.0`, `"alive"`, `""` for an entity).
- **`luna-format`'s `speed.rs`** is deleted now, not in F13: its fixture was the demo scene's `.luna` text, and `luna-data`'s `speed.rs` holds the parse gates.
- **Conversion.** The ten files were converted by a throwaway converter over `luna-format` (comments carried), and each was read back against the old reader: both readers' binary scenes, loaded into a fresh Registry, give the same entities, component fields, blobs and reference records. The three `#hex` colours became linear arrays (`red.material.toml`, `crate_heavy.scene.toml`, `ship_hull_paint.material.toml`).

## 5. Import descriptions and presets

`ship.gltf.import.toml` (`docs/design/assets-examples/models/ship.gltf.luna`):

```toml
# ship.gltf's import description. The importer makes the parts `scene` (the node tree, which
# scenes place with `from`), `meshes/<name>`, `materials/<name>` and `textures/<name>` below
# the asset's root. The entries after the settings change those parts after every import,
# the way a scene changes the parts of an instance, so a re-exported ship keeps them.
[import]
id = "w84e430t70"
importer = "luna.render_import.gltf"
GltfImport.scale = 0.01 # exported in centimetres
GltfImport.cameras = false

[import.when.web]
GltfImport = { max_texture_size = 1024 }

# Tuned by hand since it was extracted: the importer's material is replaced by the file's
# entity, and references to `materials/hull_paint` reach that entity.
[[entity]]
name = "root/materials/hull_paint"
use = "@models/ship_hull_paint.material.toml#shjzn0f7en"

# The flag uses the project's red paint instead of the material in the file.
[[entity]]
name = "root/materials/flag"
use = "@materials/red.material.toml#e4k62kd2pa"

# The hull gets a static body around the deck.
[[entity]]
name = "root/scene/hull"
RigidBody = { shape = "&hull_shape", motion_type = "static", layer = 0 }

[[entity]]
name = "hull_shape"
parent = "root/scene/hull"
shape = { kind = "box", half_extents = [4, 1.5, 12] }

# Helpers the artist left in the file.
[[entity]]
name = "root/scene/rigging_helpers"
removed = true
```

A description with a preset, the preset, and a description with nothing but its id (`textures/crate_albedo.png.luna`, `presets/props.luna`, `examples/demo/assets/checker.png.luna`):

```toml
# The crate's colour texture. Its size budget comes from the props preset; the file only adds
# a flip, since the paint tool that exported it writes rows bottom to top.
[import]
id = "2jcsb9g1a3"
importer = "luna.render_import.image"
preset = "@presets/props.preset.toml#6x7v05xdyj"
ImageImport = { flip_y = true }
```

```toml
# Import settings shared by prop textures: at most 1024 texels a side, 512 in the web build.
[preset]
id = "6x7v05xdyj"
importer = "luna.render_import.image"
ImageImport = { max_size = 1024 }

[preset.when.web]
ImageImport = { max_size = 512 }
```

```toml
# checker.png's import description. The PNG and this file are the asset; the texture made from
# them is a cache under .luna-cache/ that any checkout rebuilds. The importer's default
# settings apply, so the file holds only the id and the importer.
[import]
id = "7n6g68cgg2"
importer = "luna.render_import.image"
```

- **The kind table** holds `id`, `importer` (always written, design §4.2), `preset` and the settings: the importer's settings component (`GltfImport`, `ImageImport`) as one inline table or dotted lines; any other component or key is an error naming the settings component (`luna-scene/src/import.rs:93-145`). The converter keeps a field on a dotted line where it carries a comment, as `scale` does above.
- **Entries** are composition over the importer's output, whose root is `root`, exactly as in a variant (§4.2): `root/<part>` overrides a part, `use` replaces one, `removed` drops one, a plain name with `parent = "root/<part>"` adds an entity. `when` is allowed in the kind table only: entries are Registry data (design §4.9).
- **Settings resolve** as design §7.2 says, now over tables: the component's default, then the project's (or the package's) `[importer."<name>"]` table with its `preset` and `when` sub-tables, then the description's preset (its kind table, `when` resolved), then the description's kind table (`when` resolved), each step merging the settings component's fields over the previous (`settings`, `import.rs:195-239`). Each file's settings are read alone first, so an error names its file (`check_alone`, `import.rs:177-193`).
- **Tools write descriptions as edits**: a missing description is created as new text (`import.rs:657-663`), extraction appends a `use` entry (`text.rs:36-46`), id repairs change the `id` value.
- **`Asset.key`** hashes the import key with `Item::hash` of the entries (§2.5), not their canonical text.

**As built (F3).** Where the code departs from §5, or says more:

- **What is resolved.** Only the kind table's `when` tables resolve (`when::resolve` over `[import]` or `[preset]`), each file for itself before its settings merge, so a `when` in an entry is never merged away: the entity reader refuses it at its key, as in an entity file ("an entity takes no `when`"). A description holds `[import]` and `[[entity]]` tables and a preset `[preset]` alone; another top-level key is an error at its position. A `preset` may be path-only (`"@presets/props.preset.toml"`), resolved through the index, and must name a `<name>.preset.toml` whose `importer` is the description's.
- **Settings merge.** Each layer (the project's or the package's `[importer]` sections with their `preset=`, the description's preset, the description) is read alone first against the settings component, so its errors name its own file; then their fields merge in that order, each over the ones before, and the merged component is read once. A key of the kind table other than `id`, `importer`, `preset`, `when` and the settings component, by its full or short name, is an error at the key naming the settings component ("an import's settings are the fields of `luna-renderer::ImageImport`; `Line` is none"). An importer without a settings component refuses any setting.
- **`Asset.key`** of an import without entries is its cache key's hash alone, as before F3, so the key of an asset dependency, which enters its dependant's cache key, did not change for the repository's descriptions.
- **The project's `[importer …]` sections** are still `.luna` and `importer_defaults` turns their lines into the model (`luna_text::components_of`); the bridge no longer reads descriptions or presets, and a `.luna` file whose kind is `import` or `preset` is refused by `asset.check` and `asset.save`.
- **Extraction** appends the entry with `Edit::push_entry`; the part's name path is checked with the name rule (no `/`, `:` or `#`), no longer as words. A comment at the very end of the file stays last, after the new entry, since `toml_edit` keeps a document's trailing comments at its end.
- **Tools.** `asset.get` returns `data` for descriptions and presets too. `asset.save` takes TOML `text` for a description or a preset, checked for syntax, kind table and stale hints, with its id chosen against its source's path, and refuses `data` for them; `asset.check` checks their syntax, kind table and hints, not their settings or entries, which need the importer (an import reports those).
- **The demo** reads the ids of the descriptions it carries with `luna_data::toml::parse`; `luna-format` left its dependencies.
- **Conversion.** The eleven files (ten descriptions and one preset) were converted by a throwaway converter over `luna-format`, comments carried; a component whose lines carried a comment stayed in dotted lines (`GltfImport` in `ship.gltf.import.toml`), the others became inline tables, and unit suffixes plain numbers in the field's unit. Two phrases of the ship's comment that named the old syntax (`from=`, "sections") were reworded by hand. Each was checked by importing every source of both example projects (the design examples with the renderer's stand-in ship, a checker, the demo's cooked meshes) through the old and the new pipeline, without and with the `web` tag: the 26 imports gave the same cache keys, so the same settings bytes, importer, dependencies and source, and the same asset trees after the entries.

## 6. The project and packages

`luna.toml` (`examples/demo/assets/luna.toml`, which adds to it):

```toml
# The luna demo's project: the modules it runs, its first scene and the settings it starts with.
# The directory holding this file is the project root; asset paths are relative to it.
[project]
name = "Luna demo"
version = "0.1.0"
main_scene = "@demo.scene.toml#4nqfxpn5nv"
modules = [
    "luna.platform",
    "luna.scene",
    "luna.assets",
    "luna.renderer",
    "luna.resource",
    "luna.render_import",
    "luna.physics",
    "luna.physics_hair",
    "luna.ui",
    "luna.ui_import",
    "luna.video",
    "luna.script",
    "demo",
]
# Native and script modules: each module's manifest is found below these directories.
module_dirs = ["modules"]

[singleton."luna.script"]
# Agents drive the demo, so they may run code in it.
ScriptSettings = { eval = 1 }

# Default import settings for every image in the project.
[importer."luna.render_import.image"]
ImageImport = { max_size = 4096 }

[importer."luna.render_import.image".when.web]
ImageImport = { max_size = 2048 }
```

With #396's module list (compiled-scripts §7.1's example, converted):

```toml
[project]
name = "Gameplay"
version = "0.1.0"
modules = ["luna.core", "luna.physics", "luna.logic", "luna.script", "game.combat", "game.armor"]
module_dirs = ["mods"]

[module."game.armor"]
path = "modules/armor"
form = "compiled"

[module."game.combat"]
path = "scripts/combat"
form = "compiled"

[module."game.combat".when.debug]
form = "interpreted"
```

| Table | Holds | Read by |
|---|---|---|
| `[project]` | `name`, `version`, `main_scene` (a reference), `modules` (static modules and plugins linked into the binary, in load order), `module_dirs`, `tags`, and `update_keys` (compiled-scripts §10) | `luna::Project` (`luna/src/project.rs:86-160`) |
| `[singleton."<module>"]` | components written to that module's singleton each time it loads (design §4.4 A9) | `luna.assets` (`luna-scene/src/assets.rs`, `project_sections`) |
| `[importer."<importer>"]` | `preset` and the importer's settings component: the project's defaults (§5) | `luna.assets` |
| `[module."<name>"]` | `path` (the module's directory, holding its `module.toml`) and `form` (`interpreted` or `compiled`) of one of the game's own modules (compiled-scripts §7.1; its `path` named the manifest file, which is now always `module.toml`) | `luna::Project` |

`when` sub-tables may sit in any of them. A project file inside a pack is the model as JSON at `luna.json` (§10.4); `Project::from_text` becomes `Project::from_item` over either.

`packages/web.package.toml` (`examples/demo/assets/packages/web.package.toml`):

```toml
# The demo's web build: one pack the page fetches, cooked with the tags `web` and `release`.
# The main scene and everything it references are always in it.
[package]
platform = "web"
profile = "release"
# Fonts and the video are named by path from code, so no scene references them.
include_paths = ["fonts/**", "video/**"]
docs = ["en"]
output = "../web/pkg/demo.lpk"

# The web build's image defaults, in place of the project's.
[importer."luna.render_import.image"]
ImageImport = { max_size = 1024 }
```

The package's name is its file name's stem (`web`); the `[package web]` header that held it and the `name` field of `luna_scene::Package` (`luna-scene/src/cook.rs:24-52`) go, and `asset.pack { package: "web" }` finds `**/web.package.toml`. `include` takes references (strings that are parsed again today, `cook.rs:201`). `docs`, a boolean today (`cook.rs:43-45`), lists the languages whose docs the pack carries, English first: `["en"]`, `["en", "zh-CN"]` for Chinese too, none when left out (§8.7.8).

**As built (F4).** Where the code departs from §6 and §10.4, or says more:

- **`[module."<name>"]`'s `path`** names the module's directory already (`"."` for the root), so the project files need no change when manifests become `module.toml`. The manifest is that directory's `module.toml` (`luna_scene::module_manifest_at`, since F5); a directory holding another module's manifest, or none, is an error naming both.
- **Reading.** `Project::from_item(file, tags)` reads the model; `Project::from_text` (native only) is the TOML reader over it, and `Project::from_pack` reads `luna.json` with the JSON reader. The project's own `tags` are read before its `when` tables resolve, then every `when` table resolves for the build's tags and those. A top-level table other than `project`, `singleton`, `importer`, `module` and `fonts` is an error at its key; an unknown key of `[project]` is the data model's error, with the nearest known keys. `main_scene` may be path-only (`"@scenes/main.scene.toml"`) and is checked as the file is read, at its value. `Project::open` refuses a file not named `luna.toml`.
- **`luna.assets` holds the model**, not text: `AssetsModule::with_project(Item)`, and blob `luna-scene::project` is gone. Singleton and importer tables resolve their own `when` tables for the App's tags; their errors name `luna.toml` (or the package's file) with the position. `check_packed_project`'s function takes the model.
- **`luna.json`** holds the `[project]` table with its `when` tables (when the cook packs languages, the packed list replaces `languages` there and in every `when` table), the `[module."…"]` tables, the `[singleton."…"]` tables with the package's merged into them table by table, and `[fonts]` as cooked (the package's entries over the project's, keys spelled as `luna.i18n` reads them); importer tables stay out. Its text is `json::write_sorted`, so two cooks of one project write the same bytes, and comments or key order in `luna.toml` change nothing.
- **Packages.** `Package::from_text`/`from_item`; `platform` and `profile` errors point at their values. `asset.pack { package: "web" }` takes the one `web.package.toml` of the index, and refuses two of that name, naming both; the package's errors and its `[importer."…"]` errors name that file.
- **`luna-tsc`** finds a module's project as the nearest directory holding `luna.toml`; `luna-asset` and `luna-module` default to `luna.toml`.
- **Conversion.** The five project and package files (the demo's two, the design example's two, `examples/gameplay`) were converted by a throwaway converter that kept the comments: `//` became `#`, words and references strings, unit suffixes plain numbers, `[when …]` the `when` table of the table before it, and a component set by one line an inline table. The test texts of `luna`, `luna-scene`, `luna-tsc` and the demo were converted the same way and checked by hand. `examples/mixed` holds no project file.

## 7. Module manifests

### 7.1 What stays, by reader

Decision 11: a manifest keeps what is read before any of the module's code runs and is not said by code. Each field of `ModuleManifest` (`luna-app/src/module.rs:165-201`) against its readers:

| Field | Read by | Before code runs | Said by code | Verdict |
|---|---|---|---|---|
| `name`, `version` | resolution (`luna-app/src/app.rs:388-405`) | yes | no | stays |
| `abi` | resolution (`app.rs:381-386`) | yes | no | stays |
| `build` | nothing from the file: the host sets it (`app.rs:254`, `:269`; `luna-script/src/lib.rs:342`) | — | — | leaves the file; stays in the Rust type |
| `determinism` | `luna-script/src/module.rs:54`, `luna-script/src/testing.rs:146` | yes | no | stays |
| `requires` | resolution (`app.rs:388-405`) | yes | no | stays |
| `provides.apis` | resolution finds the provider of every used table (`app.rs:406-418`); `provide` checks it (`module.rs:524-541`); contract files list importers by it (`luna-scene/src/contract.rs:157`) | yes | the minor also in the declaration (§9) | stays: resolution orders modules before any `load` |
| `provides.labels` | only `testing::check_module` (`luna-app/src/testing.rs:131-135`), against the labels the systems declare; the schedule matches labels at run time (`luna-ecs/src/schedule.rs:619`) | no | yes (every `SystemDesc.labels`) | goes |
| `uses.apis` | resolution (`app.rs:406-418`), `use_api` (`module.rs:560-578`) | yes | no | stays |
| `contract.components`, `channels`, `blobs` | after `load`, refusing what the load registered beyond them (`app.rs:528-543`); `check_module` both ways (`testing.rs:96-121`) | no | yes (what the load registers, which the host records anyway, `app.rs:521-524`) | go, with `ModuleError::Undeclared` and the check |
| `contract.gpu` | other modules' grants (`app.rs:440-450`): components the `gpu` grant opens | when another module loads | no | stays as `open_to_gpu` |
| `grants` | grant checks at the hot host (paradigm §10.4) | yes | no | stays |
| `limits` | sandboxed script modules (`luna-script/src/module.rs:68`) | yes | no | stays |
| `docs` | enable (`app.rs:545-554`), `check_docs` (`luna-app/src/testing/docs.rs:78-103`) | yes | no | stays |

Two fields are new, because the fixed name `module.toml` (decision 9) drops the stem that paired a manifest with its code: `<stem>.luna` beside `<stem>.ts` made a script module and beside `lib<stem>.so` a native one (`luna/src/project.rs:350-380`, `luna-app/src/app.rs:236-238`):

| Field | Meaning |
|---|---|
| `script = "turret.ts"` | the module is a script module and this is its entry file, relative to the manifest (the same name `luna_module!(…, script = "…")` takes for a mixed module, compiled-scripts §6.1) |
| `library = "counter"` | the module is native and its library is `<prefix>counter.<ext>` or `counter.<ext>` beside the manifest, as `Project::load_module` looks for it today (`luna/src/project.rs:370-376`); `App::load_hot_module(path)`, given the library's path, reads the `module.toml` in its directory (a library without one gets the manifest named after its stem, as today, `app.rs:242-244`) |

`module.list` shows the data a module registered (`owned`, which stays the module's while it is unloaded, paradigm §10.1) where it showed the manifest's contract lists. Static modules drop `contract_components`, `contract_channels`, `contract_blobs` and `provides_label` from their manifest builders (19 source files, e.g. `luna-scene/src/lib.rs:260-273`, `luna-physics-module/src/lib.rs:2076`); the renderer's `contract_gpu` becomes `open_to_gpu` (`luna-renderer/src/lib.rs:1267`).

### 7.2 The file

`module.toml` beside the manifest's code: `crates/luna-script/examples/turret/module.toml` (`turret.luna`):

```toml
# The example turret script module's manifest, read before any of its code runs. Its table is
# declared in `turret.ts`.
[module]
name = "game.turret"
version = "0.1.0"
script = "turret.ts"
docs = "docs"
provides.apis = { "game.turret.v1" = 0 }
uses.apis = { "luna.physics.query.v1" = 0 }
# Applied when luna.script sandboxes its script modules.
limits = { fuel_per_frame = 10_000_000, memory_mb = 16 }

[requires]
"luna.scene" = "*"
```

`examples/gameplay/scripts/combat/module.toml`, `examples/hot-counter/module.toml` and `examples/hot-ui/module.toml`:

```toml
# The combat module's manifest as a TypeScript script module, read before any of its code runs.
# It registers the Rust module's components, so its docs are the Rust module's.
[module]
name = "game.combat"
version = "0.1.0"
script = "combat.ts"
docs = "../../docs"

[requires]
"luna.core" = "*"
"luna.physics" = "^0.1"
"luna.logic" = "^0.1"
```

```toml
# The counter module's manifest, read by the host before the module's code loads. It sits in the
# library's directory, next to `libcounter.so`.
[module]
name = "counter"
version = "0.1.0"
abi = "2.4"
library = "counter"
docs = "docs"
provides.apis = { "counter.v1" = 0 }
```

```toml
# The badge module's manifest, read by the host before the module's code loads.
[module]
name = "badge"
version = "0.1.0"
abi = "2.5"
library = "badge"
docs = "docs"
# Defines a widget kind by spawning a `luna-ui::UiKindDef` entity.
grants.registry_write = ["luna.ui"]
```

- `provides.apis` and `uses.apis` are tables from table name to minor, and `requires` a table from module name to semver range: their order meant nothing already (resolution orders modules by dependency), and one key per item drops the `{name, minor}` records and `[requires]` sections that repeated their keys (INVENTORY P3, P5).
- The JSON form, which C passes to `luna_module_begin_manifest` (`luna-capi/src/module.rs:393-418`) and packs carry, is the same tree: `{"module": {"name": "game.turret", …, "provides": {"apis": {"game.turret.v1": 0}}}, "requires": {"luna.scene": "*"}}`.
- `when` sub-tables select per-build values (`[module.when.web]`), as `[when]` did.

### 7.3 Where manifests are found

- **`module_dirs`**: every `module.toml` below them (`Project::load_module_dirs`, `luna/src/project.rs:316-347`, which today parses every `.luna` file there to find kind `module`); a manifest with `script` loads through `luna.script`, one with `library` through `App::load_hot_module`, one with neither is an error naming both keys.
- **`[module."<name>"]`** (#396): the manifest in `path`.
- **A hot module's sidecar**: `module.toml` in the library's directory (`app.rs:236-249`); the tests install each hot module into its own directory already (`luna-app/tests/common/mod.rs:43-56`).
- **A mixed module**: `module.toml` beside `Cargo.toml`, which `luna_tsc::build("module.toml")` reads (compiled-scripts §6.1).
- **Static modules** build their manifest in Rust and have no file, as today.

### 7.4 Linked modules on the web

A linked module (a hot module crate compiled into the binary) carries its manifest as text through `luna_module!` (`luna-abi/src/lib.rs:759-776`), and `App::add_linked_module` parses it at run time (`app.rs:266-271`); the web demo links two (`examples/demo/src/web.rs:11-12`). With no TOML parser in the web module, the crate turns its manifest into JSON when it builds: its `build.rs` calls `luna_data::build::json("module.toml")`, `luna_module!(M, manifest = "module.toml", …)` includes `OUT_DIR/module.toml.json`, and `add_linked_module` reads JSON on every target. A mixed module's `build.rs` already calls `luna_tsc::build`, which does the same. The six example hot module crates gain a two-line `build.rs`.

**As built (F5).** Where the code departs from §7, or says more:

- **The type.** `ModuleManifest`'s serde form is the `[module]` table: `requires` (a `BTreeMap` from module name to range) is read from the `[requires]` table beside it, and `build` from no file. `from_item(file, tags)` reads the model with every `when` table resolved for `tags`; `from_json` reads the JSON form on every target and `from_text` the TOML natively (the web build refuses it, naming the JSON form). A top-level table other than `module` and `requires`, and an unknown key of either, is an error at its key with the nearest known keys. `provides.apis` and `uses.apis` are `BTreeMap`s from table name to minor (`luna_app::Apis`); `Requirement` and `ApiRef` are gone, and `Contract` is only the data a module's loads registered.
- **`module.list`** gives each module's `build`, `requires` and `owned` (`components`, `channels`, `blobs`), and `ModuleInfo` carries `owned`; `contract` is gone from it.
- **Hot modules.** `App::load_hot_module(path)` reads the `module.toml` in the library's directory, whatever the library file is called; without one the module is named after the library's stem. `load_hot_module_with(path, manifest, dir)` takes a parsed manifest (a project's module crate, or a manifest a pack holds).
- **Linked modules.** `luna_module!(M, manifest = "module.toml")` includes `OUT_DIR/module.toml.json`; generated code that has the JSON at hand passes `manifest_json = include_str!(…)` instead (the crates `luna-module` generates, `luna_tsc::testing`, the demo's compiled script modules). `luna_data::build::json` writes each `..` of its path as `up`, so a manifest outside the crate (the demo's orbit and combat) is written below `OUT_DIR`. `luna_tsc::build("module.toml")` writes the JSON form too.
- **Script modules.** `luna_script::load(app, path)` takes the `module.toml` path; `load_files(app, manifest_json, files)` takes the manifest's JSON form, and the entry is its `script`, so the separate entry argument is gone. A manifest without `script` is no script module.
- **Projects.** `module_dirs` loads every `module.toml` below them (`module.json` in a pack): one with `script` through `luna.script`, else one with `library` from that library beside it, else an error naming both keys. A `[module."…"]` table whose manifest has no `script` is a module crate of Rust alone, loaded from the library `luna-module build` made, whatever `library` says. A pack ships each manifest as `<dir>/module.json`, sorted JSON of its model with its `when` tables.
- **Conversion.** The 18 manifests of the repository (the 13 of §20's F5, the two of `examples/mixed`, the demo's `gate` and `heap`, and the module-library test's counter) were converted by a throwaway converter that kept the comments: `//` became `#`, the header `[module <name>]` the `name` key, `script` or `library` from the stem pairing, bare words strings, `{name, minor}` lists tables, `[requires <name> version=…]` sections one `[requires]` table, and the contract lists and labels were dropped. The test texts were converted the same way and checked by hand.

## 8. Docs

Decision 10 split the doc files into **operations**, written in Markdown, and **reference entries**, generated from the declarations that already say what they document.

*Revised 2026-11-14.* The human decided on #406 that reference docs live in separate doc files, not in code ("我希望他在单独的文档里面"; ADR 0048, which supersedes ADR 0046's reference docs from `///` and JSDoc). So components, channels, API entries, and host and C functions are written too, one Markdown file per entry like an operation, and only their structure is read from their declarations (§8.2). Only capabilities and singletons are still generated from code. *Revised 2026-11-14 (translations):* the first revision made every translation a file, and the human then chose the translation table for every entry (ADR 0049). So each docs directory has one table per language, `<lang>.docs.toml`, for operations and reference entries alike (§8.7.1).

Today's doc files hold 723 entries: 273 components, 143 C functions, 132 API entries, 81 capabilities, 38 host functions, 28 operations (Markdown since F6), 16 channels and 12 singletons. `DocEntry` (`luna-app/src/docs.rs:46-100`) stays the shape `docs.search`, `docs.get` and `luna_docs_get` return. Only where entries come from changes, and the store adds `lang` and `stale` when it serves one (§8.7.3). English is the source, and Chinese translations sit beside it in tables (§8.7).

### 8.1 Operations in Markdown

`examples/gameplay/docs/damage_zone.md` (from the operation entry of `examples/gameplay/docs/combat.luna`):

````markdown
+++
id = "op.combat.damage_zone"
summary = "Place a damage zone that hurts damageable entities standing in it each time its timer fires."
keywords = ["damage", "zone", "hazard", "health", "trap"]
refs = [
    "luna-example-gameplay::DamageZone",
    "luna-example-gameplay::Inside",
    "luna-example-gameplay::Health",
    "luna-example-gameplay::HitEvent",
    "luna-logic::Timer",
    "luna-logic::Tags",
    "scene.load",
    "physics.step",
]
+++

Entities tagged `combat.damageable` with a `Health` lose health while they stand inside an
area, and each hit is recorded.

1. Load a scene whose root is a sensor `RigidBody` with a `DamageZone` (damage per hit) and a
   repeating `luna-logic::Timer` (its period is the hit interval), and a child with the zone's
   shape blob.
2. Give each target a `Health`, a body and the `combat.damageable` tag in its `luna-logic::Tags`
   (the symbol `luna.registry.symbol("combat.damageable")` returns in `script.eval`).
3. Step the simulation: targets inside lose `damage` health each time the timer fires, and
   `luna-example-gameplay::HitEvent` records each hit (read it with
   `luna.registry.events(HitEvent, since)` in `script.eval`).

## Example: a 4 x 2 x 4 zone dealing 5 damage every half second

```invoke
[
  {"id": "scene.load", "args": {"scene": {
    "scene": {"DamageZone": {"damage": 5},
              "Timer": {"remaining": 0.5, "period": 0.5, "flags": ["repeat"]},
              "RigidBody": {"shape": "&zone_shape", "motion_type": "static", "layer": 0, "sensor": true},
              "Transform": {}},
    "entity": [{"name": "zone_shape", "shape": {"kind": "box", "half_extents": [2, 1, 2]}}]}}},
  {"id": "physics.step", "args": {"steps": 60}}
]
```
````

| Part of the file | `DocEntry` field |
|---|---|
| front matter between `+++` lines: `id`, `summary`, `keywords`, `refs`, `see_also`, `since`, `deprecated` (any other key is an error naming these) | the same fields; `kind` is `operation` |
| the paragraphs before the first list | `goal` |
| the first ordered list, one step per item (Markdown kept); a step is one paragraph, and a list, code block or second paragraph inside one is an error naming its line | `steps` |
| a `## Example: <title>` section's first fenced block, whose info string is its language: `invoke` (a JSON list of calls) and `eval` (TypeScript for `script.eval`) run, any other (`ts`, `rust`, `toml`, `json`) is shown | `examples` (`lang`, `title`, `code`) |
| everything else in the body (prose after the list, other `##` sections) | `details`, Markdown as written |

- **Files.** One operation per file, any `*.md` directly in the module's docs directory, whose kind directories hold reference docs (§8.2); the file name is free (`damage_zone.md`) and the id is the front matter's. A file without front matter, or a first-level heading (the summary is the title), is an error that says so. A file name carries no language, since translations are entries of the directory's table (§8.7.1). *Revised 2026-11-14 (translations):* F6 read a language tag before `.md` (`damage_zone.zh-CN.md`) as a translation, and so kept dots out of operations' file names. With the tag gone, the name is free, and a leftover `damage_zone.zh-CN.md` is an operation file like any other (§8.7.1). An English entry's `keywords` are English: the Chinese one this entry has today (`伤害区域`) moves into its translation (§8.7.4).
- **Front matter is TOML** (the amendment to decision 10): `luna_data::toml::parse` reads it with the same diagnostics as every TOML file, its positions shifted to the file's lines (`damage_zone.md:4:1: …`), and `from_item::<OperationFront>` types it. No other Markdown front matter is read; a `---` block is an error naming `+++`.
- **Examples** keep their languages as fence info strings (decision 10): today's `[example lang=invoke title="…"]` with `code = """…"""` becomes `## Example: …` and a ` ```invoke ` fence, so the code is written as it reads, without the indentation and quoting of a text block. 13 `invoke` and 71 `eval` examples run under `check_docs` as today.
- **The reader** is `pulldown-cmark` (§15) with `Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS`, which yields the `+++` block as one metadata event before the body; the parser walks the events once. Natively only: the web module parses no Markdown (§8.4).
- **What the move costs.** GitHub renders YAML front matter as a table and shows `+++` TOML front matter as text at the top of the page; agents and editors read it as TOML. That is the amendment's trade: one syntax for every hand-written data block in luna (§19).

### 8.2 Reference entries: prose in doc files, structure from declarations

*Revised 2026-11-14* (#406, ADR 0048). Before, this section generated the entries of components, channels and API entries from the `///` on `component!` and `api!` and from JSDoc, with `ComponentDesc.doc` and `FieldDesc.doc` carrying the text, and generated host and C functions from `abi.json` and `luna-capi`'s `///`.

| Kind (entries today) | English prose | Structure, from the declaration | |
|---|---|---|---|
| `component` (273), `channel` (16) | `docs/component/<Name>.md`, `docs/channel/<Name>.md` | the registered descriptor (a channel's record, `luna-ecs/src/component.rs:199`): each field's name, kind, count and hint (unit, values, flags) | written |
| `api` (132) | `docs/api/<table>/<entry>.md` | the table's description (§9.4): the input and output records' fields, statuses, `since`, deprecation (the thread is served for no kind, *As built (F8)*) | written |
| `host_function` (38), `c_function` (143) | `crates/luna-abi/docs/host_function/<name>.md`, `c_function/<name>.md`, the core's docs directory for them | `abi.json`: `params` with their C types, `result`, `since`, `deprecated` (the thread is served for no kind, *As built (F8)*) | written |
| `capability` (81) | its `CapabilityDesc` (`luna-app/src/capability.rs:43-68`): `title`, `summary`, `description`, example notes, the input schema's property descriptions | the same descriptor: input schema, examples' arguments, `docs` as `see_also`, `since`, `deprecated` | generated: MCP reads the descriptor at run time |
| `singleton` (12) | generated: "Singleton of `<module>`.", the same in every App (*As built (F14d)*) | its components, as `see_also`, and the components and blobs on it as `fields` with no text (*As built (F8)*, *(F14d)*) | generated |
| `operation` (28) | `docs/<name>.md` (§8.1) | — | written |

- **Which kinds are generated.** An entry is generated from code only when its text has to be in code anyway. A capability's `CapabilityDesc` is what MCP lists at run time, so its entry is generated from it, and a doc file would be a second copy. A singleton has no declaration of its own and says nothing that a sentence over its components would not. A C function's `///`, which cbindgen copies into `luna.h`, and a host function's `doc` in `abi.json` stay for those readers, but the docs store reads neither: host and C functions have files like API entries. Their 664 param descriptions exist only in doc files today, and moving them into `abi.json` or `///` would move doc text into code, which the human rejected (decided by the lead on 2026-11-14, §19 item 15).
- **One entry per file, in a directory named for its kind.** The directories are `component/`, `channel/`, `api/<table>/`, `host_function/` and `c_function/` below the module's docs directory, beside its operations. `crates/luna-ui/docs/component/UiTextEdit.md` documents `luna-ui::UiTextEdit`, `examples/gameplay/docs/channel/HitEvent.md` documents `luna-example-gameplay::HitEvent`, `crates/luna-physics-module/docs/api/luna.physics.query.v1/raycast.md` documents `luna.physics.query.v1.raycast`, and `crates/luna-abi/docs/c_function/luna_docs_get.md` documents `luna_docs_get`. A component's or channel's file is named for the part of its id after `::`, an API entry's for the entry inside its table's directory, and a host or C function's for its name. Reasons:
  - An agent goes from an id to its file without a search.
  - The kind directory keeps reference files apart from operations, whose names F6 left free, and keeps luna-ui's 129 components from burying its four operations.
  - An API table's entries list together in a directory named for the table, and each file is named for its entry alone. *Revised 2026-11-14 (translations):* the reason given first was that a dot in a file name was F6's language tag, which no file name carries any more (§8.1).

  The directories carry the kinds' own words (`luna_abi::docs::KINDS`, `luna-abi/src/lib.rs:91-102`), so no mapping is learned. A module's own docs directory (F6's nested ones, such as `docs/assets/`) is never named for a kind.
- **The id is the front matter's**, as an operation's is. The crate prefix of a component's id is not in its path, so it is written there once. `check_docs` fails a file whose path is not its id's (`component/Healt.md holds luna-example-gameplay::Health: name it component/Health.md`).
- **Front matter** is TOML between `+++` lines, read as §8.1 reads an operation's:

| Kind | Keys | Not written, because the declaration says it |
|---|---|---|
| component, channel | `id`, `summary`, `keywords`, `see_also`, `since`, `deprecated` | fields and their types, counts, units and hints |
| api | `id`, `summary`, `keywords`, `see_also` | params, returns, statuses, thread, `since` and deprecation (`#[since]`, `#[deprecated(note = "…")]` in `api!`, `since` and `deprecated` in `api()`; the compiler shows a Rust caller the note) |
| host_function, c_function | `id`, `summary`, `keywords`, `see_also` (*As built (F8)*: no `deprecated`, which `abi.json` says) | params and their C types, the result's type, `since`, deprecation, thread (`abi.json`) |

  `summary` is required, at most 160 characters. Any other key is an error naming the kind's keys, and `refs` belongs to operations only. `deprecated` is written where the declaration has no deprecation of its own: a component's descriptor has none (*As built (F8)*: `abi.json` has its own, which host and C functions take).
- **The body**, read with §8.1's reader:

| Part of the file | `DocEntry` field |
|---|---|
| `## Fields` (component, channel): list items `` - `name`: description `` | `fields[].summary`, with `name`, `type` and `unit` from the descriptor |
| `## Params`: items for fields of an API entry's input record, or for a host or C function's params in `abi.json` | `params[].summary`; `name` and `type` from the declaration |
| `## Returns` (api): items for fields of the output record; none for a record without fields (`luna-scene::Empty`, `luna-ui::GraphDone`) or a component with its own file, which `returns` names | `returns` (the record's name) and `fields` (its fields, the record's as `DocEntry` already calls them) |
| `## Returns` (host and C functions): one paragraph on the result | `returns`, prose; its type is `abi.json`'s `result` |
| `## Errors`: items `` - `NOT_FOUND`: when it happens ``, each a status the API entry declares other than `OK`, or for a host or C function a status of the status table | `errors[]` |
| `## Example: <title>` sections, as in §8.1 | `examples` |
| everything else: paragraphs, other `##` sections | `details`, Markdown as written |

- **Items.** An item is one paragraph that starts with its name as a code span and a colon. A list, a code block or a second paragraph inside it is an error at its line, as in a step (§8.1). A section holds its list and nothing else. The headings are syntax, like `## Example:`, and a translation has none: it names a field by its key (`fields.count`, §8.7.1).
- **Descriptions are written where they help.** A field, param or result without an item is served with its name and type and no summary, and `check_docs` does not fail it. It fails an item that names no declared field, param or status (with the nearest names), a name described twice, and a section the kind does not take. So a file can be silent, but it cannot drift from the code. *Decided by the lead on 2026-11-14:* the first revision required every field to be described, which would have meant writing about 2,250 descriptions where today none exists (§17 item 25).
- **Served in the declaration's order.** The store joins each item to its field by name, so `fields` and `params` come in the declaration's order whatever order the file lists them in. The converters write them in that order.
- **Summaries are written as summaries**: a doc file's in its front matter, a capability's in its descriptor's `summary`, at most 160 characters each. No entry is read from `///` or JSDoc any more, so decision 10's summary rule for doc comments (the first paragraph, §17 item 15) applies to no kind.
- **No docs in descriptors.** `component!` and `api!` read no doc comments, and `ComponentDesc`, `FieldDesc` and the API description (§9.4) carry no doc text. Nor do TypeScript's `component()`, `channel()` and `api()`. `///` and JSDoc stay comments for readers of the code. The TypeScript declarations luna writes (`script.describe`, `luna_script::declarations`) take each component's, channel's and API entry's summary from the docs store, as `script.describe` already does for components through `docs.get` (`luna-script/src/dts.rs:93-99`).
- **Nothing is written twice.** The check that compared a doc entry's units with the descriptor's (`luna-app/src/testing/docs.rs:186-204`) goes, since a file holds no unit, and so do the C types a host or C function's entry repeated from `abi.json`.
- **Every module kind alike.** Static and hot modules in Rust, C modules and script modules document their components, channels and tables with the same files, in the docs directory their manifest names. C and hot modules register components with descriptor JSON (`register_component`), which needs no doc text.
- **Singletons** have no declaration of their own. The prose of the 12 written entries moves by hand to the components and capabilities it describes (F8). `blob` and `symbols` entries have no declaration that carries text either. A `blob/<name>.md` file could document a blob by the same rule (§19).

**What moves.** The conversion moves today's content as it is and writes no new prose. That content is the summaries, details, examples, keywords, `see_also`, `since` and deprecations, and the descriptions entries already have. Those are the host and C functions' 664 param descriptions and their few error texts. Today no component, channel or API field has a description of its own: their 1,776, 73 and 405 fields are listed with their types only, and what each means is in the entry's details. So their files start without `## Fields`, `## Params` or `## Returns`, and the details keep saying what the fields mean until someone moves a sentence into an item.

### 8.3 The docs store

| Module | Components, channels, API entries, host and C functions | Capabilities and singletons | Operations |
|---|---|---|---|
| enabled | its doc files, joined at enable with what its load registered (`owned` components and channels, the tables it provides) and, for the core, with `abi.json` | generated from its live declarations | its `docs/*.md` |
| loaded, not enabled | the entries it had, kept with `enabled: false` | kept | kept |
| not loaded | the files of the docs directory its contract file names, joined with the contract's descriptors (§10.1); host and C functions belong to the core, which is always loaded | its capabilities from the contract's descriptors | the same directory |
| a packed project, and the browser | the pack: `docs/<module>.json`, written by the cook when the package's `docs` lists languages | generated from the live declarations | the pack |

A static module's files are embedded (§8.4), and a hot or script module's are read from its docs directory at load (`app.rs:546-555`). The store parses them on first use, on every target but the browser. Translations load with the English, from the `<lang>.docs.toml` table of each of the module's docs directories, and in a packed project from `docs/<module>.<lang>.json` (§8.7.3, §8.7.8).

A module that is not loaded is read from its docs directory when the store can read it. A hot or script module's directory is relative to the project root. A static module's is under the docs root, which an engine checkout sets (`App::set_docs_root`, as `luna.docs_http` and the tests do). Outside a checkout, a static module that is not loaded has no docs to serve, since its files are embedded only in its own code. Enabling it serves them. Reading the directory, rather than copies in the contract file, serves such a module in every language its directory has a table for (§8.7.3).

Search hits and `docs.get` carry `enabled`, so an agent sees a component of a module it could enable instead of nothing (today a disabled module's docs leave the store, `app.rs:668-677`).

*As built (#519)*: translations no longer make the first search slow. Measured first (the test's best round, 469 translations: a synthetic one of each of `AllDocs`' 442 translatable entries, with the core's 27), the first search spent 7.9 ms reading tables one after another (2.4 ms in TOML, 3.5 ms comparing code spans and links with the English, 0.9 ms hashing the English), 12.3 ms building the translations' documents one after another, and 7.2 ms counting every term's rarity into one map, which copied each term once per document it is in. Now each table, each entry of a table and each translation's document is read or built on rayon's pool, as the Markdown files are, and rarity is counted when a search runs, for its own terms only, over the English and translated documents (`Index::search`); the index keeps no rarity map. A later search pays for that, about 50 µs a query term: `spawn a mesh with physics` took 0.94 to 0.96 ms against 0.69 to 0.75 ms before, `entity` about the same 0.4 ms. `docs_cost.rs` loads that synthetic set too (`testing::translatable` lists each translatable entry with its table's directory and the English with its `source`; the test writes each text at the English's length in CJK characters, keeping its code spans and links, where real Chinese runs about 0.54 of it) and gates it at 10 ms. Seven runs of each build alternately, on the Intel Core i5-14490F (`taskset -c 0-11`, `nice -n 10`) at a load average of 13 to 16 beside other agents' builds: with the tables there are, 3.98 ms (3.94 to 4.17) against 7.58 ms (7.43 to 8.05) before; with every entry translated, 6.95 ms (6.86 to 7.38) against 30.98 ms (30.44 to 31.89).

### 8.4 Docs in the web module

The web module holds no reference prose. Descriptors carry none (§8.2), and a static module embeds its doc files natively only. With one file per entry, a list written by hand would make every new entry an edit of the module's source: luna-ui alone has about 230 English files. So a module crate's `build.rs` lists them with `luna_abi::docs::embed_files(&["docs"])`. That function writes `OUT_DIR/doc_files.rs` with the `(path under the docs root, include_str!(…))` pairs of every `*.md` file of each docs directory and of its kind directories, and of every translation table directly in each docs directory (`<lang>.docs.toml`). It picks files by name only and parses none. It prints `cargo:rerun-if-changed` for each directory, which cargo scans as a whole. A crate with two modules lists both directories (`&["docs", "docs/assets"]`), and a directory's list never takes in a nested module's directory. `luna_app::doc_files!("crates/luna-ui/docs")` includes that directory's pairs natively and expands to nothing on `wasm32`. `luna_abi::luna_module!` takes the same list for a linked module, natively only.

The helper lives in `luna-abi` because that crate depends on nothing, every module crate (hot ones included) already depends on it, and its `docs::FILE_KINDS` names the kind directories the helper walks. A module crate's build-dependency on it compiles about 1,400 lines of std-only Rust for the host. It pulls in no TOML, JSON or Markdown crate, so `luna-data` stays out of module crates' build-dependencies.

The browser takes every entry read from a file, and every translation, from the pack as JSON (§8.3, §10.4). It generates only capabilities and singletons from the live declarations, so the web module holds no Markdown, no TOML and no parser for either (decision 2). Its only doc text is the capability descriptors that MCP needs.

### 8.5 `check_docs`

`testing::check_docs(make_app, module)` (`luna-app/src/testing/docs.rs:93`) checks that every doc file of the module parses (§8.1, §8.2). Against the declarations, it checks:

- **Every declaration has its file.** Every component and channel the module registers, and every entry of every table it provides, has its file in its kind's directory under its name. For the core, so does every host and C function of `abi.json`. A missing one fails, naming the path to write and the fields it may describe (`component luna-example-gameplay::Inside has no doc: write examples/gameplay/docs/component/Inside.md; its fields: count, missed, entities`). That message replaces `LUNA_DOCS_DRAFT`'s drafts.
- **Every file names a declaration** of its directory's kind, at the path its id gives (`component/Hp.md: game.combat registers no component luna-example-gameplay::Hp; nearest: luna-example-gameplay::Health`).
- **Every item names a declared field, param or status**, with the nearest names when it does not (`component/Inside.md:9:3: Inside has no field "cout"; its fields: count, missed, entities`). A name described twice fails with both lines. A section that another kind takes (`## Params` in a component's file) fails, naming the sections its kind takes. A field without an item does not fail (§8.2).
- **Every capability the module declares has a summary** in its descriptor.
- Summaries are at most 160 characters; `see_also` and `refs` name loaded entries; `errors` name statuses the entry declares (any of the status table for a host or C function); operations have a goal and steps; examples run.

A static module's embedded files are the files of its docs directory. With the build script listing them, this fails only on a stale build. `LUNA_DOCS_DRAFT` and `tools/docs_draft.py` go, since the failure for a missing file says what to write. Translations add the checks and the report of §8.7.5, and `check_docs` returns that report.

### 8.6 Example: a component's, an API entry's and a C function's docs

`examples/gameplay/src/lib.rs:42-48` declares `Inside`. Its `///` stays a comment for readers of the code:

```rust
component! {
    /// The damageable entities inside a zone.
    #[derive(Default)]
    pub struct Inside { pub count: u32, pub missed: u32, pub entities: [Option<Entity>; INSIDE_MAX] }
    flags: OUTPUT | ROLLBACK
}
```

`examples/gameplay/docs/component/Inside.md` is what today's entry in `examples/gameplay/docs/combat.luna` becomes. The converter moves the entry as it is: front matter with today's summary, and no `## Fields`, since the entry describes no field on its own.

```markdown
+++
id = "luna-example-gameplay::Inside"
summary = "The damageable entities inside a zone, the first `count` of `entities`; `missed` counts those that entered while it was full and are not tracked."
+++
```

Describing the fields later, by hand, moves the sentence about `missed` from the summary to its field and gives `entities` a description:

```markdown
+++
id = "luna-example-gameplay::Inside"
summary = "The damageable entities inside a zone, the first `count` of `entities`."
+++

## Fields

- `count`: How many of `entities` are inside.
- `missed`: Entities that entered while the list was full and are not tracked.
- `entities`: The tracked entities; the first `count` are in use.
```

`docs.get { id: "luna-example-gameplay::Inside" }` then returns the summary and each field's description from the file, with the fields' types from the descriptor. A field without an item comes with its name and type only:

```json
{ "entry": { "id": "luna-example-gameplay::Inside", "kind": "component", "lang": "en",
             "summary": "The damageable entities inside a zone, the first `count` of `entities`.",
             "fields": [{ "name": "count", "type": "u32", "summary": "How many of `entities` are inside." },
                        { "name": "missed", "type": "u32", "summary": "Entities that entered while the list was full and are not tracked." },
                        { "name": "entities", "type": "entity[8]", "summary": "The tracked entities; the first `count` are in use." }] },
  "module": "game.combat" }
```

The turret script module's table (§9.3) documents its entry `state` in `crates/luna-script/examples/turret/docs/api/game.turret.v1/state.md`, shown here with its params, results and error described by hand. Its record names, field types, statuses and thread come from `api()`:

```markdown
+++
id = "game.turret.v1.state"
summary = "The turret's last target, the shots it fired and the seconds until it fires again."
+++

A `chunk` entry: it reads `game.turret::Turret`, which the calling system lists in its reads.

## Params

- `turret`: The turret.

## Returns

- `target`: The body its last shot hit; 0 for none.
- `shots`: How many times it has fired.
- `cooldown`: Seconds until it fires again.

## Errors

- `NOT_FOUND`: `turret` is not a turret.
```

`crates/luna-abi/docs/c_function/luna_docs_get.md` is today's entry in `crates/luna-abi/docs/capi.luna`, moved as it is. The param types (`LunaApp*`, `size_t`), the result `LunaStatus`, `since` (2.5) and the thread come from the function's declaration in `abi.json` (as built, the thread is served for no kind). The `///` on `luna_docs_get` in `luna-capi` stays the comment cbindgen copies into `luna.h`.

```markdown
+++
id = "luna_docs_get"
summary = "Writes the doc entry `id` of a loaded module to `out` as JSON, as the `docs.get` capability returns it."
see_also = ["docs.get", "docs.search"]
+++

The JSON is `{entry, module, capability?, refs?}`. Search with `luna_capability_invoke` of `docs.search`.

## Params

- `app`: The App.
- `id`: The id.
- `id_len`: Length of `id` in bytes.
- `out`: Receives the JSON; release it with `luna_buf_free`.

## Errors

- `NOT_FOUND`: no loaded module documents `id`.
```

### 8.7 Translations

English is the source and the default; Chinese (`zh-CN`) is provided beside it. "Decision n" in this section is one of #439's six, recorded on that ticket from TRANSLATIONS §8. Nothing in the mechanism is particular to Chinese: a language is the tag in a table's name, and the engine's own docs carry English and Chinese. Game text is map #433's. It shares the language tags, the fallback chain, the `source` marker and the shape of a table (§8.7.11).

*Revised 2026-11-14 (translations).* The human decided on #406 that doc translations live in a separate translation table ("应该需要翻译表才对啊，就是一个单独的表", "there should be a translation table, a separate table"). Asked what it covers, they chose every entry. This reverses the first revision of the same day, which made every translation a file `<name>.<lang>.md` beside its English. It also replaces F6's translated operation files (ADR 0049, which supersedes that part of ADR 0048). Every translation, an operation's and every reference kind's, is an entry of one table per docs directory and language. The English side stays as §8.1 and §8.2 say. #439 decision 1 had put reference entries in a table, because their English was in code, and operations in files. Now the table holds both.

#### 8.7.1 Where translations live: one table per docs directory and language

**The table.** A docs directory holds one table for each language it is translated into, `<lang>.docs.toml`. The table sits directly in the docs directory, never in a kind directory: `crates/luna-ui/docs/zh-CN.docs.toml`, `examples/gameplay/docs/zh-CN.docs.toml`. It translates every entry read from that directory:

- its operations;
- the reference docs of its kind directories;
- in the directory the module's manifest names (`docs`), the module's capabilities and singletons, which are generated from code and have no English file.

So the core, whose docs come from three crates, has three tables:

- `crates/luna-ecs/docs/zh-CN.docs.toml` translates the components `luna-ecs` documents;
- `crates/luna-abi/docs/zh-CN.docs.toml` translates the host and C functions;
- `crates/luna-app/docs/zh-CN.docs.toml`, the directory the core's manifest names, translates the rest: the core's operations, the components and channels documented there, its capabilities and its singletons.

A module whose docs directory sits below another's (`luna.assets`' `crates/luna-scene/docs/assets/`, as built by F6) has its own table there, so each table belongs to one module.

A table has a game's string table's shape (`localization.md` §2, ADR 0047). It is TOML with no kind table: each top-level table is an id, holding the translated text and `source`, and the file name gives the language. `examples/gameplay/docs/zh-CN.docs.toml` translates §8.1's operation and §8.6's component:

```toml
# 战斗示例模块文档的简体中文译文。
["op.combat.damage_zone"]
summary = "放置一个伤害区域：每当它的计时器触发，站在区域内的可受伤实体就会受到伤害。"
keywords = ["伤害区域", "伤害", "陷阱", "危险区域", "生命值"]
goal = '''
带有 `Health` 且标记为 `combat.damageable` 的实体站在某个区域内时会损失生命值，每次命中都会被记录。
'''
steps = [
    "加载一个场景：它的根是一个传感器 `RigidBody`，带有 `DamageZone`（每次命中的伤害）和重复触发的 `luna-logic::Timer`（周期即命中间隔），还有一个持有区域形状 blob 的子实体。",
    '给每个目标一个 `Health`、一个刚体，并在它的 `luna-logic::Tags` 中加上 `combat.damageable` 标签（`script.eval` 中 `luna.registry.symbol("combat.damageable")` 返回这个符号）。',
    "推进模拟：区域内的目标在计时器每次触发时损失 `damage` 点生命值，`luna-example-gameplay::HitEvent` 记录每次命中（在 `script.eval` 中用 `luna.registry.events(HitEvent, since)` 读取）。",
]
examples.1.title = "4 x 2 x 4 的区域，每半秒造成 5 点伤害"
source = "3e9b0c7d51a4f286"

["luna-example-gameplay::Inside"]
summary = "区域内的可受伤实体，即 `entities` 的前 `count` 个。"
fields.count = "`entities` 中位于区域内的数量。"
fields.missed = "列表已满时进入、未被记录的实体数。"
fields.entities = "被记录的实体，前 `count` 个有效。"
source = "5d1a8e3f60c2b7a4"
```

`crates/luna-script/examples/turret/docs/zh-CN.docs.toml` translates §8.6's API entry. Its params are the fields of its input record. Its `## Returns` items describe the fields of its output record, which are served as the entry's `fields` (§8.2), so they are translated as `fields.<name>`:

```toml
["game.turret.v1.state"]
summary = "炮塔上一次的目标、已开火的次数，以及距下次开火的秒数。"
details = "一个 `chunk` 条目：它读取 `game.turret::Turret`，调用它的系统要在读取列表里列出这个组件。"
params.turret = "炮塔。"
fields.target = "上一发击中的刚体；没有则为 0。"
fields.shots = "已开火的次数。"
fields.cooldown = "距下次开火的秒数。"
errors.NOT_FOUND = "`turret` 不是炮塔。"
source = "b70e4a9d2c3f8165"
```

A capability's English is its `CapabilityDesc` (`physics.step`'s is at `luna-physics-module/src/caps.rs:232-247`), and its translation is an entry of `crates/luna-physics-module/docs/zh-CN.docs.toml` like any other:

```toml
["physics.step"]
title = "推进物理"
summary = "立即运行若干个完整的固定步，无论是否暂停，并把结果写回实体。"
keywords = ["单步", "步进", "推进模拟", "物理"]
details = '''
把 `fixed` 阶段运行 `steps` 次，让每个模块的固定步系统与物理一起运行，然后把 `PhysicsSettings.paused` 恢复为原值（这些步中它为 false）。每一步的长度是 `luna-ecs::FixedTime` 的 `dt`。设置了 `paused` 时，可以一步一步地检查场景。
'''
examples.1.title = "以 60 Hz 推进一秒"
source = "47f2a90c1e6d3b85"
```

- **Ids** are the English entries' ids, each one key. TOML reads a dotted header as nested tables and takes `::` only in a quoted key. So an id that holds a dot or `::` is quoted: `["op.combat.damage_zone"]`, `["luna-example-gameplay::Inside"]`. That is every id but a host or C function's (`[luna_docs_get]`). An unquoted one fails with the header to write (§13.1). A string table reads its dotted ids as levels and refuses a quoted header (`localization.md` §2.3). A doc id is one name, not a path of levels: no entry `op.combat` sits above `op.combat.damage_zone`, and a component's id holds `::`. So the two kinds of table have one shape and differ only in how an id is written.
- **Keys** name the served field they replace, so an entry holds the keys of its English view (§8.7.2):

| Key | Replaces | Kinds |
|---|---|---|
| `summary` | the summary; required, at most 160 characters | all |
| `keywords` | the keywords: search terms in the language, chosen for it rather than translated from the English ones | all |
| `title` | the title | capability |
| `deprecated` | the text saying why the entry is deprecated and what replaces it | entries their English deprecates |
| `details` | the details, Markdown | all |
| `goal` | the goal, Markdown paragraphs | operation |
| `steps` | the steps: an array of strings, one per English step, each Markdown | operation |
| `fields.<name>` | that field's description; for an API entry, a field of its output record | component, channel, API entry |
| `params.<name>` | that param's description | API entry, host and C function, capability |
| `returns` | the paragraph on the result | host and C function |
| `errors.<STATUS>` | when that status happens | API entry, host and C function |
| `examples.<n>.title` | the title of the `n`-th example, counted from 1 in the English's order | entries with examples |
| `source` | nothing: the hash of the English view the translation was made from (§8.7.2), 16 lower-case hex digits; required | all |

  A key is written only where its English has text. So `fields.count` is written only where the English describes `count`, `examples.2.title` only where the second example has a title, and `deprecated` only where the entry is deprecated. Any key but `summary` and `source` may be left out, and that field is then served in English (§8.7.3).
- **No code and no structure.** An example is translated by its title only, and its code is always served from English. Types, units, statuses, `refs`, `see_also` and `since` come from the English entry and its declaration and are never written in a table.
- **Text is Markdown in TOML strings.** One-line text is a basic string (`"…"`, with `\"` and `\\` escaped) or a literal one (`'…'`, taken as written). A literal string suits text that holds `"`, like step 2 above. Text of several lines, usually `details` and `goal`, is a multi-line literal string between `'''` lines. That is Markdown as written, with no escapes and a blank line between paragraphs. It is the form `luna-data`'s canonical writer gives text holding a line break (§3.5). The line end before the closing `'''` is not part of the text. Code spans, links and identifiers are kept as the English has them.
- **Chinese lines are not wrapped.** Markdown turns a line break inside a paragraph into a space, which Chinese text does not have.
- **Entries are written in id order** by the converter and by translators, so a table reads in the order of the report (§8.7.5). Key order means nothing to the reader (§2.2), and comments are free, as in every TOML file.
- **The file name** is `<lang>.docs.toml`, where `<lang>` is a canonical BCP 47 tag and Chinese is named by its region (`zh-CN`, never `zh-cn`, `zh-Hans`, `zh` or `zh_CN`; Traditional `zh-TW`). `luna_app::lang::spelling(tag)` gives the spelling to write. It is F6's `tag_spelling`, which F15 moved from `docs.rs` beside `parse`, `chain` and `resolve` (#440). *Changed by #457* (the user's decision, 2026-11-14): Chinese took its script, as #436 decision 5 named it (`zh-Hans`). A game's string tables take the same check from F7a (`localization.md` §2.1, §17 item 42). English has no table: the English is what the directory's files and the declarations say.
- **No translation files.** A Markdown file holds an entry's English and nothing else. No `*.<lang>.md` file is a translation, and the store has no rule that names one. A leftover `damage_zone.zh-CN.md` is an operation file like any other `*.md` of the directory, and `check_docs` fails it as one, because `source` is not a key an operation takes. A leftover in a kind directory (`component/Inside.zh-CN.md`) fails as a reference doc whose path is not its id's (§8.5). No check looks for translation files, since none is written any more (no compatibility rules for a removed form).
- **Not assets.** Like a string table, a translation table has no id, nothing references it, and it is not imported. The scan lists it as luna's file, not as an asset, and does not open it (§3.1).
- **Code never holds a translation**: no Chinese in `///`, JSDoc, `CapabilityDesc` or `abi.json`, keywords included (decision 1). `check_docs` fails on CJK characters in an English entry's `keywords`, whether a file or a descriptor holds them.

#### 8.7.2 The `source` marker and staleness

A translation records the English it was made from (decision 2). The **English view** of an entry is a table of the model holding its English under the keys of §8.7.1, empty fields left out:

| Kind | Keys of its view |
|---|---|
| every kind | `summary`, `keywords`, `details`, `examples.<n>.title` for each example with a title, and `deprecated` when it is deprecated |
| operation | also `goal` and `steps` |
| component, channel | also `fields.<name>` for each described field |
| API entry | also `params.<name>`, `fields.<name>` for its output record's described fields, and `errors.<STATUS>` |
| host and C function | also `params.<name>`, `returns` when it is a paragraph (not a type's name), and `errors.<STATUS>` |
| capability | also `title` and `params.<name>` (its input schema's property descriptions); its `details` is its descriptor's `description`, and its example titles its examples' notes |
| singleton | its generated `summary` only |

`source` is `Item::hash64()` of that table (§2.5), as 16 lower-case hex digits. `Inside`'s view, from §8.6:

```toml
summary = "The damageable entities inside a zone, the first `count` of `entities`."
fields.count = "How many of `entities` are inside."
fields.missed = "Entities that entered while the list was full and are not tracked."
fields.entities = "The tracked entities; the first `count` are in use."
```

- **Example code is not in the view.** A table copies no code, and served code is always the English's. So a change to an example's code leaves its translations fresh. *Revised 2026-11-14 (translations):* F6 hashed an operation's example code, because its translation file copied the fences, and the first revision of that day hashed every kind's. F7a drops the code from the view and recomputes the `source` of F6's 22 translations as it moves them into tables (§17 item 16).
- **Computed from the entry as served**, never from files or git, so the store computes it natively, in a pack and in the browser alike (TRANSLATIONS §8.2: MDN's commit markers go unread, and 32 of 40 sampled pages were behind). An operation's view is its served fields, not its Markdown, so the browser computes it from the pack's `DocEntry` JSON.
- **Any change to the English text** a translation depends on makes it stale, a typo fix included. Ids, types, units, `refs`, `see_also`, `since` and example code are not text a translation depends on.
- **Stale is served, marked**: a slightly old Chinese entry helps more than none (decision 2), so the store serves it with `"stale": true`, and `check_docs` reports it (§8.7.5) without failing.
- **Where the value comes from**: `check_docs` reports every missing, stale and partial translation with the `source` the English hashes to now, and a translation without `source` fails, naming that value. Updating a stale translation is reading the English, changing the Chinese, and writing the new value.

The `source` values in this section's examples are illustrative.

#### 8.7.3 Loading, fallback and the `lang` and `stale` fields

- **Finding the tables.** *Revised 2026-11-14 (translations).*
  - A static module embeds its tables, natively, through its build script's list (§8.4). `luna_abi::docs::embed_files` lists every `*.docs.toml` directly in each docs directory it is given, by name only, so `luna-abi` parses nothing.
  - With a docs root set (`App::set_docs_root`), an embedded table is read from `<root>/<path>` instead, as every embedded doc file is, so an edited table is served without a rebuild.
  - A hot or script module's tables are read from its docs directory at load (`dir_files`), with its English files.
  - A packed project and the browser read `docs/<module>.<lang>.json` from the pack (§8.7.8) and no table, so the web module parses no TOML (decision 2).
  - A module that is not loaded is served from the docs directory its contract file names, tables included (§8.3).
- **Reading.** A module's tables are parsed on first use with the rest of its docs, by `luna_data::toml::parse`. Each entry is read into the shape of the entry it translates: summary, keywords, title, deprecation text, details, goal, steps, field, param and error descriptions, returns and example titles, with `source` and each key's position. So the store holds, per module and language, one map from entry id to translation. A module with several docs directories merges their tables, which never share an id (§8.7.5). A table that does not parse is skipped with its errors, as an English file is. An entry that breaks a rule of §8.7.5 is left out with its error and the rest of its table is served, as a string table leaves out a broken message (`localization.md` §5.7). Both fail `check_docs`.
- **Languages.** The store serves English and every language a loaded table is in.
- **Resolving `lang`.** `lang` is a BCP 47 tag, `en` by default, resolved by `luna_app::lang::resolve(tag, languages)`: parsed by `icu_locale_core`, walked down CLDR's fallback chain (`icu_locale_fallback`'s `LocaleFallbacker`) to the first language the store has, and ending in English (decision 4, #436 decision 5). The store's languages are compared first along the chain, in the form the fallbacker normalizes them to, since it drops a default script (`zh-Hans-CN` is `zh-CN`, `icu_locale_fallback-2.4.0/src/lib.rs:71-85`), then by language and script after likely subtags, the asked tag's likely region first. So `zh`, `zh-Hans`, `zh-SG`, `zh-Hans-CN` and `zh-Hans-TW` reach `zh-CN`; `zh-TW`, `zh-HK` and `zh-Hant` are Traditional, which has no docs, so English, never Simplified; `fr` English. *Changed by #457*: the store's Chinese was `zh-Hans`, which `zh`, `zh-CN` and `zh-SG` reached along the chain alone; no chain reaches `zh-CN` from `zh` or `zh-SG`. A POSIX spelling (`zh_CN`) or a tag that does not parse is `INVALID`, with a message naming the BCP 47 form.
- **Fallback by entry, field by field** (decision 3). Asked for `zh-CN`, an entry with a Chinese translation is served with each field its table entry holds a key for replaced: summary, details, goal, steps, field and param descriptions, returns, error texts, example titles, keywords, a capability's title and the deprecation text. Everything else is the English entry's: ids, kinds, types, units, example code (so a stale translation never serves code that no longer runs), `refs`, `see_also`, `since`, and whether it is deprecated. An entry without a translation is served in English.
- **`lang` and `stale`.** `DocEntry` gains `lang` (`zh-CN` when a translation was applied, else `en`) and `stale` (true when the translation's `source` is not the English view's hash; left out when false). The store sets both when it serves an entry; files and packs never hold them. Every search hit carries them too, so a reader knows which entries came in Chinese and which are behind their English (HTTP's `Content-Language`, MCP's proposed `contentLanguage` of SEP-2792, TRANSLATIONS §4.2).
- **`docs.get { id, lang? }`** serves `entry` and each of `refs` in that language; `capability`, the descriptor, stays English, as `luna_describe` shows it (§8.7.9). `docs.get { id: "luna-example-gameplay::Inside", lang: "zh-CN" }`:

```json
{ "entry": { "id": "luna-example-gameplay::Inside", "kind": "component", "lang": "zh-CN",
             "summary": "区域内的可受伤实体，即 `entities` 的前 `count` 个。",
             "fields": [{ "name": "count", "type": "u32", "summary": "`entities` 中位于区域内的数量。" },
                        { "name": "missed", "type": "u32", "summary": "列表已满时进入、未被记录的实体数。" },
                        { "name": "entities", "type": "entity[8]", "summary": "被记录的实体，前 `count` 个有效。" }] },
  "module": "game.combat" }
```

- **Modules that are not loaded** are served from the docs directory their contract file names (§8.3), so in every language that directory has a table for. The contract file itself holds no doc text but its capability descriptors, which stay English as every descriptor does (§8.7.9). *Revised 2026-11-14:* until then contract files carried the English entries, and such a module was served in English only.

#### 8.7.4 Search: one index, a document per entry and language

- **Documents.** Each entry keeps its English document as today (`mcp.md` "Docs": BM25, the field boosts, CJK bigrams). Each translation adds a document under the same id holding the id, the translation's own fields and its keywords, with the same boosts; English fields it falls back to stay in the English document only (decision 5).
- **Lengths per language, rarity over both.** The average document length that BM25 normalizes by is counted per language, so Chinese documents, longer in index terms because of their bigrams, never lengthen the English average (in one document holding both languages, a translated entry was about 2.4 times as long as before, TRANSLATIONS §5). Document frequency is counted over every document, so an identifier in a Chinese document's code spans is as rare as it is in English, and a handful of translations cannot make it look rarer. TRANSLATIONS §5 simulated the shapes on luna's entries: one document per entry and language kept English rankings at a known-item MRR of 0.909–0.914 at any coverage (0.908 untranslated), where one document holding both languages pushed translated entries down to 0.80–0.82 while coverage was partial.
- **Merged by entry.** A query is scored against every document; an entry scores its best document's score and is one hit, served in the language asked for. The exact-id rule and the deprecation order hold per entry as today; `total` counts entries; an empty query lists every entry once, in id order.
- **So a Chinese query finds Chinese text whatever `lang` asks**: `延迟渲染` reaches `op.render.deferred` through its translation with `lang` left at `en`, and comes back as an English hit. An English query is scored on English documents as before, and a translated entry only gains a second chance to match.
- **Today's Chinese keywords move into translations** (decision 5): 41 keywords on 27 entries, and three capability descriptors that hold Chinese keywords in code. Each moved entry gets its summary translated with it, since a translation holds at least the summary. The golden query `延迟渲染` keeps passing through every slice.
  - F6 moved those of the 22 operation entries (20 operations; the combat operation is in three directories) into translation files with front matter only, and F7a moves those into tables (*revised 2026-11-14, translations*).
  - F7 moves those of the four UI components (`UiTextEdit`, `UiLineEdit`, `UiSpinBox`, `UiTextArea`) into `crates/luna-ui/docs/zh-CN.docs.toml`.
  - F8 moves `script.eval`'s, and those of `docs_http.get`, `resource.stats` and `asset.stats`, into the tables of their modules' docs directories: `crates/luna-script/docs`, `crates/luna-docs-http/docs`, `crates/luna-resource/docs` and `crates/luna-scene/docs/assets`.

#### 8.7.5 `check_docs`

*Revised 2026-11-14 (translations).* `check_docs` fails on a broken table or table entry (decision 2), each problem with its `path:line:col`:

| Fails | Example message |
|---|---|
| a table that does not parse | as every TOML file (§13) |
| a table name whose tag is not as `lang::spelling` writes it (Chinese by its region), or is `en` | `crates/luna-ui/docs/zh-Hans.docs.toml: write the language as zh-CN` |
| an id split at its dots, from an unquoted header | `examples/gameplay/docs/zh-CN.docs.toml:2:2: a doc id is one key: quote it: ["op.combat.damage_zone"]` |
| an id that no entry of the table's directory has, with the nearest ids; for another directory's entry, the table that takes it | `crates/luna-physics-module/docs/zh-CN.docs.toml:1:2: crates/luna-physics-module/docs documents no "physics.stp"; nearest: physics.step` |
| a key the entry's kind does not take, `goal` or `steps` on an entry that is not an operation included, naming the keys it takes | `…:21:1: luna-example-gameplay::Inside is a component; its translation takes summary, keywords, details, deprecated, fields.<name>, examples.<n>.title and source, not goal` |
| in a fresh translation, a key whose English has no text: a field, param or status it does not describe, an example it lacks or that has no title, `deprecated` on an entry that is not deprecated, `returns` where the English's is a type's name | `…:18:1: Inside's English describes no field "cout"; it describes count, missed, entities` |
| an empty value (`""`, `[]`, or a list holding `""`), which translates nothing; `summary` and `source` cannot be left out instead | `…:17:1: details is empty; leave a key out to serve its English`, `…:16:1: summary is empty; write it, since every translation has one` |
| no `summary` or no `source`, or a `source` that is not 16 lower-case hex digits | `…:16:2: source is missing; the English hashes to "5d1a8e3f60c2b7a4"` |
| an id written twice in one table | the TOML reader's message, with both positions |
| in a fresh translation only: code spans of a key's text that differ from its English's (compared as sets with counts), link targets that differ, another number of steps, a summary over 160 characters | `examples/gameplay/docs/zh-CN.docs.toml:10:5: step 2 lacks the code span luna-logic::Tags` |
| CJK characters in an English entry's `keywords`, in a file or a descriptor | `crates/luna-ui/docs/component/UiTextEdit.md:3:1: keywords hold Chinese; move them to crates/luna-ui/docs/zh-CN.docs.toml` |
| a table in a static module's docs directory that the module does not embed | as an English file (§8.5) |

- **Fresh translations only** are compared with their English: a stale one was made from an English text the store no longer has, so it is reported and never compared. An English change therefore never fails `check_docs`: it leaves translations stale (decision 6). A stale entry's key whose English has no text any more, such as a field description that was removed, is not served, and its translator drops it when updating the entry. Removing an entry is different: the change that removes it also removes its translations, since an id that no entry has fails.
- **The report.** `check_docs(make_app, module)` returns `Ok(DocsReport)`. Per language, it lists the module's entries without a translation (`missing`) and its stale translations (`stale`). It also lists its fresh translations that leave out a key whose English has text (`partial`): an entry holding only `summary` and `source`, or one without its `details` or a field's description. Each comes with the `source` the English hashes to now. Entries are counted for `zh-CN` and any other language the module ships. With `LUNA_DOCS_REPORT=<file>` it also appends the report to that file as JSON lines (`{"module", "lang", "id", "state", "source"}`, `state` one of the three), so one run of `cargo test-all` lists every module's (decision 2: reported per module as a list, without failing).
- **Embedded files**: a static module embeds every `*.md` file of its docs directory and its kind directories, and its translation tables (§8.4, §8.5).

#### 8.7.6 `luna.docs_http`

The language is in the URL (decision 4); `Accept-Language` only picks where a URL without one goes (TRANSLATIONS §4.1).

| Path | Answer |
|---|---|
| `/en/…`, `/zh-CN/…`: `index.html`, `kind/<kind>.html`, `entry/<id>.html`, `search.html?q=`, `status.html` | the page in that language; a prefix the store does not serve is 404 |
| the same paths without a language (`/`, `/entry/<id>.html`, …) | 302 to `/<lang>/<path>`, `<lang>` picked from `Accept-Language` among the store's languages through the fallback chain of §8.7.3; English when the header is absent, `*` or matches nothing; `Vary: Accept-Language`; a short body with the link |
| `/api/search?query=…&lang=…`, `/api/get?id=…&lang=…` | the capability's JSON, `lang` passed as the capability takes it; not negotiated |

- **Every page** sets `<html lang="…">` and `Content-Language`, and its header links the same page in each other language ("English", "中文"); a page's links stay in its language.
- **An entry served in English on a Chinese page** has `lang="en"` on its content, and a stale entry shows a note ("此译文早于当前的英文原文。") linking its English page, as Kubernetes' outdated banner does (TRANSLATIONS §2.4).
- **The page chrome** (Goal, Steps, Parameters, Fields, Returns, Errors, Examples, Uses, See also, the counts) comes from a two-language table in `pages.rs`; kind names stay as the code spells them.
- **The static export** writes one tree per language (`en/`, `zh-CN/`, each with its `search.json`) and a root `index.html` linking them, since a static host cannot negotiate.

#### 8.7.7 MCP

- `luna_search` and `luna_read_doc` take `lang` and pass it to `docs.search` and `docs.get`; hits carry `lang` and `stale` (`mcp.md` "The four MCP tools"). `luna_describe` takes none: a capability's descriptor is code-facing and stays English (decision 4).
- **`LUNA_DOCS_LANG`**, read by the bridge when it starts, is the `lang` of every call that sets none, so a client configured for Chinese sets it in the server's environment. Without it, English: agents' clients send no language (TRANSLATIONS §4.1), MCP has no language field yet (§4.2), and SEP-2792 warns that translating model-facing text changes model behaviour, so Chinese is opt-in.

#### 8.7.8 Packs

- A package's `docs` lists the languages whose docs its pack carries, English first: `docs = ["en", "zh-CN"]` (§6). The web pack carries Chinese only when its package lists `zh-CN` (decision 6).
- For each listed language other than English, the cook writes `docs/<module>.<lang>.json` for every module the project enables: every translation the store holds for the module, of every kind, keyed by entry id. Each is in the shape of its English view (§8.7.2) with its `source`, as JSON with sorted keys (§2.5). So the file is the module's translation tables, merged by id, as the store holds them. The cook writes what the store holds and reads no table, so a static module's and a hot module's translations are packed alike. The browser's store reads the file as a native store reads the tables. *Revised 2026-11-14 (translations):* the format does not change.

```json
{"luna-example-gameplay::Health": {"keywords": ["生命值", "血量"], "source": "2b7e4c19d0a83f56", "summary": "可受伤实体的生命值，不会低于零。"},
 "luna-example-gameplay::Inside": {"fields": {"count": "`entities` 中位于区域内的数量。", …}, "source": "5d1a8e3f60c2b7a4", "summary": "区域内的可受伤实体，…"},
 "op.combat.damage_zone": {"examples": {"1": {"title": "4 x 2 x 4 的区域，每半秒造成 5 点伤害"}}, "goal": "带有 `Health` 且标记为 …", "keywords": ["伤害区域", …], "source": "3e9b0c7d51a4f286", "steps": ["加载一个场景：…", …], "summary": "放置一个伤害区域：…"}}
```

#### 8.7.9 What stays English

Code-facing text stays English (decision 4): `script.describe`'s declarations and their doc summaries, `luna.h`, generated declarations, contract files (which hold no doc text but capability descriptors, §10.1), capability descriptors as `luna_describe` and `docs.get`'s `capability` return them (title, description, input schema), `luna_docs_get` (the C function serves `docs.get` with its `id` only; a C caller wanting Chinese invokes `docs.get` with `lang` through `luna_capability_invoke`), and the structure `luna_read_doc` renders (its headings). A capability's `title` and an entry's deprecation text are translated as the keys `title` and `deprecated` of its table entry (§8.7.1, §19 item 12), and served so in `entry`, never in the descriptor.

#### 8.7.10 Who translates, and when

- **The mechanism** comes with the slices that shape the files (decision 6). F6 built it with operations: translation files, `lang`, `stale`, the hash, the index, the checks and the report. F15 carries it to `luna.docs_http`, MCP and packs. F7a replaces F6's files with the tables and moves F6's 22 translations into them. F7 gives components and channels their keys. F8 gives API entries, host and C functions and the generated kinds theirs, with `title` and `deprecated`. F9 serves translations of modules that are not loaded (*revised 2026-11-14, translations*). Each slice's tests cover a translated example, and each moves the Chinese keywords of what it converts (§8.7.4).
- **The content** is F14, after F8: every entry translated into Chinese module by module by agents, checked by `check_docs` and read in samples by the lead before each merge (TRANSLATIONS §1.3: about 150,000 Chinese characters; §7: Vue and MDN translate docs with AI under review).
- **Afterwards**, a change to English docs updates the Chinese in the same change or leaves it reported stale, and the checklist keeps a row for docs whose translation is stale.

#### 8.7.11 Shared with game localization

Map #433 translates a game's text with string tables (#436); the two keep one way to translate:

| | Engine docs | Game string tables (#436) |
|---|---|---|
| Language tags | BCP 47, `zh-CN`; POSIX spellings refused | the same (#436 decision 5) |
| Fallback | CLDR's chain ending in English, `luna_app::lang::resolve` | the same chain (#436 decision 5) |
| File | `<lang>.docs.toml` in each docs directory, a table per entry id, no kind table (§8.7.1) | `strings/<lang>.strings.toml`, a table per message id, no kind table (#436 decision 1) |
| Ids | one key each, quoted when they hold a dot or `::` (`["op.combat.damage_zone"]`) | dotted paths read as nested tables (`[demo.layout.row]`); a quoted header is refused |
| Keys of an entry | the translated fields of the English view (§8.7.1) | `text` or the plural forms |
| Staleness | `source` = `Item::hash64()` of the English view, served marked and reported | `source` = the same hash of the English message's text fields, shown and reported (#436 decision 9) |

`luna_app::lang` and `Item::hash64` are written once, by F6, for both: `luna-i18n` is a module crate, so it depends on `luna-app`, and it reads its tables through `luna-data` (#436 decision 12), so the design of #437 can take them rather than write a second copy.

*Designed by #437* ([`localization.md`](localization.md)): the game's side takes both. Its slice L1 depends on F1 only, so if it lands before F6 it writes `luna_app::lang` and `Item::hash64` to F6's text, and F6 takes them.

*As built by L1* (#448, ahead of F6; [`localization.md`](localization.md) §5.7): `Item::hash64` is as §2.5 says, `crates/luna-data/tests/hash.rs` holding F6's test with the design's values (`menu.start`'s view `87e8621085cbb69a`). `luna_app::lang` (`crates/luna-app/src/lang.rs`, with `icu_locale_core` and `icu_locale_fallback` 2.4.0 in `luna-app`'s manifest) has, beside F6's two functions, a third: `parse(tag) -> Result<String, LangError>` returns the canonical spelling and refuses a tag holding `_`, `.` or `@`, naming the BCP 47 form; `chain(tag, languages) -> Result<Vec<String>, LangError>` lists the given languages the chain reaches, in order, English only when the chain reaches it; `resolve(tag, languages)` is the chain's first, else `en`. The store's `lang` resolves with `resolve`; a caller that must tell "the chain reached English" from "nothing matched" uses `chain`. `LangError(String)` displays its message, so `docs.*` can return it as `INVALID`.

*As built (F6)* (#425): operations are Markdown and their translations served, checked and reported as §8.1–§8.7.5 said then, with these departures and precisions. *Since the 2026-11-14 translation revision, F7a replaces the translation files below with tables (§8.7.1); the rest stands.*

- **The reader.** `luna_app::parse_operation(text)` takes no path: its diagnostics carry `line:col`, and the store and `check_docs` put the file's path before them (`doc file crates/luna-app/docs/find.md:4:1: …`). The goal's paragraphs and each step are their text as written with their lines joined by single spaces, as Markdown reads a paragraph, so wrapping a line changes nothing served; `details` is the source of the other top-level blocks as written, joined by blank lines, and that includes what an `## Example:` section holds besides its first fence. `## Example` without a title gives an untitled example: six of the converted operations had `[example lang=invoke]` without a title. An example's code is its fence's content, ending in a newline. A section's fence must name its language, and a second `+++` block is refused. A step that holds a list, a code block or a second paragraph is refused at that block's line, since Markdown would read it into the step's one line. A file is read with its CRLF line ends as LF, so a Windows checkout hashes its English as Linux does. pulldown-cmark 0.13.6 (with `unicase` 2.10.0) was already in the cargo cache, so nothing was fetched.
- **`doc_files!`** takes each file's path under the docs root (`luna_app::doc_files!("crates/luna-scene/docs/save_load.md", …)`) and reads the file two directories above the calling crate, where every module crate of the workspace sits; the reference entries' `.luna` files stay listed with `include_str!`, on every target, until F8, since the browser still reads them. A linked module (`luna_abi::luna_module!`) embeds what its `docs` lists on every target; the store skips Markdown on `wasm32`, and no module the web build links has an operation.
- **A docs directory per module.** "Exactly the `*.md` files of its docs directory" holds only where no two modules share a directory, so the second module of a crate has one of its own below the first's, its `.luna` file moved there: `luna.assets` `crates/luna-scene/docs/assets/`, `luna.physics_hair` `crates/luna-physics-module/docs/hair/`, `luna.ui_import` `crates/luna-ui/docs/ui_import/`, `luna.render_import` `crates/luna-renderer/docs/import/`. F7's table, one per docs directory, then belongs to one module.
- **Translations in memory** are entries of `DocEntry`'s shape (summary, keywords, goal, steps, details, examples with their titles, and their code for the checks), with `source`, the file and the lines of their parts, not the table form of §8.7.3; F7's table reader fills the same shape. The language tag, the English file the stem names and the `id` it must hold are checked when the store reads the files, so a broken one is skipped with its error, as an English file is, and `check_docs` fails through that error. The tag must be canonical with Chinese's script: `zh-hans`, `zh_CN` and `zh` all name `zh-Hans`. *Changed by #457*: they name `zh-CN`, and so does `zh-Hans`.
- **Rarity per entry.** §8.7.4 counts document frequency "over every document". As built, a term counts once per entry, whichever of the entry's documents in any language holds it, and BM25's document count is the number of entries. A translation's document scores only the terms its English document lacks: it repeats its English's id and code spans, and a short translation, normalised by the other language's average length, would otherwise outscore its long English for an English query and become the entry's score. So a translation changes no English score (`a_translation_changes_no_english_score_of_its_entry`) and English hits keep their order. When two modules hold one id, only the translations of the module whose entry won it are served or indexed. Average lengths are per language, as designed. Every hit carries `lang`, `en` included; `stale` only when true.
- **What F6 checks and reports is operations'**: the report lists operations only, and Chinese keywords fail only on an English operation; F7 and F8 widen both as they give reference entries their translations and move their Chinese keywords (four UI components, `script.eval`, three capability descriptors). The two-translations check of §8.7.5 has nothing to find for operations, each translation being paired with one English file by its stem; it arrives with F7's tables.
- **`DocEntry.lang` and `stale`** are never read from a file (`skip_deserializing`), and `crates/luna-abi/docs.schema.json` lists them, which F8 had planned.
- **Packs.** `cook(registry, package, operations)` takes the enabled modules' operations, which `asset.pack` gets from `App::markdown_entries()`, and with `docs = true` writes each module's as `docs/<module>.json` (pack kind `docs`), the JSON list of its English `DocEntry`s in their field order. A packed project, natively as in the browser, takes every module's operations from its packs (`luna::Project::app` hands them to `App::set_pack_docs`) and reads no Markdown, so a packed build serves what it shipped; reference entries still come from the modules.
- **Converted**: 28 operations from 16 `.luna` files into `docs/<name>.md` (the three copies of `op.combat.damage_zone` included), and 22 front-matter-only `zh-CN` translations (20 operations; the combat one in three directories), each with a Chinese summary, the Chinese keywords its English entry had, and `source`. Every one is reported `partial`, as a front-matter-only translation is; the other six operations are reported `missing`.

*As built (F15)* (#440): `luna.docs_http`, MCP and packs serve the translations as §8.7.6–§8.7.8 say, which §8.7.10 had put in F6, with these departures and precisions:

- **The site's languages are its chrome's**, `en` and `zh-CN` (`LANGS` in `luna-docs-http/src/pages.rs`), not the store's: a page runs one `docs.search` or `docs.get`, which does not list the store's languages, and a language the chrome table lacks could not be shown in it. So `/zh-CN/` is served whatever the store holds, an entry without a Chinese translation coming marked English, and any other prefix is 404 (`/fr/`; `/en` without its slash too). `Accept-Language` is read as its tags by quality (`q=0` or `Q=0` refused, equal qualities in the header's order), each walked down `luna_app::lang::chain` to `en` or `zh-CN`: `fr, zh-CN;q=0.8` reaches `zh-CN`, `zh-TW` reaches neither. The JSON endpoints take no prefix (`/en/api/get` is 404).
- **`lang="en"` is per entry**, as the served entry says its language: on the text of an entry served in English on a Chinese page (summary, goal, steps, details, field and parameter tables, returns, errors, example titles), on a listing row or `Uses` row of such a hit, and always on a Chinese page's capability descriptor, deprecation text and status meanings, which have no translation. A translation that leaves fields to English (a front-matter-only one) is `zh-CN` as a whole, since the entry does not say which field came from where. The stale note opens the entry's page and ends in a link "阅读英文原文".
- **Headers.** Pages carry `Content-Language`; the 302 carries `Location` and `Vary: Accept-Language`. A target holding a control character is 400, since it goes back in `Location`. The server's own errors (403, 404 of an unknown path, 405, 503) stay English.
- **The export** writes `en/` and `zh-CN/`, each with its `search.json` and its static search page (heading in the page's language, a hit in the other marked), and a root `index.html` linking the two.
- **MCP.** `Bridge::new(link).with_lang(lang)` sets the default, and `luna-mcp`'s `main` passes it `LUNA_DOCS_LANG`, so tests set it without the environment; an empty value is no default. A default the engine refuses (`-32602`) fails with the engine's message and `(from LUNA_DOCS_LANG=<value>)`; `luna_describe` passes no `lang`. `lang` is required on a hit in `luna_search`'s output schema; the engine sets it on every hit.
- **Packs.** `Package::docs` is a list (`docs = [en, zh-CN]` in today's `.luna` package text; F4 converts it). Any listed language ships the docs below `module_dirs` and the English operations; each listed language besides `en` ships `docs/<module>.<lang>.json` for every enabled module with translations into it, from `App::translations(lang)`: every translation the store holds for the module, whatever file it came from, so F7's tables need no change to the cook. `cook(registry, package, operations, translations)` takes them as `(module, lang, table)`. A translation's table is its English view's keys that it holds (`summary`, `details`, `keywords`, `goal`, `steps`, `examples.<n>.title`; no example code) and `source`. A listed language is spelled as the docs' file names spell it (`luna_app::lang::spelling`, which the store's file-name check uses too): `docs = [en, zh-CN]` is refused at its line with ``write `zh-CN` ``, never packed as `zh-CN` unasked. `asset.pack` fails with `INVALID` on a listed language other than `en` that no enabled module is translated into (``docs lists `fr`, but no enabled module's docs are translated into it``), rather than ship nothing.
- **Reading a pack**, `docs/<module>.<lang>.json` is told from another module's `docs/<module>.json` by the loaded modules' names: the key must be a loaded module's name, a dot and a canonical BCP 47 tag, and no loaded module's name itself. The packed store computes `stale` from the pack's English entries, as the native store does from its files, so a packed project serves what the native one served (`docs_get_in_a_packed_project_serves_translations_from_the_pack` compares the two, and `a_translation_with_a_body_comes_back_from_a_pack_as_it_was_served` with a goal, steps and an untitled first example). An `examples.<n>` past the English entry's examples refuses its file, which would otherwise size the list by `n`. A pack's file that does not load, English or translation, is printed on stderr with the module's own files' errors, and that module is served without it.
- **Left for F7**: `a_package_listing_zh_cn_holds_the_module_s_table_as_json`, the counterpart of `a_package_listing_zh_cn_holds_each_module_s_translations_as_json` for a reference entry's table.

*As built (F7a)* (#456): every doc translation is an entry of its directory's `<lang>.docs.toml`, read, checked and reported as §8.7.1–§8.7.5 say for operations' keys, with these departures and precisions:

- **Every rule is the reader's.** The store's table reader (`read_table` in `luna-app/src/docs.rs`) checks every rule of §8.7.5. That includes the fresh-only comparisons: code spans, links, the number of steps and the summary's length. An entry that breaks one is left out with its error, as §8.7.3 says, so it is served in English until it is fixed. F6 served such a translation and failed only `check_docs`. `check_docs` fails through the store's errors, as it does for an English file, and its own part is the report. A translation in memory keeps no file or positions. `Translation` is its language, its text in `DocEntry`'s shape (one example per English example) and its `source`, read the same way from a table and from a pack.
- **Positions.** A key's error is at its last key (`examples.2.title` at `title`), so a dotted key points at the line it is on. A comparison's error is at its value (a step at its string in the array). An error of the entry as a whole is at its id in the header (`:1:2:`, after the `[`): an id no entry of the directory has, a missing `summary` or `source`, a dotted id. Messages are `<table>:<line>:<col>: …`, without the `doc file` that F6's file errors carry. The wording:
  - `crates/game-wheel/docs documents no "game.wheel.chek"; nearest: game.wheel.check`, with no `nearest` when the directory documents nothing. An id another directory of the module documents gets `…; crates/x/docs/sub does: translate it in its table`.
  - `game.wheel.check is an operation; its translation takes summary, keywords, details, goal, steps, examples.<n>.title and source, not refs`.
  - `game.wheel.check's English has no example 2; it has 1`, `game.wheel.check's English example 1 has no title`, `…'s English has no details` (or `goal`, `steps`).
  - `goal is empty; leave a key out to serve its English`. For a required key: `summary is empty; write it, since every translation has one` and `source is empty; the English hashes to "…"`. For a list holding `""` (`steps = ["", "…"]`, `keywords = [""]`): `steps holds an empty string, which translates nothing; write it, or leave the key out to serve its English`.
  - `summary is a string`, `steps is a list of strings`, `source is 16 lower-case hex digits; the English hashes to "…"`.
  - `en.docs.toml: English has no table; its text is the docs directory's files`.
  - A top-level key holding a value rather than a table: `a doc id holds its translation's keys: write ["summary"]`.
- **A dotted id** is a top-level table holding none of an operation's keys and only tables. Each path of names down to a table holding one is refused, so `[op.a.x]` and `[op.a.y]` give two messages. The keys are an operation's (`KEYS`), and F7 and F8 add theirs.
- **An id written twice** gets luna-data's duplicate-key message at the second header (`` `"game.wheel.check"` is written twice: at 1:2 and 5:2 ``). It is followed by one such message for each key the second entry repeats, since TOML reads them into the same table. The table does not parse, so it is skipped whole.
- **Keywords are taken whatever the English has.** They are chosen for the language (§8.7.1), so they are never "a key whose English has no text". As in F6, they are not compared and do not count toward `partial`.
- **Until F7, a table translates the operations of its own directory.** The store pairs each operation with its file's stem (`Parsed.files`). The `.luna` reference entries of the directory are not yet in a table's reach. An id they hold fails as one the directory does not document.
- **Line ends.** `details` and `goal` drop one final line end whatever the string's form, a basic string ending in `\n` included. A table is not read with CRLF turned into LF as an operation file is, because no hash covers a translation's own text.
- **Leftover files.** A `*.zh-CN.md` file is an operation (`a_markdown_file_named_with_a_language_tag_is_read_as_an_operation`), and a leftover translation fails at its `source` line as an unknown front matter key. `dir_files` reads a hot module's `*.luna` and `*.md` files and its `*.docs.toml` tables.
- **Packs.** `examples.<n>` counts from 1 in the English view, the tables and `docs/<module>.<lang>.json`. A pack's `examples.0`, or a number past the English's examples, refuses its file (`` `op.x` titles examples.0, but its English has 1 examples, counted from 1 ``).
- **The scan** (`luna-scene/src/index.rs`, `is_table`) tells a table by its name's ending, `*.strings.toml` or `*.docs.toml`, wherever it sits. It does not check that a string table is in `strings/` or a docs table in a docs directory. Such a file gets no kind (`kind_of_name` gives none) and no id. It is listed in the index with its hash, since every listed file is hashed, but never parsed. `asset.check` and the reference search behind `asset.move` skip it, so a broken table fails neither. `asset.check` given a table's path, with or without `text`, returns no error: `check_strings` and `check_docs` check tables. String tables take `lang::spelling` (`localization.md` §2.1). `zh_TW.strings.toml` now names `zh-TW`, so L1's `check_strings` test changed its expected message.
- **luna-data** rewords a header holding `::` by quoting the whole header (`[luna-example-gameplay::Inside]`: `a name holding :: is quoted: ["luna-example-gameplay::Inside"]`), keeping an array header's doubled brackets (`[[game::Wave]]`: `[["game::Wave"]]`). A dotted header with one part holding `::` gets the same whole-header quoting, which is not the header to write. No file writes one.
- **Converted.** F6's 22 translations moved into 15 tables, each holding `summary`, `keywords` and `source`, with entries in id order and no comment:
  - `crates/luna-app/docs`: 4.
  - `crates/luna-docs-http/docs`, `crates/luna-renderer/docs`, `crates/luna-resource/docs`, `crates/luna-scene/docs`, `crates/luna-script/docs`, `crates/luna-ui/docs`, `crates/luna-video/docs`, `docs/design/assets-examples/modules/combat/docs`, `examples/gameplay/docs` and `examples/hot-gameplay/docs`: 1 each.
  - `crates/luna-logic/docs`, `crates/luna-physics-module/docs`, `crates/luna-platform-module/docs` and `crates/luna-scene/docs/assets`: 2 each.

  All 22 were fresh under F6's view, so every `source` was recomputed over the new one. The 7 whose English has no example kept their value. The combat operation's three copies now share one `source`: their English differed only in example code. Each is reported `partial`, as before.
- **The first docs search** (`examples/demo/tests/docs_cost.rs`, release, `taskset -c 0-11`, `nice -n 0`) takes 5.48 ms, the median of 7 runs from 5.42 to 5.62 ms, within the 10 ms gate. It ran on the Intel Core i5-14490F at a load average of 1.95, beside another agent's `cargo test -p luna-tsc --test differential` and a `cargo build`.
- **Left for F7**: the keys of components and channels (`fields.<name>`) and a reference entry's place in its directory's table, and the build script's list (`embed_files`) taking tables by name. Until then the static modules list their table in `doc_files!` by hand. Also left are the Chinese keywords of the four UI components, `check_docs`' CJK keyword check for reference entries, and F15's `a_package_listing_zh_cn_holds_the_module_s_table_as_json`.
- **Left for F8**: the keys `params.<name>`, `returns`, `errors.<STATUS>`, `title` and `deprecated`. Also left are the capabilities and singletons in the table of the directory their manifest names, and the Chinese keywords of `script.eval`, `docs_http.get`, `resource.stats` and `asset.stats`.

*As built (F7)* (#426): components and channels are Markdown files in their docs directory's `component/` and `channel/` directories, joined with their registered descriptors, read, checked, translated and packed as §8.2–§8.7.5 say, with these departures and precisions:

- **Joining.** When a module is enabled, and again when `App::with_module` registers a component or channel for it, the store takes from the Registry the descriptor of every component and channel named like one of the module's files (`component/Wheel.md`: any `<crate>::Wheel`), whoever registered it, and joins each file with the one its id names. A component a module's systems register before its own module does is so joined all the same, as `check_docs` already accepted it. A file whose id names nothing registered is kept for the check and not served. A field's `type` is its kind, with `[count]` when the count is not 1 (`f32[3]`, `entity[8]`), and its `unit` the hint's unit name. An item naming no field is left out and the entry is still served; the check fails it.
- **Messages.** §8.5's are illustrative; as built:
  - a registered component without its file: `` component `game-wheel::Wheel` has no doc: write crates/game-wheel/docs/component/Wheel.md; its fields: angle ``, the directory being the module's docs directory of the id's crate (the core's `crates/luna-ecs/docs` for `luna-ecs::Time`), else the manifest's;
  - a file naming nothing registered: `` doc file crates/game-wheel/docs/component/Whel.md: no component `game-wheel::Whel` is registered; nearest: game-wheel::Wheel ``;
  - a file at another path than its id's: `` doc file …/component/Weel.md: it holds `game-wheel::Wheel`: name it component/Wheel.md ``. Such a file, like one that does not parse, fails on its own, without a second failure for its component having no file;
  - `doc file …/Wheel.md:8:3: Wheel has no field "angel"; its fields: angle` and `…:9:3: field "angle" is described twice: at 8:3 and 9:3`;
  - `` …:6:1: a component's file takes `## Fields` and `## Example: <title>` sections, not `## Params` ``; an item that does not start with its name as a code span and a colon, an item of more than one paragraph, and anything but a list in `## Fields` fail at their line;
  - an item that names its field and describes nothing (`` - `angle`: ``): `` …:8:1: the item of `angle` describes nothing: write its description, or leave the item out ``.
- **Translations.** A component's or channel's table entry takes `summary`, `keywords`, `details`, `fields.<name>`, `examples.<n>.title` and `source` (`deprecated` comes with F8's keys): `goal` gets `game-wheel::Wheel is a component; its translation takes summary, keywords, details, fields.<name>, examples.<n>.title and source, not goal`. A fresh `fields.<name>` whose English describes no such field gets `Wheel's English describes no field "angel"; it describes angle` (`…; it describes none`), and its code spans and links are compared as a step's are (`field angle lacks the code span rad`). The report lists every entry read from a Markdown file, operations, components and channels, in id order, and a fresh translation without a described field's key is `partial`.
- **`.luna` files** refuse a component or channel entry, naming its file: `` entry `game-wheel::Wheel`: a component is a Markdown file, docs/component/Wheel.md, its keys in TOML front matter between `+++` lines ``.
- **Embedding.** `embed_files` walks the directories `docs::FILE_KINDS` names, `component/` and `channel/`, and the store reads a reference file only there; F8 adds its kinds to that list. Any other directory below a docs directory is another module's docs directory. `luna_app::doc_files!` takes the docs directory (`doc_files!("crates/luna-ui/docs")`) and picks it from `OUT_DIR/doc_files.rs`. `luna_abi::embedded_docs!()` gives the whole list natively and none on wasm32, and a linked module passes it as `luna_module!(…, doc_files = luna_abi::embedded_docs!())`, which `LinkedModule::doc_files` carries beside `docs`: the list cannot be flattened into `docs`' static slice in a const. `luna_ecs::DOCS` is the list of `luna-ecs`, which does not depend on `luna-app`. Crates with two modules list both directories: `luna-renderer` (`docs`, `docs/import`), `luna-scene` (`docs`, `docs/assets`), `luna-physics-module` (`docs`, `docs/hair`) and `luna-ui` (`docs`, `docs/ui_import`). The build scripts of 18 crates call it: 12 static module crates (`examples/gameplay` among them), the demo, the core's two (`luna-app`, `luna-ecs`), and three hot module crates (`hot-counter`, `hot-raycast`, `hot-gameplay`); the hot crates without component files keep their lists. The demo lists `docs/bodies` and `docs/ui` only: `demo.camera` has no Markdown file.
- **The demo's modules get a docs directory each.** `demo.camera`, `demo.bodies` and `demo.ui` shared `examples/demo/docs`, each with its own `.luna` file. With a list per directory, each would have been given the others' component files, so `demo.bodies` and `demo.ui` have directories of their own below it, as F6 gave a crate's second module: `examples/demo/docs/bodies/` and `examples/demo/docs/ui/`, their manifests' `docs` naming them.
- **Installed hot modules' tests** (`luna-app`'s counter, the gameplay example's and the physics module's raycast) install the docs directory with its kind directories through `luna_app::testing::install_docs`, which first removes what an earlier run installed.
- **The docs cost test** joins the files: `AllDocs` registers what a demo App with `luna.logic` added registers, so its component and channel files are served and indexed, as in an App. Its parse-only line reads them with the operation reader. The first search takes 5.48 ms (§14, *As built (F7)*), and the web module shrank by 259,168 bytes.
- **Converted**: 290 entries, 274 components and 16 channels (the slice counted 273 components; L2's `luna-ui::UiText`, #449, came since), from 25 `.luna` files, with a throwaway converter that wrote the front matter, the details as the body and each example as a `## Example:` section, and no `## Fields`, since no field had a description. Ten `.luna` files were left without entries and deleted: `crates/luna-ecs/docs/ecs.luna`, `crates/luna-script/examples/guide/docs/spin.luna`, `examples/{gameplay,hot-gameplay}/docs/combat.luna`, `docs/design/assets-examples/modules/combat/docs/combat.luna`, `examples/hot-raycast/docs/raycast.luna` and `examples/demo/docs/{bodies,ui}.luna`. The Chinese keywords of `UiTextEdit`, `UiLineEdit`, `UiSpinBox` and `UiTextArea` moved into `crates/luna-ui/docs/zh-CN.docs.toml`, each entry with a Chinese summary and `source`; each is reported `partial`, since its English has details.
- **The converter-time comparison.** `docs.get` was taken for every component and channel of every module `check_docs` runs on (the design example's copy of the combat module, which no test loads, holds the same files as `examples/gameplay`), before the conversion and after: 282 ids, the 8 more entries being the same ids in the combat module's copies. Summaries, details, examples, `see_also`, `since` and deprecations are the same for all of them. Keywords differ only for the four UI components, whose Chinese keywords moved into the table. Fields differ for 22 entries, where the written field lists had drifted from the descriptors: fields the descriptor lacks (`Ragdoll.parts`, `RagdollPart.ragdoll` and `shape`, `SoftBody.preset`, `vertices`, `faces` and `pinned`, `Vehicle.wheels`, `UiLineEdit.width`), declared fields the list left out (`Character`, `CharacterState`, `Ragdoll`, `SoftBody`, `Vehicle`, `VehicleState`, `UiDrawList`), and units the list left out (`CharacterInput`, `ContactEvent`, `RigidBody`, `Velocity`, `Camera`, `DirectionalLight`, `Fog`, `PointLight`, `PostFxVolume`, `Sky`, `SpotLight`, `ResourceSettings`, `Transform`). They are now the descriptors'. The prose of `RagdollPart`, `SoftBody` and `UiLineEdit` named dropped fields, and now names only fields their components have.
- **Left for F8**: API entries, host and C functions as files, the keys `params.<name>`, `returns`, `errors.<STATUS>`, `title` and `deprecated`, capabilities and singletons in the table of their manifest's directory, `LUNA_DOCS_DRAFT` and `tools/docs_draft.py`, the remaining `.luna` reference files and their `include_str!` lists (their text is still in the web module), and `script.eval`'s and three capabilities' Chinese keywords.

*As built (F8)* (#427): API entries, host functions and C functions are Markdown files joined with their declarations, capability and singleton entries are generated, and their translations are entries of the tables, as §8.2–§8.7.5 say, with these departures and precisions:

- **Files.** `docs::FILE_KINDS` is `component`, `channel`, `api`, `host_function` and `c_function`; an API entry is `api/<table>/<entry>.md`, and `luna_abi::docs::kind_files` walks the tables' directories for `embed_files` and the store alike. A `.luna` file in a docs directory is refused: `` doc file crates/game-wheel/docs/wheel.luna: a docs directory holds Markdown files and `<lang>.docs.toml` tables, not this file ``. `luna_app::parse_doc_file`, `luna_abi::DOCS`, `luna_module!`'s `docs = […]` and `LinkedModule::docs` are gone; the core's `docs()` is `crates/luna-app/docs`, `luna_ecs::DOCS` and `crates/luna-abi/docs`, the last embedded by `luna-app`'s build script.
- **API entries.** At enable, and again when `App::with_module` changes what the module declares, each file is joined with the description of the provided table its id names: `params` are the input record's fields (names and types), `returns` the output record's name, `fields` its fields unless it is a registered component (whose own file describes them), `errors` every declared status but `OK` with `when` from its `## Errors` item, `since` the table's major and the entry's `since` (`1.1`), and `deprecated` the description's. The thread class is served for no kind: neither an API entry's nor a host or C function's. `## Params` and `## Returns` items describe the input and output fields; an item naming no field fails (`` doc file …/turn.md:9:3: turn has no param "bye"; its params: by ``), as does a status the entry does not declare (`` turn declares no status "INVALID"; it declares NOT_FOUND ``). The descriptions and their locks lost `doc` alike, so the lock check needed no exception.
- **Host and C functions.** Joined with `abi.json` (`luna_abi::ABI_JSON`, natively only): params with their C types, `returns` the result type, or the `## Returns` paragraph when there is one, `since` `2.<since>`, and `deprecated` from `abi.json`, not front matter: 20 C functions `abi.json` marks deprecated now say so, which their entries did not. A `## Returns` section is a paragraph rather than a list when it holds a space, which no result type of `abi.json` (`void`, `LunaStatus`, `int32_t`) or record name has; a translation's `returns` is kept whenever written, Chinese having no spaces. Each `## Errors` item names a status of the status table.
- **Generated entries.** `capability_entry` is the only source of a capability's entry: title, summary, `description` as details, keywords, the input schema's properties as params, examples as `invoke` code titled by their notes, `docs` as `see_also`, `since` and `deprecated`. `check_docs` does not run those examples, which `check_capabilities` already runs. A singleton's summary names the components it holds by the part after `::` (`` Singleton of `luna.logic` holding `StateMachine`, `Rng`. ``), and the blobs on its entity when the module is enabled (`` Singleton of `luna.scene` holding the blob `codecs`. ``), its `see_also` the components' ids; when that summary would pass 160 characters it gives their counts instead (`luna.renderer` holds 11 components). A blob written after the module is enabled is not named. The core's entries include the singletons `Registry::new()` makes and `luna.core`, made when the schedule or an invoke first needs it.
- **Translations.** A capability's or singleton's table is that of the docs directory its manifest names when one of its files is there, else that of its first doc file's directory: a module whose manifest names none, and a linked module, whose manifest names its directory relative to itself (`docs`) while its embedded files are named under the workspace (`examples/hot-counter/docs`). Elsewhere it fails naming the table that takes it (`` crates/luna-abi/docs documents no "module.list"; crates/luna-app/docs does: translate it in its table ``). `deprecated` is a key of every kind but a singleton, refused on an entry that is not deprecated; `title` only on a capability.
- **`check_docs`** wants a file for every component, channel and provided API entry, and for the core every `abi.json` function (`` api entry `game.wheel.v1.turn` has no doc: write crates/game-wheel/docs/api/game.wheel.v1/turn.md; its params: by ``); a file naming no provided entry fails with the nearest. A capability without a summary fails, and so does a CJK keyword in its descriptor, naming the table to move it to. A `.luna` file fails in every docs directory a module's embedded files are in (the core's three) and in their kind and table directories, and so does a file directly in `api/` (`` doc file …/api/stray.md: an API entry's file is in its table's directory, api/<table>/stray.md ``). The report covers generated entries in their home table.
- **Descriptors' `docs`** are served as `see_also`, so the links to design documents that `luna.physics`'s two descriptor helpers and `luna.ui`'s gave every capability were dropped. Hot modules' `Capability` has no `docs` or `since`, so the old entries' values for them were dropped.
- **Converted**: 134 API entries (the slice counted 132; the hot counter's and the script turret's tables hold two each), 38 host and 143 C functions, with their 181 param descriptions as `## Params` items; 82 capability entries and 12 singleton entries were deleted after moving what the descriptors lacked. 26 `.luna` doc files were deleted, `ui.luna` among them, and `tools/docs_draft.py`. `hot-gpu`, `hot-jump` and `hot-ui` have no docs directory left, and their manifests no `docs`. The Chinese keywords of `script.eval`, `docs_http.get`, `resource.stats` and `asset.stats` are in their modules' tables, each with a Chinese summary and `source`.
- **Moved by hand.** The details of `script.load`, `script.list`, `script.eval` and `script.describe` became their descriptions, with the error texts of `load`, `eval` and `describe` as an `Errors:` sentence and `script.eval`'s param texts as its input schema's descriptions; `render.stats`, `resource.stats`, `asset.stats`, `asset.list`, `docs_http.get`, `ecs.component.list` and the hot `gpu`, `jump` and `ui` capabilities took the sentences their descriptors lacked. The singletons' prose went into `StateMachine`, `PhysicsSettings`, `RenderSettings`, `ResourceSettings`, `AssetSettings` and `ScriptSettings`.
- **The converter-time comparison.** `docs.get` was taken for every id of the demo App, 387 entries of these kinds, before the conversion and after. Summaries, details, examples, keywords and `see_also` of API entries and host and C functions are the same, host and C param descriptions included. The rest differs in structure only: API entries gained `errors` for every declared status (128), `since` (130) and their output `fields` (28); `luna.renderer.procedural.v1.checker`'s param `size` lost its written unit `px`, since API layouts carry no units; capabilities' entries are now their descriptors'. 18 API descriptions' `doc` differed from their entries' details; each details text held the `doc`'s, so the details were kept. The hot counter's and turret's API entries and the agent link's, docs server's, orbit's and hot modules' capabilities were checked through `check_docs` only.
- **Prose corrected**: the entries of `asset.get`, `asset.save` and `asset.check` said they read or wrote `.luna` text; their descriptors' summaries, which do not, are served.
- **`luna.i18n`** had no doc file: `crates/luna-i18n/docs` now holds `I18nSettings`, `I18nState` and `LanguageChanged`, and its tests run `check_docs`. `every_declaration_of_every_module_has_a_doc` (`examples/demo/tests/demo.rs`) covers every module of the demo App with `luna.logic`, singletons included, and wants a non-empty summary and, for a capability, its input schema's properties with their descriptions as params.
- **Packs and pages.** A project's `.luna` files have no `docs` kind any more, so a module's doc files never ship: the pack carries its entries as `docs/<module>.json` and their translations as `docs/<module>.<lang>.json`. `luna.docs_http` shows a capability's description and examples once, as its entry's details and examples, with its title and input schema from the descriptor.
- **Known limits.** `docs.search`'s `since` filter compares versions of different kinds on one scale: API tables' `1.x`, the ABI's `2.x` and module versions. A hot module's capabilities carry no `see_also`, `since` or deprecation, since the hot ABI's `Capability` has no such fields. 75 input schema properties of 34 capabilities have no description, so their entries list those params without one.
- **Measured** (§14, *As built (F8)*): the first docs search took 6.87 ms against 5.73 ms at the commit before; parsing a module's files one by one was the cost, so each file now parses on rayon's pool, and it takes 5.92 ms. The web module shrank by 284,736 bytes.

*As built (F14a)* (#441): the core's two directories of F14a (`crates/luna-ecs/docs`, `crates/luna-app/docs`), `luna.agent_link`, `luna.docs_http`, `luna.logic`, `luna.resource`, `luna.video`, `luna.script`, `luna.platform` and the example modules are translated into Chinese, as §8.7.1 says, with these precisions:

- **Size.** 118 distinct entries, 128 table entries with the combat module's three copies, in 16 tables. Their English prose, measured over the served entries as F14 says, is 54,854 characters; the Chinese is 30,730 characters with the copies, about 0.54 of the English. Every entry has every key its English has text for, and the report lists none of them. `hot-gpu`, `hot-jump`, `hot-ui` and `demo.camera` have no docs directory, so nothing of theirs is reported or translated.
- **The style guide** is `docs/agents/zh-CN-style.md`: what is never translated, the terms (asset 资产 and resource 资源 kept apart, as `docs/checklist.md` writes them, where the slice had seeded asset as 资源), the punctuation and spacing, and the keys. `docs/conventions.md` says that a change to an entry's English updates its Chinese or leaves it stale.
- **Golden queries.** `chinese_golden_queries_find_their_entries` (`examples/demo/tests/demo.rs`): `生成实体` → `op.ecs.edit_entities`, `剪贴板` → `platform.clipboard.get`, `随机数` → `luna-logic::Rng`, each in the top three with `lang` left at `en` and served in Chinese with `zh-CN`. `the_demo_modules_document_everything_they_register` now checks `demo.ui` too, whose entries no test reported before. A keyword shared by `op.script.agent` and `script.eval` made the agent operation outrank `script.eval` for `执行脚本`; the operation's keywords name the task instead.
- **Measured** (§14, *As built (F14a)*): the first docs search takes 7.72 ms against 5.32 ms with the tables before F14a; the 75 translated entries `AllDocs` loads cost about 2.4 ms, about 32 µs each. At that rate the whole Chinese set would pass the 10 ms gate long before F14 ends; the lead decides whether the gate or the cost of reading and indexing translations changes.

*As built (F14b)* (#441): the core's host and C functions (`crates/luna-abi/docs`) are translated into Chinese in `crates/luna-abi/docs/zh-CN.docs.toml`, with these precisions:

- **Size.** 181 entries, 38 host and 143 C functions, none an operation. Their English prose (summaries, details, param and error descriptions and the deprecation texts `abi.json` gives, measured over the served entries) is 51,624 characters; the Chinese is 26,703, about 0.52 of the English, and 2,062 more in keywords, which the English entries have none of. 25 functions are deprecated (`use read_blob`), so their translations carry `deprecated` (改用 read_blob). No entry has a `## Returns` paragraph: the result is a type from `abi.json`, which takes no translation.
- **Repeated sentences.** The 664 param descriptions are 140 distinct sentences (`The App.` 131 times, `Length in bytes of the preceding pointer's data.` 51 times), and the `luna_*` C functions `luna.platform` deprecated repeat their `luna_platform_*` twins' English whole. Each sentence has one Chinese everywhere; the style guide lists the common ones in its *Host and C functions* section, beside the terms the group added (deferred 延迟执行, handle 句柄, sequence number 序号, constraint 约束 and the rest of the physics words).
- **Golden queries.** `释放缓冲区` → `luna_buf_free`, `标记变更` → `mark_changed`, `碰撞组` → `luna_physics_add_group_filter`; each failed before the table and passes in the top three, in English and in Chinese. The C clipboard functions first took the keyword `剪贴板`, which pushed `platform.clipboard.get` out of F14a's `剪贴板` query's top three; their keywords now leave the bare word to the capability (the style guide says so).
- **English corrected first.** Seven entries F14a found wrong or unclear were corrected with their Chinese in the same commit. `module.reload` said a changed layout fails the reload: a component the module owns migrates its rows by field name (`registry.migrate_component`, the hot loader's `register_component`; `reloading_with_a_changed_component_layout_migrates_the_counters_by_field_name`), and only another module's component with a changed layout fails it, as `op.module.hot_reload` said. `schedule.list` names the lists `access` holds, `luna-logic::Timer` what `TIMER_STEPS` does, `luna-resource::ResourceSettings` whose batches, `docs_http.get` 127.0.0.1 once, `counter.total.get` "the same amount" for "a fixed step", and `op.agent_link.connect`'s goal has its tool names in code spans.
- **Measured** (`docs_cost.rs`, release, `taskset -c 0-11`, `nice -n 10`, Intel Core i5-14490F, load average 8 to 14 beside other agents' builds): the first docs search takes 5.40 ms, the median of five runs from 5.26 to 5.77 ms, against 4.38 ms (4.15 to 4.95) with the table before F14b, run just after it; the 181 entries cost about 1 ms, about 6 µs each, since translations are read and indexed on rayon's pool (#519). With a synthetic translation of every other entry `AllDocs` loads, 7.83 ms (7.54 to 8.16) against 7.44 ms (6.95 to 9.05). Both are within the 10 ms gate. Three runs at a load average of 21 took 19 to 30 ms and are not counted.

*As built (F14c)* (#441): `luna.scene` and `luna.assets` (`crates/luna-scene/docs`, `crates/luna-scene/docs/assets`), `luna.physics` and `luna.physics_hair` (`crates/luna-physics-module/docs`, `crates/luna-physics-module/docs/hair`, whose table is new) are translated into Chinese, as §8.7.1 says, with these precisions:

- **Size.** 109 entries: 17 of `luna.scene`, 24 of `luna.assets`, 66 of `luna.physics`, 2 of `luna.physics_hair`; 7 operations, 53 components, 2 channels, 22 API entries, 22 capabilities and 3 singletons. Their English prose, measured over the served entries, is 66,173 characters (6,862, 23,887, 34,570 and 854), more than the slice's 51,000 since capabilities' parameter descriptions and the details F8 joined count too; the Chinese is 34,174 (3,621, 11,813, 18,334 and 406), about 0.52 of the English, and 1,154 more in keywords. The six summary-only entries F7a and F7 wrote got their other keys, and their keywords that said 资源 for an asset now say 资产, as the style guide does.
- **Repeated sentences and terms.** The physics and asset entries repeat sentences of their own (the object layer filter of every query, `NOT_FOUND` for a symbol not interned, `FAILED` in the browser), each translated one way; the style guide lists them in a section of their own, beside the terms the group added (entity file 实体文件, codec 编解码器, path hint 路径提示, stub 存根, warm 保温, sync-in 同步入, sensor 传感器, broad phase 宽相, island 岛 and the rest).
- **Golden queries.** `刚体组件` → `luna-physics-module::RigidBody`, `射线检测` → `luna.physics.query.v1.raycast`, `加载场景` → `scene.load`; each failed before the tables and passes in the top three, in English and in Chinese, and the earlier six keep their entries in their top three. The slice's `刚体` cannot find `RigidBody`: body is 刚体 in about forty entries, the operations rank first, and BM25 ranks `RigidBody`'s long details below the short C functions that name a body (15th); `刚体组件`, as Chinese readers name the component, ranks it first. `SoftBody` and `Vehicle` keep no 组件 keyword, which outranked it.
- **Pack test.** `crates/luna-scene/tests/pack.rs` checked that a pack ships the scene table's one entry and that it has no goal or steps; it now checks that the pack ships every entry of the scene and assets tables, and replaces the table's `luna-scene::Transform` entry rather than appending a second one.
- **English corrected first.** In `crates/luna-abi/docs`, with their Chinese in the same commit: the 38 placeholder params that said only "The `x` argument." (20 functions), the IME `cursor` copied from an event reader, `luna_physics_soft_vertices`' `capacity`, `luna_actions_set`'s JSON (`{actions, set, reset}`), `blob_set`'s and `register_channel`'s summaries, the `api` of `luna_api_call` (a name), `api_call` (the handle `use_api` returned) and `provide_api` (the module's own number), the clipboard picture's `width` and `height` (outputs) and `luna_physics_soft_pin`'s `out_pinned` (how many are pinned now). `abi.json` keeps its `doc` texts: the docs do not read them, and the append-only test refuses a change to a released function.
- **Measured** (`docs_cost.rs`, release, `taskset -c 0-11`, `nice -n 10`, Intel Core i5-14490F, load average 9 to 11 beside other agents' builds): the first docs search takes 5.74 ms, the median of five runs from 5.71 to 6.11 ms, against 5.72 ms (5.33 to 5.90) with the tables before F14c, run just after it, with 134 entries served in Chinese against 55; with a synthetic translation of every other entry, 7.74 ms (7.68 to 7.81) against 8.42 ms (7.75 to 8.55). The difference is within the noise, and both are within the 10 ms gate. `AllDocs` registers every capability and singleton under one module, so their translations in the scene, asset and physics tables are left out of that measurement, as the earlier groups' were (the test logs them as documenting no such entry).

*As built (F14d)* (#441): `luna.renderer` and `luna.render_import` (`crates/luna-renderer/docs`, `crates/luna-renderer/docs/import`, whose table is new) are translated into Chinese, as §8.7.1 says, with these precisions:

- **Size.** 55 entries: 45 of `luna.renderer` (2 operations, 37 components, 2 API entries, 3 capabilities, 1 singleton) and 10 of `luna.render_import` (4 components, 6 API entries). Their English prose, measured over the served entries, is 55,560 characters (49,862 and 5,698), `render.stats`' details alone 6,406; the Chinese is 26,062 (22,682 and 3,380), about 0.47 of the English, and 697 more in keywords. The summary-only `op.render.deferred` F6 wrote got its other keys; its summary keeps 延迟渲染, which `search_with_lang_zh_cn_serves_the_deferred_operation_s_chinese_summary` looks for.
- **Terms.** The style guide's *Rendering entries* section keeps in English what Chinese graphics programmers write in English (G-buffer, LOD, HZB, BVH, BRDF, TAA, bindless) and gives one Chinese word for the rest (pass 通道, cluster 簇, cascade 级联, shadow atlas 阴影图集, probe 探针, decal 贴花, strand 发丝, post-process setting group 后处理设置组, bloom 泛光, eye adaptation 人眼适应, colour grading 调色), with the sentences the setting groups and importers repeat (`Read and blended as luna-renderer::BloomSettings is.` 读取和混合方式与 … 相同).
- **Golden queries.** `泛光` → `luna-renderer::BloomSettings`, `贴花` → `luna-renderer::Decal`, `截图` → `render.screenshot`; each failed before the tables and passes in the top three, in English and in Chinese, and the earlier nine keep their entries in their top three.
- **A singleton's summary is one sentence.** It named the components and blobs the singleton held when its module was enabled, so `luna.assets`' summary named the blob `contracts` in the App `check_docs` uses and `contracts` and `project` in the demo, and its one translation was stale in the demo. `singleton_entry` now writes "Singleton of `<module>`." in every App and lists what the singleton holds as its `fields` (`{name, type}`, `type` `component` or `blob`, no text), which the English view leaves out, as it leaves out every field without a summary. The six singleton translations that named their components (`luna.assets`, `luna.physics`, `luna.logic`, `luna.resource`, `luna.script`, `demo.ui`) now say "`<module>` 的单例。". `the_assets_singleton_is_served_in_chinese_in_an_app_built_from_a_project` (demo) and `…_in_the_app_check_docs_uses` (`luna-scene`) check it.
- **English corrected first.** `op.assets.edit_files`' goal named "the project's `.luna` files"; it names the entity files, import descriptions and presets. Entries that named blobs and states by Rust constants (`SHAPE_BLOB`, `PATH_BLOB`, `STATE_BLOB`, `RAGDOLL_POSE_BLOB`, `JointState`'s `Self::LIVE`, `RagdollInput::OFF`, `RigidBody::CONTACTS`, `LAYER_MOVING`, `NO_GROUP_FILTER`, `Asset::READY`, `CursorShape::ALL`, the renderer's `*_BLOB`s and `GpuTexture::`, `Probe::` and `RenderPass::` constants, `luna.ui`'s `BITS_BLOB`, `CAPTURE_BLOB`, `URI_BLOB` and `UNDERLINE_*`) give the blob's registered name (`luna-physics-module::shape`) or the number the Registry holds, with their Chinese; `luna.ui`'s three have no translation yet. Five summaries that grew past 160 characters with full blob names were shortened.
- **Measured.** `docs_cost.rs` registered every capability and singleton under one module, so the 31 capability and singleton translations of the tables it loads were refused and that row was too low. Each module of the demo's App is now a stand-in under its own name and docs directory, its doc files read from that directory, with its components, channels, API tables, capabilities and singleton, and the test checks that every entry of the tables is served in Chinese (235). The modules the old list left out (`luna.resource`, `luna.video`, `luna.script`, `luna.ui_import`, `luna.i18n`, the demo's script module) are in; `luna.agent_link`, which the demo does not load, is out. Release, `taskset -c 0-11`, Intel Core i5-14490F at a load average of 7 beside other agents' builds: the first docs search takes 7.60 ms, the median of seven runs from 7.14 to 8.03 ms, with 218 hits for `entity`; with a synthetic translation of each of the 476 translatable entries, 9.44 ms (8.82 to 9.76). Run alternately at a load average of 12 to 13, the new stand-ins and the old `AllDocs` take 7.83 ms (7.31 to 8.66) and 7.62 ms (6.88 to 8.50), and 9.95 and 9.90 ms with every entry translated: registering the modules apart costs no more than the noise. Both rows are within the 10 ms gate, the second by little: a run of the first stand-ins beside heavier builds (a load average of about 15) took 10.03 and 11.08 ms.

*As built (F14e)* (#441): `luna.ui`'s components, channels, singletons, capabilities and operation (`crates/luna-ui/docs`) are translated into Chinese in `crates/luna-ui/docs/zh-CN.docs.toml`, as §8.7.1 says; its API entries are F14f's, which writes the same table after F14e. With these precisions:

- **Size.** 141 entries: 130 components, 3 channels, 5 capabilities, 2 singletons (`luna.ui` and `luna.ui.default_theme`, both "Singleton of `luna.ui`.") and 1 operation. Their English prose, measured over the served entries (a summary and the details that repeat it both count), is 64,534 characters: 60,160 of components, 849 of channels, 2,571 of capabilities, 908 of the operation; the Chinese is 35,635, about 0.55 of the English, and 1,336 more in keywords. The four summary-only components F7 wrote and the summary-only `op.ui.build` F7a moved got their other keys.
- **Terms.** The style guide's *UI entries* section takes the words `luna.ui`'s own string tables already show players (取色器, 色板, 节点图编辑器, 端口, 插槽, 文件对话框), keeps Godot's class names in English, and gives one Chinese word for the rest (line edit 单行文本框, text edit 多行文本框, tab 选项卡, item list 条目列表, style box 样式框, nine-patch 九宫格), with the sentences the widget states repeat (`Written by luna.ui:` 由 `luna.ui` 写入：).
- **Golden queries.** `取色器` → `luna-ui::UiColorPicker`, `文件对话框` → `luna-ui::UiFileDialog`, `模拟点击` → `ui.input.click`; each failed before the table and passes in the top three, in English and in Chinese, and the earlier twelve keep their entries in their top three. `ui.screenshot` leaves the bare `截图` to `render.screenshot`.
- **English corrected first.** In `crates/luna-renderer/docs`, with their Chinese in the same commit: `AmbientOcclusionSettings` says `ambient_occlusion` is the effect's strength, which scales the share of the hemisphere the geometry blocks, not that share itself; `LineSet` says a shadow-casting set's lines are not drawn over the frame; debug view 5 is `velocity` in `op.render.deferred` as in the code and in `RenderSettings`' example title; `RenderSettings` gives `debug_view` as the number of the view shown, and `RenderPass` the slot names (`simulate` … `ui`), where they named the Rust types `DebugView` and `Slot`.
- **Measured.** `docs_cost.rs`'s stand-in modules made only the singleton named after their module, so `luna.ui.default_theme`'s translation was refused there; each stand-in now makes every singleton the docs attribute to its module. Release, `taskset -c 0-11`, Intel Core i5-14490F at a load average of 15 to 17 beside other agents' builds: the first docs search takes 9.17 ms, the median of seven runs from 8.58 to 15.11 ms, with 218 hits for `entity` and 371 entries served in Chinese; with a synthetic translation of each of the 477 translatable entries, 10.54 ms (10.09 to 14.51). Both are within the 19 ms gate.

*As built (F14f, F14g)* (#441): `luna.ui`'s API entries (`crates/luna-ui/docs`, in the table F14e wrote), `luna.ui_import` (`crates/luna-ui/docs/ui_import`, whose table is new) and the script modules (`example.counter_js` in `examples/demo/assets/modules/counter/docs`, `example.orbit`, `game.spin` and `game.turret` in `crates/luna-script/examples/{orbit,guide,turret}/docs`, each table new) are translated into Chinese, as §8.7.1 says, and with them the last of F14. With these precisions:

- **Size.** F14f: 94 entries, 91 API entries of `luna.ui` and 3 of `luna.ui_import`. Their English prose, measured over the served entries, is 41,656 characters (40,297 and 1,359); the Chinese is 24,078 (23,170 and 908), about 0.58 of the English, and 968 more in keywords. F14g: 16 entries (8 of `example.counter_js`, 3 of `example.orbit`, 1 of `game.spin`, 4 of `game.turret`: 6 components, 2 channels, 2 API entries, 4 capabilities, 2 singletons), 1,899 characters of English and 953 of Chinese, 136 in keywords.
- **Outside the groups.** `luna.i18n` (`crates/luna-i18n/docs`), written after the slice was cut, belonged to no group; its three entries and its singleton are translated too, in a table of its own.
- **Terms.** The style guide's *UI API entries* section adds the words the API entries need (code edit 代码编辑框, completion 代码补全, breakpoint 断点, foldable container 可折叠容器, window root 窗口根节点, drop section 放置区段) and their repeated sentences (`NOT_FOUND` if `node` is no …, Emits nothing. 不发出事件。, cause api 原因为 api, the window's layout after a popup); *Script modules' entries* adds gain 增益, turret 炮塔 and body 物体 for a thing that orbits.
- **Golden queries.** `代码补全` → `luna.ui.code_edit.v1.completion`, `创建树项` → `luna.ui.tree.v1.create_item`, `导入字体` → `luna.ui_import.font.v2.import` (F14f), `生成计数器` → `counter_js.spawn`, `设置增益` → `counter_js.gain.set` (F14g); each failed before the tables and passes in the top three, in English and in Chinese, and the earlier fifteen keep their entries in their top three. The text edit clipboard entry's keyword `文本框剪贴板` pushed `luna-ui::UiTextEdit` out of the top three of `文本框` (`a_chinese_query_reaches_the_text_edit_component_through_its_translation`); it takes `粘贴主选区` instead.
- **English corrected first.** In `crates/luna-ui/docs`, with their Chinese in the same commit: `UiShortcutDef` and `UiDragSource` name their blobs `luna-ui::events` and `luna-ui::drag_data` (the Rust constants `SHORTCUT_EVENTS` and `DRAG_DATA` before), and the blobs named by a short name (`text`, `font_data`, `wgsl`, `tab_stops`, `split_offsets`, `pixels`) take their registered names; the 45 component entries that named value or bit constants (`a11y::ROLES`, `a11y::LIVE_*`, `STRETCH_*`, `ALIGN_*`, `CHECK_*`, `FILE_MODE_*`, `DIALOG_BUTTON_*`, `ROOT_WINDOW`, `NODE_*`, `STATE_*`, `GLOBAL_*`, `INPUT_*`, `AXIS_*` and the rest) list the numbers with their meanings (`0 top, 1 bottom`), as the renderer's entries do; `UiA11y` lists the role names; `UiA11y`, `UiGlobal`, `UiShortcutDef` and `UiTextureRect`, summary-only before, gained details, and five summaries that grew past 160 characters were shortened. `UiViewPanner` says that `luna.ui` feeds it the node's input, what it emits and what its `scheme`, `pan_axis` and `zoom_style` hold, where it said "Written by the interpreter"; `UiTabContainer` says its bar shows while `tabs_visible`, where it said "unless `!tabs_visible`"; `UiFont` says that a font with a `luna-ui::scripts` blob (the writing systems it is the fallback for) stays loaded with nothing naming it, where it said "as a script pack". The API entries `luna.ui.window.v1.popup` and `grab_focus` named `WINDOW_NO_FOCUS` and were corrected before they were translated.
- **The whole set.** The doc-checking tests of every crate with a docs directory (`check_docs` of every module, the renderer's GPU tests left out), run with `LUNA_DOCS_REPORT`, report nothing for `zh-CN`: no entry is missing, stale or partial.
- **Measured.** `docs_cost.rs`, release, `taskset -c 0-11`, Intel Core i5-14490F at a load average of 14.7 to 17.1 beside other agents' builds: the first docs search takes 7.93 ms, the median of nine runs from 7.69 to 8.67 ms, with 218 hits for `entity` and all 477 translatable entries served in Chinese; with the synthetic translation of each, 8.70 ms (8.51 to 9.35). Both are within the 19 ms gate. Runs at a load average of 22 to 34 took 24 to 84 ms and failed it.
- **The web pack.** The demo's `web` package cooked with `docs = [en, zh-CN]` holds 449,651 bytes in its `docs/*.zh-CN.json` entries (the English `docs/*.json` 498,680), in a pack of 7,047,468 bytes; under 500 KB, so the package now lists `docs = [en, zh-CN]` (`examples/demo/assets/packages/web.luna` and the example it must equal), and `the_demo_runs_from_its_web_pack_alone` checks that the pack holds the Chinese docs.

## 9. API tables declared in code

Decision 11: a table's description (its functions, their threads, statuses and records, with sizes and offsets) is said by the code that provides it; the description is generated JSON, and the lock is a snapshot of it. Today 34 tables and 132 functions are written twice: in `api/<table>.luna` with offsets by hand, and in the provider's Rust or TypeScript (`api_facade!`, `luna-app/src/api.rs:436-460`; `provide_api` over an `include_str!` of the `api/` file, in 32 static modules' tables and the hot counter's).

### 9.1 Rust: `luna_app::api!`

```rust
luna_app::api! {
    pub mod query = "luna.physics.query.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] #[status(OK, INVALID, FAILED)]
            fn raycast(RayQuery) -> QueryHit;
        1 => #[since(0)] #[thread(chunk)] #[status(OK, INVALID, NOT_FOUND, FAILED)]
            fn shape_cast(ShapeQuery) -> QueryHit;
    }
}

// In the module's load:
ctx.provide(query::table(), serve_query)?;
```

- The macro generates what `api_facade!` generates (one function per entry calling `Api::call`, `NAME`), plus `table() -> ApiDesc`: name, minor, and per entry, in id order, its name, `since`, `thread`, `status`, `deprecated` (from `#[deprecated(note = "…")]`), and the input and output records from their types' descriptors, so sizes and offsets are the compiler's (`ApiDesc`, `luna-app/src/api.rs:105-178`).
- *Revised 2026-11-14:* the description carries no `doc`. `///` on the table or an entry is a comment for readers of the code, which the macro accepts and drops. The entries' prose is in `docs/api/luna.physics.query.v1/raycast.md` and `shape_cast.md` (§8.2).
- Records are `component!` types (they are today: `RayQuery`, `QueryHit`); a record used only by a table is still declared with `component!` and never registered.
- `ModuleContext::provide(ApiDesc, imp)` replaces `provide_api(text, imp)` for Rust callers; `ApiDesc::parse` reads JSON only.

### 9.2 Hot modules and C

- **Hot modules in Rust** use `luna_abi::api!`, the same syntax over `layout!` records (compiled-scripts T5's `#[repr(C)]` structs with descriptors), and pass the generated JSON to the host's `provide_api` (`counter.v1`, today `host.provide_api(include_str!("../api/counter.v1.luna"), …)` at `examples/hot-counter/src/lib.rs:466`).
- **C modules** pass the description as JSON to `luna_provide_api`, as they may today (`ApiDesc::parse` takes JSON already, `luna-app/src/api.rs:116-119`); they have no declarations to generate it from.

### 9.3 TypeScript: `api()` and `record()`

```ts
export const TurretRef = record("game.turret.v1::TurretRef", { turret: entity });
export const TurretState = record("game.turret.v1::TurretState", {
  target: entity, shots: u32, cooldown: f32,
});
export const Reload = record("game.turret.v1::Reload", { turret: entity, cooldown: f32 });
export const Shots = record("game.turret.v1::Shots", { shots: u32 });

export const TurretV1 = api("game.turret.v1", { minor: 0 }, {
  state: { since: 0, thread: "chunk", status: ["OK", "NOT_FOUND"], input: TurretRef, output: TurretState },
  reload: { since: 0, thread: "exclusive", status: ["OK", "NOT_FOUND"], input: Reload, output: Shots },
});

export function load(): void {
  api.provide(TurretV1, {
    state(cx, { turret: e }) { /* … */ },
    reload(cx, { turret: e, cooldown }) { /* … */ },
  });
}
```

- `record(name, fields)` lays fields out as `component()` does (C layout over the field kinds); `api(name, { minor }, entries)` describes a table in entry order (ids 0, 1, …), and `api.provide(table, impl)` replaces `api.provide("<name>", impl)` reading `api/<name>.luna` (`luna-script/src/raw.rs:398-421`). The runtime (`luna.js`) builds the description from the call. *Revised 2026-11-14:* JSDoc is a comment for readers of the code and nothing passes it on; the entries' prose is in `docs/api/game.turret.v1/state.md` and `reload.md` (§8.2, §8.6).
- Order is in the call (entries as an object literal keep insertion order in JavaScript, which the runtime reads; the description lists them as an array with their ids), so no key order of the data model is relied on (§2.2).
- `luna-tsc` reads the same calls from the source to type `api.provide` and to write compiled descriptions (compiled-scripts §2.2, which read `api/<table>.luna`).

### 9.4 The generated description and its lock

```json
{
  "api": { "name": "game.turret.v1", "minor": 0 },
  "functions": [
    {
      "name": "state", "since": 0, "thread": "chunk", "status": ["OK", "NOT_FOUND"],
      "input": { "name": "game.turret.v1::TurretRef", "size": 8, "align": 8,
                 "fields": [{ "name": "turret", "offset": 0, "kind": "entity", "count": 1 }] },
      "output": { "name": "game.turret.v1::TurretState", "size": 16, "align": 8, "fields": [ … ] }
    }
  ]
}
```

- The description is what `provide` receives and what contract files (§10.1), `luna-tsc` and the TypeScript bindings read; nobody writes it by hand. It holds no doc text: the declarations take each entry's summary from the docs store (§8.2), and F8 drops the `doc` lines today's `api/*.luna` descriptions and locks hold.
- **The lock** `api/<table>.lock.json` beside the provider (a crate's or a module's directory) is the description at the last release. `luna_app::testing::check_api_locks(make_app, module, dir)` compares every table the module provides with its lock by the append-only rules of today's check (`luna-abi/tests/abi_append_only.rs:54-100`: entries only added, existing entries unchanged, minor raised with additions), and with `LUNA_UPDATE_LOCKS=1` writes the locks instead. Today 27 of the 34 locks are byte copies of their descriptions, kept by hand.
- `abi.lock.json` stays as it is: `abi.json` is hand-written (its host functions are declared there and `host.rs` is generated from it, `luna-abi/tests/generated.rs`), so its lock is a copy made at release, which decision 11's "(as abi.lock.json)" describes for API locks only by analogy (§17).

**As built (F10).** Where the code departs from §9.1, §9.2 and §9.4, or says more:

- **No `id`.** A description carries no entry id: an entry's index in `functions` is its id, and the descriptions had to equal the old `api/*.luna` files and locks. `api!` checks at compile time that the ids it is given count up from 0 in order, that each `#[status(…)]` names a status code and that `#[thread(…)]` is `chunk`, `exclusive` or `any`.
- **`record!`.** `luna_abi::api!` takes `layout!` structs and `luna_abi::record!` structs, a `#[repr(C)]` struct of scalars with `NAME` and `FIELDS` that may have padding, which `layout!` refuses: `counter.v1::Add` (an entity and a `u32`, 16 bytes) has trailing padding. `layout!` is `record!` with the no-padding check and the `Layout` marker. `luna_abi::Entity` is the scalar of kind `entity`.
- **`t.edges`.** The armor example's `t.edges` (`examples/mixed/armor/tests/edges`) declares `t.edges.v1` with `luna_abi::api!` and provides that, but `api/t.edges.v1.luna` stays, because `luna-tsc` reads the file of every table a script or mixed module provides. A test checks the file and the declaration agree. F11 removes the file with the rest of the script modules' `api/*.luna`.
- **The luna-tsc bridge.** `ApiDesc::parse` reads JSON only, so `luna.script` turns a script module's `api/<table>.luna` into JSON with `luna_tsc::api_description` before providing it, and the Rust part of a mixed module may pass either JSON or that text (`provide_rust_api`). Both go with F11.
- **The turret's lock is unchecked until F11.** The `(lock, current)` pairs of `abi_append_only.rs` are gone, and they also checked `game.turret.v1.lock.luna`; F11's lock test for script modules takes that over.
- **Two tests are deleted.** `luna-physics-module/tests/query.rs`'s `the_table_describes_the_entries_rust_calls` and `luna-renderer/tests/module.rs`'s `the_procedural_table_describes_the_entries_rust_calls` compared hand-written descriptions with the Rust types; the description is now made from those types.
- **Updating locks.** `LUNA_UPDATE_LOCKS=1` writes a table's lock only when the lock it would replace allows the change by the append-only rules, or there is none; otherwise it keeps the lock and reports the change.

**As built (F11).** Where the code departs from §9.3, §9.4 and §10.3, or says more:

- **What `api()` and `record()` return.** `api(name, { minor }, entries)` returns `{ name, minor, description }`, the shape of a contract module's table constant, so `api.use` takes either. `record(name, fields)` returns the layout `component()` would give the fields, each field with only `name`, `offset`, `kind` and `count`: a hint is dropped, since a Rust table's records carry none. An entry's keys other than `since`, `thread`, `status`, `deprecated`, `input` and `output` are not passed on. Both return copies frozen all the way down, so a declaration cannot change after it is made.
- **`api.provide` takes only a declared table.** A table's name throws `INVALID`; the manifest's `provides.apis` is checked by `ModuleContext::provide`, as for every module. `ApiDesc::parse` refuses a record field that lies outside its record or is not aligned to its kind, whoever wrote the description.
- **What `luna-tsc` reads.** An `api()` bound to a top-level `const`, its records `record()`s bound to top-level `const`s or written in place, `api`, `record`, `array`, `hint` and the field types all resolved through the file's import from `luna`, so a renamed import or a local function of the same name is told apart. A table declared elsewhere (a `let`, or inside a function), declared by more than one `api()`, or whose records have spread or computed fields or a field type luna does not read is not read: the entries `api.provide` serves of it run interpreted, with that reason. `luna_tsc::Module` has no `provides`: the tables come from the files, which the fingerprint already covers. `luna_tsc::api_description`, the `luna-format` dependency and `provide_rust_api`'s `.luna` fallback are gone.
- **The runtime checks what the code was typed against.** The library's description holds, beside its components and channels, the tables its entries were typed against (`layouts.apis`). `api.provide` links a compiled entry only when the input and output of the table the runtime built equal those; otherwise the entry runs interpreted, and the report says why. JavaScript's own key order (a field named `1` comes first) is one way they differ.
- **Locks.** No script-module wrapper of `check_api_locks`: `luna_app::testing::check_api_locks` checks every table a module in the App provides, a script module's included, and the turret's test calls it on `examples/turret/api`. The lock is written key-sorted, as `LUNA_UPDATE_LOCKS=1` writes every lock.
- **Reports and updates.** The build report was `report.json` from #396 T2 on. #396 T9's signed update was not built, so no update file exists to convert.

## 10. Generated files are JSON

Every file a tool writes and only tools read is the data model as JSON (decision 11), read with serde_json on every target and never edited by hand:

### 10.1 Contract files

`.luna-cache/contracts/<module>.json` (today `<module>.luna`, `luna-scene/src/contract.rs:1-5`, written when a module loads, `contract.rs:403`): the module's components with their descriptors, its blobs and which have a codec, the data kinds whose component it owns, and the importers among the tables it provides (`contract`, `contract.rs:116-195`).

```json
{
  "contract": "game.combat",
  "components": [
    { "name": "luna-example-gameplay::Health", "size": 8, "align": 4, "flags": ["rollback"],
      "fields": [{ "name": "current", "kind": "f32", "count": 1, "offset": 0, "default": 0 },
                 { "name": "max", "kind": "f32", "count": 1, "offset": 4, "default": 0 }] }
  ],
  "blobs": [],
  "codecs": [],
  "kinds": [],
  "importers": [],
  "build": "static",
  "capabilities": [],
  "docs": "examples/gameplay/docs"
}
```

- Field defaults are values of the model (`"default": 1`), written by the field writer of the scene files (§4.4), which is why contract files move with the entity files in F2: today they read and write defaults with the scene text's field functions (`contract.rs:14`, `:183-240`).
- The index blob `CONTRACTS_BLOB` on `luna.assets`' singleton keeps its one-line-per-item form (it is not a file).
- #396 T6 adds what `luna-tsc` and `luna.script` read from contracts (channels, API descriptions). F9 adds `capabilities`, the module's capability descriptors as `luna_describe` returns them, and `docs`, the docs directory its files were read from: relative to the project root for a hot or script module, under the docs root for a static one (§8.3). Whichever of F2 and T6 lands later carries the other's change.
- *As built (F9)*: the file also holds `build`, the module's build as its manifest gives it (`static`, `native`, `script` or `linked`), since the reader of `docs` has to know which root the directory is under. Capability descriptors are written without the keys `luna_describe` leaves null (`output_schema`, `deprecated`), since the data model has no null. `luna.assets` hands the docs store each contract's directory and descriptors when it loads, and they go when it unloads; a loaded module's docs replace them. The store orders a module's docs enabled, then disabled, then not loaded, so an entry of an enabled module wins over one with the same id. Search hits and `docs.get` carry `loaded` beside `enabled`: false for a module that is not loaded, which `module.enable` cannot enable (it is added to the project and built), where a disabled module has `loaded: true`. A `docs` that is absolute or holds `..` or `.` is not read. A contract file serves docs only for a module the project can still load (F5): a hot or script module whose `module.toml` is below `module_dirs` or that a `[module."…"]` table names, and a static or linked module the build has (`AssetsModule::with_static_modules`, which `luna::Project` fills with the engine's modules, the game's linked ones and the module crates it links in). Without a project, or without that list, `luna.assets` cannot tell, and every contract file serves its docs. The file itself stays until `.luna-cache` is cleared.
- *Revised 2026-11-14:* contract files carry no doc entries and no field docs; F9 had planned to copy the module's entries into them. The capability descriptors are the one text they hold, because nothing else gives a module that is not loaded its capabilities.

### 10.2 The index

`.luna-cache/index.json` (today `.luna-cache/index.luna`, `luna-scene/src/index.rs:11`): `{"files": {"prefabs/crate.scene.toml": {"id": "q5p7tre7gk", "kind": "scene", "size": 857, "mtime": 1763110000000000000, "hash": "<32 hex digits>"}, …}}`, the fields of today's `[file]` sections (`index.rs:15-24`, `:88-112`), keyed by path. The index is not the model's input to any hash, so its key order does not matter either. The scan reads it, compares sizes and times, and hashes only changed files (§3.1).

### 10.3 Build reports, hot updates and locks

- `.luna-cache/modules/<module>/report.json`, the build report of a compiled module (compiled-scripts §2.4's `report.luna`).
- The signed differential update (compiled-scripts §10), JSON whose signature covers the model's hash form without the `signature` key (§2.5).
- `api/<table>.lock.json` (§9.4).

Whichever of the #396 slices that write these (T2, T9) and F11 lands later converts the other's.

### 10.4 Packs

A pack's text entries (today canonical `.luna`, `luna-scene/src/cook.rs:170-173`, `:270-323`) are the model as compact JSON with sorted keys (§2.5):

| Entry | From | Read by |
|---|---|---|
| `luna.json` | `luna.toml`'s `[project]` and `[singleton."…"]` tables, `when` kept, and the package's `[singleton."…"]` tables (today `project.luna`, `cook.rs:274-292`) | `Project::from_pack` (`luna/src/project.rs:184-193`) |
| `<dir>/module.json` | each `module.toml` below `module_dirs` | the browser's module loader |
| `docs/<module>.json` | the English entries of every module the project enables that the store reads from files (operations, components, channels, API entries, host and C functions), as `DocEntry` JSON as served, when the package's `docs` lists languages | the docs store (§8.3) |
| `docs/<module>.<lang>.json` | that module's translations into each language `docs` lists besides English, of every kind, keyed by entry id (§8.7.8) | the docs store |
| `.ts`, `.js` sources | as written | `luna.script` |

Scenes, prefabs and data assets stay binary scenes in packs (design §4.7); import descriptions and presets are cooking inputs and are not shipped. A pack holds no TOML, so the web module needs no TOML parser (decision 2).

## 11. Agents and the wire

Agents send and receive the data model as JSON objects (decision 2). What changes in the capabilities:

| Capability | Today | New |
|---|---|---|
| `scene.load` | `scene`: `.luna` text, or a binary scene as bytes, or a project path (`luna-scene/src/api.rs:184-213`) | `scene`: an entity file as a JSON object (§4.1), or bytes; `path`: a scene file of the project. Text is not taken (§19) |
| `asset.get` | `{text, kind, references, referenced_by}` with canonical text | `{path, id, kind, data, text, references, referenced_by}`: `data` the model, `text` the file as written (comments included) |
| `asset.save` | `{path, text}`: `.luna` text, written canonical | `{path, data}` or `{path, text}`: `data` is written as an edit of the existing file (§3.4) or as new canonical text; `text` (TOML) is checked and written as given |
| `asset.check` | `{path?, text?, fix?}` | `{path?, data?, text?, fix?}` |
| `scene.save`, `asset.create` | `.luna` files | `.toml` files, through edits (§3.4) |
| `module.list` | each manifest's contract lists | `owned` (what the module registered) |
| `docs.search`, `docs.get` | entries of enabled modules | the same entries, from §8, with `enabled`; `lang` asks for a language, and every hit and entry carries its `lang` and, when it applies, `stale` (§8.7.3) |

- **Errors** list every diagnostic: `INVALID` with `materials/red.material.toml:4:14: …` for files and text, `/entity/3/RigidBody/shape: …` for data (§13).
- **The description** of `scene.load` (1,801 characters of `.luna` syntax) gives way to its input schema (§12.3) and a few lines on references and composition, which point at `docs.get` for components.
- **Doc examples** send objects: the `invoke` example of §8.1 is plain JSON, where today's sends `.luna` text escaped inside a JSON string inside a TOML-like text block (INVENTORY P1).

## 12. Schemas and editors

### 12.1 One schema per kind

`luna_scene::schemas(registry) -> Vec<(kind, serde_json::Value)>` writes `.luna-cache/schemas/<kind>.schema.json` for every kind of §3.1 that is TOML, with the contract files (`contract.rs:403`), so they follow the modules the project loads; `luna-asset schemas` writes them for a project without running it.

- **Entity kinds** (`scene`, each data kind) and **import descriptions** are generated from the component descriptors the Registry and the contract files know: an object per component with its fields (`type` from the field kind, arrays of the exact length, `enum` for `values(…)` and `flags(…)` names), each component under its short name when unique and its full name, field descriptions from the module's reference docs (§8.2) and units as `description` ("Mass of a dynamic body. Unit: kg."), the structural keys of §4.2, references as strings with a `pattern`.
- **Schema kinds** (`project`, `package`, `module`, `preset`'s header) come from their Rust types through `schemars` (§15), with a post-pass to the common keywords.
- **Keywords** are those drafts 4 to 2020-12 share (`type`, `properties`, `additionalProperties`, `required`, `items`, `minItems`, `maxItems`, `enum`, `pattern`, `description`, `anyOf`, `$ref` into `definitions`), so Taplo (draft 4), Tombi and VS Code's JSON support read them (decision 12, FORMATS §3.1). `const` is written as a one-value `enum`; no `$schema` keyword.

### 12.2 Editor association

The project root's `.taplo.toml`, written by `luna-asset schemas` when missing and committed with the project:

```toml
# Schemas for luna's files, generated by `luna-asset schemas` from the project's modules.
[[rule]]
include = ["**/*.scene.toml"]
[rule.schema]
path = ".luna-cache/schemas/scene.schema.json"

[[rule]]
include = ["**/*.material.toml"]
[rule.schema]
path = ".luna-cache/schemas/material.schema.json"

[[rule]]
include = ["luna.toml"]
[rule.schema]
path = ".luna-cache/schemas/project.schema.json"
```

One rule per kind; files carry no `#:schema` line (decision 12). Tombi reads its own `tombi.toml` and Taplo's file is not one of its inputs (§19).

### 12.3 MCP input schemas

`scene.load`, `asset.save` and `asset.check` declare the **structural** schema of an entity file as the input schema of `scene`/`data`: the kind table and `entity` array, `name` and the composition keys, references as patterned strings, and components as objects of any fields. Decision 12 names "the kind's schema"; the full one is per project and changes as modules load, while a capability's input schema is fixed when it registers (`CapabilityDesc.input_schema`, registered by `luna.scene` before most modules load) and comes back whole from every `luna_describe` and with every rejected call (`docs/design/mcp.md` "`luna_invoke`"), so the component part stays with `docs.get` and the editor schema (§17).

**As built (F12).** Where the code departs from §12, or says more:

- **Where.** `luna_scene::schemas(registry)` returns `project` (once `set_project_schema` gave its `[project]` table), `module`, `package`, `scene`, each data kind of the Registry and the contract files, `import` and `preset`; `write_schemas` writes them, each file only when it changed. `luna.assets` marks them stale as each module is enabled (beside its contract file) and its `Last`-stage watch system writes them once in the next frame, so an App enabling twenty modules generates them once; nothing is written in the browser or below a root that is no directory. `luna-asset schemas` writes them at once, prints the files that changed, then writes `.taplo.toml` when the project root has none, and takes the project as every command does (`--project <luna.toml>`, by default `luna.toml` of the directory it runs in), not as an argument of its own. Taplo reads `.taplo.toml` only at the root of the editor's workspace, so the project's directory is the one to open.
- **Entity kinds.** Each file holds the component schemas once, in `definitions` by full name, and the kind table (`root`) and `[[entity]]` tables (`entity`) name them by `$ref` under their full name and, when unique, their short name. A component is an object of its fields with `additionalProperties: false`: an `f32` or `f64` a `number` (the strings `inf`, `-inf` and `nan` JSON spells are left to the reader), an integer an `integer`, `bool` a `boolean`, an entity a reference string, a symbol a string, `values(…)` `anyOf` its names and an integer, `flags(…)` `anyOf` an array of names and integers and an integer, a count above 1 an array of that exact length. A table's other keys are blobs, a string or an object. `patternProperties` is a common keyword, but refusing a misspelt component name while taking any blob name would need a negative lookahead, which the regular expressions of Taplo and other Rust validators lack, so a misspelt component is `asset.check`'s to report, not the editor's.
- **Docs.** `ModuleExports.component_docs` carries a module's English component entries joined with their descriptors, read from its component files alone (or taken from its parsed docs); `luna.assets` keeps them by component for the schemas. The component's summary is its schema's description, a field's description its entry's line and then `Unit: <unit>.`. A component only a contract file knows, of a module not loaded, has no descriptions but its units.
- **Import descriptions and presets** are generated like entity kinds, not through `schemars`: no Rust type reads a preset's header. `[import]` and `[preset]` take `id`, `importer`, `preset` (descriptions only), `when` and the settings components of the registered importers, nothing else.
- **Schema kinds.** `schema_of::<T>()` runs `schemars` with draft-07 settings and subschemas inlined, then keeps the common keywords, `minimum` and `maximum` among them (inclusive in every draft): `const` becomes a one-value `enum`, `oneOf` `anyOf`, `null` leaves type lists and `anyOf`, and `title`, `format`, `default` and `$schema` go. `Package.platform`, `Package.profile` and `Project.cpu` stay strings in Rust, whose readers name the wrong value at its position, and are `enum`s in the schema. `luna-scene` cannot name `luna::Project`, so `Project::app` hands `schema_of::<Project>()` to `luna_scene::set_project_schema`; a manifest's comes from `ModuleManifest::file_schema`, over the private type that reads `[module]` and `[requires]`. Every table of a project, a package and a manifest gets a `when` property, as `when::resolve` resolves one in any table: per tag set what the table holds (its keys, or a map table's entries), nothing required, since an override merges into the table. The `[importer]` and `[singleton]` maps get none: `luna.assets` reads each importer's and singleton's table alone, and the TOML reader takes `[importer.when.web."…"]` for a dotted importer name. `schemars` is a native dependency only, as is everything but `entity_file_schema`: the browser writes no schemas (it added 393,755 bytes to the demo's wasm).
- **Tests.** The repository test runs `luna-asset schemas` over a project of every engine module, then checks every `luna.toml`, `module.toml` and `<stem>.<kind>.toml` below `crates/`, `examples/` and `docs/` (the translation and string tables have no schema): the `.taplo.toml` of its project (the nearest directory holding `luna.toml`, else the generated one at the repository root) attaches exactly the schema of its kind, and a validator of the common keywords finds nothing wrong. The demo's `.taplo.toml` is the demo binary's `asset schemas` output, committed.

## 13. Diagnostics

Every reader reports every error it finds as `path:line:col: message` (1-based, columns in characters) or `pointer: message` for JSON data, with a message that says what to write.

### 13.1 TOML's traps

| Written | Message |
|---|---|
| `Transform = { scale = [2, 2, 2] }` then `Transform.translation = [0, 1, 0]` | `Transform is an inline table at 4:1; add translation inside its braces, or write every field as Transform.<field> lines` |
| `mass = -0` in a float field | `-0 is the integer 0; write -0.0 for negative zero` |
| `material = none`, `"null"`, JSON `null` | `there is no none; write "" for no entity, or leave the key out for the default` |
| `mesh = @cube.lvgm#14xjzccnr6` | `a reference is a string: write "@cube.lvgm#14xjzccnr6"` |
| `[singleton.luna.script]` | `module names hold dots; quote them: [singleton."luna.script"]` |
| `luna-scene::Transform = {}` | `a full component name is quoted: "luna-scene::Transform" = {}` |
| `[luna-example-gameplay::Inside]` | `a name holding :: is quoted: ["luna-example-gameplay::Inside"]` |
| `[op.combat.damage_zone]` in a translation table | `a doc id is one key: quote it: ["op.combat.damage_zone"]` |
| `[entity]` | `entities are an array of tables: write [[entity]]` |
| `mass = "20kg"`, `max_size = "1024px"` | `RigidBody.mass is a number in kg: write mass = 20` |
| `base_color = "#d93326"` | `Material.base_color is a linear colour [r, g, b, a]: #d93326 is [0.69387174, 0.033104766, 0.019382361, 1]` |
| `motion_type = static` | `a name is a string: write "static"` (TOML's own error, reworded) |
| a duplicate key or `[[entity]]` name | both positions |
| a TOML date or time | `luna takes no dates; write the value as a string or a number in the field's unit` |

**As built (F1).** `toml::parse` also rewords a bare word (`motion_type = static`: `a name is a string: write "static"`) and a unit on an unquoted number (`mass = 20kg`: `a number carries no unit: write 20, in the field's unit`). A duplicate key names both positions (`` `a` is written twice: at 2:1 and 3:1 ``), and an integer outside `i64` is refused (`an integer is at most 9223372036854775807`). An unquoted `@path#id` turns the rest of its line into a comment, which can leave an inline table open, so the parser's own errors after it are dropped as its echoes. `[singleton.luna.script]` is recognised in `singleton` and `importer` headers only, since a project's `[module.game.combat]` and a manifest's `[module.provides.apis]` read alike. The messages for quoted units and `#hex` colours, and a duplicate `[[entity]]` name, need the entity reader, so they come with F2.

*Revised 2026-11-14 (translations).* F1 rewords `::` in a key only on a `key = value` line, so F7a gives a header holding `::` its own message. The translation table reader, not `toml::parse`, refuses a dotted id: only it knows that every top-level key of a table is an id. It finds a top-level table whose keys are tables only and joins their names down to the first table holding a translation key (`op` → `combat` → `damage_zone`), and reports the header to write at the header's position (§8.7.1, §8.7.5).

### 13.2 Descriptor errors

Unchanged in substance from today's reader (design §2.7, A1): an unknown component, field, enum or flag name with the nearest names; a wrong type or array length; a reference that resolves to nothing; an ambiguous short name with every candidate; a part path that names no part. Each now carries its own position (today list elements get their line's, INVENTORY P8).

## 14. Speed and size gates

Decision 12 sets the gates again from the new reader, on the machine the tests run on (Intel Core i5-14490F); FORMATS §5.1 measured the crates there. Release builds; `#[ignore]` timing tests as today.

| Gate | Today | New | Test |
|---|---|---|---|
| TOML parse of the demo scene (`luna_data::toml::parse`, positions) | 100 µs (`luna-format/tests/speed.rs:40`) | 400 µs as built, measured 310 µs (300 µs planned from `DeTable`'s 193 µs, FORMATS §5.1) | `crates/luna-data/tests/speed.rs` |
| TOML parse of 10,002 entities | 10 ms | 50 ms as built, measured 39.6 ms (30 ms planned from `DeTable`'s 20.6 ms) | the same |
| JSON parse of 10,002 entities into the model | — | 10 ms, measured 8.8 ms (serde_json alone 6.8 ms) | the same |
| Demo scene text to binary scene | 400 µs (`examples/demo/tests/scene_text.rs:85`, measured 257 µs) | 500 µs planned; 900 µs as built, measured 756 µs | the same test, over `demo.scene.toml` |
| Registry save of the demo scene as an edit (§3.4) | — | 3.5 ms as built, measured 2.76 ms | `examples/demo/tests/scene_text.rs` |
| First docs search with every module's docs | 10 ms (`examples/demo/tests/docs_cost.rs:46`, about 5 ms) | 10 ms, with Markdown parsing, generated entries and every translation (F14 measures it as the Chinese set grows, §19); as built by F6, measured 5.6 ms; by F7, with components and channels from Markdown, 5.5 ms; by F8, with every reference entry from Markdown or generated, 6.9 ms, then 5.9 ms with each file parsed on rayon's pool | the same |
| The web module's dependency graph | — | no `toml`, `toml_edit`, `toml_parser` or `pulldown-cmark` for `wasm32-unknown-unknown` | `luna-data/tests/web_graph.rs` (F1), over `cargo metadata` |

The load of a scene from a pack (binary) and the browser's JSON (`luna.json`, manifests, docs) have no new gate: packs keep binary scenes, and the JSON entries are a few kilobytes.

**As built (F1).** Measured on the Intel Core i5-14490F, the test pinned to one P-core (`taskset -c 2`), release build, no other cargo process running and a load average of 1.5 to 2.6; medians of 21 runs. The demo scene (100 entities, 17 KB) parses in 310 µs, against 192 µs for `DeTable` alone. 10,000 entities (1.7 MB) parse in 39.6 ms, against 23 ms for `DeTable` alone. Their JSON (1.5 MB) reads in 8.8 ms. Turning `DeTable` into the owned model, with its positions and number text, costs about 1.2 µs an entity, most of it allocating the model, so the TOML gates are set again from these medians: the demo scene 400 µs and 10,000 entities 50 ms (`the_demo_scene_parses_in_400_us_and_10k_entities_in_50_ms`). The JSON gate stays at 10 ms.

**As built (F2).** Measured on the Intel Core i5-14490F, release build, pinned to one P-core (`taskset -c 2`), no other cargo process running, load average 1.9 to 2.5; each figure the median of seven runs of the test, each run the best of 20 rounds. Text to binary scene (`the_demo_scene_text_reads_into_a_binary_scene_in_900_us`): 756 µs, of which the TOML parse is about 313 µs and the reader about 358 µs when timed apart. The old pipeline, built from the commit before F2 and run the same way, takes 503 µs today (its own gate is 400 µs; the 257 µs recorded was older): `luna_format::parse` 109 µs and its reader about 394 µs. The new reader is the faster of the two; the 500 µs plan assumed the old reader's 183 µs beside a 310 µs parse, so the gate is set at 900 µs from the measurement. A Registry save of the demo scene as an edit of its file (`a_registry_save_of_the_demo_scene_as_an_edit_stays_within_its_gate`: `write_scene`, `Edit::open`, `apply`, the write and the index refresh) takes 2.76 ms; its gate is 3.5 ms. `web_graph.rs` now checks the `wasm32` graphs of `luna-scene` and `luna-demo`, the web module, beside `luna-data`'s.

**As built (F6).** Measured on the Intel Core i5-14490F, release build, the test given cores 0 to 11 (`taskset -c 0-11`, as its header says: the store parses modules on rayon's pool, so one core measures a different thing), no other cargo or rustc process running, load average 1.2; each figure the median of nine runs of the test, each run the best of 20 rounds, alternating with a build of the commit before F6. The first docs search with every module's docs (`loading_every_module_s_docs_stays_within_budget`, 198 hits for `entity`, 648 entries and 15 translations indexed) takes 5.61 ms, against 5.01 ms before F6; parsing every doc file alone, one after another, 2.22 ms against 2.01 ms, the Markdown reader included. The gate stays at 10 ms. Counting rarity per entry first went through a set of every entry's terms and cost 3 to 5 ms (7.3 ms in all); the English documents' terms are now counted directly and only a translation's terms its English lacks go through the set.

**As built (F7).** The first docs search with every module's docs, its component and channel files joined with the descriptors a demo App with `luna.logic` registers (`loading_every_module_s_docs_stays_within_budget`, release, `taskset -c 0-11` and `nice -n 10`, 199 hits for `entity`), takes 5.48 ms, the median of 7 runs from 5.28 to 5.58 ms, within the 10 ms gate; parsing every doc file alone takes 1.66 ms. It ran on the Intel Core i5-14490F at a load average of 15 to 16, beside another agent's `cargo test-all`. The demo's web module (`cargo build --release -p luna-demo --lib --target wasm32-unknown-unknown`) is 33,888,108 bytes, against 34,147,276 bytes at the commit before F7, 259,168 bytes smaller; after `wasm-bindgen` 32,010,197 against 32,267,971 bytes. The `.luna` text of the 290 converted entries left it, and no Markdown was added: the browser takes those entries from the pack.

**As built (F8).** The first docs search with every module's docs (`loading_every_module_s_docs_stays_within_budget`, release, `taskset -c 0-11` and `nice -n 10`, 212 hits for `entity`), its API, host and C function files joined and its capability and singleton entries generated (`AllDocs` now provides every table and registers every capability), takes 6.87 ms, the median of 7 runs from 6.09 to 7.09 ms, within the 10 ms gate; the commit before F8, run alternately with it, 5.73 ms (5.33 to 5.97). The line that parses alone (1.58 ms) reads the engine modules' files but the core's, each Markdown file as an operation, so it leaves out the core's 181 function files and the reference reader's sections. Each file then parsed on rayon's pool rather than one module's files in order: run alternately with the build before that change, seven runs each at a load average of 9 to 12, the first search takes 5.92 ms (5.72 to 6.36) against 7.13 ms (6.85 to 7.70). It ran on the Intel Core i5-14490F at a load average of 11 to 15, beside other agents' builds. The demo's web module (`cargo build --release -p luna-demo --lib --target wasm32-unknown-unknown`) is 33,838,605 bytes, against 34,123,341 bytes at the commit before F8, 284,736 bytes smaller; after `wasm-bindgen` 31,965,940 against 32,248,006 bytes. The `.luna` text of the 409 converted entries left it.

**As built (F14a).** The first docs search with every module's docs (`loading_every_module_s_docs_stays_within_budget`, release, `taskset -c 0-11` and `nice -n 10`, 212 hits for `entity`) takes 7.72 ms, the median of 7 runs from 7.46 to 7.97 ms, within the 10 ms gate; the same test built with the translation tables before F14a, run alternately with it, 5.32 ms (5.05 to 5.78). It ran on the Intel Core i5-14490F at a load average of 12 to 17, beside other agents' builds; one earlier run at a load average of 17 took 12.45 ms and failed the gate. The 75 entries F14a translated among those `AllDocs` loads (the core's, `luna.platform`'s, `luna.logic`'s, `luna.agent_link`'s and the demo's) are the difference.

## 15. Dependencies

| Crate | Version | Where | Status in this repository |
|---|---|---|---|
| `toml` | 1.1.4, `default-features = false`, features `std`, `parse`, `serde` (its `de` module, with `DeTable`, needs `serde`) | `luna-data`, native only | in the local cargo cache, not in `Cargo.lock`; its own dependencies `toml_parser` 1.1.5, `toml_datetime` 1.1.2, `serde_spanned` 1.1.2, `toml_writer` 1.2.0 and `winnow` 1.0.5 are in `Cargo.lock` already |
| `toml_edit` | 0.25.18, features `parse`, `display` | `luna-data`, native only | in `Cargo.lock` (through `proc-macro-crate`) |
| `pulldown-cmark` | 0.13, `default-features = false` | `luna-app`, native only | not in the cache: F6 fetches it once, which an offline build cannot (§19) |
| `schemars` | 1.2.3 | `luna-scene`, native only | in `Cargo.lock` (through `rmcp`) |
| `serde_json` | as today | everywhere | already linked by every target |
| `icu_locale_core`, `icu_locale_fallback` | 2.4.0, `default-features = false`, the fallback with `compiled_data` | `luna-app` (`luna_app::lang`, §8.7.3), everywhere | in `Cargo.lock` (through `luna-text` and `icu_segmenter`) and in the local cargo cache; every binary that links `luna-text` links them already |

No YAML crate, no JSON5 or JSONC crate, no Markdown writer. `luna-format` leaves the workspace in F13.

## 16. What changes per crate

| Crate | Changes | Slices |
|---|---|---|
| `luna-data` (new) | the model, TOML reader and writer, edits, JSON, `when`, hash, references, `AssetId`, diagnostics, `build::json`; `Item::hash64` (§2.5); the message for a header holding `::` (§13.1) | F1, F5, F6, F7a |
| `luna-format` | deleted | F13 |
| `luna-scene` | `text.rs` over the model (§4.6); `database.rs` saves as edits; `index.rs` scans by names, `index.json`, string and translation tables listed and not assets (§3.1); `assets.rs` kinds, checks, capabilities (§11), `asset.pack` handing the cook every entry read from files; `contract.rs` JSON, with `capabilities` and `docs`; `import.rs` descriptions, presets, settings, `Asset.key`; `cook.rs` packages, JSON pack entries, `docs` as a list of languages and `docs/<module>.<lang>.json`; `scene.rs` codec v3; `api.rs` `scene.load`; schemas | F2, F3, F4, F6, F7a, F7, F9, F12, F15 |
| `luna-physics-module` | codec v3 over JSON; `query` and codec tables through `api!`; manifest builder without contract lists and labels | F2, F5, F10 |
| `luna-app` | `ModuleManifest` fields (§7.1), `module.toml` sidecars, `add_linked_module` reads JSON; `docs.rs` operations and reference docs from Markdown joined with their declarations, entries generated for capabilities and singletons, store of §8.3, translations from one table per docs directory and language, `lang` and `stale`, the index by entry and language (§8.7); `doc_files!` over the build script's list; `lang.rs` (`luna_app::lang`, with `spelling` from F15); `testing/docs.rs` with the translation checks and `DocsReport`; `api!`, `provide(ApiDesc)`, `check_api_locks`; `testing::check_module` without contract and label checks | F5, F6, F7a, F7, F8, F9, F10, F15 |
| `luna-ecs` | its components' entries become files in `docs/component/` (the descriptor types do not change) | F7 |
| `luna-abi` | `luna_module!` includes the JSON manifest and `doc_files!`-style docs; `luna_abi::api!` over `layout!`; `docs/host.luna` and `docs/capi.luna` become `docs/host_function/` and `docs/c_function/` files joined with `abi.json`; `docs::embed_files`, the build scripts' list of doc files and translation tables (§8.4); `docs.schema.json` describes the JSON entries only | F5, F7, F8, F10 |
| `luna-capi` | the manifest JSON's new shape (`requires` and `provides.apis` as maps); its `///` stays the comment cbindgen copies into `luna.h`, and the docs store does not read it | F5 |
| `luna` | `Project` over `luna.toml` and `luna.json`; `module_dirs` finds `module.toml`; `luna-asset schemas` | F4, F5, F12 |
| `luna-script` | manifests with `script`; `api()`, `record()`, `api.provide(table, impl)` in `luna.js` and the transform; `dts.rs` takes entry summaries from `docs.get`; declarations from JSON contracts; the script examples' docs as files | F5, F7, F8, F9, F11 |
| `luna-tsc` (#396) | reads `module.toml` and `api()` declarations; writes `report.json` and the JSON description | F5, F11 |
| `luna-renderer`, `luna-ui`, `luna-logic`, `luna-platform-module`, `luna-video`, `luna-text`, `luna-resource`, and the other module crates | manifest builders (`open_to_gpu`, no contract lists or labels); doc files become operations and reference docs in kind directories, which a `build.rs` lists; Chinese keywords move into their docs directories' translation tables; API tables through `api!` | F5, F6–F8, F10 |
| `luna-mcp` | `lang` on `luna_search` and `luna_read_doc`, `lang` and `stale` in their output, `LUNA_DOCS_LANG` (§8.7.7) | F15 |
| `luna-docs-http` | pages under `/<lang>/`, locale-less paths sent by `Accept-Language`, `Content-Language`, links between languages, the chrome in two languages, `lang` on the JSON endpoints, the export per language (§8.7.6) | F15 |
| `luna-i18n` | a string table's file name checked with `luna_app::lang::spelling` ([`localization.md`](localization.md) §2.1) | F7a |
| every crate and example with docs | `zh-CN.docs.toml` in every docs directory: every entry in Chinese | F7a, F7, F8, F14 |
| examples | every `.luna` file converted by its slice; six hot module crates gain a `build.rs` (§7.4) | F2–F11 |
| tools | `tools/docs_draft.py` deleted | F8 |

## 17. Precisions and departures from #409

The decisions stand; these say where the code needed more than a decision said, or where a decision could not hold as written.

1. **Decision 13's order meets #396 in two places it did not name.** (a) Contract files read and write field defaults with the scene text's field functions (`luna-scene/src/contract.rs:14`, `:183-240`), so slice 1 cannot change entity values without changing contract files, which T6 also changes: F2 moves contract files to JSON (decision 13 put "contracts JSON" in slice 4), and of F2 and T6 the later carries the other's change. (b) Docs of modules that are not loaded go through contract files (T6), so that part is F9, after T6; F6–F8 run beside #396 as decision 13 says. Until the 2026-11-14 revision, script modules' JSDoc, carried through the transform that T1 changes (`luna-script/src/transform.rs`), was F9's too.
2. **Decision 9's fixed `module.toml` loses the stem that paired a manifest with its code** (`luna/src/project.rs:350-380`, `luna-app/src/app.rs:236-238`), so the manifest gains `script = "<entry>.ts"` and `library = "<stem>"`, and a directory holds one module (§7.1, §7.3). The repository's 13 manifests are already one per directory.
3. **Decision 2 (no TOML parser in the browser) and linked hot modules**, whose manifests are parsed at run time in the web build (`luna-app/src/app.rs:266-271`, `examples/demo/src/web.rs:11-12`): each such crate turns its `module.toml` into JSON in `build.rs` (§7.4). Static modules' docs, operations and reference entries alike, reach the browser through the pack, not the binary (§8.4).
4. **Decision 11's "(as `abi.lock.json`)"**: no test writes `abi.lock.json`; it is a copy made by hand at release (`luna-abi/tests/abi_append_only.rs:104`). API locks are written by `check_api_locks` with `LUNA_UPDATE_LOCKS=1` (§9.4); `abi.lock.json` stays as it is.
5. **Decision 11's open manifest question, answered per reader** (§7.1): `contract.components`, `channels`, `blobs`, `provides.labels` and `build` leave the file; `provides.apis`, `uses.apis`, `abi`, `determinism`, `grants`, `limits`, `docs` stay; `contract.gpu` stays as `open_to_gpu`.
6. **Decision 12's MCP input schemas** are the structural schema, not the kind's full one, since a capability's input schema is fixed at registration, before the modules whose components it would list, and is returned whole by every `luna_describe` and rejected call (§12.3).
7. **Decision 6**: (a) the three `#hex` colours become linear arrays with long digits (`#d93326` is `[0.69387174, 0.033104766, 0.019382361, 1]`), the cost of one spelling; (b) bytes without a codec are `{ base64 = "…" }`, since a bare string is a text blob (§4.4); (c) floats from JSON carry no text, because MCP arguments arrive as `serde_json::Value`; an `f32` field takes the `f64` rounded, which can differ from rounding the text only for a text within an `f64` rounding error of an `f32` rounding boundary.
8. **Decision 3**: a key is a component when the segment after its last `::` starts with an upper-case letter (`"luna-scene::Transform"`), since full names start with a crate name in lower case.
9. **Decision 5**: `without` is also allowed on a variant's kind table (a variant that drops a root component), which today's `-key` lines allow on a variant's root.
10. **Decision 4**: asset paths may not hold `#` or `:` (they delimit the reference), and entity names any string without `/`, `:` or `#` (no longer words), so imported parts with spaces can be extracted. Sigils are also read in `preset`, a project's `main_scene` and a package's `include`.
11. **Decision 7**: `when` is allowed in every table of the five kinds it names, and in operation front matter it is not.
12. **Decision 9**: a package's name is its file name's stem; `[package]` holds no `name`.
13. **The codec tables** become `luna.scene.codec.v3` and `luna.physics.codec.v3`: they exchange JSON instead of value text (§4.4).
14. **Decision 8**: `asset.save { text }` writes the text as given, after checking it; only `data` goes through the canonical writer or an edit.
15. **Decision 10**: the goal of an operation is the paragraphs before the steps, not only the first. Its rule that a summary is a doc comment's first line, which became rustdoc's first paragraph, has no subject since the 2026-11-14 revision: every summary is written as one, in a doc file's front matter or a capability's `summary` (§8.2).

The six decisions of #439 (translations, §8.7) hold as decided; where the code needed more:

16. **#439 decision 2's hash "for an operation: its summary, keywords and body"** is taken over the body as served (goal, steps, details, example titles and code), not its Markdown text, so the browser, which gets operations as `DocEntry` JSON, computes it too. For a reference entry it covers the keys its translation may hold. *Revised 2026-11-14:* every translation is a file that copies its example fences, so example code is in every entry's view, and a changed example makes its translation stale (§8.7.2). *Revised again 2026-11-14 (translations, item 33):* a table copies no code, so example code is in no entry's view. A changed example leaves its translations fresh, and the served code is always the English's.
17. **#439 decision 2's failing checks** (code spans, links, example code) compare a translation with the English it was made from, which the store has only while the translation is fresh. A stale translation is reported and not compared, so an English change never fails `check_docs`, as decision 6's "or leaves it reported stale" needs (§8.7.5).
18. **#439 decision 1's translation must hold `summary`**, so `lang: "zh-CN"` always means at least a Chinese summary. The Chinese keywords decision 5 moves come with their entry's summary translated, and a table entry may hold only `summary`, `keywords` and `source` (§8.7.1, §8.7.4).
19. **#439 decision 1's "one table per module"** was one per docs directory: a module whose entries come from several crates (the core: `luna-ecs`, `luna-app`, `luna-abi`) had a table beside each crate's declarations. *Superseded 2026-11-14 (item 28):* no table is built, and such a module translates each entry in the crate whose docs directory holds its kind (§8.7.1). *Restored the same day (item 33):* one table per docs directory, so the core has three, and its capabilities and singletons go in the table of the directory its manifest names (item 35).
20. **#439 decision 4's locale-less URLs** redirect to a language prefix, and English has its own (`/en/…`), so a Chinese page's link to its English page is never sent back to Chinese by the reader's `Accept-Language`. The JSON endpoints take `lang` as a parameter and are not negotiated (§8.7.6).
21. **#439 decision 4 keeps contract files English.** *Revised 2026-11-14:* they hold no doc text but capability descriptors, and a module that is not loaded is served from its docs directory in the language asked for (item 29). `luna_docs_get` keeps its arguments (the C ABI is append-only) and serves English (§8.7.3, §8.7.9).
22. **#439 decision 6's "docs languages"** are the package's `docs` key, which was a boolean: `docs = ["en", "zh-CN"]` (§6, §8.7.8).
23. **#439 decision 4's CLDR fallback** compares the store's languages in the form `icu_locale_fallback` normalizes them to, since it drops a default script: `zh-CN` walks to `zh`, which is how it reaches `zh-Hans` (§8.7.3). *Changed by #457*: the store's Chinese is `zh-CN`, which no chain reaches from `zh` or `zh-SG`, so the chain is followed by a comparison by language and script after likely subtags.

The design revision of 2026-11-14 applies the human's decision on #406, that reference docs live in separate doc files and not in code (ADR 0048). Where it needed more than the decision said:

24. **What it reverses.** #409's "docs' reference entries from declarations in code" and ADR 0046's "Reference docs come from the declarations" no longer hold for any kind but capabilities and singletons. A component's, channel's, API entry's, host function's and C function's prose is a Markdown file per entry, and only its structure comes from the declaration or `abi.json` (§8.2). A capability's `CapabilityDesc` keeps its text because MCP reads it at run time, and singletons are generated from their components.
25. **Descriptions are optional** (decided by the lead, 2026-11-14). The first revision made `check_docs` fail a field without a description, which was the lead's addition to the human's decision. It met entries that describe no field on its own: 1,776 component and 73 channel fields, and the 307 params and 98 results of the API entries' records, each with its meaning in the entry's details. Writing about 2,250 descriptions is no part of moving the docs, so the requirement and the split it forced (a slice F7b for luna-ui) were dropped. The converters move today's content as it is and write no new prose. `check_docs` fails names that drift from the code, not descriptions that were never written. F7 converts every module's components and channels, luna-ui's included.
26. **An API entry's output fields**, when described, are items under `## Returns`, served as the entry's `fields`, which `DocEntry` already defines as a record's fields, with `returns` naming the record. So `DocEntry` gains no field. An output that is a component with its own file takes no `## Returns`, since its own file describes it (§8.2).
27. **Errors, like fields and params, are optional.** `## Errors` names only statuses the API entry declares, or, for a host or C function, which declare none, statuses of the status table (§8.2).
28. **The translation table goes.** #439 decision 1 put reference translations in a table because their English was in code. With their English in files every translation is a file, and a generated entry's translation is named for its id in its kind's directory (§8.7.1). Example code joins every entry's English view, since every translation file copies its fences (§8.7.2, item 16). *Reversed the same day by the human (item 33, ADR 0049).*
29. **Modules that are not loaded** are served from the docs directory their contract file names, so in every language that directory has (item 21, §19 item 11). Contract files carry the module's capability descriptors, because nothing else gives a module that is not loaded its capabilities (§10.1). A static module that is not loaded is documented only where its docs directory is on disk, which is an engine checkout. Enabling it serves its embedded files anywhere.
30. **Static modules list their doc files in `build.rs`.** One file per entry would make hand-kept `doc_files!` lists of hundreds of lines (luna-ui's would hold about 460), and every translation would edit them. The helper is `luna_abi::docs::embed_files`, because `luna-abi` depends on nothing and every module crate already depends on it. So listing docs adds no `luna-data`, with its TOML crates, to a module crate's build-dependencies (decided by the lead, §8.4). Only the six hot module crates that link into a binary take it, for their manifest (§7).
31. **Script modules' entries convert with F7 and F8**, like any module's, since files need nothing from the transform. F9 keeps only the docs of modules that are not enabled or not loaded, and F14g no longer waits for #396 T6 (§20).
32. **Host and C functions are doc files** (decided by the lead, §19 item 15). The human's decision listed a C function's `///` and a host function's `doc` among the text that stays in code with its entry generated from it. But their 664 param descriptions exist only in doc files, and moving them into `abi.json` or `///` would move doc text into code. So these entries are files in `crates/luna-abi/docs/host_function/` and `c_function/`, matched by name against `abi.json`. The `///` stays for `luna.h`, `abi.json`'s `doc` stays for its own readers, and the store reads neither (§8.2).

The revision of 2026-11-14 on translations applies the human's second decision on #406 that day: doc translations live in a separate translation table, and every entry goes in it (ADR 0049). Where it needed more than the decision said:

33. **What it reverses.** Item 28's translation files and #439 decision 1's translated operation files both go. #439 decision 1's table returns for every kind, one per docs directory and language (`<lang>.docs.toml`). F7a moves F6's 22 operation translations into 15 tables. No `*.<lang>.md` file is a translation any more, and nothing reads one (§8.7.1).
34. **Ids are one key, quoted**, where a string table reads its dotted ids as nested tables (`localization.md` §2.3). A doc id is one name, not a path of levels, and a component's holds `::`, which TOML takes only quoted. An unquoted dotted id fails with the header to write, and so does a header holding `::` (§13.1). A host or C function's id needs no quotes.
35. **Which table holds an entry.** A written entry goes in the table of the docs directory its English file is in. A generated entry (a capability or singleton) goes in the table of the directory its module's manifest names, which for the core is `crates/luna-app/docs` (§8.7.1). An id that no entry of the directory has fails, naming the table that takes it when another directory of the module has it. So two tables never hold one id.
36. **`title` and `deprecated` are keys** though the decision's list leaves them out. §19 item 12 decided that a capability's title and an entry's deprecation text are translated. Without these keys, a Chinese capability hit would show an English title.
37. **Examples are counted from 1** in `examples.<n>.title`, as a reader counts the `## Example:` sections and as `check_docs` names them ("example 2's title"). F6's view and F15's packs counted from 0. F7a changes the view in any case, by dropping example code, and recomputes every `source` (decided by the lead).
38. **An empty value fails.** A key that is left out serves its field in English. An empty one (`summary = ""`, `keywords = []`) would serve nothing in Chinese, so it fails and names the fallback (§8.7.5).
39. **No rule names a leftover translation file.** The engine is in development and keeps no compatibility rules for a removed form. A leftover `*.<lang>.md` is read for what its name and place make it: an operation, or a reference doc in a kind directory. It then fails as one (§8.7.1). Operation file names are free again, since F6 kept dots out of them only to read the language tag (§8.1).
40. **The language tag is checked by `luna_app::lang::spelling`.** This is F6's `tag_spelling`, which F15 moved beside `parse`, `chain` and `resolve` (#440). It asks for Chinese with its script, which `parse` alone does not (`zh` and `zh-CN` parse). String tables take it too (item 42).
41. **Multi-line text** is a multi-line literal string between `'''` lines, the form `luna-data`'s canonical writer gives text holding a line break. The reader drops the line end before the closing `'''`, so a value reads as the English field it replaces (§8.7.1).
42. **F7a, split from F7** (decided by the lead, 2026-11-14). The table mechanism lands before F7's conversion of 289 entries, so F7a reads only operations' keys and moves F6's 22 translations, and F7 adds `fields.<name>`. F7a also closes two gaps L1 left in the game's string tables, since it builds the same rules. A string table's file name is checked with `lang::spelling`, so `zh.strings.toml` and `zh-CN.strings.toml` are refused naming `zh-Hans`, as `localization.md` §2.1 already asks. *Changed by #457*: `zh`, `zh-Hans` and `zh-cn` are refused naming `zh-CN`. And the scan lists `*.strings.toml`, like `*.docs.toml`, as luna's files and not assets, unopened, as §3.1 and `localization.md` §2.1 already say. F7a depends on F15, which moved `spelling` into `luna_app::lang`.

## 18. What this design does not do

- No formatter: files need not be canonical, and no tool rewrites a file for layout.
- No TOML, YAML, JSON5 or Markdown parser in the web module; no YAML anywhere.
- No `#:schema` lines in files, and no Tombi configuration (§19).
- No change to the binary scene format, the pack container, asset ids, path hints, import caches, composition at load or the descriptor types (ADR 0025's parts that stand).
- No committed converter: each slice converts its files once with a throwaway program over `luna-format`.
- No reference entries for blobs or symbol namespaces (§19).
- No translation inside code, no translation files, no gettext catalogs, no machine translation in the build, and no search that hides one language: translations are one table per docs directory and language, written by agents and checked (§8.7).
- No doc text in component, channel or API descriptors, no reference prose in the web module, and no doc comment read into the docs (§8.2, §8.4).

## 19. Open questions

1. **Agents' first-try validity of TOML** is the weakest evidence of the three formats (FORMATS §2, decision 1's risk). The diagnostics of §13.1 are the answer; how often agents hit them is measured once F2 lands, by the `asset.check` errors of agent sessions.
2. **`scene.load` takes no TOML text.** Decision 2 makes the wire JSON; an agent that wrote a `.scene.toml` loads it by `path`. Taking `text` as `asset.save` does would be one line; it is left out until an agent needs it.
3. **Tombi** reads `tombi.toml`, not `.taplo.toml`; writing both is cheap, but which editors luna's users run is unknown.
4. **Blobs have no docs.** `register_blob(name)` carries no text and no blob has an entry today. A `blob/<name>.md` file would document one as a component's file does, checked against the module's `owned.blobs` (§8.2).
5. **`pulldown-cmark` is not in the local cargo cache**, and builds on this machine run offline: F6 needs it fetched once (or vendored) before it can build.
6. **JSON number text on the wire** (§17 item 7c): serde_json's `arbitrary_precision` would keep it, but it changes `serde_json::Number` for every crate in the graph (`rmcp` included); left out.
7. **`luna-tsc` reads the manifest** (`luna_tsc::build("<stem>.luna")` in T2 and T5): if those land before F5, F5 converts their reading; if F5's names reach them first, they read `module.toml` from the start.
8. **The front matter amendment's cost**: GitHub shows a `+++` block as text above a rendered operation, where it renders YAML front matter as a table. Accepted by the human; noted for readers of the docs on GitHub.
9. **The first search's cost with every translation** is unmeasured (TRANSLATIONS §8.5): with every entry translated the index holds about 2.5 times today's terms (§5's simulation: twice the documents, at a mean of 143 terms against 114). F14 measures it against the 10 ms gate after each module group; if it goes over, building the Chinese documents only on the first query that asks for or matches Chinese is the first remedy to weigh. One file per entry also adds about 600 English files for the first search to parse, and every translation of a docs directory is one table (*revised 2026-11-14, translations*). F7 and F8 measure it.
10. **MCP's `_meta` language (SEP-2792)**, if it lands and clients send it, would be a default between `lang` and `LUNA_DOCS_LANG`; not built while it is a proposal.
11. **Modules that are not loaded were English only**, because contract files stayed English (#439 decision 4). Resolved by the 2026-11-14 revision: a contract file names the module's docs directory, and the store reads its translations with the English (§8.3, §17 item 29).
12. **A capability's `title` and an entry's `deprecated` text** — decided by the lead: both are translated, added by F8, so a Chinese hit shows a Chinese title. Since the 2026-11-14 revisions they are the keys `title` and `deprecated` of a table entry (§8.7.1, §17 item 36).
13. **The demo's web package** — decided by the lead: the last F14 group measures the `docs/*.zh-CN.json` entries of a demo pack and lists `zh-CN` in the web package when they are under 500 KB (the human asked for Chinese to be provided).
14. **F14's order** — decided by the lead (decisions are delegated on this map): the script modules are their own group, F14g. Since the 2026-11-14 revision, F7 and F8 convert script modules' entries, so F14g needs only F8, and #396 T6 delays no F14 group (§17 item 31).
15. **Descriptions of host and C function params** — decided by the lead: today's `host.luna` and `capi.luna` describe all 664 params (160 host, 504 C), and `abi.json` holds only each param's name and C type. Host and C functions are doc files like API entries, their `## Params` items matched against `abi.json`. The `///` on `luna-capi`'s functions stays the comment cbindgen copies into `luna.h`, and a host function's `doc` in `abi.json` stays for its own readers; the docs store reads neither (§8.2, §17 item 32).
16. **One spelling check for both kinds of table** — decided by the lead: yes. F7a checks a string table's file name with `lang::spelling` as it checks a docs table's, and makes the scan list both kinds as luna's files, not assets (§17 item 42). L1 had used `lang::parse` (`luna-i18n/src/table.rs:106`), which takes `zh` and `zh-CN`.

## 20. Slices

In decision 13's order. Each converts the repository's files of its kinds once, with a throwaway converter over `luna-format` that keeps comments and is not committed; each says which files it converts. F6–F8 (F7a included) do not wait for #396; F4, F5, F9, F10 and F11 start after #396 T6. F6–F8 also build the translations of what they convert, and F9 serves those of modules that are not loaded (§8.7.10); F14 converts nothing and translates every entry, in module groups, each one agent's ticket. F7, F8, F9, F12, F14 and F15 changed with the design revision of 2026-11-14 (§8.2, §17 items 24–32). Its translation revision split F7a from F7 and changed F7, F8, F13 and F14 again (§8.7, §17 items 33–42).

| Slice | What | Converts | Depends on |
|---|---|---|---|
| [F1](luna-files-slices/F1.md) | `luna-data`: the model, TOML reader with positions, JSON, edits, canonical writer, hash, `when`, references, `AssetId`, diagnostics | nothing | — |
| [F2](luna-files-slices/F2.md) | Entity files: scenes, prefabs, data assets; the scan and `index.json`; saves as edits; contract files as JSON; `scene.load` and `asset.*` take the model; codec v3 | 7 scenes and prefabs, 3 materials, scene texts in tests and docs | F1 |
| [F3](luna-files-slices/F3.md) | Import descriptions and presets: settings with `when`, entries, `Asset.key` from the model | 10 import descriptions, 1 preset | F2 |
| [F4](luna-files-slices/F4.md) | The project and packages: `luna.toml`, `*.package.toml`, `[module."…"]`, JSON pack entries | 2 projects, 2 packages | F3, #396 T6 |
| [F5](luna-files-slices/F5.md) | Module manifests: `module.toml`, the fields of §7.1, `build.rs` JSON for linked modules, the C manifest JSON | 13 manifests and manifest texts in tests | F4 |
| [F6](luna-files-slices/F6.md) | Operations in Markdown with TOML front matter; translations: operation files, `lang`, `stale`, the source hash, the index by entry and language, checks and report | 28 operations; Chinese keywords of 22 operation entries into front-matter translations | F1 |
| [F7a](luna-files-slices/F7a.md) | The translation tables: one per docs directory and language, the reader, the checks and the report over them, the hint for an unquoted id; string tables' names checked with `lang::spelling`; both kinds of table listed by the scan and not assets | F6's 22 translation files into 15 tables, then deleted | F6, F15 |
| [F7](luna-files-slices/F7.md) | Component and channel docs as Markdown files with their structure from the descriptors; their `fields.<name>` keys in the tables; the checks; `doc_files!` from `build.rs` through `luna-abi`'s helper; the pack carries them | 273 component and 16 channel entries, moved as they are, into `component/` and `channel/` files; four UI components' Chinese keywords into luna-ui's table | F7a |
| [F8](luna-files-slices/F8.md) | API entries', host functions' and C functions' docs as Markdown files like F7's; capability and singleton entries generated from their declarations; their keys in the translation tables | 132 API entries, 38 host and 143 C functions, moved as they are, into `api/<table>/`, `host_function/` and `c_function/` files; 93 entries left for generation; every remaining `docs/*.luna` deleted; four capabilities' Chinese keywords into their modules' tables | F7 |
| [F9](luna-files-slices/F9.md) | Docs of modules not enabled or not loaded: `enabled` on hits, contract files naming the docs directory and carrying capability descriptors | nothing | F8, F2, #396 T6 |
| [F10](luna-files-slices/F10.md) | API tables declared in Rust; JSON locks; `check_api_locks` | Rust and hot module tables (`api/*.luna` of crates and hot examples) | F8, F5, #396 T5, T6 |
| [F11](luna-files-slices/F11.md) | API tables declared in TypeScript; `report.json` and the update file | script modules' `api/*.luna`; #396's reports and updates | F10, #396 T6 |
| [F12](luna-files-slices/F12.md) | Schemas per kind, `.taplo.toml`, MCP input schemas, `luna-asset schemas` | — | F5, F7 |
| [F13](luna-files-slices/F13.md) | `luna-format` deleted; every `.luna` mention gone; glossary and guides swept | 216 mentions in 34 Markdown files, 329 header lines in 46 sources | F1–F12, F7a included |
| [F14](luna-files-slices/F14.md) | Every entry in Chinese, module by module, in seven groups (F14a–F14g), into the translation tables; F14f after F14e, which writes luna-ui's table first | nothing; about 300,000 characters of English prose translated | F8 |
| [F15](luna-files-slices/F15.md) | Docs in two languages over `luna.docs_http` (pages under `/<lang>/`), MCP (`lang`, `LUNA_DOCS_LANG`) and packs (doc languages per package) | the demo's web package lists `[en]` | F6 |
