# Reference docs are written in doc files, and what the declaration says is not written again

The prose of a component, a channel, an API table entry, a host function or a C function is written in a Markdown file of its own in its module's docs directory, as an operation's is. The file holds TOML front matter between `+++` lines, then what only words can say: the entry's details, its examples, and descriptions of its fields or params where they help. The file sits in a directory named for its kind (`component/UiTextEdit.md`, `channel/HitEvent.md`, `api/luna.physics.query.v1/raycast.md`, `c_function/luna_docs_get.md`), the same for modules in Rust, C and TypeScript.

What the declaration says is still read from it and never written in the file:

- field names, types, counts, units and other hints;
- an API entry's records, statuses, `since`, thread and deprecation;
- a host or C function's params with their C types, its result type, `since` and thread, from `abi.json`.

`check_docs` fails a declaration without its file, a description naming something the module does not declare, a field described twice, and a section the entry's kind does not take. It does not fail a field without a description. Doc comments (`///`, JSDoc) are for readers of the code. Nothing reads them into the docs, and component, channel and API descriptors carry no doc text.

Only two kinds are still generated from code. A capability's entry comes from its `CapabilityDesc`, whose text MCP needs at run time, and a singleton's comes from its components. A C function's `///` (which cbindgen copies into `luna.h`) and a host function's `doc` in `abi.json` stay for those readers, but the docs store reads neither of them. Every translation is a file `<name>.<lang>.md` beside its English file. A capability's or singleton's translation is a file named for its id in its kind's directory. So the per-directory translation table `<lang>.docs.toml` is never built. Contract files name a module's docs directory instead of copying its entries, and packs carry the English entries read from files, so no binary holds reference prose.

We chose this because:

- The human wants the docs in documents of their own, not in code ("我希望他在单独的文档里面", #406, 2026-11-14).
- Every doc a person writes then has one format, one reader, and one way to be translated, checked and packed. Operations already had it (ADR 0045), and the human asked to unify as far as possible.
- A file works for every kind of module. C and hot modules register components through descriptor JSON and have no `///` the engine could read, and a script module's JSDoc would have had to be carried through the transform.
- Host and C functions' 664 param descriptions exist only in doc files. Moving them into `abi.json` or `///` would have moved doc text into code.
- Godot keeps its class reference in a file per class beside the code, not in C++ comments. Its doctool writes the members from the code, and people write their descriptions (`docs/research/docs-translations.md` §2.2, §3). luna's files go one step further and hold no member types at all.
- ADR 0046 rejected text kept away from its declaration because it drifts. What drifted was the structure: units and types written a second time. That stays with the declaration, and `check_docs` fails a file whose names drift from the code.

## Considered options

- **Doc comments as the source** (ADR 0046's bullet): rejected by the human. It also put every component's prose into every binary that registers it, the web module included.
- **Host and C function entries generated from `abi.json` and `///`**: rejected. Their param descriptions would have had to move into code.
- **One file per module holding all its entries**, as today: rejected. A file per entry pairs with its translation by name, so a listing shows what is untranslated. Parallel edits to one module's entries also stay out of each other's way, where today's UI doc file is about 2,400 lines.
- **Field descriptions as front matter keys** (`fields.count = "…"`): rejected. Prose inside TOML strings is what made the old doc files hard to read, and a Markdown list reads as written.
- **A description required for every field and param**: rejected. Today no component, channel or API field has a description of its own, and writing about 2,250 is no part of moving the docs. The check catches names that drift from the code, not descriptions that were never written.
- **Keeping the translation table for the generated kinds**: rejected. It would be a second mechanism for 93 entries (81 capabilities and 12 singletons), where a file per id works as it does for the rest.
- **Contract files carrying a module's doc entries**: rejected. They would be a copy. The docs directory they name is the source, translations included.

## Consequences

- The entries move as they are: their summaries, details, examples and keywords, and the descriptions they already have, which are the host and C functions' params. A field or param gets a description of its own when someone writes one.
- `component!` captures no docs, and API descriptions lose `doc`. The generated TypeScript declarations take entry summaries from the docs store, as they already do for components.
- A docs directory holds a subdirectory per kind. A static module embeds every file in it through a list its `build.rs` writes with a std-only helper in `luna-abi`.
- A module that is not loaded is served from the docs directory its contract file names, in every language that directory has.
- The web module reads reference entries from the pack, as it reads operations.

## Status

Accepted 2026-11-14. Supersedes ADR 0046's "Reference docs come from the declarations" for components, channels, API entries, and host and C functions. It also supersedes that ADR's consequences that `component!` captures doc comments, that 690 entries leave the doc files, and that contract files carry doc entries. Capabilities and singletons are still generated from their declarations. Design: `docs/design/luna-files.md` §8 (revised 2026-11-14).

Its translations are superseded by ADR 0049 (2026-11-14). That covers "Every translation is a file `<name>.<lang>.md` beside its English file", the files named for the ids of capabilities and singletons, and the considered option "Keeping the translation table for the generated kinds". Every translation is now an entry of one table per docs directory and language, `<lang>.docs.toml`. The English side of this decision stands, but one reason for a file per entry no longer holds: it paired with its translation by name.
