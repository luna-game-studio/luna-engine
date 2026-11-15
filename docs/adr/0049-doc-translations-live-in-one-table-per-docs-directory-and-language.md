# Doc translations live in one table per docs directory and language

Every translation of a doc entry is an entry of one TOML table per docs directory and language, `<lang>.docs.toml` in the directory (`crates/luna-ui/docs/zh-Hans.docs.toml`). This covers operations and every reference kind alike: components, channels, API entries, host and C functions, capabilities and singletons. A table has a game's string table's shape (ADR 0047). It has no kind table. Each top-level table is the quoted id of an entry the directory documents, and it holds the translated fields of that entry's English view and `source`, the hash of the view. The fields are `summary`, `keywords`, `details`, `goal`, `steps`, `fields.<name>`, `params.<name>`, `returns`, `errors.<STATUS>`, `examples.<n>.title`, a capability's `title` and the `deprecated` text. A field left out is served in English. Example code is never in a table and never in the hash, so a change to an example's code leaves its translations fresh. No `*.<lang>.md` file is a translation. The 22 operation translations F6 wrote as files move into tables, and the code that read them goes. The English side of ADR 0048 stands: one Markdown file per entry, with its structure from the declaration.

We chose this because:

- The human asked for a separate table, "应该需要翻译表才对啊，就是一个单独的表" ("there should be a translation table, a separate table"). Asked what it covers, they chose every entry (#406, 2026-11-14).
- One table per language is how a game's text is translated (ADR 0047). Engine docs and game text then share one way to translate: a table per id, the language in the file name, the same `source` hash, and JSON in packs. An agent that has translated one has translated the other.
- A table holds only the text that differs. A translation file repeated its English's structure: headings, item names and every example fence. A correct translation could then fail on a fence copied wrong, and the hash had to cover the code it copied. A table copies no code, so no translation can drift from its English's code.
- A translator works on a directory at a time. One file shows every entry's translation, and its keys show which fields are translated. `check_docs`'s report already names what is missing, stale or partial, with the `source` to write. That replaces what a listing of per-entry files showed.
- Capabilities and singletons have no English file for a translation to sit beside. In a table they are entries like any other, with no `capability/` and `singleton/` directories that hold translations only.
- The pack file planned for a module's translations (`docs/<module>.<lang>.json`, F15) is already one JSON object keyed by id. A table is that object in TOML.

## Considered options

- **A translation file beside each English file** (ADR 0048, and #439's files for operations): rejected by the human.
- **One table per module**: rejected. The core's docs come from three crates (`luna-ecs`, `luna-app`, `luna-abi`). A table in each docs directory keeps a translation beside the English it translates, and each crate's build embeds its own.
- **Ids as dotted paths read as nested tables**, as a string table writes them: rejected. A component's id holds `::`, which TOML takes only in a quoted key. A doc id is also one name, not a path of levels: no entry `op.combat` sits above `op.combat.damage_zone`. So every id is one key, quoted when it holds a dot or `::`.
- **Example code in the hash**, so that a changed example would make its translations stale: rejected. A translation holds only the example's title, and the served code is always the English's.

## Consequences

- F7a, split from F7, builds the table reader. It moves F6's 22 translations into 15 tables and recomputes their `source`, since the English view no longer holds example code. It deletes the `*.zh-Hans.md` files and the code that read them. F7 and F8 add their kinds' keys, and F14 translates into tables. F14e and F14f both write luna-ui's table, so F14f starts after F14e merges.
- A static module embeds its tables through the list its build script writes. A hot or script module's tables are read at load. With a docs root set, tables are read from disk, so an edit shows without a rebuild.
- ADR 0048 gave two reasons for one file per entry. A file paired with its translation by name, and that reason no longer holds. Parallel edits to one module's entries stay out of each other's way, and the English keeps a file per entry for that reason.
- Operation file names are free again, since no file name carries a language. A leftover `damage_zone.zh-Hans.md` is an operation file like any other, and `check_docs` fails it as one.

## Status

Accepted 2026-11-14. Supersedes ADR 0048's "every translation is a file `<name>.<lang>.md` beside its English file", with its considered option "keeping the translation table for the generated kinds", and #439 decision 1's translation files for operations. Design: `docs/design/luna-files.md` §8.7 (revised 2026-11-14).

Amended 2026-11-14, by the user's decision (#457): Simplified Chinese is named `zh-CN`, which replaced the `zh-Hans` this decision was written with. The tables are `zh-CN.docs.toml` (`crates/luna-ui/docs/zh-CN.docs.toml`), a table named `zh-Hans.docs.toml` fails naming `zh-CN`, and `lang` takes `zh`, `zh-Hans` and `zh-SG` to `zh-CN`.
