# Reference docs are written in doc files, and what the declaration says is not written again

The prose of a component, a channel or an API table entry is written in a Markdown file of its own in its module's docs directory, as an operation's is: TOML front matter between `+++` lines, then what only words can say, which is the entry's details, a description of each field or param, and its examples. The file sits in a directory named for its kind (`component/UiTextEdit.md`, `channel/HitEvent.md`, `api/luna.physics.query.v1/raycast.md`), the same for modules in Rust, C and TypeScript. What the declaration says is still read from it and never written in the file: field names, types, counts, units and other hints, and an API entry's records, statuses, `since`, thread and deprecation. `check_docs` fails a declaration without its file, a declared field or param without a description, and a file or description naming something the module does not declare. Doc comments (`///`, JSDoc) are for readers of the code. Nothing reads them into the docs, and component, channel and API descriptors carry no doc text.

Text the program already ships to another reader stays where it is, and its entry is generated from it: a capability's `CapabilityDesc` (MCP lists it at run time), a C function's `///` (cbindgen copies it into `luna.h`) and a host function's `doc` in `abi.json`. A singleton's entry is generated from its components. Every translation is a file `<name>.<lang>.md` beside its English file. A generated entry's translation is a file named for its id in its kind's directory. So the per-directory translation table `<lang>.docs.toml` is never built. Contract files name a module's docs directory instead of copying its entries, and packs carry the English entries read from files, so no binary holds reference prose.

We chose this because:

- The human wants the docs in documents of their own, not in code ("我希望他在单独的文档里面", #406, 2026-11-14).
- Every doc a person writes then has one format, one reader, and one way to be translated, checked and packed. Operations already had it (ADR 0045), and the human asked to unify as far as possible.
- A file works for every kind of module. C and hot modules register components through descriptor JSON and have no `///` the engine could read, and a script module's JSDoc would have had to be carried through the transform.
- Godot keeps its class reference in a file per class beside the code, not in C++ comments. Its doctool writes the members from the code, and people write their descriptions (`docs/research/docs-translations.md` §2.2, §3). luna's files go one step further and hold no member types at all.
- ADR 0046 rejected text kept away from its declaration because it drifts. What drifted was the structure: units and types written a second time. That stays with the declaration, and `check_docs` fails a file whose names drift from the code.

## Considered options

- **Doc comments as the source** (ADR 0046's bullet): rejected by the human. It also put every component's prose into every binary that registers it, the web module included.
- **One file per module holding all its entries**, as today: rejected. A file per entry pairs with its translation by name, so a listing shows what is untranslated. Parallel edits to one module's entries also stay out of each other's way, where today's UI doc file is about 2,400 lines.
- **Field descriptions as front matter keys** (`fields.count = "…"`): rejected. Prose inside TOML strings is what made the old doc files hard to read, and a Markdown list reads as written.
- **Keeping the translation table for the generated kinds**: rejected. It would be a second mechanism for 274 entries (81 capabilities, 38 host functions, 143 C functions and 12 singletons), where a file per id works as it does for the rest.
- **Contract files carrying a module's doc entries**: rejected. They would be a copy. The docs directory they name is the source, translations included.

## Consequences

- When the entries move, about 1,850 component and channel fields and 400 API params and results each get a description of their own. Today all of that is in the entries' details.
- `component!` captures no docs, and API descriptions lose `doc`. The generated TypeScript declarations take entry summaries from the docs store, as they already do for components.
- A docs directory holds a subdirectory per kind, and a static module embeds every file in it through a list its `build.rs` writes.
- A module that is not loaded is served from the docs directory its contract file names, in every language that directory has.
- The web module reads reference entries from the pack, as it reads operations.

## Status

Accepted 2026-11-14. Supersedes ADR 0046's "Reference docs come from the declarations" for components, channels and API entries. It also supersedes that ADR's consequences that `component!` captures doc comments, that 690 entries leave the doc files, and that contract files carry doc entries. Capabilities, host and C functions, and singletons are still generated from their declarations. Design: `docs/design/luna-files.md` §8 (revised 2026-11-14).
