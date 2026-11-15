# luna's files F7a: the translation tables

## What

*Split from F7 by the lead, 2026-11-14,* after the human decided that doc translations live in a separate translation table that holds every entry (ADR 0049).

Every translation of a doc entry becomes an entry of one TOML table per docs directory and language, `<lang>.docs.toml` (`crates/luna-ui/docs/zh-CN.docs.toml`). Each entry is keyed by its entry's quoted id and holds the translated fields of its English view and `source`. F7a builds the table and everything around it: the reader, serving, the checks of §8.7.5 and the report. It moves F6's 22 operation translations out of their `*.zh-Hans.md` files into 15 tables and deletes the files and the code that read them. A Markdown file then holds English only.

The keys F7a reads are an operation's: `summary`, `keywords`, `details`, `goal`, `steps`, `examples.<n>.title` and `source`. F7 adds `fields.<name>` for components and channels, and F8 adds `params.<name>`, `returns`, `errors.<STATUS>`, `title` and `deprecated` for its kinds. The English view loses example code, so F7a recomputes the `source` of the translations it moves.

F7a also closes two gaps L1 left in the game's string tables, since they follow the same rules as the docs' tables (`localization.md` §2.1):

- A string table's file name is checked with `luna_app::lang::spelling`, so `zh.strings.toml` and `zh-CN.strings.toml` are refused, naming `zh-Hans`. *Changed by #457*: `zh.strings.toml` and `zh-Hans.strings.toml` are refused, naming `zh-CN`.
- The scan lists `*.strings.toml` and `*.docs.toml` files as luna's files, not as assets, and never opens them.

Design: `docs/design/luna-files.md` §3.1, §8.1, §8.7.1–§8.7.5, §13.1, §17 items 33–42.

## Failing tests first

Translation tables, over a fixture module with operations and its `zh-CN.docs.toml`, in `crates/luna-app/tests/docs.rs`:

- `an_operation_translation_in_the_table_serves_its_summary_goal_steps_and_example_titles`.
- `a_key_left_out_serves_that_field_in_english`.
- `a_multi_line_goal_string_is_served_without_its_closing_line_end`.
- `a_changed_example_s_code_leaves_its_translation_fresh_and_serves_the_new_code`.
- `example_titles_are_counted_from_one`.
- `an_entry_breaking_a_rule_is_left_out_and_the_rest_of_its_table_is_served`.
- `a_hot_module_s_table_is_read_from_its_docs_directory_at_load`.
- `a_table_edited_under_the_docs_root_is_served_without_a_rebuild`.
- `a_markdown_file_named_with_a_language_tag_is_read_as_an_operation`.

F6's tests that speak of translation files are renamed for tables, and their fixtures become tables:

- `a_translated_operation_whose_id_or_file_stem_is_not_its_english_s_fails` becomes `a_table_id_naming_no_entry_of_its_directory_fails_naming_the_nearest`.
- `a_translated_front_matter_key_other_than_id_summary_keywords_source_fails` becomes `a_key_the_entry_s_kind_does_not_take_fails_naming_its_keys`.
- `a_file_name_with_a_non_canonical_language_tag_fails` becomes `a_table_name_with_a_non_canonical_language_tag_fails`.
- `a_fresh_translation_with_other_steps_examples_or_example_code_fails` becomes `a_fresh_translation_with_another_number_of_steps_fails`.
- `a_front_matter_only_translation_is_reported_partial` becomes `a_summary_only_translation_is_reported_partial`.
- `a_front_matter_only_translation_serves_the_english_body` becomes `a_summary_only_translation_serves_the_english_goal_steps_and_details`.
- `a_static_module_embeds_exactly_the_markdown_files_of_its_docs_directory` becomes `a_static_module_embeds_exactly_the_markdown_files_and_tables_of_its_docs_directory`.

The rest of F6's and F15's translation tests keep their names. The tests whose fixtures number examples, such as F15's `a_translation_with_a_body_comes_back_from_a_pack_as_it_was_served`, count them from 1.

`crates/luna-app/tests/docs_check.rs`:

- `an_unquoted_dotted_id_fails_naming_the_quoted_header`.
- `an_example_title_key_for_an_example_the_english_lacks_fails`.
- `an_empty_value_fails_naming_the_fallback`.
- `an_id_written_twice_in_a_table_fails_with_both_positions`.
- `an_en_table_fails`.
- `a_stale_entry_s_key_whose_english_has_no_text_is_neither_served_nor_failed`.
- `chinese_keywords_on_an_english_entry_fail_check_docs` keeps its name, and its message now names the table to move them to.

`crates/luna-data/tests/toml.rs`: `a_header_holding_a_double_colon_names_the_quoted_header`.

`crates/luna-scene/tests/database.rs`: `string_and_translation_tables_in_a_project_are_listed_and_are_not_assets`. A project holding `strings/zh-CN.strings.toml` and `modules/combat/docs/zh-CN.docs.toml` lists both as luna's files, makes no asset of them, reports no unknown kind, and never opens them, so a broken one does not fail the scan.

`crates/luna-i18n/tests/tables.rs`: `a_table_named_zh_or_zh_cn_is_refused_naming_zh_hans` (*since #457* `a_table_named_zh_or_zh_hans_is_refused_naming_zh_cn`). L1's `a_posix_tag_is_refused_naming_its_bcp47_form` keeps its name, and its file name's message becomes `strings/zh_CN.strings.toml: write the language as zh-CN`. `set_language("zh_CN")` keeps L1's message.

`examples/demo/tests/demo.rs`: `延迟渲染` still reaches `op.render.deferred` through its translation, now read from `crates/luna-renderer/docs/zh-CN.docs.toml`.

## Contents

- **`luna-app/src/docs.rs`, the table reader** (§8.7.1, §8.7.3):
  - `<lang>.docs.toml` directly in a docs directory is parsed by `luna_data::toml::parse` on first use, with the module's other docs.
  - Each top-level key is an entry id, and the entry's keys are read into the `Translation` F6 built (`DocEntry`'s shape, `source`, positions). Positions now come per key from the model rather than per Markdown block.
  - A table that does not parse is skipped with its errors. An entry that breaks a rule of §8.7.5 is left out with its error, and the rest of its table is served.
  - A top-level table holding only tables is a dotted id written unquoted. The reader joins the names down to the first table holding a translation key and refuses it with the header to write: `a doc id is one key: quote it: ["op.combat.damage_zone"]`. Only this reader knows that a top-level key is an id, so the message is its own, not `toml::parse`'s.
  - A table translates the entries of its own directory, which until F7 are its operations. An id that no entry there has fails with the nearest ids.
  - `details` and `goal` drop the line end before a closing `'''`.
- **The table's name** is checked with `luna_app::lang::spelling`, which F15 moved from `docs.rs` into `luna_app::lang` (#440). A tag that is not canonical, or `en`, refuses the table.
- **Deleted**: `parse_translation`, `TranslationFront` and the tag split in `markdown_files`. Every `*.md` directly in a docs directory is then an operation with a free name (§8.1), and a leftover `*.zh-Hans.md` fails as an operation file.
- **The English view** (§8.7.2) loses `examples.<n>.code`, which F6 hashed for an operation. `examples.<n>` counts from 1, where F6 counted from 0, in the view, the tables and the pack's `docs/<module>.<lang>.json` alike. F15's reader of a pack's translations (`luna-app`) refuses an `examples.<n>` past the English's examples, and that bound moves with the count.
- **`check_docs`** (§8.7.5): every check is written for table entries: an id per directory, the keys a kind takes, keys whose English has no text (fresh only), empty values, `summary` and `source`, and code spans, links, steps and summary length for fresh entries only. The report is unchanged. The message for CJK in an English entry's `keywords` names the table. `files_problems` also requires every `*.docs.toml` of the docs directory to be embedded.
- **Embedding.** The static modules with a table list it in their `doc_files!` (`"crates/luna-renderer/docs/zh-CN.docs.toml"`) in place of their `*.zh-Hans.md` lines. F7's build-script list then takes tables by name. A hot or script module's `dir_files` also reads its `*.docs.toml`.
- **`luna-data`** (`src/toml.rs`): a header holding `::` gets `a name holding :: is quoted: ["luna-example-gameplay::Inside"]` at its position. F1 reworded only a `key = value` line (§13.1).
- **`luna-scene`** (`src/index.rs`): `kind_of_name` gives no asset kind for `<lang>.strings.toml` or `<lang>.docs.toml`. The scan lists them as luna's files, not as assets, and never opens them (§3.1). Today it reads `strings` and `docs` as data kinds that no module registers.
- **`luna-i18n`** (`src/table.rs`): `read` checks the file name's tag with `luna_app::lang::spelling` instead of `parse`, with the message `<path>: write the language as zh-CN`, as a docs table's is (`localization.md` §2.1).

Converts, with a throwaway converter, F6's 22 translation files into tables, one per docs directory, 15 in all. The directories are `crates/{luna-app,luna-docs-http,luna-logic,luna-physics-module,luna-platform-module,luna-renderer,luna-resource,luna-scene,luna-script,luna-ui,luna-video}/docs`, `crates/luna-scene/docs/assets`, `examples/{gameplay,hot-gameplay}/docs` and `docs/design/assets-examples/modules/combat/docs`.

- Each file's `summary` and `keywords` become an entry of its directory's `zh-CN.docs.toml`, under its quoted id, in id order.
- Its `source` is recomputed over the new English view when the old one was fresh, which all 22 are (each is reported `partial`). A stale one would keep its value.
- The 22 files are deleted, with their lines in the modules' `doc_files!` lists.

No prose is written.

## Crates / files

- `luna-app` (`src/docs.rs`, with the pack's translations, `src/testing/docs.rs`, `src/core_module.rs`'s `doc_files!`, `tests/docs.rs`, `tests/docs_check.rs`)
- `luna-data` (`src/toml.rs`, `tests/toml.rs`)
- `luna-scene` (`src/index.rs`, `tests/database.rs`, and `tests/pack.rs` where a fixture numbers examples) and `luna` (`tests/packaged.rs`, likewise)
- `luna-i18n` (`src/table.rs`, `tests/tables.rs`)
- the modules with F6's translations: their `docs()` lists, their `zh-CN.docs.toml` (new) and their `*.zh-Hans.md` (deleted)
- `docs/guides/gameplay.md`: the gameplay module's `docs()` lists its table, and the paragraph on its docs describes the table instead of `damage_zone.zh-Hans.md`
- `examples/demo/tests/demo.rs`

## Done when

- Every test above passes, and `check_docs` passes for every module.
- No translation file is left: `git ls-files '*.zh-Hans.md'` prints nothing.
- F6's 22 translations are served from the tables with the summaries and keywords they had, and are reported `partial` as before.
- The golden query `延迟渲染` passes, and the first docs search stays within 10 ms (`examples/demo/tests/docs_cost.rs`, Intel Core i5-14490F), with the measurement recorded on the ticket.
- `cargo test --workspace`, clippy and fmt are clean.

## Depends on

F6 and F15 (#440): `lang::spelling` lives in `luna_app::lang` since F15, and F15's pack carries the translations whose example count changes.
