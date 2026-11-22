# luna's description files in well-known formats: candidates compared on luna's own files

Research ticket #408 of map #406. The human finds the look of luna's `.luna` files ugly and asked for a redesign that need not be a new format ("同时重新设计luna文件，现在的描述形式有点丑陋，不一定需要新建一种格式"), with no compatibility and no regard for the old syntax ("引擎是开发阶段，不需要考虑兼容", "不用考虑旧的luna格式"). luna is an engine for agents, who read and write its files directly and through MCP, so the format must be one they already write well; niche formats are out, as for the script language (map #396).

Question: which existing formats should luna's description files use, one for all kinds or one per kind? How do other engines and tools describe scenes, manifests and docs? How does each candidate read on luna's own files, what does it cost to parse and write a large scene, and what does its parser add to the web module?

Builds on [`assets.md`](assets.md) (INV), whose comparison chose the custom format under constraints the human set on 2026-11-09 (a sectioned `[kind attrs]` format, compact, fast: the demo scene was 15 KB against 48 KB of JSON and parsed in 84 µs against 142 µs); its numbers are cited, not repeated. What changed: the human's priority is now how the files read and how well agents know the format, and the old syntax is no constraint. Sibling #407 ([`luna-files-inventory.md`](luna-files-inventory.md), INVENTORY) lists every kind, its readers and what reads badly; this document takes its requirements as given and uses luna's files only as material for rewrites. Map #396 settled TypeScript for scripts, compiled to Rust (grilling #400), which matters for module-level descriptions (§3.6).

Notes: researched 2026-11-14. Measurements (§5) were taken on an **Intel Core i5-14490F** (6 P-cores and 4 E-cores, 16 threads), Linux 7.0, rustc 1.99.1, every process pinned to one P-core (`taskset -c 2`); a cell is the minimum of 15 runs after 3 warm-ups, and medians were within 3%. The benchmark was a throwaway crate built offline from the crates in the local cargo cache; what the cache lacked could not be measured (§5.5). Sources are primary: specifications, official documentation, papers, crates.io and RustSec records, and crate sources at the versions named; web pages were read on 2026-11-14. "Derived" marks a conclusion drawn from cited facts or measurements; "unconfirmed" marks a claim no primary source confirmed.

---

## TL;DR

- **Three well-known formats by role, no new one** (derived, §6). **TOML** for every hand-written data file: the project, packages, module manifests, import descriptions and presets, scenes, prefabs and data assets. **Markdown with front matter** for docs, the form agents already get docs in through MCP. **JSON** for generated files (API locks, contracts, the index) and on the wire (MCP, `script.eval`, packs), as the same data model the TOML files spell. Contracts, API descriptions and the reference half of docs come from declarations in code (TypeScript `component()` and `api()`, Rust `component!` with `///`), which already hold what those files repeat.
- **Agents' evidence ranks JSON first, YAML second, TOML third.** The Stack v1 holds 252.9 GB of JSON, 77.6 of Markdown, 17.3 of YAML and 0.55 of TOML (compressed parquet bytes, summed for this document from the dataset's listing). On StructEval's text-to-format tasks GPT-4o scores 99.4 (JSON), 97.7 (YAML) and 90.2 (TOML), GPT-4.1-mini 99.3, 95.3 and 91.3, and open 4–8B models average 8.6 on TOML. StructEval parses TOML with a TOML v0.5 library from 2020 and scores an unparsable file 0, so part of TOML's gap may be the checker (unconfirmed how much). luna's TOML is shallow and Cargo-shaped: one kind table, one array of entity tables, one inline table per component.
- **On luna's files** YAML reads lightest, TOML close behind, JSONC heaviest: the warehouse scene is 37 lines, 19% punctuation and 21 quotes in YAML, 57 lines, 21% and 51 quotes in TOML, 47 lines, 30% and 157 quotes in JSONC (today's `.luna`: 48 lines, 15%, 1). Docs are where formats differ most: Markdown keeps prose and code as written, TOML and YAML need multi-line strings, and JSON puts an example on one 506-character escaped line.
- **YAML collides with luna's references.** Measured with two parsers: `material: &concrete` is an anchor and the field becomes `""` with no error; `@…` and `*` are syntax errors; `version: 1.0` is a float; the valid id `0x1f2e3d4c5b` is an integer; the parsers disagree on `12e4567890`. TOML and JSON reject every such line with its line and column.
- **Round trips.** `toml_edit`, Cargo's own editor, gives back a parsed file byte for byte (checked on every rewrite and on the 1.7 MB scene) and keeps comments through edits; jsonc-parser has a comment-keeping CST for JSONC; of the maintained YAML parsers in Rust, saphyr-parser and yaml-rust2 drop comments in the scanner, and only yaml-edit (0.3.6) claims lossless edits.
- **Speed on a 10,002-entity scene:** today's parser 7.9 ms, writer 1.8 ms; serde_json 6.8 / 2.0–3.7 ms; JSONC 7.9 ms; oxc on the same data as a TypeScript literal 4.9 ms with spans; TOML 20.6 ms with spans (toml), 28.3–36.8 ms (toml_edit, editable) and 9.7–15.8 ms to write; YAML 40.6–51.6 / 10.7–24.5 ms with the only (unmaintained) YAML crates in the cache. Every candidate loads a large level in development in well under 0.1 s; packs stay binary.
- **Web module.** A TOML parser and writer adds 241–273 KB to a wasm32 module with luna's release profile, 161–177 KB (69–73 KB gzipped) with opt-level `s` and LTO; YAML 182–289 and 134–204 KB; serde_json and oxc are already in luna's 30.7 MB demo module. If packs carry the JSON model, the browser parses no TOML at all (derived).
- **Engines** (§3.7): Unity (a YAML subset), O3DE and Flax (JSON) and Unreal's experimental text assets (JSON) use well-known formats but write them for tools, with GUIDs, `m_` fields and JSON Patch paths; Unity says not to edit its YAML by hand. Godot's TOML-inspired format, Bevy's BSN (its `.bsn` file loader not yet released), Defold's protobuf text with escaped nested objects and Unreal's T3D are their own. None keeps comments through a save. USD's composition (`over`, references, variants, deactivation) is the closest model to luna's, in a syntax agents rarely see.

---

## 1. What the files must express

INVENTORY §4 lists twenty requirements; the ones that separate formats are:

| Need | Requirement on a format |
|---|---|
| Kinds | 140 tracked files: 34 module docs (69% of the bytes), 34 API descriptions and 34 locks (25%), 13 manifests, 10 import descriptions, 7 scenes, 3 materials, 2 projects, 2 packages, 1 preset; generated contracts and an index under `.luna-cache/` (INVENTORY §1). The kind must be readable from the head of a file |
| Ids and references | 10-character Crockford ids that must stay strings (`7n6g68cgg2`, also `0x1f2e3d4c5b`); a reference by path and id, optionally to a part (`@models/ship.gltf#w84e430t70:textures/hull_albedo`); a local one by name path (`&crate_2/lid`); the empty reference |
| Entity trees | ordered siblings, components with partial fields, blobs through codecs (`shape = {kind = box, …}`), names |
| Composition | instances (`from`), part overrides, added children, removed components and parts, `use` replacements, variants (design §6) |
| Typing | values typed by component descriptors: vectors, colours, enum names, flags, units; defaults left out; `f32` exact |
| Feature tags | overrides by tag on five kinds (`[when web]`) |
| Canonical writing | one writer for every save, same bytes for the same data; comments kept on the section and key they belong to; clean diffs |
| Diagnostics | `path:line:col: message` for syntax and for every descriptor error |
| Agents | entity files and import descriptions as text through `asset.get`/`save`/`check` and `scene.load`/`save`; docs as Markdown and API tables as TypeScript through MCP and `script.describe`; JSON everywhere on the wire |
| Platforms | native and wasm32; the browser parses pack text entries and `scene.load` text |

Hand-written: docs, API descriptions (and their copied locks), manifests, the project, packages, import descriptions, presets, scenes and materials; tools also write entity files, new import descriptions and `use` entries. Generated: contracts and the index (INVENTORY TL;DR).

## 2. Agents' familiarity: the evidence

| Evidence | JSON | YAML | TOML | Markdown | Source |
|---|---|---|---|---|---|
| The Stack v1, compressed parquet bytes per language (summed for this document from the dataset's listing) | 252.86 GB (17.7%) | 17.32 GB (1.21%) | 0.551 GB (0.039%) | 77.57 GB (5.43%) | [HF listing](https://huggingface.co/datasets/bigcode/the-stack); JSON5 0.029 GB; Rust 7.32 GB for scale |
| StarCoder training mix (Table 2) | 17.0M files after dedup, 4.75M (5.62 GB) after filters, re-weighed to 1 GB | 5.28M, 4.00M (3.76 GB), re-weighed to 1 GB | not in the paper | 21.0M files, 75.25 GB, 9.77% of the mix | [arXiv 2305.06161](https://arxiv.org/abs/2305.06161) |
| The Stack v2 / StarCoder2 | subsampled to 8 GB, files over 512 lines removed | same | listed as a configuration language beside `Cargo.toml`, `package.json`, `tsconfig.json`, `docker-compose.yaml` | 281.04 GB, 82.78M files | [arXiv 2402.19173](https://arxiv.org/abs/2402.19173) |
| StructEval text→format, GPT-4o / GPT-4.1-mini / GPT-4o-mini / o1-mini / Gemini-1.5-pro / Gemini-2.0-flash | 99.36 / 99.26 / 97.88 / 92.56 / 94.06 / 48.88 | 97.68 / 95.26 / 96.84 / 88.28 / 97.58 / 91.44 | 90.22 / 91.34 / 29.56 / 89.40 / 75.38 / 78.78; six open 4–8B models average 8.58 | text→Markdown 93.02 (GPT-4o) | [arXiv 2505.20139](https://arxiv.org/abs/2505.20139) Table 8, TMLR 01/2026 |
| crates.io downloads, all time | serde_json 1.61 B; json5 92 M; jsonc-parser 13 M | serde_yaml 472 M; yaml-rust 205 M; yaml-rust2 75 M | toml 1.14 B; toml_edit 1.03 B | pulldown-cmark 208 M | crates.io API, 2026-11-14 |
| npm downloads, week of 2026-11-07 | json5 318 M; jsonc-parser 107 M | js-yaml 390 M; yaml 316 M | smol-toml 67 M; toml 42 M | – | api.npmjs.org |
| SchemaStore schemas by file pattern (of 1,596; counted for this document) | 643 (+30 JSONC, 8 JSON5) | 798 | 133 | – | [catalog](https://www.schemastore.org/api/json/catalog.json) |

How to read them:

- **StructEval** scores 0.2 × syntax validity + 0.8 × the share of expected key paths found, 50 examples per task, and gives no explanation of the TOML failures. Its checker parses TOML with the PyPI `toml` package (`structeval/eval_engine/eval_utils.py:59-61` at `13033f28`), version 0.10.2 of 2020-11-01, which implements TOML v0.5.0 ([PyPI](https://pypi.org/project/toml/)), and an unparsable file scores 0 (`main.py:91-96`). Output that is valid TOML 1.0 or 1.1 but not v0.5 (mixed-type arrays, multi-line inline tables) therefore counts as a failure; how much of the gap that explains is unconfirmed. YAML is parsed with PyYAML's `safe_load` (YAML 1.1).
- **Other studies** measure other things. "Let Me Speak Freely?" ([arXiv 2408.02442](https://arxiv.org/abs/2408.02442)) shows format constraints changing reasoning scores (Claude-3-Haiku produced unparsable YAML in 86.66% of DDXPlus answers). He et al. ([arXiv 2411.10541](https://arxiv.org/abs/2411.10541)) show prompt formats moving scores by up to 40%. Aider ([2024-08-14](https://aider.chat/2024/08/14/code-in-json.html), not peer-reviewed) found every model wrote worse code inside JSON than in Markdown (claude-3.5-sonnet 54.1 against 60.5; DeepSeek 25 syntax errors against 0), which bears on code examples in docs. improvingagents.com ([2025-10-14](https://www.improvingagents.com/blog/best-nested-data-format), not peer-reviewed) found small models reading nested YAML best (GPT-5 Nano 62.1% against 50.3% for JSON) and Markdown 34–38% fewer tokens than JSON.
- **Derived.** JSON is the format models are trained and measured hardest on; YAML is close; TOML has a small share of training bytes (its files are small: `Cargo.toml`, `pyproject.toml`) and the weakest benchmark numbers, worst for small models. Frontier models score about 90 on StructEval's TOML tasks against 95–99 for YAML and JSON, and a parser that names the line and column turns a syntax failure into one more round trip (§5.3). Markdown is the form agents read and write their own instructions in (`AGENTS.md`, `SKILL.md`, §3.4).

## 3. The candidates

### 3.1 TOML

[TOML 1.1.0](https://toml.io/en/v1.1.0) (2025-12-18; 1.0.0 was 2021-01-11): `[table]` headers, `key = value` lines, `[[array]]` tables, `#` comments. 1.1 "allow[s] newlines and trailing commas in inline tables" and adds `\e` and `\xHH` escapes and optional seconds ([CHANGELOG](https://github.com/toml-lang/toml/blob/main/CHANGELOG.md)).

- **Agents.** §2: the weakest evidence of the three data formats, with a TOML v0.5 checker behind the worst numbers. The shape luna needs is the shape of `Cargo.toml` and `pyproject.toml`.
- **Reads** like today's files without the custom parts: sections and `key = value` lines, a component per line as an inline table (`Transform = { translation = [0, 0.5, 0] }`), so the `Component.` prefix that is 29.5% of today's scene text (INVENTORY P3) is written once per component. Costs: a `[[entity]]` header and a `name = "…"` line per entity; quotes on every string and on keys holding dots, `::` or `/` (`[singleton."luna.script"]`, `"luna-scene::Transform" = {…}`).
- **Expresses** everything in §1 with three conventions (§4.0): there is no null, so the empty reference and removal need a spelling; table order is not significant in the spec, so ordered siblings are an array of tables; a component is written either as one inline table or as dotted lines, never both (an inline table cannot be extended: §5.3).
- **Comments and round trips.** `toml_edit`'s `DocumentMut` keeps "comments, spaces and relative order" but not "order of dotted keys" or a missing trailing newline ([docs.rs](https://docs.rs/toml_edit)); it is the library `cargo add` edits manifests with. Measured: every rewrite of §4 and the 1.7 MB scene come back byte for byte (§5.1). A save from the Registry can reuse a file's comments by key, as luna does today, with comments available as each item's decor.
- **Diffs.** Line-oriented: one entity per block, one component per line.
- **Schemas and editors.** [Taplo](https://taplo.tamasfe.dev/) (0.10.0, 2025-05-23; JSON Schema draft 4, `#:schema` directive) and [Tombi](https://tombi-toml.github.io/tombi/) (1.11.2, 2026-11-10; drafts 7 to 2020-12, the same directive; TOML 1.0 by default, 1.1 opt-in). Every TOML rewrite of §4 is also valid TOML 1.0 (checked with toml 0.8.23), so a writer that emits 1.0 serves 1.0-only tools while the reader takes 1.1.
- **Diagnostics.** `toml::de::DeTable` and `toml_edit::Document` keep a span on every key and value; errors print "TOML parse error at line L, column C" with the line and a caret (§5.3). Today's values carry no spans (INVENTORY P8).
- **Crates.** toml 1.2.1 and toml_edit 0.25.19 (both 2026-11-06, the toml-rs team), over a billion downloads each; serde on both.

### 3.2 YAML

[YAML 1.2.2](https://yaml.org/spec/1.2.2/) (2021-10-01, "no normative changes" from 1.2): indentation, flow `{}`/`[]` collections, `#` comments, anchors `&a`, aliases `*a`, tags `!t`. 1.2's core schema dropped 1.1's `yes`/`on`/`off` booleans, base-60 numbers and `0`-prefixed octal; whether a parser applies it is up to the parser (serde-saphyr reads 1.1 booleans unless `strict_booleans` is set).

- **Agents.** §2: second to JSON on every measure; the format of Kubernetes, GitHub Actions, docker-compose and Unity scenes.
- **Reads** lightest of the candidates: no quotes on most strings, no headers, 37 lines for the warehouse against TOML's 57.
- **Expresses** everything, null included, but luna's reference sigils are YAML indicators: `&` starts an anchor, `*` an alias, and `@` is reserved, so every reference must be quoted, and an unquoted `&name` is not an error but an empty value (measured, §5.3). Plain scalars are typed by their look: `1.0` is a float, `0x…` an integer, and ids made of Crockford characters can look like either; strings with `: ` must be quoted.
- **Comments and round trips.** saphyr-parser 0.3.4 and yaml-rust2 0.13.0 discard comments in the scanner; granit-parser (under serde-saphyr 2.1.1) emits comment events with "best-effort" placement, and serde-saphyr's `Commented<T>` keeps one comment on values of that type; yaml-edit 0.3.6 (rowan-based, no serde) claims to keep "all whitespace, comments, and original formatting" (unconfirmed beyond its README).
- **Schemas and editors.** Red Hat's [yaml-language-server](https://github.com/redhat-developer/yaml-language-server) (2.0.0, 2026-10-16): JSON Schema drafts 4 to 2020-12, a `# yaml-language-server: $schema=` modeline, SchemaStore on by default.
- **Crates.** In flux: serde_yaml was declared "no longer maintained" and archived in 2024 (0.9.34+deprecated); yaml-rust is unmaintained (RUSTSEC-2024-0320); serde_yml is a deprecated shim with an unsoundness advisory (RUSTSEC-2025-0068); the maintained line is saphyr 0.3.4 (2026-11-11, YAML 1.2, passes the YAML test suite, serde support "soon"), yaml-rust2 (basic maintenance) and serde-saphyr 2.1.1. Only the old serde_yaml 0.8 and yaml-rust 0.4 were in the cache to measure.

### 3.3 JSON, JSONC, JSON5

[RFC 8259](https://www.rfc-editor.org/rfc/rfc8259) JSON has no comments. **JSONC** is VS Code's "JSON with Comments" (`//`, `/* */`; trailing commas accepted with a warning, [docs](https://code.visualstudio.com/docs/languages/json)), the format of `tsconfig.json` and editor settings; its only written spec, [jsonc.org](https://jsonc.org), is a community draft. **JSON5** 1.0.0 (March 2018, [spec](https://spec.json5.org/)) adds unquoted keys, single quotes, multi-line strings, hex, `Infinity` and `NaN`: ECMAScript object-literal syntax.

- **Agents.** The strongest evidence (§2); JSON is also what every tool call and MCP message is.
- **Reads** heaviest: the warehouse has 157 quotes in JSONC, 51 in JSON5. No multi-line strings in JSON or JSONC, so docs and code examples become escaped one-liners (§4.6).
- **Expresses** everything, null included; no sigil or typing traps.
- **Comments and round trips.** serde_json is strict by design. serde_json_lenient 0.2.4 (Google) takes comments and trailing commas and drops the comments. jsonc-parser 0.34.0 (dprint) takes every extension and its `cst` feature edits a document with comments kept (its doc example runs as a test); its AST carries byte ranges. The json5 crate (1.3.7) keeps neither comments nor value positions. oxc, already in luna, parses the JSON5 spelling as a TypeScript literal with spans and comments (§5.1).
- **Schemas and editors.** JSON Schema 2020-12 is the common schema language of every candidate; VS Code validates JSON and JSONC against drafts 4 to 7 (2019-09 and 2020-12 limited); its JSON page covers JSON and JSONC only (JSON5 support through extensions unconfirmed).
- **Already in luna.** serde_json is a dependency of 17 workspace crates and of the web module; C callers pass manifests and API descriptions as JSON (`luna-app/src/api.rs:116-131`).

### 3.4 Markdown with front matter

[CommonMark](https://spec.commonmark.org/0.31.2/) 0.31.2 (2024-01-28). Front matter is a convention, not CommonMark: YAML between `---` lines ([Jekyll](https://jekyllrb.com/docs/front-matter/)), or TOML between `+++` and JSON ([Hugo](https://gohugo.io/content-management/front-matter/)). Agents' own files are Markdown: `AGENTS.md` ("just standard Markdown", [agents.md](https://agents.md)), Agent Skills' `SKILL.md` (YAML front matter with a required `name` and a `description` of up to 1,024 characters, then Markdown, [docs](https://platform.claude.com/docs/en/agents-and-tools/agent-skills/overview)), [llms.txt](https://llmstxt.org).

- **Fit.** For docs only. A `DocEntry`'s `details` is already Markdown (`luna-app/src/docs.rs:27-29`), and MCP's doc tools already hand agents Markdown (INVENTORY TL;DR). Prose and code stay as written: no quoting levels (INVENTORY P1), code in fences whose info string is the example's `lang`.
- **Structure.** Front matter holds what tools query (id, summary, keywords, refs); the body is the goal, the steps as an ordered list and examples as fenced blocks. That is the shape of an Agent Skill, one operation per file. Of the 714 entries in today's 34 doc files, 27 are operations; the other 687 (272 components, 143 C functions, 132 API entries, 80 capabilities, 32 host functions, 16 channels, 12 singletons) are mostly fields and types that code declares (INVENTORY §6), so they are generated from declarations rather than written as Markdown (§3.6).
- **Crates.** pulldown-cmark 0.13.6 (2026-10-30) reports `---` and `+++` metadata blocks as events without parsing them; comrak 0.59.0 writes Markdown back; markdown-rs 1.0.0 parses only. None was in the cache to measure.

### 3.5 Scene formats: glTF and USD

- **glTF 2.0** ([2.0.1](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html), 2021-10-11) is JSON or the binary GLB. "Entities of a glTF asset are referenced by their indices in corresponding arrays", the hierarchy is node `children` indices, and only buffers and images point to other files (`uri`). One glTF cannot instance another or override it; the unratified 2.1 draft adds `externalAssets`, whose roots become children of the referencing node, with file `aliases` as the only override (`specification/2.1/Specification.adoc` on `draft-2.1` at `8ba7786`). It is the interchange format luna imports (design §8). As an authoring format, index references shift with every insertion, nothing names an entity, and there is no composition: out.
- **OpenUSD `.usda`** has the composition closest to luna's: `def`, `over` (the weakest specifier, an override) and `class`; `references = @./planet.usda@</Planet>` (a file and a path inside it, like `@path#id:part`); `inherits`, `specializes`, `variantSets` and payloads; list edits with `prepend`, `append` and `delete`. A child of a referenced prim cannot be deleted from a stronger layer, only deactivated with `active = false` ([glossary](https://openusd.org/release/glossary.html), [FAQ](https://openusd.org/release/usdfaq.html)). Comments (`#`, `//`, `/* */`) are dropped by the parser (`pxr/usd/sdf/textFileFormatParser.h:210-228` at `ee47c67`), and there is "no such utility" to merge. USD names prims by namespace paths and has "No GUIDs", paying "namespace fix-up" on renames for readable text, the opposite of luna's ids. The AOUSD Core Specification 1.0 is ratified (date unconfirmed). A model for luna's overrides, variants and deactivation, but a syntax from film pipelines with no measured training share and no Rust parser in the cache: out as the file format.

### 3.6 Declarations in code: TypeScript and Rust

Three kinds repeat what code already says (INVENTORY P2, §6): API descriptions spell byte layouts by hand (74% of their lines; offsets the script runtime computes anyway, `luna-script/src/runtime/luna.js:94-108`), locks copy descriptions, and docs copy doc comments and field lists (the docs summary of `Health`, "Health of a damageable entity; never below zero.", is the `///` line on its `component!` declaration, `examples/gameplay/src/lib.rs:31-34`).

- **API tables.** Declared beside the code that provides them, layouts computed, the description generated (JSON for C, hot modules and agents; TypeScript declarations for scripts), the lock a generated snapshot like `abi.lock.json`. §4.5 shows a TypeScript declaration (15 lines against 18–24 for the data formats). In Rust the same is a table declaration over `#[repr(C)]` records with `///` docs (a sketch; no such macro exists yet).
- **Contracts** are generated already; under #396 they feed generated declarations (decision 5 of #400).
- **Manifests.** The contract lists and provided tables follow from the code; `requires`, grants, limits and determinism are policy that the host reads before any module code runs (`luna-app/src/module.rs:165-166`), for Rust, C and TypeScript modules alike. A TypeScript literal (`export default {…} satisfies Module`, §4.2) would have to be read without running, a literal-only subset of TypeScript that agents cannot tell apart from code. A language-neutral data file serves all module languages (derived).
- **What stays data** (INVENTORY §6): scenes, data assets, import descriptions, presets, the project and packages, which tools save from the Registry and the browser reads.

### 3.7 Engines' own formats, for contrast

Commits read: godot `960f4db`, godot-docs `c5b3485`, bevy `7ea4827`, defold `2b0e9ed` and its doc `72bbfd5`, o3de `32d6edd` and o3de.org `9486d79`, flax `533d933`, Unreal Engine `release` `f45729c` (5.8.4).

| Engine | Format | References | Instances, overrides, removal | Comments | Stated reason |
|---|---|---|---|---|---|
| Godot 4 `.tscn`, `.tres` | its own sections and `key = value` lines, typed constructors (`Vector3(…)`, `Color(…)`), defaults left out; the implementation is the reference ([tscn](https://docs.godotengine.org/en/stable/engine_details/file_formats/tscn.html)) | `ext_resource` with uid, `res://` path and a file-local id, used as `ExtResource("1_7bt6s")`; `SubResource(…)`, `NodePath(…)`; nodes by `parent="Arm/Hand"` and, since 4.6, `unique_id` | `instance=ExtResource(…)` plus the differing properties, `[editable path=…]`; no removal (the editor refuses: "Can't operate on nodes from a foreign scene!") | `;`, "discarded when saving" | "a new text file format inspired by TOML", replacing XML that "is not friendly to VCS" ([Godot 2.0](https://godotengine.org/article/godot-engine-reaches-2-0-stable/), 2016) |
| Bevy, RON | `DynamicWorld` (was `DynamicScene`): entities keyed by id (`"0v0"`), components by full Rust type path, sorted | asset paths in handles (`Path("…gltf#Scene0")`); parents through `ChildOf` | none | allowed by RON, cannot survive a save | "not human-composable to the level it needs to be" (Cart, [bevy discussion 9538](https://github.com/bevyengine/bevy/discussions/9538)) |
| Bevy, BSN | its own: `#Name`, `Children [ … -- … ]`, `:"inherited.bsn"`; the `bsn!` macro shipped in 0.19 (2026-06-18), the `.bsn` file parser merged 2026-10-15 for 0.21, no loader or writer released | `#Name` within a scope; asset paths as strings | a patch sets only the fields written; one inherited scene, first; no removal syntax | none in the file lexer | "as Rust-ey as possible", the same syntax in files and in code ([bevy PR 23413](https://github.com/bevyengine/bevy/pull/23413); file parser [PR 26043](https://github.com/bevyengine/bevy/pull/26043)) |
| Defold | protobuf text format; an embedded game object is an escaped string in `data:`, its components escaped again | project-absolute paths; string ids within a file | `instance_properties` with string values and a type enum; no removal, no inheritance | `#` in the format; kept on save unconfirmed | "simple plain text formats, optimally structured for Git merges" (`design.md`) |
| Unity | UnityYAML, "a custom subset of the YAML"; one document per object, `--- !u!1 &6` ([format](https://docs.unity.com/en-us/engine/6000.6/manual/working-with-scenes/text-scene-format/format-description)) | `{fileID: 6}` in the file, `{fileID, guid, type}` across files, GUIDs in `.meta` files | `m_Modifications` (a `propertyPath` and a string `value` each), `m_RemovedComponents`, `m_RemovedGameObjects`, added objects; variants are prefab instances | "UnityYAML does not support comments"; "Avoid generating or editing Unity YAML files directly" | text "can be merged more easily than binary files"; UnityYAMLMerge merges semantically |
| Unreal | binary levels (One File Per Actor against lock conflicts); T3D from copy and export (`Begin Actor Class=… Name=… Archetype=…`, `Begin Object`, structs as `(Name=Value,…)`, `EditorExporters.cpp`), grammar undocumented by Epic (unconfirmed); experimental `.utxt`/`.utxtmap` text assets written as JSON, editor-only, without user documentation (unconfirmed) | unconfirmed | unconfirmed | unconfirmed | – |
| O3DE `.prefab` | JSON, sorted keys, defaults left out | alias keys (`Entity_[…]`, `Component_[…]`); assets as `{assetId: {guid, subId}, assetHint}` | nested instances with `Patches` in JSON Patch form (`op`, `path`, `value`), adding and removing components, entities and instances | parsed with RapidJSON's comment flag; lost on save (inferred) | replaced slices with "the well-understood prefab model"; no reason given for JSON |
| Flax | JSON, one flat array, parents before children | GUIDs (32 hex characters) for objects and assets | "modified properties compared with the default object from prefab", `PrefabID`/`PrefabObjectID`, `RemovedObjects` | not accepted by its RapidJSON flags (inferred) | "a lightweight and very standardized format" |

What luna takes from them (derived):

- **Well-known formats in engines are written for tools.** Unity, O3DE, Flax and Unreal's text assets use YAML or JSON with GUIDs, `m_` fields, JSON Patch paths and escaped values, and Unity tells people not to edit its files. The readable formats (Godot's, BSN) are their own, and Godot's was "inspired by TOML". luna's aim, files that people and agents write and read, is Godot's and BSN's aim in a format agents already know (§6).
- **Overrides as the changed fields of a part**, as Godot, Flax and BSN write them, read best; Unity's property-path list and O3DE's JSON Patch are for tools. Removal exists in Unity, O3DE and Flax, not in Godot, Defold or BSN; USD deactivates instead.
- **No engine keeps comments through a save**; luna does (INVENTORY R18), which `toml_edit` makes cheap.

Engines' module manifests use well-known formats: Unreal's `.uplugin` ("Plugin descriptors are in the Json … file format", [plugins](https://dev.epicgames.com/documentation/en-us/unreal-engine/plugins-in-unreal-engine)) and O3DE's `gem.json` (`Gems/Atom/gem.json` at `32d6edd`) are JSON, Godot's `plugin.cfg` is INI-style (INV G36), and a Bevy plugin is a Rust crate described by its `Cargo.toml`.

### 3.8 Out: niche formats

- **RON** (Rust Object Notation; ron 0.12.3, 2026-10-28): Bevy's scene format until BSN; not in The Stack as a language (the extension list maps `.ron` to Markdown), no JSON Schema tooling (a third-party LSP checks against Rust types).
- **KDL** 2.0.0 (2024-12-22; kdl 6.7.1, which round-trips documents): node syntax used by Zellij and niri; no measurable training share; its schema language (1.0.0, 2021) has no validator in kdl-rs.
- **HCL, XML, INI**: no candidate needed them. Godot's INI-like files are luna's current family.

## 4. Side by side on luna's files

Every snippet below parses with the real parsers (TOML with toml 1.1.4 and toml 0.8.23 for TOML 1.0, YAML with serde_yaml 0.8.26 and yaml-rust 0.4.5, JSONC with serde_json_lenient 0.2.4, TypeScript with oxc_parser 0.158.0, front matter with serde_yaml), `toml_edit` gives each TOML file back byte for byte, and the TOML, YAML and JSONC versions of one file hold the same tree (checked in §5.4). Comments are the originals'. References name files with the candidate's extension; file names are §6.2's.

### 4.0 Spelling luna's concepts

One data model for every candidate (derived; the design ticket decides the details):

| Concept | Spelling |
|---|---|
| Kind and header fields | a top-level table named for the kind: `[scene]`, `[material]`, `[import]`, `[preset]`, `[project]`, `[package]`, `[module]`; it holds `id`, `from` and, for entity files, the root's components |
| Entities | an ordered list: `[[entity]]` tables in TOML, `entities:` in YAML and JSON, with `name`, then `parent`, `from`, `use`, `remove`, `removed`, then components and blobs |
| Components | `Transform = { translation = [0, 0.5, 0] }`, or dotted lines `Transform.translation = …` when the inline table would pass 100 characters; `Camera = {}` for all defaults |
| References | strings with today's sigils: `"@cube.lvgm#14xjzccnr6"`, `"@models/ship.gltf#w84e430t70:scene"`, `"&concrete"`, `"&crate_1/lid"`; the empty reference is open (TOML has no null) |
| Composition | an entry named `crate_2/lid` overrides a part; `parent = "crate_1/lid"` adds one; `remove = ["RigidBody"]` takes components off a copy; `removed = true` drops a part; `use = "@…"` replaces one |
| Values | vectors and tuples as arrays; colours as `"#d93326"` or arrays; enum and flag names as strings; numbers in the field's declared unit (unit suffixes such as `"90deg"` are open) |
| Feature tags | a `when.<tag>` table inside the section it overrides: `[importer."luna.render_import.image".when.web]` |
| Comments | `#` in TOML and YAML, `//` in JSONC |

### 4.1 Project (`examples/fps-and-replay/assets/project.luna`)

TOML:

```toml
# The luna demo's project: the modules it runs, its first scene and the settings it starts with.
# The directory holding this file is the project root; asset paths are relative to it.
[project]
name = "Luna demo"
version = "0.1.0"
main_scene = "@scene.toml#4nqfxpn5nv"
modules = [
  "luna.platform", "luna.scene", "luna.assets", "luna.renderer", "luna.resource",
  "luna.render_import", "luna.physics", "luna.physics_hair", "luna.ui", "luna.ui_import",
  "luna.video", "luna.script", "demo",
]
# Native and script modules: each module's manifest is found below these directories.
module_dirs = ["modules"]

# Agents drive the demo, so they may run code in it.
[singleton."luna.script"]
ScriptSettings.eval = 1

# Default import settings for every image in the project.
[importer."luna.render_import.image"]
ImageImport.max_size = 4096

[importer."luna.render_import.image".when.web]
ImageImport.max_size = 2048
```

YAML:

```yaml
# The luna demo's project: the modules it runs, its first scene and the settings it starts with.
# The directory holding this file is the project root; asset paths are relative to it.
project:
  name: Luna demo
  version: 0.1.0
  main_scene: "@scene.yaml#4nqfxpn5nv"
  modules: [luna.platform, luna.scene, luna.assets, luna.renderer, luna.resource,
    luna.render_import, luna.physics, luna.physics_hair, luna.ui, luna.ui_import,
    luna.video, luna.script, demo]
  # Native and script modules: each module's manifest is found below these directories.
  module_dirs: [modules]
singleton:
  # Agents drive the demo, so they may run code in it.
  luna.script:
    ScriptSettings: {eval: 1}
importer:
  # Default import settings for every image in the project.
  luna.render_import.image:
    ImageImport: {max_size: 4096}
    when:
      web: {ImageImport: {max_size: 2048}}
```

JSONC:

```jsonc
// The luna demo's project: the modules it runs, its first scene and the settings it starts with.
// The directory holding this file is the project root; asset paths are relative to it.
{
  "project": {
    "name": "Luna demo",
    "version": "0.1.0",
    "main_scene": "@scene.jsonc#4nqfxpn5nv",
    "modules": [
      "luna.platform", "luna.scene", "luna.assets", "luna.renderer", "luna.resource",
      "luna.render_import", "luna.physics", "luna.physics_hair", "luna.ui", "luna.ui_import",
      "luna.video", "luna.script", "demo"
    ],
    // Native and script modules: each module's manifest is found below these directories.
    "module_dirs": ["modules"]
  },
  "singleton": {
    // Agents drive the demo, so they may run code in it.
    "luna.script": { "ScriptSettings": { "eval": 1 } }
  },
  "importer": {
    // Default import settings for every image in the project.
    "luna.render_import.image": {
      "ImageImport": { "max_size": 4096 },
      "when": { "web": { "ImageImport": { "max_size": 2048 } } }
    }
  }
}
```

### 4.2 Module manifest (`crates/luna-script/examples/turret/turret.luna`)

TOML:

```toml
# The example turret script module's manifest, read before any of its code runs. Its entry
# file is `turret.ts` beside it; the table it provides is described in `api/`.
[module]
name = "game.turret"
version = "0.1.0"
docs = "docs"
provides.apis = { "game.turret.v1" = 0 }
uses.apis = { "luna.physics.query.v1" = 0 }
contract.components = ["game.turret::Turret"]
contract.channels = ["game.turret::Fired"]
# Applied when luna.script sandboxes its script modules.
limits = { fuel_per_frame = 10_000_000, memory_mb = 16 }

[requires]
"luna.scene" = "*"
```

YAML (`"*"` must be quoted: unquoted, it starts an alias):

```yaml
# The example turret script module's manifest, read before any of its code runs. Its entry
# file is `turret.ts` beside it; the table it provides is described in `api/`.
module:
  name: game.turret
  version: 0.1.0
  docs: docs
  provides: {apis: {game.turret.v1: 0}}
  uses: {apis: {luna.physics.query.v1: 0}}
  contract: {components: [game.turret::Turret], channels: [game.turret::Fired]}
  # Applied when luna.script sandboxes its script modules.
  limits: {fuel_per_frame: 10000000, memory_mb: 16}
requires:
  luna.scene: "*"
```

JSONC:

```jsonc
// The example turret script module's manifest, read before any of its code runs. Its entry
// file is `turret.ts` beside it; the table it provides is described in `api/`.
{
  "module": {
    "name": "game.turret",
    "version": "0.1.0",
    "docs": "docs",
    "provides": { "apis": { "game.turret.v1": 0 } },
    "uses": { "apis": { "luna.physics.query.v1": 0 } },
    "contract": { "components": ["game.turret::Turret"], "channels": ["game.turret::Fired"] },
    // Applied when luna.script sandboxes its script modules.
    "limits": { "fuel_per_frame": 10000000, "memory_mb": 16 }
  },
  "requires": { "luna.scene": "*" }
}
```

TypeScript, a literal read without running, with `contract` and `uses` taken from `turret.ts`'s `component()`, `channel()` and `api.use()` calls (a sketch; `Module` is not in `luna.d.ts`):

```ts
// The example turret script module's manifest: a literal that luna reads without running it,
// before any of the module's code loads. `contract` and `uses` come from the `component()`,
// `channel()` and `api.use()` calls in `turret.ts`, so they are not written here.
import type { Module } from "luna";

export default {
  name: "game.turret",
  version: "0.1.0",
  requires: { "luna.scene": "*" },
  provides: { apis: { "game.turret.v1": 0 } },
  // Applied when luna.script sandboxes its script modules.
  limits: { fuel_per_frame: 10_000_000, memory_mb: 16 },
  docs: "docs",
} satisfies Module;
```

### 4.3 Scene with references and overrides (`docs/design/assets-examples/scenes/warehouse.luna`, without the `heavy` instance)

TOML:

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
from = "@prefabs/crate.toml#q5p7tre7gk"
Transform.translation = [-2, 0.5, 0]

# A label added under the first crate's lid.
[[entity]]
name = "label"
parent = "crate_1/lid"
MeshInstance = { mesh = "@cube.lvgm#14xjzccnr6", material = "@materials/red.toml#e4k62kd2pa" }
Transform = { translation = [0, 0.6, 0], scale = [0.3, 0.05, 0.3] }

# Only the lid of this one is painted.
[[entity]]
name = "crate_2"
from = "@prefabs/crate.toml#q5p7tre7gk"
Transform.translation = [0, 0.5, 0]

[[entity]]
name = "crate_2/lid"
MeshInstance.material = "@materials/red_glossy.toml#34ymbsdj8c"

# A prop: no body, and no lid.
[[entity]]
name = "crate_3"
from = "@prefabs/crate.toml#q5p7tre7gk"
remove = ["RigidBody"]
Transform.translation = [2, 0.5, 0]

[[entity]]
name = "crate_3/lid"
removed = true

[[entity]]
name = "ship"
from = "@models/ship.gltf#w84e430t70:scene"
Transform.translation = [0, 0, -20]
```

YAML (every reference quoted):

```yaml
# A warehouse floor with crates and the ship: prefab instances, overrides on their parts,
# removed parts and components, and an entity added inside an instance.
scene:
  id: sjmvgtf2de
  Transform: {}
entities:
  - name: floor
    RigidBody: {shape: "&floor_shape", motion_type: static, layer: 0}
    MeshInstance: {mesh: "@cube.lvgm#14xjzccnr6", material: "&concrete"}
    Transform: {translation: [0, -0.5, 0], scale: [20, 0.5, 30]}
  - name: floor_shape
    shape: {kind: box, half_extents: [20, 0.5, 30]}
  - name: concrete
    Material: {base_color: [0.5, 0.5, 0.48, 1], roughness: 0.95}
  - name: crate_1
    from: "@prefabs/crate.yaml#q5p7tre7gk"
    Transform: {translation: [-2, 0.5, 0]}
  # A label added under the first crate's lid.
  - name: label
    parent: crate_1/lid
    MeshInstance: {mesh: "@cube.lvgm#14xjzccnr6", material: "@materials/red.yaml#e4k62kd2pa"}
    Transform: {translation: [0, 0.6, 0], scale: [0.3, 0.05, 0.3]}
  # Only the lid of this one is painted.
  - name: crate_2
    from: "@prefabs/crate.yaml#q5p7tre7gk"
    Transform: {translation: [0, 0.5, 0]}
  - name: crate_2/lid
    MeshInstance: {material: "@materials/red_glossy.yaml#34ymbsdj8c"}
  # A prop: no body, and no lid.
  - name: crate_3
    from: "@prefabs/crate.yaml#q5p7tre7gk"
    remove: [RigidBody]
    Transform: {translation: [2, 0.5, 0]}
  - {name: crate_3/lid, removed: true}
  - name: ship
    from: "@models/ship.gltf#w84e430t70:scene"
    Transform: {translation: [0, 0, -20]}
```

JSONC (JSON5 would drop the quotes on keys: 1,721 bytes, 24% punctuation, 51 quotes):

```jsonc
// A warehouse floor with crates and the ship: prefab instances, overrides on their parts,
// removed parts and components, and an entity added inside an instance.
{
  "scene": { "id": "sjmvgtf2de", "Transform": {} },
  "entities": [
    {
      "name": "floor",
      "RigidBody": { "shape": "&floor_shape", "motion_type": "static", "layer": 0 },
      "MeshInstance": { "mesh": "@cube.lvgm#14xjzccnr6", "material": "&concrete" },
      "Transform": { "translation": [0, -0.5, 0], "scale": [20, 0.5, 30] }
    },
    { "name": "floor_shape", "shape": { "kind": "box", "half_extents": [20, 0.5, 30] } },
    { "name": "concrete", "Material": { "base_color": [0.5, 0.5, 0.48, 1], "roughness": 0.95 } },
    {
      "name": "crate_1",
      "from": "@prefabs/crate.jsonc#q5p7tre7gk",
      "Transform": { "translation": [-2, 0.5, 0] }
    },
    // A label added under the first crate's lid.
    {
      "name": "label",
      "parent": "crate_1/lid",
      "MeshInstance": { "mesh": "@cube.lvgm#14xjzccnr6", "material": "@materials/red.jsonc#e4k62kd2pa" },
      "Transform": { "translation": [0, 0.6, 0], "scale": [0.3, 0.05, 0.3] }
    },
    // Only the lid of this one is painted.
    {
      "name": "crate_2",
      "from": "@prefabs/crate.jsonc#q5p7tre7gk",
      "Transform": { "translation": [0, 0.5, 0] }
    },
    { "name": "crate_2/lid", "MeshInstance": { "material": "@materials/red_glossy.jsonc#34ymbsdj8c" } },
    // A prop: no body, and no lid.
    {
      "name": "crate_3",
      "from": "@prefabs/crate.jsonc#q5p7tre7gk",
      "remove": ["RigidBody"],
      "Transform": { "translation": [2, 0.5, 0] }
    },
    { "name": "crate_3/lid", "removed": true },
    {
      "name": "ship",
      "from": "@models/ship.gltf#w84e430t70:scene",
      "Transform": { "translation": [0, 0, -20] }
    }
  ]
}
```

### 4.4 Import description (`docs/design/assets-examples/models/ship.gltf.luna`)

TOML:

```toml
# ship.gltf's import description. The importer makes the parts `scene` (the node tree, which
# scenes place with `from`), `meshes/<name>`, `materials/<name>` and `textures/<name>` below
# the asset's root. The entities after the settings change those parts after every import,
# the way a scene changes the parts of an instance, so a re-exported ship keeps them.
[import]
id = "w84e430t70"
importer = "luna.render_import.gltf"
GltfImport.scale = 0.01 # exported in centimetres
GltfImport.cameras = false

[import.when.web]
GltfImport.max_texture_size = 1024

# Tuned by hand since it was extracted: the importer's material is replaced by the file's
# entity, and references to `materials/hull_paint` reach that entity.
[[entity]]
name = "root/materials/hull_paint"
use = "@models/ship_hull_paint.toml#shjzn0f7en"

# The flag uses the project's red paint instead of the material in the file.
[[entity]]
name = "root/materials/flag"
use = "@materials/red.toml#e4k62kd2pa"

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

YAML:

```yaml
# ship.gltf's import description. The importer makes the parts `scene` (the node tree, which
# scenes place with `from`), `meshes/<name>`, `materials/<name>` and `textures/<name>` below
# the asset's root. The entities after the settings change those parts after every import,
# the way a scene changes the parts of an instance, so a re-exported ship keeps them.
import:
  id: w84e430t70
  importer: luna.render_import.gltf
  GltfImport:
    scale: 0.01 # exported in centimetres
    cameras: false
  when:
    web: {GltfImport: {max_texture_size: 1024}}
entities:
  # Tuned by hand since it was extracted: the importer's material is replaced by the file's
  # entity, and references to `materials/hull_paint` reach that entity.
  - name: root/materials/hull_paint
    use: "@models/ship_hull_paint.yaml#shjzn0f7en"
  # The flag uses the project's red paint instead of the material in the file.
  - name: root/materials/flag
    use: "@materials/red.yaml#e4k62kd2pa"
  # The hull gets a static body around the deck.
  - name: root/scene/hull
    RigidBody: {shape: "&hull_shape", motion_type: static, layer: 0}
  - name: hull_shape
    parent: root/scene/hull
    shape: {kind: box, half_extents: [4, 1.5, 12]}
  # Helpers the artist left in the file.
  - {name: root/scene/rigging_helpers, removed: true}
```

JSONC:

```jsonc
// ship.gltf's import description. The importer makes the parts `scene` (the node tree, which
// scenes place with `from`), `meshes/<name>`, `materials/<name>` and `textures/<name>` below
// the asset's root. The entities after the settings change those parts after every import,
// the way a scene changes the parts of an instance, so a re-exported ship keeps them.
{
  "import": {
    "id": "w84e430t70",
    "importer": "luna.render_import.gltf",
    "GltfImport": {
      "scale": 0.01, // exported in centimetres
      "cameras": false
    },
    "when": { "web": { "GltfImport": { "max_texture_size": 1024 } } }
  },
  "entities": [
    // Tuned by hand since it was extracted: the importer's material is replaced by the file's
    // entity, and references to `materials/hull_paint` reach that entity.
    { "name": "root/materials/hull_paint", "use": "@models/ship_hull_paint.jsonc#shjzn0f7en" },
    // The flag uses the project's red paint instead of the material in the file.
    { "name": "root/materials/flag", "use": "@materials/red.jsonc#e4k62kd2pa" },
    // The hull gets a static body around the deck.
    {
      "name": "root/scene/hull",
      "RigidBody": { "shape": "&hull_shape", "motion_type": "static", "layer": 0 }
    },
    {
      "name": "hull_shape",
      "parent": "root/scene/hull",
      "shape": { "kind": "box", "half_extents": [4, 1.5, 12] }
    },
    // Helpers the artist left in the file.
    { "name": "root/scene/rigging_helpers", "removed": true }
  ]
}
```

### 4.5 API description (`crates/luna-script/examples/turret/api/game.turret.v1.luna`, its first entry)

TOML (newlines inside an array are valid even in TOML 1.0):

```toml
[api]
name = "game.turret.v1"
minor = 0

[[function]]
name = "state"
since = 0
thread = "chunk"
doc = "The turret's last target (0 for none), the shots it fired and the seconds until it fires again; `NOT_FOUND` if the entity is not a turret."
status = ["OK", "NOT_FOUND"]
input = { name = "game.turret.v1::TurretRef", size = 8, align = 8, fields = [
  { name = "turret", offset = 0, kind = "entity", count = 1 },
] }
output = { name = "game.turret.v1::TurretState", size = 16, align = 8, fields = [
  { name = "target", offset = 0, kind = "entity", count = 1 },
  { name = "shots", offset = 8, kind = "u32", count = 1 },
  { name = "cooldown", offset = 12, kind = "f32", count = 1 },
] }
```

YAML:

```yaml
api: {name: game.turret.v1, minor: 0}
functions:
  - name: state
    since: 0
    thread: chunk
    doc: >-
      The turret's last target (0 for none), the shots it fired and the seconds until it fires
      again; `NOT_FOUND` if the entity is not a turret.
    status: [OK, NOT_FOUND]
    input:
      name: game.turret.v1::TurretRef
      size: 8
      align: 8
      fields:
        - {name: turret, offset: 0, kind: entity, count: 1}
    output:
      name: game.turret.v1::TurretState
      size: 16
      align: 8
      fields:
        - {name: target, offset: 0, kind: entity, count: 1}
        - {name: shots, offset: 8, kind: u32, count: 1}
        - {name: cooldown, offset: 12, kind: f32, count: 1}
```

JSONC (close to the JSON form `ApiDesc` already gives C callers and agents):

```jsonc
{
  "api": { "name": "game.turret.v1", "minor": 0 },
  "functions": [
    {
      "name": "state",
      "since": 0,
      "thread": "chunk",
      "doc": "The turret's last target (0 for none), the shots it fired and the seconds until it fires again; `NOT_FOUND` if the entity is not a turret.",
      "status": ["OK", "NOT_FOUND"],
      "input": {
        "name": "game.turret.v1::TurretRef", "size": 8, "align": 8,
        "fields": [{ "name": "turret", "offset": 0, "kind": "entity", "count": 1 }]
      },
      "output": {
        "name": "game.turret.v1::TurretState", "size": 16, "align": 8,
        "fields": [
          { "name": "target", "offset": 0, "kind": "entity", "count": 1 },
          { "name": "shots", "offset": 8, "kind": "u32", "count": 1 },
          { "name": "cooldown", "offset": 12, "kind": "f32", "count": 1 }
        ]
      }
    }
  ]
}
```

TypeScript declaration, layouts computed (a sketch: `api()` and `record()` are not in `luna.d.ts`):

```ts
// Sizes, alignments and offsets are computed from the field types, as `component()` does today;
// the lock file records them.
import { api, entity, f32, record, u32 } from "luna";

export const turretV1 = api("game.turret.v1", { minor: 0 }, {
  /**
   * The turret's last target (0 for none), the shots it fired and the seconds until it fires
   * again; `NOT_FOUND` if the entity is not a turret.
   */
  state: {
    since: 0, thread: "chunk", status: ["OK", "NOT_FOUND"],
    input: record("game.turret.v1::TurretRef", { turret: entity }),
    output: record("game.turret.v1::TurretState", { target: entity, shots: u32, cooldown: f32 }),
  },
});
```

### 4.6 Module doc page (`examples/gameplay/docs/combat.luna`: the operation and `Health`)

The example passes the scene to `scene.load` as a JSON object in the data model of §4.0, which every candidate can do; today it is `.luna` text escaped inside JSON inside a text block (INVENTORY P1).

TOML (a literal multi-line string holds the code unescaped; a single-quoted literal holds the step with double quotes):

```toml
# game.combat: damage zones built from a physics sensor, a timer and tags.

[[entry]]
id = "op.combat.damage_zone"
kind = "operation"
summary = "Place a damage zone that hurts damageable entities standing in it each time its timer fires."
keywords = ["damage", "zone", "hazard", "health", "trap", "伤害区域"]
goal = "Entities tagged `combat.damageable` with a `Health` lose health while they stand inside an area, and each hit is recorded."
steps = [
  "Load a scene whose root is a sensor `RigidBody` with a `DamageZone` (damage per hit) and a repeating `luna-logic::Timer` (its period is the hit interval), and a child with the zone's shape blob.",
  'Give each target a `Health`, a body and the `combat.damageable` tag in its `luna-logic::Tags` (the symbol `luna.registry.symbol("combat.damageable")` returns in `script.eval`).',
  "Step the simulation: targets inside lose `damage` health each time the timer fires, and `luna-example-gameplay::HitEvent` records each hit (read it with `luna.registry.events(HitEvent, since)` in `script.eval`).",
]
refs = [
  "luna-example-gameplay::DamageZone", "luna-example-gameplay::Inside", "luna-example-gameplay::Health",
  "luna-example-gameplay::HitEvent", "luna-logic::Timer", "luna-logic::Tags", "scene.load", "physics.step",
]

[[entry.example]]
lang = "invoke"
title = "A 4 x 2 x 4 zone dealing 5 damage every half second"
code = '''
[
  {"id": "scene.load", "args": {"scene": {
    "scene": {"DamageZone": {"damage": 5}, "Timer": {"remaining": 0.5, "period": 0.5, "flags": ["repeat"]},
      "RigidBody": {"shape": "&zone_shape", "motion_type": "static", "layer": 0, "sensor": true}, "Transform": {}},
    "entities": [{"name": "zone_shape", "shape": {"kind": "box", "half_extents": [2, 1, 2]}}]}}},
  {"id": "physics.step", "args": {"steps": 60}}
]
'''

[[entry]]
id = "luna-example-gameplay::Health"
kind = "component"
summary = "Health of a damageable entity; never below zero."
fields = [{ name = "current", type = "f32" }, { name = "max", type = "f32" }]
```

YAML (the third step must be quoted for its `: `):

```yaml
# game.combat: damage zones built from a physics sensor, a timer and tags.
entries:
  - id: op.combat.damage_zone
    kind: operation
    summary: Place a damage zone that hurts damageable entities standing in it each time its timer fires.
    keywords: [damage, zone, hazard, health, trap, 伤害区域]
    goal: Entities tagged `combat.damageable` with a `Health` lose health while they stand inside an area, and each hit is recorded.
    steps:
      - Load a scene whose root is a sensor `RigidBody` with a `DamageZone` (damage per hit) and a repeating `luna-logic::Timer` (its period is the hit interval), and a child with the zone's shape blob.
      - Give each target a `Health`, a body and the `combat.damageable` tag in its `luna-logic::Tags` (the symbol `luna.registry.symbol("combat.damageable")` returns in `script.eval`).
      - "Step the simulation: targets inside lose `damage` health each time the timer fires, and `luna-example-gameplay::HitEvent` records each hit (read it with `luna.registry.events(HitEvent, since)` in `script.eval`)."
    refs: [luna-example-gameplay::DamageZone, luna-example-gameplay::Inside, luna-example-gameplay::Health,
      luna-example-gameplay::HitEvent, luna-logic::Timer, luna-logic::Tags, scene.load, physics.step]
    examples:
      - lang: invoke
        title: A 4 x 2 x 4 zone dealing 5 damage every half second
        code: |
          [
            {"id": "scene.load", "args": {"scene": {
              "scene": {"DamageZone": {"damage": 5}, "Timer": {"remaining": 0.5, "period": 0.5, "flags": ["repeat"]},
                "RigidBody": {"shape": "&zone_shape", "motion_type": "static", "layer": 0, "sensor": true}, "Transform": {}},
              "entities": [{"name": "zone_shape", "shape": {"kind": "box", "half_extents": [2, 1, 2]}}]}}},
            {"id": "physics.step", "args": {"steps": 60}}
          ]
  - id: luna-example-gameplay::Health
    kind: component
    summary: Health of a damageable entity; never below zero.
    fields: [{name: current, type: f32}, {name: max, type: f32}]
```

JSONC (the example's code on one escaped line):

```jsonc
// game.combat: damage zones built from a physics sensor, a timer and tags.
{
  "entries": [
    {
      "id": "op.combat.damage_zone",
      "kind": "operation",
      "summary": "Place a damage zone that hurts damageable entities standing in it each time its timer fires.",
      "keywords": ["damage", "zone", "hazard", "health", "trap", "伤害区域"],
      "goal": "Entities tagged `combat.damageable` with a `Health` lose health while they stand inside an area, and each hit is recorded.",
      "steps": [
        "Load a scene whose root is a sensor `RigidBody` with a `DamageZone` (damage per hit) and a repeating `luna-logic::Timer` (its period is the hit interval), and a child with the zone's shape blob.",
        "Give each target a `Health`, a body and the `combat.damageable` tag in its `luna-logic::Tags` (the symbol `luna.registry.symbol(\"combat.damageable\")` returns in `script.eval`).",
        "Step the simulation: targets inside lose `damage` health each time the timer fires, and `luna-example-gameplay::HitEvent` records each hit (read it with `luna.registry.events(HitEvent, since)` in `script.eval`)."
      ],
      "refs": [
        "luna-example-gameplay::DamageZone", "luna-example-gameplay::Inside", "luna-example-gameplay::Health",
        "luna-example-gameplay::HitEvent", "luna-logic::Timer", "luna-logic::Tags", "scene.load", "physics.step"
      ],
      "examples": [
        {
          "lang": "invoke",
          "title": "A 4 x 2 x 4 zone dealing 5 damage every half second",
          "code": "[\n  {\"id\": \"scene.load\", \"args\": {\"scene\": {\n    \"scene\": {\"DamageZone\": {\"damage\": 5}, \"Timer\": {\"remaining\": 0.5, \"period\": 0.5, \"flags\": [\"repeat\"]},\n      \"RigidBody\": {\"shape\": \"&zone_shape\", \"motion_type\": \"static\", \"layer\": 0, \"sensor\": true}, \"Transform\": {}},\n    \"entities\": [{\"name\": \"zone_shape\", \"shape\": {\"kind\": \"box\", \"half_extents\": [2, 1, 2]}}]}}},\n  {\"id\": \"physics.step\", \"args\": {\"steps\": 60}}\n]\n"
        }
      ]
    },
    {
      "id": "luna-example-gameplay::Health",
      "kind": "component",
      "summary": "Health of a damageable entity; never below zero.",
      "fields": [{ "name": "current", "type": "f32" }, { "name": "max", "type": "f32" }]
    }
  ]
}
```

Markdown, one operation per file in the Agent Skills shape (`docs/damage_zone.md`): the front matter holds what `docs.search` queries, the first paragraph is the goal, the ordered list the steps, each `## Example:` section an example whose fence names its `lang`. `Health` has no Markdown: its summary is the `///` line of its `component!` declaration and its fields are the struct's (§3.6).

````markdown
---
id: op.combat.damage_zone
summary: Place a damage zone that hurts damageable entities standing in it each time its timer fires.
keywords: [damage, zone, hazard, health, trap, 伤害区域]
refs: [luna-example-gameplay::DamageZone, luna-example-gameplay::Inside, luna-example-gameplay::Health,
  luna-example-gameplay::HitEvent, luna-logic::Timer, luna-logic::Tags, scene.load, physics.step]
---

Entities tagged `combat.damageable` with a `Health` lose health while they stand inside an area,
and each hit is recorded.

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
    "scene": {"DamageZone": {"damage": 5}, "Timer": {"remaining": 0.5, "period": 0.5, "flags": ["repeat"]},
      "RigidBody": {"shape": "&zone_shape", "motion_type": "static", "layer": 0, "sensor": true}, "Transform": {}},
    "entities": [{"name": "zone_shape", "shape": {"kind": "box", "half_extents": [2, 1, 2]}}]}}},
  {"id": "physics.step", "args": {"steps": 60}}
]
```
````

### 4.7 What the rewrites show

Bytes, lines, ASCII punctuation as a share of the non-blank characters, and quote characters (today's `.luna` files for the same content in the first column):

| File | Today | TOML | YAML | JSONC | TypeScript | Markdown |
|---|---|---|---|---|---|---|
| Project | 898 B, 34 lines, 12%, 8 | 911, 24, 15%, 42 | 875, 21, 11%, 4 | 1,038, 27, 21%, 72 | – | – |
| Manifest | 567, 14, 16%, 7 | 551, 15, 18%, 19 | 530, 13, 16%, 3 | 630, 15, 26%, 49 | 602, 14, 18%, 16 | – |
| Scene | 1,400, 48, 15%, 1 | 1,546, 57, 21%, 51 | 1,485, 37, 19%, 21 | 1,820, 47, 30%, 157 | JSON5: 1,721, 47, 24%, 51 | – |
| Import | 1,262, 29, 12%, 5 | 1,342, 38, 14%, 31 | 1,306, 28, 12%, 11 | 1,500, 34, 21%, 85 | – | – |
| API entry | 650, 17, 17%, 3 | 688, 18, 24%, 33 | 711, 23, 17%, 1 | 871, 24, 34%, 103 | 652, 15, 19%, 15 | – |
| Doc page | – | 2,015, 36, 22%, 131 | 2,059, 28, 19%, 67 | 2,303, 34, 27%, 167 | – | 1,629, 31, 20%, 65 (without `Health`) |

- TOML and YAML stay within 11% of today's sizes; JSONC grows 11–34%, JSON5 23% on the scene. What differs is the noise: quote characters (TOML 19–51 per file where YAML has 1–21) and punctuation (JSONC 21–34%).
- TOML's extra lines in entity files are `[[entity]]` headers and `name` lines; YAML has the fewest lines everywhere.
- Docs: JSONC puts the example on a 506-character line (the longest of any rewrite); TOML and YAML keep code readable with `'''` and `|`; only Markdown keeps prose as wrapped paragraphs.
- The TypeScript API declaration is the shortest form because it writes no `size`, `align`, `offset` or `count`.

## 5. Measurements

### 5.1 Parse and write a 10,002-entity scene

The scene: per group a material, a ball and a box with references to the material and two shared shapes, and an instance of the crate prefab; one group in four overrides its crate's lid, one in eight removes a component, one in sixteen removes a part; a comment every hundred groups. 2,500 groups give 10,002 entities and 782 part entries. Each format is written in the layout of §4 (one component per line). "Parse" builds the format's document tree; "write" serializes that tree; every parsed tree was checked against the generated scene (numbers as `f32` bits), today's text against its canonical writer, and `toml_edit`'s output against its input.

| Format, crate | File | Parse, ms | Write, ms | Notes |
|---|---|---|---|---|
| today's `.luna`, `luna-format` | 1.56 MB, 56,286 lines | 7.9 | 1.8 | spans per line; canonical |
| JSON, serde_json 1.0.154 | 1.98 MB, 55,954 | 6.8 | 3.7 pretty, 2.0 compact | `Value` has no spans |
| JSONC, serde_json_lenient 0.2.4 | 1.98 MB, 55,979 | 7.9 | 4.7 | comments dropped |
| JSON5 syntax as a TypeScript module, oxc_parser 0.158.0 | 1.89 MB, 55,979 | 4.9 (AST), 7.4 (to a value tree) | 3.8 (oxc_codegen) | spans on every node; codegen kept the comments |
| TOML, toml 1.1.4 | 1.71 MB, 55,977 | 20.6 (`DeTable`, spans), 29.3 (`Table`) | 15.8 | writes `[entity.X]` sub-tables, not the input's layout |
| TOML, toml_edit 0.25.18 | 1.71 MB | 28.3 (`Document`, spans), 36.8 (`DocumentMut`, editable) | 9.7 | lossless: output equals input |
| YAML, serde_yaml 0.8.26 | 1.59 MB, 34,410 | 51.6 | 24.5 | unmaintained line (§3.2) |
| YAML, yaml-rust 0.4.5 | 1.59 MB | 40.6 | 10.7 | unmaintained (RUSTSEC-2024-0320) |

On a 100-entity scene (17 KB as TOML) the same crates take 0.083 ms (today), 0.070 (JSON), 0.086 (JSONC), 0.050 (oxc), 0.193–0.356 (TOML) and 0.414–0.527 ms (YAML) to parse. Today's speed gates (100 µs for the demo scene, 10 ms for 10,000 entities, INVENTORY R20) hold for JSON and oxc; TOML needs about 2.5–3.5× and YAML 5–6.5× the time (derived). The new parse cost sits under the reader that checks descriptors and spawns (257 µs for the demo scene today, design §4.10).

### 5.2 Size in the wasm32 web module

A `cdylib` per crate that parses a document and writes it back, built for `wasm32-unknown-unknown`; deltas over a baseline that formats a string (17.7 KB with the small profile). "release" is luna's profile (opt-level 3, no LTO, unstripped); "small" is opt-level `s`, LTO, one codegen unit, `panic = abort`, stripped.

| Crate | release | small | small, gzip -9 |
|---|---|---|---|
| serde_json | +73 KB | +38 KB | +18 KB |
| serde_json_lenient | +72 | +51 | +28 |
| `luna-format` (today) | +118 | +90 | +44 |
| yaml-rust | +182 | +134 | +53 |
| toml_edit | +241 | +161 | +69 |
| toml | +273 | +177 | +73 |
| serde_yaml | +289 | +204 | +86 |
| oxc_parser with oxc_codegen | +1,100 | +787 | +261 |

The demo's web module built on 2026-11-14 is 30.7 MB (10.5 MB gzipped) and already contains serde_json, oxc (through `luna-script`) and `luna-format`. A TOML parser in the browser would add about 0.6% (derived). The browser reads text only from pack entries and `scene.load` (INVENTORY R20): if the cooker writes the project, manifests and docs into packs in the JSON model and `scene.load` takes the JSON model, the web module needs no TOML parser (derived).

### 5.3 Lines an agent might write, as the parsers read them

| Input | Result |
|---|---|
| YAML `material: &concrete` | `material` is `""` in both serde_yaml 0.8.26 and yaml-rust 0.4.5, no error |
| YAML `mesh: @cube.lvgm#14xjzccnr6` | error at 1:6, "unexpected character: `@'" |
| YAML `requires: {luna.scene: *}` | error at 1:23, while scanning an alias |
| YAML `version: 1.0` | the float 1.0 |
| YAML `id: 0x1f2e3d4c5b` (a valid luna id) | the integer 133919755355 in both |
| YAML `id: 12e4567890` | a string in serde_yaml, a float in yaml-rust |
| YAML `tags: [no, off, on, yes, y, n]` | six strings in both (YAML 1.2 behaviour; PyYAML and other 1.1 parsers read booleans) |
| YAML `summary: Step the simulation: targets…` | error at 1:28, "mapping values are not allowed in this context" |
| TOML `Transform = {…}` then `Transform.scale = …` | error at 2:1, "cannot extend value of type inline table with a dotted key" |
| TOML the same key twice | error at 8:11, "duplicate key" |
| TOML an inline table across lines, with a trailing comma | accepted by toml 1.1.4 (TOML 1.1); "invalid inline table" in toml 0.8.23 (TOML 1.0) |
| TOML `material = none` | error at 1:12 (TOML has no null) |
| TOML `z = -0` | the integer 0: a float field's `-0.0` must be written `-0.0` |
| JSON `{"a": 1,}`, `{"a": 1 // why}` | errors in serde_json; accepted by serde_json_lenient |
| JSON `{a: 1}` | an error in both (JSON5 only) |

### 5.4 Method

A throwaway workspace outside the repository with its own target directory, built with `CARGO_NET_OFFLINE=true` and `--release` from the crates in `~/.cargo/registry/cache` (crates whose archives were cached but missing from the local index, serde_json_lenient, serde_yaml, yaml-rust, linked-hash-map and toml_write, were unpacked from their archives and patched in); `luna-format` was copied from the repository at `ccbca351`. One binary generates the scene in each format, checks each parse, and times each operation with `std::time::Instant` (minimum and median of 15 runs after 3 warm-ups; 50 runs for the 100-entity scene); oxc parses into an arena reset between runs. A second binary parses every snippet of §4 with the parsers named there and compares the TOML, YAML and JSONC trees of each file after mapping `entity`, `function`, `entry`, `example` to their plural and the references' extensions to one. A third runs the lines of §5.3. Size probes are one `cdylib` per crate with `run(ptr, len)` parsing and writing back, built for `wasm32-unknown-unknown` per crate so features do not unify. The workspace and its target directory were deleted afterwards.

### 5.5 Not measured

- **Maintained YAML crates** (saphyr, yaml-rust2, serde-saphyr), **json5**, **jsonc-parser**, **RON**, **KDL**, **USD** and **Markdown** parsers (pulldown-cmark, comrak): not in the local cache. The YAML numbers are the unmaintained serde_yaml 0.8 and yaml-rust 0.4; saphyr descends from yaml-rust, so its speed is probably similar (unconfirmed).
- **JSON with spans**: serde_json's `Value` has none; jsonc-parser's AST has byte ranges but was not measured. oxc (measured) gives spans on the JSON5 spelling.
- **Tokens** per format for a given model's tokenizer; bytes and quote counts stand in.
- **Agents writing luna's own files** in each format: no benchmark exists; §2's studies use other content.
- **toml 1.2.1 and toml_edit 0.25.19** (released 2026-11-06) were not in the cache; 1.1.4 and 0.25.18 were measured.

## 6. Recommendation

### 6.1 Per kind, ranked

| Kind | 1 | 2 | 3 | Why |
|---|---|---|---|---|
| Project, packages | TOML | YAML | JSONC | Settings files edited by people, agents and tools: TOML is the format of `Cargo.toml` and `pyproject.toml`, and `toml_edit` keeps comments when a tool changes one value. YAML reads lighter and has better agent evidence but brings the reference and typing traps (§5.3) and Rust crates in flux |
| Module manifests | TOML, its contract lists generated from declarations | TypeScript literal, for script-only modules | JSON (C passes it today) | Read before any code runs, for Rust, C and TypeScript modules alike, so language-neutral data; `requires`, grants and limits are policy; `[requires]` becomes one table instead of a section per dependency |
| Import descriptions, presets | TOML | YAML | JSONC | Settings plus part entries in the scene's spelling, so the same format as entity files; tools append `use` entries, which `toml_edit` does without touching the rest |
| Scenes, prefabs, data assets | TOML | JSONC (or JSON5) | YAML | One spelling with the files above; component per line; loud errors with spans; lossless edits; 20.6 ms per 10,000 entities with spans. JSONC if the design weighs StructEval's TOML numbers above readability: the strongest evidence, the fastest parsers, no new code in the web module, a comment-keeping CST. YAML last because references fill entity files and every one must be quoted, an unquoted `&name` vanishing without an error |
| Module docs | Markdown, YAML front matter; reference entries generated from declarations | TOML with multi-line strings | YAML with block scalars | Prose and code as written; the shape of `SKILL.md`; what MCP already serves; code in JSON costs models accuracy (Aider). JSON last |
| API descriptions | declarations in TypeScript or Rust, the description generated as JSON | TOML | JSON | Layouts computed instead of hand-written (74% of today's lines); the JSON form already exists for C and agents |
| API locks, contracts, the index (generated) | JSON | TOML | – | Written and read by tools: the fastest parsers and no new code anywhere; contracts become build inputs under #396 |

### 6.2 Together

- **Formats.** TOML for data people write, Markdown for prose, JSON for what tools write and send; one data model under TOML and JSON, so `asset.get` can return either and `asset.save`, `scene.load` and `script.eval` can take JSON objects, which makes doc examples and agents' calls plain JSON instead of text escaped in JSON (derived).
- **Canonical writer.** Emits TOML 1.0 (every rewrite here is 1.0) so that 1.0-only tools work, reads 1.1 so that agents' multi-line inline tables are accepted; edits files through `toml_edit` to keep comments and layout; one inline table per component up to 100 characters, dotted lines beyond.
- **File names.** Options for the design ticket: standard extensions with the kind in the name (`warehouse.scene.toml`, `red.material.toml`, `ship.gltf.toml`, `docs/damage_zone.md`, `game.turret.v1.lock.json`), which editors, GitHub and agents recognise and schemas match by pattern; or a luna extension holding TOML, as Unity's `.prefab` holds YAML and O3DE's `.prefab` JSON, which keeps luna's files apart from `Cargo.toml` at the cost of editor setup. The kind table at the top of a file identifies it either way.
- **Schemas.** One JSON Schema per kind (generated from the Rust schema types and component descriptors), used by Taplo and Tombi for TOML, by VS Code for JSON, and by luna's own checks.
- **Open for the design ticket.** The empty reference and removals in a format without null; unit suffixes; whether `when` tables or a separate override list express feature tags; whether reference sigils stay; whether packs carry the JSON model so the browser parses no TOML.

## 7. Unconfirmed

- How much of TOML's StructEval gap comes from its TOML v0.5 checker.
- The speed of saphyr and the other maintained YAML parsers; yaml-edit's lossless editing beyond its README.
- VS Code JSON5 support through extensions.
- Tokens per format.
- Engines (§3.7): Epic documents neither T3D's grammar nor the `.utxt` text assets; whether Defold keeps comments on save; O3DE's and Flax's comment handling is inferred from their RapidJSON flags; the date of the AOUSD Core Specification 1.0.

## 8. Sources

- Specifications: [TOML 1.1.0](https://toml.io/en/v1.1.0) and its [CHANGELOG](https://github.com/toml-lang/toml/blob/main/CHANGELOG.md), [TOML 1.0.0](https://toml.io/en/v1.0.0); [YAML 1.2.2](https://yaml.org/spec/1.2.2/), YAML 1.1 [bool](https://yaml.org/type/bool.html) and [int](https://yaml.org/type/int.html) types; [RFC 8259](https://www.rfc-editor.org/rfc/rfc8259); [JSON5 1.0.0](https://spec.json5.org/); [jsonc.org](https://jsonc.org) (draft); [CommonMark 0.31.2](https://spec.commonmark.org/0.31.2/); [JSON Schema 2020-12](https://json-schema.org/specification).
- Conventions and tools: VS Code [JSON](https://code.visualstudio.com/docs/languages/json); [Jekyll](https://jekyllrb.com/docs/front-matter/) and [Hugo](https://gohugo.io/content-management/front-matter/) front matter; [Agent Skills](https://platform.claude.com/docs/en/agents-and-tools/agent-skills/overview) and its [specification](https://agentskills.io/specification); [AGENTS.md](https://agents.md); [llms.txt](https://llmstxt.org); [SchemaStore catalog](https://www.schemastore.org/api/json/catalog.json); [Taplo](https://taplo.tamasfe.dev/); [Tombi](https://tombi-toml.github.io/tombi/); [yaml-language-server](https://github.com/redhat-developer/yaml-language-server).
- Crates (versions and dates from `https://crates.io/api/v1/crates/<name>`, advisories from [RustSec](https://rustsec.org)): toml, toml_edit ([docs.rs](https://docs.rs/toml_edit)), serde_json, serde_json_lenient (source of 0.2.4), json5, jsonc-parser, serde_yaml ([README](https://github.com/dtolnay/serde-yaml)), yaml-rust ([RUSTSEC-2024-0320](https://rustsec.org/advisories/RUSTSEC-2024-0320.html)), yaml-rust2, saphyr, saphyr-parser, serde-saphyr, granit-parser, serde_yml ([RUSTSEC-2025-0068](https://rustsec.org/advisories/RUSTSEC-2025-0068.html)), yaml-edit, ron, kdl, pulldown-cmark, comrak, markdown; oxc 0.158.0.
- Papers and studies: D. Kocetkov et al., "The Stack", 2022 ([arXiv 2211.15533](https://arxiv.org/abs/2211.15533)); R. Li et al., "StarCoder", 2023 ([arXiv 2305.06161](https://arxiv.org/abs/2305.06161)); A. Lozhkov et al., "StarCoder 2 and The Stack v2", 2024 ([arXiv 2402.19173](https://arxiv.org/abs/2402.19173)); "StructEval", TMLR 01/2026 ([arXiv 2505.20139](https://arxiv.org/abs/2505.20139); code at [TIGER-AI-Lab/StructEval](https://github.com/TIGER-AI-Lab/StructEval) `13033f28`; [PyPI toml](https://pypi.org/project/toml/)); Z. R. Tam et al., "Let Me Speak Freely?", 2024 ([arXiv 2408.02442](https://arxiv.org/abs/2408.02442)); J. He et al., "Does Prompt Formatting Have Any Impact on LLM Performance?", 2024 ([arXiv 2411.10541](https://arxiv.org/abs/2411.10541)); Aider, ["LLMs are bad at returning code in JSON"](https://aider.chat/2024/08/14/code-in-json.html), 2024; improvingagents.com, ["Which nested data format do LLMs understand best?"](https://www.improvingagents.com/blog/best-nested-data-format), 2025.
- Engines and scene formats: Godot [TSCN format](https://docs.godotengine.org/en/stable/engine_details/file_formats/tscn.html), `scene/resources/resource_format_text.cpp` and `editor/docks/scene_tree_dock.cpp` at `960f4db`, [Godot 2.0](https://godotengine.org/article/godot-engine-reaches-2-0-stable/); Bevy at `7ea4827` (`crates/bevy_bsn`, `crates/bevy_world_serialization`), [PR 23413](https://github.com/bevyengine/bevy/pull/23413), [PR 26043](https://github.com/bevyengine/bevy/pull/26043), [discussion 9538](https://github.com/bevyengine/bevy/discussions/9538); Defold at `2b0e9ed` (`engine/gameobject/proto/gameobject/gameobject_ddf.proto`, the editor's test projects) and its documentation at `72bbfd5` (`design.md`, `physics-shapes.md`); Unity Manual, [text scene format](https://docs.unity.com/en-us/engine/6000.6/manual/working-with-scenes/text-scene-format/format-description) and its UnityYAML and prefab pages, Smart Merge; Unreal Engine `release` at `f45729c` (`EditorExporters.cpp`, `PackagePath.cpp`, `SavePackage2.cpp`, `EditorExperimentalSettings.h`), [One File Per Actor](https://dev.epicgames.com/documentation/en-us/unreal-engine/one-file-per-actor-in-unreal-engine), [plugins](https://dev.epicgames.com/documentation/en-us/unreal-engine/plugins-in-unreal-engine); O3DE at `32d6edd` (`MapSerializer.cpp`, `JsonUtils.cpp`, `Gems/Atom/gem.json`) and o3de.org at `9486d79` (prefab file format, overrides); Flax at `533d933` (`Level.cpp`, `JsonWriter.cpp`, `Actor.cpp`, `SceneObjectsFactory.cpp`) and FlaxDocs; [glTF 2.0.1](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html) and the glTF `draft-2.1` branch at `8ba7786`; OpenUSD [FAQ](https://openusd.org/release/usdfaq.html), [glossary](https://openusd.org/release/glossary.html) and `release` at `ee47c67`.
- luna: [`docs/design/assets.md`](../design/assets.md); [`luna-files-inventory.md`](luna-files-inventory.md); `crates/luna-format`; `crates/luna-app/src/docs.rs`, `api.rs`, `module.rs`; `crates/luna-script/src/runtime/luna.js`; `examples/gameplay/src/lib.rs`; the files rewritten in §4.
