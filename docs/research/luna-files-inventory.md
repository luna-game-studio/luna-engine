# luna's description files: what each kind expresses, who reads and writes it, and what reads badly

Research for issue #407 (map #406). Every pre-pack file of luna is a `.luna` file in one sectioned text format (ADR 0025, `docs/design/assets.md` §2). The human finds it ugly and wants it redesigned, with no compatibility. This document inventories, from the code and the files, every kind of file and its size (§1), the code that reads and writes them (§2), what agents touch (§3), what the files must express in engine terms (§4), what reads badly, with numbers (§5), and which kinds could become code under map #396 (§6). Candidate formats and their measurements are #408's.

Notes: researched 2026-11-14 at `ccbca351` (branch `t406`) by reading code and files; nothing was built or run. A path that starts with a crate name (`luna-scene/src/text.rs:200`) is under `crates/`; `examples/…`, `docs/…` and `tools/…` are from the repository root; "design §n" is `docs/design/assets.md`. Counts come from scratch scripts (not committed) over the 140 files `git ls-files '*.luna'` lists, and over the generated files in the main checkout's `examples/fps-and-replay/assets/.luna-cache/`, written by local runs on 2026-11-09 to 11-13 and so older than HEAD in places (§7). Character classes follow `luna-format`'s lexer: **syntax** is brackets, braces, parentheses, `=`, `,`, quotes, `"""`, the `& @ # :` of references and colours, the `-` of removals and backslash escapes; **keys** are section kinds, attribute names, line keys and map keys; **content** is section names, values and the text of strings and text blocks. Shares are of the non-blank characters outside comments. "Derived" marks a conclusion drawn from cited code.

---

## TL;DR

- **140 tracked files (750 KB, 13,110 lines) in nine kinds, plus two generated kinds.** Module docs are 69% of the bytes (515 KB, 34 files, 714 entries) and API descriptions with their locks 25% (188 KB, 68 files); scenes are 5%; the project, packages, manifests, import descriptions, presets and materials together are 12 KB. 36 of the 140 files are byte-identical copies (27 locks equal their description; 9 example files are mirrored between `docs/design/assets-examples/` and `examples/`). The demo's cache holds 21 contract files (157 KB) and an index.
- **Written by hand, mostly by coding agents.** 82 of the 115 commits that touched a `.luna` file carry a Claude co-author line, and 110 of the 115 changed a docs file. Tools write the contracts and the index, and also entity files (`scene.save { path }`, `asset.save`, `asset.create`), new import descriptions, `use=` sections, id repairs and path hints. Nothing writes manifests, API descriptions or docs at run time: their `to_text` writers are called only by tests, and docs have none.
- **One parser, many readers.** `luna-format` (serde only, native and wasm32) feeds the scene reader, five schema readers through a serde bridge (project, package, manifest, docs, API), code over the parsed document for the other kinds, the scan, cook, the module loaders, the docs store and the API broker. Packs carry the project, manifests, API descriptions and docs as text the browser parses at run time. A Python tool reads API files with regular expressions, and 329 header lines of `.luna` text sit inside 46 Rust, TypeScript and Python sources (278 in tests).
- **Agents.** Through MCP's doc tools they read docs as Markdown, and through `script.describe` API tables as TypeScript declarations; those kinds' `.luna` form reaches them only if they open the file. They read and write entity files and import descriptions as `.luna` text through `asset.get`, `asset.save`, `asset.check`, `scene.load` and `scene.save`, and only `scene.load`'s 1,801-character capability description teaches that syntax. Coding agents write every kind.
- **What the files must express** (§4): a kind and an id readable from the head of a file; 10-character random ids; references by id with a path hint and a part path, and local ones by name path; entity trees with partial components, blobs through codecs and names; instances, part overrides, removals, variants and `use=` extraction; settings resolved through defaults and presets; feature-tag overrides on five kinds; defaults left out while absent stays distinct from empty; values typed by descriptor hints, `f32` exact; doc entries with Markdown, typed fields and runnable examples; append-only API layouts; one canonical writer that packs and cache keys depend on; comments anchored to section and key; `line:col` diagnostics; parsing in the browser.
- **The five worst patterns** (§5): prose in one-line quoted strings (a 5,426-character line, 35 lines over 1,000, three levels of quoting); derived data written by hand, up to three times (API layouts with hand-computed offsets, 74% of API lines; locks identical to their description; docs copying API docs and capability summaries); keys repeated on every line and record (`Component.` prefixes are 29.5% of scene text, record keys 37% of contract text); trees and ownership expressed by section order; data inside headers in a second `key=value` syntax.
- **Into code** (§6): API descriptions and locks (layouts derived from Rust or TypeScript types), the code-derived half of docs, contracts (generated anyway, and build inputs under #396), and part of manifests (20 static modules already build theirs in Rust). Scenes, data assets, import descriptions, presets, the project and packages stay data.

---

## 1. The kinds

| Kind | What it says | Tracked (distinct) | Bytes / lines | Typical · worst | Written by |
|---|---|---|---|---|---|
| `project` | the game: `name`, `version`, `main_scene`, static `modules` in order, `module_dirs`, `tags`; `[singleton <module>]` field lines, `[importer <name>]` defaults (`luna/src/project.rs:86-118`) | 2 (2) | 1,777 / 67 | `examples/fps-and-replay/assets/project.luna` (34 lines) | hand |
| `package` | one build: `platform`, `profile`, `tags`, `include`, `include_paths`, `exclude_paths`, `docs`, `output`; `[importer]`, `[singleton]` (`luna-scene/src/cook.rs:20-51`) | 2 (1) | 1,000 / 26 | `examples/fps-and-replay/assets/packages/web.luna` (13) | hand |
| `module` | a hot or script module's manifest (`luna-app/src/module.rs:165-201`), one `[requires]` section per dependency | 13 (12) | 5,072 / 143 | `examples/hot-counter/counter.luna` (7) · `examples/gameplay/scripts/combat/combat.luna` (18, three `[requires]`) | hand; static modules build theirs in Rust, C passes JSON |
| `scene` | an entity tree: the header is the root, `[entity]` sections the rest, composition (design §4.1, §6) | 7 (5) | 34,185 / 1,277 | `docs/design/assets-examples/prefabs/crate.luna` (21) · `examples/fps-and-replay/assets/scene.luna` (582 lines, 100 entities) | hand, or `scene.save { path }`, `asset.save`, `asset.create` |
| data kinds | an entity file whose root holds the kind's component: `material` (3 files); `input`, `theme` (none) | 3 (3) | 852 / 17 | `…/materials/red.luna` (4) · `…/models/ship_hull_paint.luna` (references into an import's parts) | as `scene` |
| `import` | beside a source: id, importer, preset, settings lines, part sections (design §4.2) | 10 (7) | 3,063 / 55 | `examples/fps-and-replay/assets/checker.png.luna` (a header) · `docs/design/assets-examples/models/ship.gltf.luna` (29) | hand; created when missing (`luna-scene/src/import.rs:619-624`), `use=` sections appended (`text.rs:36-46`), ids and hints rewritten (`index.rs:405-418`) |
| `preset` | settings lines for one importer | 1 (1) | 222 / 6 | `docs/design/assets-examples/presets/props.luna` | hand |
| `docs` | a module's doc entries (`luna-app/src/docs.rs:17-112`) | 34 (32) | 515,667 / 7,679 | `luna-ecs/docs/ecs.luna` (64) · `luna-ui/docs/ui.luna` (172 KB, 2,458 lines) | hand, from drafts by `tools/docs_draft.py` |
| `api` | one API table: entries with thread class, doc, statuses, input and output byte layouts (`luna-app/src/api.rs:34-100`) | 34 (34) | 105,688 / 2,144 | `luna-scene/api/luna.assets.v1.luna` (82) · `luna-ui/api/luna.ui.graph.v1.luna` (14 KB) | hand |
| `api` lock | the last released description, `<table>.lock.luna` | 34 (34) | 82,869 / 1,696 | 27 of 34 byte-identical to their description | hand copy |
| `contract` | generated: a module's component descriptors, blobs, codecs, data kinds and importers (design §3.4) | 21 in the demo cache | 156,690 / 2,747 | `game.combat.luna` (17) · `luna.ui.luna` (90 KB, 1,567) | `luna.assets` when a module is enabled (`luna-scene/src/assets.rs:455`) |
| `index` | generated: path to id, kind, size, mtime, hash (design §7.4) | 1 per project root | 2,054 / 34 | `examples/fps-and-replay/assets/.luna-cache/index.luna` | the scan (`luna-scene/src/index.rs:89-113`) |

Not text, but bound to the writer: import cache entries are binary (`LUNAIMPT`, the key, a binary scene), yet an import's `Asset.key` hashes the canonical text of its description's part sections (`luna-scene/src/import.rs:456-464`); packs are binary, yet their text entries are canonical `.luna` (`luna-scene/src/cook.rs:170-173`, `:280-323`). Outside `.luna` and staying JSON by design (design §4.7): `luna-abi/abi.json` (175 functions), `abi.lock.json` and `docs.schema.json`, a JSON Schema of doc entries "as JSON sees them". `.luna` is named 216 times in 34 Markdown files, which a format change also rewrites.

**Constructs per kind** (counted in the files; "allowed" means the reader takes it and no file uses it):

| Construct | project | package | module | scene, data | import | preset | docs | api, lock | contract | index |
|---|---|---|---|---|---|---|---|---|---|---|
| attributes in headers | – | – | `version=` | `id= from= parent= use=` | `id= importer= preset=`, `use=` | `id= importer=` | `kind=`, `lang= title=` | `minor=`, `since= thread=` | `size= align= flags=` | every field |
| `@path#id[:part]` | `main_scene` | `include` (as strings) | – | 142 | 3 | – | – | – | – | – |
| `&local` | – | – | – | 238 | 1 | – | – | – | – | – |
| dotted keys | `Comp.field` | `Comp.field` | `contract.*`, `limits.*` | `Comp.field` (810) | `Comp.field` | `Comp.field` | – | `input.*`, `output.*` (1,056 in descriptions) | – | – |
| arrays of inline records | – | – | `provides.apis` | blob maps | blob maps | – | `fields`, `params`, `errors` (2,832 records) | layout `fields` (450 records in descriptions) | `fields` (1,691 records) | – |
| tuples, units, `#hex`, enum names | units | units | – | 289 tuples, 14 units | yes | units | – | – | in defaults | – |
| `[when …]` | yes | allowed | allowed | refused | yes | yes | refused | refused | – | – |
| `"""` text blocks | – | – | – | allowed | – | – | `code` 72, `details` 1 | – | – | – |
| `-key`, `[remove]` | – | – | – | yes | yes | – | – | – | – | – |
| `//` comment lines | 10 | 8 | 33 | 24 | 25 | 1 | 35 | 0 | 0 | 1 |

The nesting of values is two levels at most (a list of maps), except contracts: `fields = [{…, hint = {values = {virtual = 0, rigid = 1}}}]` is four.

---

## 2. Readers and writers

- **The format** (`luna-format`, 2,030 lines of source; dependency `serde` only). `parse` builds `Document { sections: [Section { comments, kind, name, attrs, comment, lines, end_comments, span }] }` and stops at the first error (`luna-format/src/lib.rs:23-70`, `parse.rs:11-56`); `write` is the canonical writer (`write.rs:9-67`); `Document::resolve(tags)` applies `[when]` sections (`lib.rs:84-113`); `Value::parse_one` and `to_text` exchange one value (`value.rs:321-331`). The serde bridge reads a section as a record (`de.rs:1-4`, `:62-131`) and writes records as sections, with three marks on Rust fields deciding what goes into a header (`attr`), what is written as a bare word (`word`) or both (`ser.rs:14-39`).
- **Entity files** (all in `luna-scene/src/`). `read_scene` (`text.rs:200-210`) and `write_scene` (`:1108-1123`), `read_parts` for an import's part sections (`:215`). The asset database loads and saves them (re-attaching comments, `database.rs:696-721`), scans the root reading only each file's first header line (`index.rs:166-188`), finds referrers by searching the text for `#<id>` before parsing (`assets.rs:627-637`), refreshes path hints (`:641-659`) and repairs duplicate ids (`index.rs:277-354`, `:405-418`). `asset.check` and `asset.save` check an entity file against descriptors and every other kind for syntax only (`assets.rs:541-575`).
- **Schema kinds.** Five go through Rust types with `deny_unknown_fields` and the serde bridge: `Project::from_text` (`luna/src/project.rs:123-160`), `Package::from_text` (`luna-scene/src/cook.rs:57-102`), `ModuleManifest::from_text` and `to_text` (`luna-app/src/module.rs:224-255`), `parse_doc_file` (`luna-app/src/docs.rs:123-138`, no writer) and `ApiDesc::parse` and `to_text` (`luna-app/src/api.rs:116-178`, which also takes JSON). The others are read by code over the parsed document: the contract writer and reader (`luna-scene/src/contract.rs:69-181`; read back through JSON into `reflect::parse_descriptor`, `:183-240`), the index (`luna-scene/src/index.rs:89-154`), import descriptions and presets (`luna-scene/src/import.rs:45-120`).
- **Callers.** Hot modules read `<stem>.luna` beside the library (`luna-app/src/app.rs:236-249`); linked modules carry it embedded by `luna_module!` (`app.rs:266-271`, `luna-abi/src/lib.rs:747-776`); script modules read the manifest and, for `api.provide`, `api/<name>.luna` (`luna-script/src/lib.rs:297-334`, `raw.rs:396-413`); the project parses every `.luna` below `module_dirs` to find kind `module` (`luna/src/project.rs:310-342`); cook writes canonical text entries (`luna-scene/src/cook.rs:280-323`) and `Project::from_pack` reads them back (`luna/src/project.rs:182-193`); the docs store parses lazily and in parallel (`luna-app/src/docs.rs:188-199`); `check_docs` runs every doc example (`luna-app/src/testing/docs.rs:59-212`); the append-only check compares each description with its lock (`luna-abi/tests/abi_append_only.rs:201-276`).
- **Outside Rust.** `tools/docs_draft.py` parses API files with regular expressions that assume the canonical layout (`:136-161`) and appends doc drafts written with `json.dumps` strings (`:30-38`, `:118-133`, `:327-353`). 64 `include_str!` in non-test sources embed `.luna` files (23 docs, 33 API descriptions, 8 others); 329 header lines of `.luna` text sit in 46 Rust, TypeScript and Python sources (278 in tests).

---

## 3. What agents touch

- **Docs reach agents as Markdown** (their `.luna` text only through `asset.get` of the file). MCP has four static tools (`luna-mcp/src/server.rs:19-25`); `luna_read_doc` renders `docs.get`'s JSON as `# id (kind, module …)`, `## Steps`, `## Parameters`, `## Fields`, `## Errors` and fenced examples (`server.rs:289-400`), and the docs server renders the same JSON as HTML, `details` as Markdown paragraphs and fences (`luna-docs-http/src/pages.rs:198-212`, `:365-420`).
- **API tables reach agents as TypeScript.** `script.describe` returns declarations generated from descriptors and the JSON form of API descriptions, `ApiTable<{ entry(input: {…}): {…} }>` (`luna-script/src/dts.rs:101-171`).
- **`.luna` text crosses the boundary in** `asset.get` (canonical text of any project file), `asset.save { path, text }` and `asset.check { text }` (INVALID with one `path:line:col: message` per error), `scene.load { scene }`, `scene.save`, and `script.load { path }` (a manifest's path). A manifest, import description or docs file an agent saves is checked for syntax only, until something loads it (derived, `luna-scene/src/assets.rs:558-575`). A reference must carry its id: `@path` alone is refused (`luna-scene/src/text.rs:65-68`, `:855-857`), though design §5.2 accepts it, so an agent looks ids up first (`asset.list`, `asset.get`).
- **What teaches the syntax.** `scene.load`'s capability description, 1,801 characters, is the grammar of entity files for agents (`luna-scene/src/api.rs:184-213`). No doc entry teaches import descriptions, presets, the project, packages or manifests (every `docs/*.luna` searched); the guides for coding agents show manifests and API files by example (`docs/guides/module-authoring.md`, `gameplay.md`, `scripting.md`). The doc guides steer agents to build trees in `script.eval` and save them with `scene.save` (`luna-scene/docs/scene.luna:4-21`).
- **Inside other languages.** 70 doc examples are `eval` (TypeScript in a text block) and 13 `invoke` (a JSON list in a text block), so a scene in an `invoke` example is a JSON string with `\n` escapes inside a text block (`examples/gameplay/docs/combat.luna:25-30`).
- **Coding agents write the 140 files and the embedded text**: since the conversion on 2026-11-09, 110 commits changed a docs file, 16 an API description or lock, 9 any other kind.

---

## 4. What the files must express

Engine concepts and what the code relies on, independent of today's spelling.

| # | Concept | What must be expressed and kept | Evidence |
|---|---|---|---|
| R1 | Kind | Every file's kind, cheap to read: the scan reads only the first header line for kind and id; the project loader finds manifests by kind among all files below `module_dirs`. Nine schema kinds (`import`, `preset`, `project`, `package`, `module`, `docs`, `api`, `contract`, `index`; `luna-scene/src/assets.rs:608-610`), `scene`, and data kinds modules register at run time (`luna_scene::register_kind`, `assets.rs:249`) | `luna-scene/src/index.rs:166-188`, `luna/src/project.rs:317-324` |
| R2 | Asset ids | 10 characters of lower-case Crockford base 32, 50 random bits, never 0, in the header of `scene`, data kinds, `import` and `preset` only; tools draw them and redraw on a clash; a repair rewrites only the `id` in place | `luna-format/src/id.rs:10-60`, design §5.1, §5.5 |
| R3 | Asset references | Id plus path hint plus optional part path (`:textures/hull_albedo`); the id wins, an unknown id falls back to the hint, the writer refreshes hints; referrers are found by plain-text search for the id. Design §5.2 also accepts a path alone from people and agents, which is not built (`luna-scene/src/text.rs:65-68`, `:855-857`). References sit in entity fields, in section attributes (`from`, `use`, `preset`) and in schema fields (`main_scene`; package `include` is a list of strings parsed again) | design §5.2, `luna-scene/src/assets.rs:627-659`, `luna-scene/src/cook.rs:201` |
| R4 | Local references | An entity of the same file by name or name path (`&crate_2/lid`, `&root/…`); `none` is entity 0 | design §5.2, `luna-scene/src/text.rs:846-853` |
| R5 | Entity trees | A root, named entities (words, unique in the file) with a parent (the root unless named), sibling order; per entity: components with only the fields that differ, a component with all defaults, blobs through codecs (value text in blob `luna-scene::value`), strings, text or bytes for blobs without one; names live on as `luna-scene::Name` | design §4.1, `luna-scene/src/text.rs:1108-1123`, `luna-physics-module/src/codec.rs:34-59` |
| R6 | Composition | Instances (`from` on an entity), variants (`from` on the root), part overrides by name path, entities added under a part, removal of components, blobs and parts, `use` replacing a part with an asset, nested instances; the writer diffs against the prefab | `luna-scene/src/text.rs:352-369`, `:400-466` (`from`), `:576-578` (`from`, `use`, `parent`), design §6 |
| R7 | Imports and settings | One settings component per importer, resolved default → project or package `[importer]` → preset → description, each step with tag overrides; part sections as composition over the importer's output; the description holds only human decisions (no hashes or outputs) | design §4.2, §7.2, `luna-scene/src/import.rs:45-120` |
| R8 | Feature tags | Overrides of a section that apply when all their tags are active, later ones winning, on the project, package, import, preset and module kinds; built-in tags (`native`/`web`, OS, `debug`/`release`) plus project and package tags; none in entity files, since a save from the Registry could not write them back | `luna-format/src/lib.rs:84-113`, `luna-app/src/module.rs:318-340`, `luna-scene/src/text.rs:365-367` |
| R9 | Defaults | Fields equal to the descriptor's default or the prefab's value are left out; schema writers leave out defaults but must keep absent apart from empty (`contract.components = []` limits a module, no contract does not) and `None` apart from `""` | `luna-scene/src/text.rs:1108-1123`, `luna-app/src/module.rs:188-190`, `:232-255` |
| R10 | Typed values | Meaning comes from the field: bool, integers (`0xff`, `1_000`), floats whose text is kept so an `f32` parses exactly, numbers with one of 17 units checked by dimension, enums and flags by name, sRGB hex colours decoded per field, fixed arrays of exact length, symbols as words or strings, bytes, multi-line text, entity references; hints `Unit`, `Values`, `Flags`, `Color { linear }`, `Symbol`; component names short when unique | `luna-format/src/value.rs:213-319`, `luna-format/src/de.rs:284-293`, `luna-ecs/src/component.rs:104-119`, design §3.2 |
| R11 | Schema records | Typed records with unknown fields refused, nested records (`grants.registry_write`), lists of records, names versus prose; the same types also serialize to JSON for C, agents and scripts | `luna-format/src/ser.rs:14-39`, `luna-app/src/module.rs:165-201`, `luna-capi/src/module.rs:392-418` |
| R12 | Docs | Entries keyed by code id and one of 10 kinds; `summary` (one line, ≤ 160 characters), Markdown `details`, `keywords` (CJK too), `params` and `fields` (`name`, `type`, `unit`, `summary`), `returns`, `errors` (status names), `examples` (`lang`, `title`, multi-line `code`) that `check_docs` runs, `since`, `deprecated`, `see_also`, `goal`, `steps`, `refs`; files embedded in binaries and checked equal to their paths | `luna-app/src/docs.rs:17-112`, `luna-abi/src/lib.rs:81-92`, `luna-app/src/testing/docs.rs:59-212`, `:238` |
| R13 | API layouts | Table name with version and a minor; entries in id order with `since`, thread class, optional `deprecated`, doc, status names, input and output layouts (`name`, `size`, `align`, fields `name`, `offset`, `kind`, `count`); append-only against a committed lock, compared in JSON | `luna-app/src/api.rs:34-100`, `luna-abi/tests/abi_append_only.rs:53-100` |
| R14 | Manifests | Name, semver version, ABI, build, determinism, `requires` (name and semver range), `provides` (labels, APIs with minor), `uses`, contract, grants, limits, docs directory, with tag overrides; read before any of the module's code runs | `luna-app/src/module.rs:165-201`, `:224-230` |
| R15 | Project, package | As in §1; `[singleton <module>]` lines are component fields written to a module's singleton at each load; platform and profile are closed sets checked at read | `luna/src/project.rs:86-160`, `luna-scene/src/cook.rs:20-102` |
| R16 | Generated kinds | Contracts: per component size, alignment, flags and fields with `kind`, `count`, `offset`, `default` (written as a scene writes the field) and `hint`; blobs, codecs, kinds, importers with version, extensions and settings component; rewritten only when the text differs. Under #396 (decision 5) they become build inputs of the TypeScript declarations. Index: path, id, kind, size, mtime in ns, 128-bit hash | `luna-scene/src/contract.rs:69-181`, `luna-scene/src/index.rs:89-154` |
| R17 | Canonical output | One writer for every save, the same bytes for the same data: order (pre-order entities, components by full name, fields in descriptor order), shortest round-trip floats, current path hints, a fixed layout; tests require every example and API file to be canonical; packs and import asset keys contain canonical text | `luna-format/src/write.rs:9-67`, `luna-scene/src/text.rs:1108-1123`, `luna-format/tests/examples.rs:25-48`, `luna-abi/tests/abi_append_only.rs:249-264`, `luna-scene/src/import.rs:456-464` |
| R18 | Comments, round trips | Comments survive the writer, and a Registry save puts them back on the section with the same kind and name and the line with the same key; schema kinds rewritten from their types lose them; tool edits (hints, ids, `use=`) go through parse and write, so they also normalise layout | `luna-scene/src/database.rs:696-721`, `luna-app/tests/manifest.rs:25-31`, `luna-scene/src/index.rs:405-418` |
| R19 | Diagnostics | `line:col` (1-based, column in characters) for the first syntax error and for every descriptor error, a field's column at its name, nearest names suggested; agents and `luna-asset check` get `path:line:col: message` | `luna-format/src/lib.rs:115-150`, `luna-format/src/parse.rs:107-133`, `luna-scene/src/text.rs:674-686`, design §2.7 |
| R20 | Platforms, speed | Native and wasm32; the browser parses pack text entries and `scene.load` text at run time; gates: the demo scene parses in ≤ 100 µs and 10,000 entities in ≤ 10 ms, parse plus read in ≤ 400 µs (recorded 74 µs, 8.4 ms, 257 µs) | `luna-format/tests/speed.rs:38-60`, design §2.7, §4.10 |

---

## 5. What reads badly

| Kind | Mean / max line | Lines > 100 | Blank lines | Syntax | Keys (dotted prefixes; record keys) | Content (prose) |
|---|---|---|---|---|---|---|
| docs | 74 / 5,426 | 1,042 | 10% | 6.9% | 10.8% (–; 5.8%) | 82.3% (69.7%) |
| api | 52 / 1,290 | 130 | 6% | 8.2% | 26.1% (7.3%; 9.1%) | 65.7% (47.5%) |
| api lock | 51 / 1,290 | 101 | 6% | 8.3% | 26.2% (7.3%; 9.2%) | 65.6% (47.0%) |
| scene | 31 / 92 | 0 | 17% | 10.7% | 55.8% (29.5%; 0.6%) | 33.4% (0) |
| module | 37 / 99 | 0 | 8% | 12.0% | 39.1% (9.1%; 1.6%) | 48.8% (7.6%) |
| import | 61 / 95 | 0 | 11% | 7.9% | 35.8% (7.4%; 1.6%) | 56.3% (0) |
| project | 28 / 97 | 0 | 9% | 10.0% | 31.1% (9.6%; –) | 58.9% (5.2%) |
| contract (generated) | 62 / 281 | 71 | 9% | 19.8% | 42.4% (–; 37.1%) | 37.7% (0) |
| index (generated) | 112 / 145 | 16 | 47% | 9.4% | 20.8% | 69.8% (44.3%) |

Across the 140 files, 1,273 lines exceed 100 characters and 563 exceed 200.

**P1. Prose in one-line quoted strings.** Docs `details` are 418 quoted strings and 1 text block, in lines averaging 448 characters, 37% of the docs' bytes; API `doc` lines average 345. 35 lines exceed 1,000 characters (31 in docs, 4 in API files), the longest a 5,426-character `details` (`luna-renderer/docs/renderer.luna:78`); the writer breaks only tuples, lists and maps, never strings (`luna-format/src/write.rs:50-59`). Quotes inside prose and code are escaped (206 `\"` and 7 `\\` in 17 files), up to three levels deep: TypeScript inside JSON inside a `.luna` string (`luna-script/docs/script.luna:64`):

```
code = "[{\"id\": \"script.eval\", \"args\": {\"code\": \"import { ScriptSettings } from \\\"luna.script\\\";\\nconst e = …
```

and a scene inside a JSON string inside a text block (`examples/gameplay/docs/combat.luna:27`). `steps` are lists of quoted sentences with code in them (`luna.registry.symbol(\"button\")`, `luna-ui/docs/ui.luna:9`).

**P2. Derived data written by hand, up to three times.** API layouts spell `size`, `align` and every `offset` by hand (264 layouts, 450 field records), 74% of the lines of API descriptions; only 2 of 34 tables have a test comparing them with the Rust types (`luna-physics-module/tests/query.rs:72-123`, `luna-renderer/tests/module.rs:1127-1148`), the rest are checked by size at each call (`luna-app/src/api.rs:290-292`). 97 of 132 entries spend four lines on an empty output (`output.name = luna-ui::GraphDone`, `size = 0`, `align = 1`, `fields = []`), and 47 layout names recur in 175 of the 264 uses. A script's handlers type their records only as `Entity` and `number` (`luna-script/examples/turret/turret.ts:56-65`), so the byte layout lives in the text, offsets computed by hand (`luna-script/examples/turret/api/game.turret.v1.luna:6-32`). 27 of 34 locks are byte-identical to their description. 111 of 132 `api` doc entries copy the description's `doc` verbatim into `details` (36.5 KB) and repeat its fields as `params`; 85 of those texts also sit in a lock, so they exist three times. 78 of 80 capability doc entries repeat the summary their code declares; `capi.luna` and `host.luna` repeat the names and types of `abi.json`'s 175 functions (checked for presence only, `luna-abi/tests/docs.rs:65-95`). `fields` and `params` lists are 27% of the docs' bytes (2,823 records); only their units are checked against descriptors (`luna-app/src/testing/docs.rs:163-182`).

**P3. Keys repeated on every line and record.** In entity files each field line names its component: 375 of the demo scene's 379 field lines carry a prefix (`MeshInstance.` 112, `Transform.` 94, `Material.` 86, `RigidBody.` 62), 29.5% of all scene text (`examples/fps-and-replay/assets/scene.luna:446-451`):

```
[entity box_17]
RigidBody.shape = &box_shape
MeshInstance.mesh = @cube.lvgm#14xjzccnr6
MeshInstance.material = &red
Transform.translation = (1, 2.5, -10)
Transform.scale = (0.5, 0.5, 0.5)
```

An import description or preset must name the importer's settings component on every line though the importer fixes it (`luna-scene/src/import.rs:94-104`). Arrays of records repeat their keys per element: contract records are 37% keys, lines up to 281 characters (`examples/fps-and-replay/assets/.luna-cache/contracts/luna.physics.luna:19`, untracked: `{name = kind, kind = u32, count = 1, offset = 0, default = virtual, hint = {values = {virtual = 0, rigid = 1}}}`); API layouts add `input.` and `output.` to 1,056 lines.

**P4. Structure by position.** A file is a flat list of sections and what belongs to what follows from order and names: an `[example]` belongs to the last `[entry]` before it (83 examples; `luna-format/src/de.rs:102-131`), a `[when web]` to the section right before it (`examples/fps-and-replay/assets/project.luna:29-34`, where it modifies `[importer luna.render_import.image]`; moving either retargets it silently), a section kind maps to a list field by its name or its name plus `s` (`[function]` to `functions`). Entities are sibling sections in pre-order with the parent in an attribute; `[entity crate_2/lid]` overrides a part while `[entity label parent=crate_1/lid]` adds an entity, the same section kind told apart by a `/` in the name (`luna-scene/src/text.rs:352-362`), and `[remove crate_3/lid]` is a section without a body. The repository's scenes are almost flat (two `parent=` in all files), so today the cost shows in docs and composition rather than in deep trees.

**P5. Data in headers, a second key/value syntax.** 1,467 attributes sit in 1,141 headers, written `key=value` without spaces while lines are `key = value`. Which field is an attribute is decided per Rust field by a serde mark, invisible in the file (`luna-format/src/ser.rs:18-22`: `version` of `[requires]`, `since` and `thread` of `[function]`, `kind` of `[entry]`, `lang` and `title` of `[example]`). The name slot means a local name, a module, a doc id (filling `id`, `luna-format/src/de.rs:65-77`), a function, a requirement or a set of tags. Headers reach 182 characters (`luna-renderer/docs/renderer.luna:251`); the index is nothing but headers (80 attributes in 16), 47% of its lines blank because the writer separates sections. Each `[requires]` takes a header and a blank line (11 in 13 manifests).

**P6. One extension for every kind.** `examples/hot-counter/` holds `counter.luna` (a manifest), `docs/counter.luna` (docs), `api/counter.v1.luna` and `api/counter.v1.lock.luna`; the kind is known only after parsing the first header (R1). No editor schema applies: `docs.schema.json` describes the JSON form only.

**P7. Sigils and hidden spelling rules.** `@path#id:part`, `&name`, `#rrggbb`, `-key`, `base64"…"` and `"""`; the demo scene repeats `@cube.lvgm#14xjzccnr6` 30 times and `@sphere.lvgm#kna1gt9a62` 28 (63 references to 3 assets). `.` is a word character (`luna-format/src/value.rs:348-375`), so the component in `example.counter_js::Counter.value` ends at the first `.` after `::` (`luna-scene/src/text.rs:641-645`); a bare `Camera` adds a component while `shape = {…}`, a key without a dot, sets a blob; a word may be an enum, a symbol, a module or an id.

**P8. Positions stop at the line.** Values carry no spans (`luna-format/src/value.rs:213-249`), and the serde bridge gives every element of a list or map the span of its line (`luna-format/src/de.rs:251-282`, `:328-345`), so an error in the twelfth record of a broken-out `fields = [` list points at its first line; a syntax error stops the parse.

**P9. Values that read as noise** (not syntax; any text format inherits them unless descriptors offer other spellings): `Material.roughness = 0.67499995` (5 times), rotations as raw quaternions (`(-0.47038856, 0.18815543, 0, 0.8621671)`, `examples/fps-and-replay/assets/scene.luna:553`), linear colours as tuples where no hex fits, 58 defaults of `3.4028235e38` (the largest `f32`) in contracts.

**The five worst**, by bytes affected and by how often agents write them: P1 (the largest kind and 110 of 115 commits), P2 (three-quarters of every API file, mostly unchecked, and duplicated prose), P3 (a third of scene text, a third of contract text), P4 (meaning moves when sections move), P5 (two syntaxes for one thing, placement decided outside the file).

---

## 6. What could move into code

Map #396 compiles TypeScript modules to Rust; its grilling (#400) settled that a module is one manifest and one crate (decision 7) and that TypeScript declarations are generated at build time from contract files (decision 5).

| Kind | Already in another form | Into code? | What constrains it |
|---|---|---|---|
| `api` description | Rust types registered as components define the layouts the text repeats; TypeScript declarations are generated from it (`luna-script/src/dts.rs:136-151`); the JSON form serves C and hot modules (`luna-app/src/hot/mod.rs:562-575`) | Yes (derived): entries declared as typed functions over records in Rust or TypeScript, sizes and offsets computed, the description generated | the host needs a description at run time for hot, linked and script modules and C; entry order is the id; the append-only check needs a committed snapshot |
| `api` lock | a copy of the description | becomes a generated snapshot, like `abi.lock.json` | committed and diffable |
| `module` | 20 static modules (16 engine, 4 example) build theirs in Rust (`luna-physics-module/src/lib.rs:2043-2050`); C passes JSON; a script manifest repeats the names its TypeScript registers (`examples/fps-and-replay/assets/modules/counter/counter.luna:5-10` against `counter.ts:13-16` beside it) | Partly: contract lists and provided tables can come from declarations; `requires`, grants and limits are policy | read before any module code runs (`luna-app/src/module.rs:165-166`), found by scanning `module_dirs`, shipped in packs and parsed in the browser; a manifest in TypeScript needs reading without running |
| `contract` | generated from registered descriptors | Needs no hand-written form: under #396 it feeds generated declarations and could be emitted as them, plus a machine form for offline checks | offline checks need defaults and hints; today written by the running engine at module load |
| `docs` | `fields`, `params`, `returns`, capability summaries and API `details` copy code; `tools/docs_draft.py` already drafts them from Rust doc comments, descriptors and API files | The code-derived half could be generated from doc comments; operations, details and examples stay data | docs load per module and are served without the code; examples run as tests |
| `project`, `package` | `luna::Linked` lists a game's static modules in Rust; #396 decision 7 puts each module's form per build in `project.luna` | No (derived): read by `luna-asset`, by packaged builds (`Project::from_pack`) and in the browser | – |
| `scene`, data kinds, `import`, `preset` | Registry data | No: saved from the Registry by tools, round-tripped with comments, read in the browser | – |
| `index` | an internal cache | any machine form | – |

---

## 7. Not confirmed

- **Runtime agents writing `.luna`.** No session logs are in the repository; capability descriptions and doc examples are the only evidence, and the examples favour building in `script.eval` and saving with `scene.save`.
- **Tokens.** Characters were counted, not tokens of any model's tokenizer.
- **Generated kinds at HEAD.** The cache measured was written by local runs on 2026-11-09 to 11-13: its `luna-renderer::DirectionalLight` has 3 fields where HEAD has 8 (`luna-renderer/src/lib.rs:138-150`), so contracts at HEAD are larger.
- **Doc fields against descriptors.** Nothing checks field names (only units). Against that stale cache, 235 of 252 component entries list the contract's field names in order and 17 differ; staleness explains at least part, so drift is unconfirmed.
- **`input` and `theme` data kinds** are registered but have no files, so their look is unexamined.
- **The manifest of a mixed module** (Rust and TypeScript in one module) is still open in #401.
- **Speed and web-module size** of any replacement are #408's.
