# Player text comes from per-language string tables keyed by message id

A game's player-visible text is named by message ids and kept in one TOML string table per language (`strings/<lang>.strings.toml`), English being the source every other language is translated from. Messages are plain text with `{name}` placeholders and CLDR plural forms chosen on `count`, formatted by ICU4X on every target. The module `luna.i18n` holds the active language as Registry data and announces a change with `luna-i18n::LanguageChanged`; UI elements bind ids with `UiText`, and code calls `text` in Rust or `luna.i18n.text` in TypeScript. Languages are BCP 47 tags with CLDR's fallback chain ending in English. Fonts are named per language and cut to the packed tables' characters by the cooker, and a language's table may remap assets with baked text, which the residency reload path swaps on a switch.

We chose this because:

- Ids stay put when English is edited, an agent can search for them, and they can name built strings (`{title} settings`), which source-text catalogs cannot; Unity, Unreal's string tables, Android, i18next and go-i18n all key by id (`docs/research/game-localization.md` §7.2).
- TOML over luna's one data model keeps the game's text in the format of every other luna file, with positions for checks and JSON in packs, and the go-i18n shape is one translation tools and agents already know (§3.10, §4).
- One formatter in Rust gives the same plural and number in native code, the browser and both script forms, where QuickJS has no `Intl` (§7.3).
- CLDR's chain keeps Traditional and Simplified Chinese apart, which luna-ui's same-language fallback did not (§5.4).
- A Chinese face is 10–16 MB whole and about 110 KB cut to the demo's text (`docs/design/localization.md` §14), which decides whether Chinese fits a web pack.

## Considered options

- **Keep luna-ui's source-text catalogs** (Godot's TranslationServer): rejected. Every English typo fix breaks every translation, built strings need one key per shown value, and nothing outside labels was reached (`docs/research/luna-text-inventory.md` §2.6, §8).
- **gettext `.po`**: rejected for the table format. It has the best tools and training share, but brings a second syntax, numbered plural forms with a C expression, and bilingual files about four times the size of a TOML table; an exporter can come for a human translator.
- **Fluent, ICU MessageFormat 1 or 2**: rejected. Agents rarely see Fluent, and a full message language adds escaping traps for select and gender forms that English and Chinese do not need; a select form can be added as another key later.
- **Per-language asset folders or `when` tags**: rejected for assets. Tags resolve when a file is read or cooked, so they cannot switch at run time.
- **`subsetter` (typst) as the font cutter**: rejected. Its fonts are meant for PDF only; `skera`, the fontations port of HarfBuzz's subsetter, keeps the layout tables a shaper needs and shares luna-text's fontations line.

## Consequences

- luna-ui's `UiTranslation`, its catalog blob, `auto_translate`, `set_locale` and `UiSettings::locale` are removed without a compatibility path; the shaping language and right to left come from the active language.
- `UiText` binds a shown text, a tooltip and an accessibility name; luna-ui's 116 built-in strings become `ui.*` messages in English and Chinese.
- Text code builds outside a binding is rebuilt by that code on `LanguageChanged`.
- The language's fonts are held from the start and packs carry cut fonts as sfnt; fonts with CFF outlines are kept whole until `skera`'s CFF support reaches luna's fontations line.
- A translation's `source` is the docs' marker, `Item::hash64` of the English, so stale game text and stale docs are found the same way.
- Capabilities `i18n.check`, `i18n.missing.list` and `i18n.language.set` let agents find, translate and preview text through files.

## Status

Accepted 2026-11-14. Supersedes the translation catalogs of `docs/design/ui.md` §8.2 and the "no localization remaps" non-goal of `docs/design/assets.md` §14. Design: `docs/design/localization.md`.

Amended 2026-11-14, by the user's decision (#457): Simplified Chinese is named `zh-CN` and Traditional `zh-TW`, which replaced `zh-Hans` and `zh-Hant`. A table's name, a list and a key spell Chinese by its region (`strings/zh-CN.strings.toml`), and `zh`, `zh-Hans` or `zh_CN` there fails naming `zh-CN`. A tag someone asks for still takes any BCP 47 form: after CLDR's chain, it reaches a listed language of its language and script after likely subtags, so `zh`, `zh-Hans` and `zh-SG` reach `zh-CN`, and `zh-TW`, `zh-HK` and `zh-Hant` never do.
