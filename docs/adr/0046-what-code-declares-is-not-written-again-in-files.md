# What code declares is not written again in files

What a declaration in code already says is not written again in a file. A module's code says it by registering components, channels, capabilities and API tables, and a file would only repeat it.

- **API tables are declared in code.** In Rust that is `luna_app::api!` (or `luna_abi::api!` for hot modules) over `component!` or `layout!` records; in TypeScript it is `api()` over `record()`s. Sizes, alignments and offsets are the compiler's or the runtime's. The description that `provide`, C, `luna-tsc`, contract files and the script bindings read is generated JSON. The append-only check compares it with `api/<table>.lock.json`, a snapshot that a test writes on request (`LUNA_UPDATE_LOCKS=1`).
- **Reference docs come from the declarations.** The `///` comments on `component!` structs and their fields, on API entries and on C functions, the text of a `CapabilityDesc`, the `doc` of a host function in `abi.json`, and JSDoc on a script's `component()` and `api()` become the doc entries of components, channels, API entries, capabilities, host and C functions. The first paragraph is the summary. Field types and units come from the descriptor. Operations, which no declaration says, are written in Markdown. The docs store serves enabled modules from their live declarations, modules that are not loaded from their contract files, and the browser from declarations and the pack.
- **A module manifest keeps only what is read before any of the module's code runs and is not said by code.** That is its name, version, ABI, entry file or library, requirements, provided and used API tables, grants, limits, determinism, docs directory and the components it opens to the `gpu` grant. The contract lists (`contract.components`, `channels`, `blobs`), `provides.labels` and `build` leave it, and so does the `Undeclared` load check. What a module registered is recorded by the host as its `owned` data, which `module.list` shows.

We chose this because:

- API layouts are 74% of API description lines, with offsets computed by hand. 27 of the 34 locks are byte copies of their descriptions, kept by hand (`docs/research/luna-files-inventory.md` P2).
- Reference entries copy code today: `Health`'s summary is its `///` line. The units a doc entry wrote had to be checked against the descriptor.
- Each manifest field was checked against its readers. `provides.apis` and `uses.apis` order modules before any load runs, so they stay. The contract lists and labels are read only after the load, or by a test, against what the load registered, so they repeat the code.

## Considered options

- **Keep hand-written descriptions and doc entries, with tests that compare them to the code**: rejected. That is today's arrangement, and the comparisons are the cost it creates.
- **Commit generated descriptions beside the code**: rejected. A generated file in the repository is a second copy that goes stale between runs. Only the lock, which is a release snapshot, is committed.
- **Keep contract lists as policy, a gate on what a load may register**: rejected. Only `testing::check_module` and the load check read them, and ADR 0028 already declined to make a manifest authoritative over static modules' registrations.
- **Doc comments in a separate per-module docs file keyed by id**: rejected. The text would live away from the declaration it describes, which is the drift this decision removes.

## Consequences

- 34 `api/<table>.luna` descriptions, their locks, `api_facade!` and every `provide_api(include_str!(…))` give way to declarations. C modules pass JSON descriptions, as they may already.
- `component!` captures doc comments into `ComponentDesc.doc` and `FieldDesc.doc`. Docs are not layout, so `same_layout` and snapshots ignore them.
- 690 of today's 718 doc entries leave the doc files. `tools/docs_draft.py` and `LUNA_DOCS_DRAFT` go.
- Contract files carry doc entries, so `docs.search` finds components of modules that are not enabled, and its hits say whether a module is enabled.
- A linked hot module turns its `module.toml` into JSON in `build.rs`, so the web module parses no TOML.
- `abi.json` stays hand-written, and so does its lock: it is the input that the host table is generated from.

## Status

Accepted 2026-11-14. Supersedes ADR 0025's hand-written module docs and API descriptions, ADR 0015's machine-readable files written beside the code (the tables, the append-only rule and the lock stay), and the manifest's data contract lists and labels of `docs/design/paradigm.md` §10.1. Design: `docs/design/luna-files.md` §7–§9.

"Reference docs come from the declarations" is superseded by ADR 0048 (2026-11-14) for components, channels, API entries, and host and C functions. Their prose is written in Markdown doc files, one entry per file, and only their structure comes from the declarations. With it go three consequences: that `component!` captures doc comments, that 690 entries leave the doc files, and that contract files carry doc entries. Capabilities and singletons are still generated from their declarations, and the rest of this decision stands.
