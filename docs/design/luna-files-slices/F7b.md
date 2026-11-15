# luna's files F7b: luna-ui's component and channel docs as Markdown files

## What

luna-ui's 129 components and 3 channels leave `crates/luna-ui/docs/ui.luna` for files in `crates/luna-ui/docs/component/` and `channel/`, as F7 did for every other module, with every field described: 1,030 fields. Today their meaning is in 57 KB of details. Describing them is about as much writing as all of F7's modules together, so it is a slice of its own after F7's mechanism (§17 item 25). The Chinese keywords of `UiTextEdit`, `UiLineEdit`, `UiSpinBox` and `UiTextArea` move into translations beside their files. Design: `docs/design/luna-files.md` §8.2, §8.6, §8.7.1, §8.7.4.

## Failing tests first

- `examples/demo/tests/demo.rs`: `文本框` reaches `luna-ui::UiTextEdit` in the top three with `lang` left at `en`, now through its translation.
- `crates/luna-app/tests/docs_check.rs`: `a_component_entry_in_a_luna_doc_file_is_refused_naming_its_markdown_file` without F7's exception for `ui.luna`.
- `chinese_keywords_in_an_english_component_file_fail` over luna-ui's files.

## Contents

- **Converts**, with F7's converter, the 129 component and 3 channel entries of `crates/luna-ui/docs/ui.luna` into `crates/luna-ui/docs/component/<Name>.md` and `channel/<Name>.md`. The agent writes each field's description, moving it out of the details where they say it, as in F7.
- **The four entries with Chinese keywords** get `crates/luna-ui/docs/component/<Name>.zh-Hans.md`, front matter only: `id`, a Chinese summary written by the agent, the keywords and `source`.
- **`luna-app/src/docs.rs`**: F7's exception for `ui.luna` goes, along with the exemption from the Chinese keywords check.
- **`ui.luna`** keeps its API entries, capabilities and singletons for F8. Whichever of F7b and F8 lands later deletes it.

## Crates / files

`luna-ui` (`docs/`, its `build.rs` and `docs()` if F7 did not already list the kind directories), `luna-app` (`src/docs.rs`, `src/testing/docs.rs`, `tests/docs_check.rs`), `examples/demo/tests/demo.rs`.

## Done when

- Every test above passes, and `check_docs` passes for `luna.ui` and `luna.ui_import`.
- `docs.get` returns the summary each component and channel returned before and a description for every field. This is a converter-time comparison, not committed.
- The golden queries `文本框` and `延迟渲染` pass.
- The first docs search stays within 10 ms (Intel Core i5-14490F), with the measurement recorded on the ticket.
- `cargo test --workspace`, clippy and fmt are clean.
- No component or channel entry is left in any `.luna` file, and no English entry of luna-ui has a Chinese keyword.

## Depends on

F7.
