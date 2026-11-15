# Game localization: string tables, languages, fonts and per-language assets

Resolves the design ticket #437 of map #433. The twelve decisions are #436's, recorded on that ticket from the research; "decision n" in this document is one of them. Evidence: [localization in engines and well-known formats](../research/game-localization.md) (#434, cited as LOC), [where player-visible text lives in luna](../research/luna-text-inventory.md) (#435, cited as TEXT) and [engine docs in two languages](../research/docs-translations.md) (#438). Builds on [`luna-files.md`](luna-files.md) (the data model of F1, and §8.7, the docs' translations, which share the language tags, the fallback chain and the `source` marker), [`residency.md`](residency.md) (the reload path), [`ui.md`](ui.md) §8.2 (text in the UI) and paradigm §3.4 and §15 (module settings are Registry data; capability ids). Decision record: ADR 0047.

Today luna-ui translates a label by looking its exact English text up in catalogs that only tests fill (TEXT §2.4), no font luna ships has a Chinese character, numbers print with `.` and no grouping, and nothing switches a picture, a window title or a string built by `format!`. This document says how a game names its text, where the text of each language lives, how a running game picks and changes its language, and what a package carries.

## 0. The design in twelve points

1. **String tables are TOML files, one per language**: `strings/<lang>.strings.toml` in the project and in any module that shows text, a table per message id holding `text` or CLDR plural forms, `description` in English, `source` in translations; JSON in packs; no kind table; not assets (§2).
2. **Ids, not English, name text.** English is the source table. A label, a script or a title names an id and passes arguments; text without an id is shown as written. luna-ui's catalogs, `UiTranslation` and `auto_translate` are removed (§2.3, §6.5).
3. **Messages are text with `{name}` placeholders**, plurals chosen on `count` by `icu_plurals`, luna's BBCode as markup, and isolates around inserted text whose direction differs from the message's (§2.4, §4).
4. **Numbers are formatted by `icu_decimal`** everywhere, so native, the browser and both script forms agree; no dates (§4.3).
5. **Languages are BCP 47 tags** listed in `luna.toml`, English first, resolved through CLDR's fallback chain to English with `luna_app::lang`, the code the docs use; the game starts in the player's language (§3).
6. **The module `luna.i18n`** (crate `luna-i18n`) loads the tables, holds the language as Registry data (`I18nSettings`, `I18nState`), sends `luna-i18n::LanguageChanged`, and serves `text` to Rust and `luna.i18n.text` to TypeScript (§5).
7. **UI binds text with `UiText { key, tooltip, name }`** and the blob `text_args`; luna-ui resolves bound text on load, on a change and on every `LanguageChanged`, and relays out what changed. Placeholders, rich text, tree cells, tooltips and accessibility names follow (§6).
8. **Fonts are named per language or script in `luna.toml`** and held from the start; luna-text tries the active language's fonts before the script fallbacks; the cooker cuts each font to the characters of the packed tables with `skera`, unless the language's fonts are marked `full` (§7).
9. **A language's table may remap assets with baked text**; a switch reloads the remapped assets in use through the residency reload path (§8).
10. **The window title is a message**, and so is the web page's title, which follows it (§9).
11. **Checks, `en-XA` and three capabilities** keep agents' translations safe: `check_strings`, `i18n.check` (run by `luna-asset check`), `i18n.missing.list`, `i18n.language.set` (§10, §11).
12. **Packages choose their languages; luna-ui and the demo ship English and Chinese.** luna-ui's 116 built-in strings become `ui.*`; the demo's 99 sites become `demo.*`, with a language menu (§12, §13).

## 1. Concepts

| Concept | Meaning | Where |
|---|---|---|
| Language | A BCP 47 tag a game ships (`en`, `zh-CN`); English is always one | `[project] languages` |
| String table | One language's messages for the project or a module | `strings/<lang>.strings.toml` |
| Message | A text with placeholders, or one form per plural category, under an id | a table in a string table |
| Message id | The dotted name of a message (`ui.dialog.ok`); APIs call it `key` | the table's path |
| English view | The table of a message's English text fields, which `source` hashes | `text` or the plural keys |
| Stale translation | A message whose `source` is not the English view's hash: shown, marked, reported | |
| Active language | The listed language the game shows | `luna-i18n::I18nState.language` |
| Requested language | What settings, a script or an agent asked for; empty means the system's | `luna-i18n::I18nSettings.language` |
| Fallback chain | Requested tag, its CLDR parents among the listed languages, then English | `luna_app::lang::resolve` |
| Text binding | A UI element's message id and arguments | `luna-ui::UiText`, blobs `text_args`, `text_keys` |
| Language font | A font named for a language or script in `[fonts]` | blob `luna-i18n::fonts` |
| Asset remap | A language's replacement of one asset by another | `[assets]` in a table; blob `luna-scene::asset_remaps` |
| Pseudo-locale | `en-XA`: English accented, lengthened and bracketed, built in | §3.4 |

## 2. String tables

### 2.1 Files and where they live

| Owner | Files | Read by |
|---|---|---|
| The project | `strings/<lang>.strings.toml` under the project root | `luna.i18n`, through `luna_scene::project_files` (§5.3) |
| A static module | `strings/<lang>.strings.toml` in its crate (`crates/luna-ui/strings/zh-CN.strings.toml`) | embedded as JSON by `build.rs`, returned by `Module::strings()` |
| A hot or script module | `strings/` beside its manifest | the host, when the module loads |
| A pack | `strings/<lang>.strings.json` (the project's), `strings/<module>/<lang>.strings.json` (script and hot modules') | the same readers, from the mounted pack |

- **The name gives the kind and the language.** `<lang>` is a BCP 47 tag as `luna_app::lang::spelling` writes it (`zh-CN`, never `zh-cn`, `zh`, `zh-Hans` or `zh_CN`); a file whose tag is spelled otherwise is an error naming the spelling. There is no kind table and no `when`: every top-level table is an id or the remap table `assets` (§8). The scan lists these files as luna's and not as assets, and does not open them (luna-files §3.1). The engine docs' translation tables, `<lang>.docs.toml` in each docs directory, follow the same rule (luna-files §8.7.1, ADR 0049). Their ids are quoted, one key each, where a string table's are dotted paths (§2.3). *As built by L1*, the file name's tag was checked with `lang::parse`, which takes `zh` and `zh-CN`, and the scan read a string table as a data asset of kind `strings`. *As built by luna-files' F7a* (#456), both are closed. The tag is checked with `luna_app::lang::spelling`, so `strings/zh-CN.strings.toml: write the language as zh-Hans`, and `zh_TW` names `zh-Hant`, where L1 named the BCP 47 form `zh-TW`. *Changed by #457*: `spelling` names Chinese by its region, so `strings/zh-Hans.strings.toml: write the language as zh-CN`, and `zh_TW` names `zh-TW`. `set_language("zh_CN")` keeps L1's message, since it takes any tag the chain resolves. The scan tells both kinds of table by their name's ending (`luna_scene`'s `index::is_table`: `*.strings.toml`, `*.docs.toml`, wherever they sit). It lists them in the index with no kind and no id, never parses them, and `asset.check` and the reference search of `asset.move` skip them.
- **Not assets.** They have no id, nothing references them, and they are not imported: `luna.i18n` reads them from directories as the docs store reads docs (decision 1).

### 2.2 A message

The demo's English table, `examples/demo/assets/strings/en.strings.toml` (excerpt; the texts are today's literals in `examples/demo/src/ui.rs`, the line of each in §13):

```toml
# The demo's text in English, the source of every other language.
[demo.title]
text = "luna demo"
description = "The window title and the web page's title."

[demo.panel.title]
text = "luna UI"
description = "The heading at the top of the side panel."

[demo.tab.controls]
text = "Controls"
description = "A tab of the side panel: buttons, ranges, text fields and menus."

[demo.dialog.drop_spheres]
one = "Drop {count} more sphere into the scene?"
other = "Drop {count} more spheres into the scene?"
description = "The confirmation dialog's question; count is how many spheres its OK button drops."

[demo.containers.flow]
text = "Flow wraps its children onto more lines"
description = "Split at spaces into one button per word, to show a flow container wrapping."

[demo.layout.row]
text = "Row {index} of a long list that scrolls"
description = "One of the twelve rows of the scroll container; index counts from 0."

[demo.layout.settings]
text = "{title} settings"
description = "The body of a foldable section; title is the section's name, demo.layout.physics and the others."

[demo.layout.physics]
text = "Physics"
description = "A foldable section's title in the Layout tab, and the title of demo.layout.settings."

[demo.layout.rendering]
text = "Rendering"
description = "A foldable section's title in the Layout tab, and the title of demo.layout.settings."

[demo.text.rich]
text = "[b]luna[/b] draws its own [color=#7fd4ff]rich text[/color]: [img width=32]checker.png[/img] a picture and [font=fonts/Inter_Regular.woff2]an imported font[/font]."
description = "A rich text label's BBCode. Keep the tags and both paths as they are."

[demo.language.zh-CN]
text = "简体中文"
description = "Simplified Chinese in its own words, in the language menu. Every language keeps it."
```

`examples/demo/assets/strings/zh-CN.strings.toml` (the `source` values are each message's real hash, §2.5):

```toml
# 演示的简体中文文本。
[demo.title]
text = "luna 演示"
source = "cbda0f37ea42067b"

[demo.panel.title]
text = "luna 界面"
source = "ffd3b6f219ac4780"

[demo.tab.controls]
text = "控件"
source = "7c1d7242b0508ca9"

[demo.dialog.drop_spheres]
other = "再往场景里投放 {count} 个球体？"
source = "90c472418f4eb77c"

[demo.containers.flow]
text = "流式布局 会把 子控件 排到 更多的 行 上"
source = "478a06699e8ab2c0"

[demo.layout.row]
text = "可滚动长列表的第 {index} 行"
source = "25648794f4217125"

[demo.layout.settings]
text = "{title}设置"
source = "17daee23de349f3a"

[demo.layout.physics]
text = "物理"
source = "e753b5a329756301"

[demo.layout.rendering]
text = "渲染"
source = "aa663c8a06468d3e"

[demo.text.rich]
text = "[b]luna[/b] 自己绘制[color=#7fd4ff]富文本[/color]：[img width=32]checker.png[/img] 一张图片，以及[font=fonts/Inter_Regular.woff2]一种导入的字体[/font]。"
source = "ea2493eb87673605"

[demo.language.zh-CN]
text = "简体中文"
source = "8749e34f06eb9522"
```

| Key | Holds | In |
|---|---|---|
| `text` | a message without plural forms | any table |
| `zero`, `one`, `two`, `few`, `many`, `other` | the forms of a plural message, chosen by `count` (§4.2); `other` is required | any table |
| `description` | what the message is for and where it shows, for translators and agents | English only |
| `source` | the English view's hash when the translation was made, 16 lower-case hex digits | translations only |

- **A message is a table holding `text` or plural keys.** A table holding neither is a level of ids. A message may have messages below it (`[menu]` with `text`, and `[menu.start]`).
- **A translation has the English message's shape.** A plain English message is translated with `text`; a plural one with the categories the language uses (English `one` and `other`, Chinese only `other`, Arabic all six). A category the language never selects is an error, so a translation does not carry dead forms.
- **No `description` in a translation**: it is English's, and an agent asked to translate reads it there (§11).

### 2.3 Ids

- **Dotted names.** Each part is letters, digits, `_` or `-` (`demo.language.zh-CN`), so it is a TOML bare key. TOML reads `[demo.layout.row]` as tables `demo` → `layout` → `row`, and the reader takes the path as the id; a quoted header (`["demo.layout.row"]`) would be one key with dots in it, which the reader refuses with the header to write instead.
- **Reserved parts**: `text`, `zero`, `one`, `two`, `few`, `many`, `other`, `description` and `source` are never id parts, and the top-level `assets` is the remap table.
- **A module's ids start with its prefix**: its name without a leading `luna.`, then a dot. `luna.ui`'s are `ui.*`, a module `game.hud`'s `game.hud.*`. The project's ids are free, and a project id equal to a module's replaces it, so a game can reword `ui.dialog.ok` in its own tables.
- **Text without an id is shown as written** (player names, debug text, `scene.json` in the demo's recent-files menu): only bound text is translated (decision 2).

### 2.4 Placeholders, plurals and markup

- **`{name}` inserts the argument `name`**; `{{` and `}}` are literal braces. A name is letters, digits and `_`. Anything else between braces (`{0}`, `{count, plural, …}`) is an error at its position: there is one placeholder form.
- **Plurals select on `count`** (§4.2). There is no select or gender form; one can be added later as another key form without changing these files (decision 3).
- **Markup is luna's BBCode**, read by rich text labels only (`luna-ui` `widgets/rich_text.rs:590-618`). A label that is not rich shows tags as text. A placeholder inside a tag's brackets (`[color={c}]`) is an error: the arguments are text, never markup, so an argument cannot open a tag. Paths in tags stay literal, as in `demo.text.rich`.

### 2.5 The `source` marker

`source` is `Item::hash64()` (FNV-1a 64 over the model's tagged form, luna-files §2.5) of the message's **English view**: a table of its English `text`, or of its plural keys, without `description` or `source`. It is the docs' marker (luna-files §8.7.2) applied to a message, so luna has one way to say a translation is behind (decision 9). Computed for real messages:

| Id | English view | `source` |
|---|---|---|
| `menu.start` | `{ text = "Start" }` | `87e8621085cbb69a` |
| `hud.keys` | `{ one = "You found {count} key.", other = "You found {count} keys." }` | `fccfa08c64f60f96` |
| `demo.dialog.drop_spheres` | `{ one = "Drop {count} more sphere into the scene?", other = "… spheres …" }` | `90c472418f4eb77c` |
| `ui.dialog.ok` | `{ text = "OK" }` | `923910ae231f594f` |
| `ui.progress.percent` | `{ text = "{value}%" }` | `37a2bc9172b6fd67` |

(#436 decision 1's `9c1f04a2d7e3b5a8` for `menu.start` was illustrative.)

- **Computed when the tables load**, natively, from a pack and in the browser alike, never from files or git.
- **A stale translation is shown and marked**: a slightly old Chinese sentence helps a Chinese player more than English (decision 9). `i18n.check` counts it, `i18n.missing.list` lists it with the English it should now say, and `check_strings` reports it without failing.
- **A translation without `source`** is stale, and `check_strings` fails on it, naming the value to write.

### 2.6 In packs

The cook writes each table as the model in compact JSON with keys sorted (`luna_data::json::write_sorted`), without `description` (packs are for players). `strings/zh-CN.strings.json` in the demo's pack begins:

```json
{"demo":{"containers":{"flow":{"source":"478a06699e8ab2c0","text":"流式布局 会把 子控件 排到 更多的 行 上"}},"dialog":{"drop_spheres":{"other":"再往场景里投放 {count} 个球体？","source":"90c472418f4eb77c"}},…
```

Static modules' tables are compiled in and never packed. Only the languages the package lists are packed (§12).

## 3. Languages

### 3.1 Tags and the list

- **Tags are BCP 47**, parsed by `icu_locale_core` through `luna_app::lang::parse`, the function the docs' `lang` uses (luna-files §8.7.3). A POSIX spelling (`zh_CN`) or a tag that does not parse is refused with a message naming the BCP 47 form (`write the language as a BCP 47 tag: zh-CN`).
- **The project lists its languages**: `[project] languages = ["en", "zh-CN"]`, English first and required; a list without it, or with it elsewhere, fails the project's load. A package may list fewer (§12). Without a project (tests, tools) the languages are English and every language a loaded table is in.
- **`luna::Project` reads the list** and writes it to `luna.i18n`'s singleton as the blob `luna-i18n::languages` (the tags, one per line), after enabling the modules; tests call `luna_i18n::set_languages`. Until map #406's F4 converts the project to `luna.toml`, the `.luna` form spells the same key (`languages = [en, zh-CN]`), and whichever of F4 and this work lands later converts the other's lines.

### 3.2 The fallback chain

A lookup in language L tries L, then the listed languages L reaches, then English (`luna_app::lang::chain` and `resolve`, luna-files §8.7.3): first CLDR's parents of L that are listed (`icu_locale_fallback`'s chain, compared in the form the fallbacker normalizes to), then the listed languages of L's language and script after likely subtags, those of L's likely region first. With `["en", "zh-CN"]` listed:

| Requested | Active | Why |
|---|---|---|
| `zh-CN`, `zh-Hans-CN` | `zh-CN` | the same language (`zh-Hans-CN` normalizes to `zh-CN`) |
| `zh`, `zh-Hans`, `zh-SG`, `zh-Hans-TW` | `zh-CN` | Chinese in Simplified script after likely subtags, as `zh-CN` is |
| `zh-TW`, `zh-HK`, `zh-Hant` | `en` | Traditional script, which `zh-CN` is not; never Simplified (decision 5) |
| `en-GB` | `en` | → `en-001` → `en` |
| `fr-FR` | `en` | not listed |
| `zh_CN` | — | refused; the active language stays |

*Changed by #457* (the user's decision, 2026-11-14): Simplified Chinese is listed as `zh-CN`, where it was `zh-Hans`, which `zh-CN`, `zh-SG` and `zh` reached through CLDR's chain alone. No chain reaches a listed `zh-CN` from `zh` or `zh-SG`, so the comparison by language and script follows the chain. With `zh-TW` listed too, `zh-TW`, `zh-HK` and `zh-Hant` reach it.

Each message falls back on its own: a message missing in `zh-CN` shows its English, the rest of the screen stays Chinese. luna-ui's same-language fallback, which could show Simplified to a Traditional reader (`text.rs:1131-1148`), goes.

### 3.3 The starting language and a switch

- **`I18nSettings.language`** (a symbol) is what is requested; empty, the default, means the system's. `I18nState.language` is the listed language shown. A project fixes it with `[singleton."luna.i18n"] I18nSettings = { language = "zh-CN" }`; a game's settings menu, a script or an agent writes it.
- **The system's languages** come from `sys-locale` (`get_locales`, the player's ordered preferences; `navigator.languages` in the browser through its `js` feature). The first whose chain reaches a listed language other than through the final English wins, else English: preferences `["fr-FR", "zh-CN"]` start a `["en", "zh-CN"]` game in Chinese.
- **The language is chosen when `luna.i18n` loads**, so modules enabled after it (luna-ui requires it) build their text in it. A later change is applied by `luna.i18n.switch` in `First`, which sets `I18nState` and sends `LanguageChanged { from, to }`; luna-ui's layout runs after it in the same frame, so no frame shows the old text in the new layout. `from` and `to` are equal when the active language's tables reloaded (§5.2), so the same handler rebuilds text after a translator's save.
- `set_language` writes the setting; `text` returns the old language until the next `First`, and `i18n.language.set` switches at once (§11).

### 3.4 The pseudo-locale `en-XA`

`en-XA` is built in (decision 10): requested like any tag and never listed, packed or chosen from the system. Each English message is turned into it when first asked for: letters `acdeghijklnorstuwyzACDEGHIJKLNORSTUWYZ` become `àçďéĝĥíĵķļñöŕšţüŵýžÀÇĎÉĜĤÍĴĶĻÑÖŔŠŢÜŴÝŽ` (Latin-1 and Latin Extended-A, which luna-ui's built-in Open Sans has), placeholders, `{{`, `}}` and BBCode tags are kept, and `~` is added for 40% of the characters outside them, rounded up, all inside `«…»` (not `[…]`, which is BBCode):

| English | `en-XA` |
|---|---|
| `Start` | `«Šţàŕţ~~»` |
| `Cancel` | `«Çàñçéļ~~~»` |
| `{value}%` | `«{value}%~»` |
| `{title} settings` | `«{title} šéţţíñĝš~~~~»` |
| `Drop {count} more spheres into the scene?` | `«Ďŕöp {count} möŕé špĥéŕéš íñţö ţĥé šçéñé?~~~~~~~~~~~~~~»` |
| `[b]luna[/b] draws its own [color=#7fd4ff]rich text[/color]` | `«[b]ļüñà[/b] ďŕàŵš íţš öŵñ [color=#7fd4ff]ŕíçĥ ţéxţ[/color]~~~~~~~~~~~~»` |

A text that overflows, a label that never changes (unbound) and a string built outside the tables all show at once. It plurals as English and shapes as `en`.

## 4. Resolving a message

### 4.1 `text(key, args)`

1. **Find the message** along the chain (§3.2): the project's tables, then the modules', in the active language, then each fallback. Not even in English: the result is the key itself, logged once per key (`luna.i18n: no message "demo.layout.colums"; nearest: demo.layout.columns`).
2. **Choose the form**: a plain message's `text`; a plural message's form for `count` (§4.2).
3. **Insert the arguments** (§4.3), isolating where the directions differ (§4.4).

Messages are parsed when their table loads (placeholders found, tags checked), so a lookup is a hash map access and a copy. LOC §5.3 measured a lookup with plural choice and substitution at 87.9 ns; the demo panel's 190 bound labels resolve in about 17 µs (derived), a small part of the 5.5–14.6 ms switch frame TEXT §9.3 measured.

### 4.2 Plurals

The category comes from `icu_plurals`' cardinal rules of the language the message was found in, applied to `count` as it is formatted (a `Decimal` with its fraction digits, so English `1` is `one` and `1.0` is `other`, as CLDR says). A form the message lacks uses `other`. A missing or non-numeric `count` uses `other` and is logged once. `en-XA` uses English's rules.

### 4.3 Arguments and numbers

| Argument | Rust | TypeScript, JSON | Inserted |
|---|---|---|---|
| integer | `Arg::Int(i64)` | a number that is integral below 2^53 | `icu_decimal`'s `DecimalFormatter` for the language: `12,345` in `en` and `zh-CN`, `12.345` in `de` |
| number | `Arg::Number(f64)` | any other finite number | the same, from the shortest round-trip digits (Rust's `{}` of the `f64`, parsed as a `Decimal`); `NaN`, `Infinity`, `-Infinity` are written as JavaScript writes them |
| string | `Arg::Str(String)` | a string | as given |
| message | `Arg::Message(String)` | `{ "key": "…" }` | that message resolved in the same language, without arguments (one level) |

- **One formatter for every target** (decision 4): QuickJS has no `Intl`, and the browser's would differ from the native result, so scripts call the same Rust (§5.5).
- **A missing argument** leaves `{name}` in the text and is logged once per key and name; an unused one is ignored.
- **Message arguments** carry built strings whose parts are themselves text: `{title} settings` takes `title = { key = "demo.layout.physics" }` and reads `Physics settings` or `物理设置`, where `format!("{title} settings")` fixed the English word order (TEXT §8).
- **No dates** (decision 4).

### 4.4 Isolation

Inserted text is wrapped in Unicode isolates when its direction differs from the message's, as MessageFormat 2's default bidi strategy does (UTS #35 Part 9): a string whose first strong character (by `icu_properties`' bidi class) is right-to-left, inserted into a left-to-right message, gets RLI…PDI, and a left-to-right one in a right-to-left message LRI…PDI. Numbers, strings without a strong character and strings of the message's direction are inserted bare. English and Chinese, both left to right, therefore get no isolates, so their window titles, logs, tests and `ui.find` read as written. luna-text gives the isolates no glyph and no advance (LOC §7.4). A message's direction is its language's: `luna_i18n::is_rtl` is the list in `luna-ui/src/layout/mod.rs:1150-1156` (`ar dv he fa ff ku ur`), moved.

## 5. The module `luna.i18n`

### 5.1 Data

| Name | Kind | Holds |
|---|---|---|
| `luna-i18n::I18nSettings { #[symbol] language }` | component on the singleton, input | the requested tag; empty for the system's |
| `luna-i18n::I18nState { #[symbol] language }` | component on the singleton, output | the active language |
| `luna-i18n::LanguageChanged { #[symbol] from, #[symbol] to }` | channel | each change, and each reload of the active tables (`from == to`) |
| `luna-i18n::languages` | blob on the singleton, input | the listed tags, one per line |
| `luna-i18n::fonts` | blob on the singleton, input | 16-byte records: font entity (`u64`), language symbol (`u32`, 0 for a script), script tag (`[u8; 4]`, zero for a language); declared with `luna_scene::entity_blob(registry, "luna-i18n::fonts", 16, 0)`, so the residency mark holds them (§7.2) |
| `luna-scene::asset_remaps` | blob on the `luna.assets` singleton, written by `luna.i18n` | 16-byte records sorted by the first: asset id → asset id, the active language's remaps (§8) |

The tables, parsed messages, plural rules and decimal formatters are the module's cache (a `luna_app::Slot`), which `text` reads through the Registry as `luna_scene::load_asset` reads its database. A snapshot carries the settings and the state; a restored App reads the tables again.

### 5.2 Systems

- `luna.i18n.switch` (`First`, label exported): resolves `I18nSettings`, applies a change (§3.3), recomputes the remaps (§8), and applies tables a watch or a module reload replaced.
- `luna.i18n.watch` (`Last`, native): every `AssetSettings.watch_ms`, the size and time of the project's and hot and script modules' table files, as the asset watch polls its files (`luna-scene/src/import.rs:765-818`). A changed file is read again; when it is in the active language's chain, `LanguageChanged { from: L, to: L }` follows. This is how an agent's saved translation reaches the running game (decision 10). Static modules' embedded tables change with a rebuild, or are read from `<root>/<path>` when the App has a docs root (`App::set_docs_root`, modules.md "Structured docs"), as their docs are.

### 5.3 Where tables come from

- **Static modules**: `Module::strings()` beside `Module::docs()` (`luna-app/src/module.rs:396-399`) returns `(path, JSON)` pairs. The crate's `build.rs` calls `luna_data::build::json("strings/zh-CN.strings.toml")` per file, which fails the build on a broken table with its `path:line:col`, and `luna_i18n::strings!("crates/luna-ui": "strings/en.strings.toml", "strings/zh-CN.strings.toml")` includes the JSON, so the web module parses no TOML. The first literal is the module's directory from the root of its repository: each embedded table is named by the path an agent edits (`crates/luna-ui/strings/zh-CN.strings.toml`), which `i18n.check` gives as `path` and `i18n.missing.list` builds `write_to` from.
- **Hot and script modules**: the host reads `strings/` beside the manifest natively, or `strings/<module>/` from the mounted packs.
- **Every module's tables reach `luna.i18n`** through `ModuleExports.strings` (`module.rs:732-738`) and `on_module_enabled` (`:494-499`), which calls back for modules enabled before `luna.i18n` too. A module enabled again replaces its tables; there is no disable hook, so a disabled module's tables stay until then, adding only ids under its own prefix.
- **The project**: `luna_scene::project_files(registry, "strings/")`, a new contract function of `luna.assets`: the files under that directory of the project root natively, or the pack entries under that path (`Pack::get_path`, `luna-scene/src/pack.rs:239`, with a prefix listing beside it), newest mount first. `luna.i18n` does not require `luna.assets`; it reads the project's tables when `luna.assets` is enabled, before or after it.

### 5.4 Rust

```rust
use luna_i18n::{args, msg};

// A one-off string: the confirmation dialog's question for 20 spheres.
let q: String = luna_i18n::text(&app.registry, "demo.dialog.drop_spheres", args! { count: 20 });

// Text that a label shows and keeps showing in the active language.
luna_ui::set_text(registry, label, msg("demo.layout.settings").with(args! { title: msg("demo.layout.physics") }));

// Plain text, never translated.
luna_ui::set_text(registry, item, "scene.json");
```

| Function | Does |
|---|---|
| `text(&Registry, key: &str, args: Args) -> String` | §4; the key when nothing has it |
| `args! { name: value, … }` | `Args`, each value `impl Into<Arg>` (integers, floats, `&str`, `String`, `Message`) |
| `msg(key) -> Message`, `Message::with(Args)` | a message to bind or pass |
| `Text` (`Plain(String)` or `Message(Message)`), `From<&str>`, `From<String>`, `From<Message>`; `resolve(&Registry, &Text) -> String` | what UI helpers and `set_title` take |
| `language(&Registry) -> String`, `languages(&Registry) -> Vec<String>` | the active and the listed languages |
| `set_language(&mut Registry, tag) -> Result<(), LangError>` | writes `I18nSettings`; refuses a tag that does not parse |
| `set_languages`, `set_fonts(&mut Registry, key, &[Entity])` | the project's list and fonts, for tests and Apps without a project |
| `is_rtl(language) -> bool` | §4.4 |
| `testing::check_strings(dir, prefix) -> Result<StringsReport, Vec<String>>` | §10 |

Code that builds text itself (outside a binding) rebuilds it on `LanguageChanged` (decision 8). The demo's flow buttons, one per word of `demo.containers.flow`, are rebuilt by its `demo.ui` system when the event arrives (§13).

### 5.5 TypeScript

```ts
import { i18n } from "luna";
import { LanguageChanged } from "luna.i18n";

// The HUD's line for the keys the player holds, in the active language. The system that
// writes it builds it again when luna.registry.events(LanguageChanged, since) has a new event.
const line = i18n.text("hud.keys", { count: keys });
i18n.text("demo.layout.settings", { title: { key: "demo.layout.physics" } }); // "物理设置"
i18n.language();           // "zh-CN"
i18n.languages();          // ["en", "zh-CN"]
i18n.setLanguage("zh-Hans"); // zh-CN from the next frame
i18n.setLanguage("zh_CN"); // throws Status INVALID, naming zh-CN
```

- `luna.js` gains `export const i18n` beside `math` (`luna-script/src/runtime/luna.js:13`), `luna.d.ts` its declaration (beside `math`, `luna.d.ts:22`), and the raw function table (`luna-script/src/raw.rs:1065`) `i18n_text(key, args_json)`, `i18n_language()`, `i18n_languages()` and `i18n_set_language(tag)`, each calling `luna-i18n`. QuickJS natively and the browser's realm (`web.rs`) bind the same raw functions, so a script gets the Rust result on every target.
- `"luna.i18n"` is a contract module like `"luna.scene"`: its components and channel come from `luna.i18n`'s contract.
- **The compiled form** (ADR 0042) compiles strings later (compiled-scripts §2.1, "strings as values"), so a function that calls `i18n.text` runs interpreted until then, which gives the same result by construction (decision 8 asks for equal results, and this is the interpreter's).

### 5.6 C and hot modules

They reach localization through data: `UiText`, `text_args`, `I18nSettings`, `I18nState` and `LanguageChanged` are ordinary Registry data. A string-returning call for them is §19's.

### 5.7 As built (L1)

`crates/luna-i18n` (#448), where the text above is less precise or differs:

- **`luna_app::lang`** (written here ahead of F6, which reuses it): `parse(tag) -> Result<String, LangError>` returns the canonical spelling (`zh-cn` is `zh-CN`) and refuses a tag holding `_`, `.` or `@` with the BCP 47 form (`zh_CN`, `en_US.UTF-8`: `write the language as a BCP 47 tag: zh-CN`); `chain(tag, languages) -> Result<Vec<String>, LangError>` lists the given languages the CLDR chain reaches, in order, English only when the chain reaches it (`en-GB` does, `fr` does not), which is how "a system language that reaches a listed one other than through the final English" is decided; `resolve(tag, languages)` is the chain's first, else `en`. *Changed by #457*: `chain` then lists the given languages of the tag's language and script after likely subtags, the tag's likely region first (§3.2), and `spelling(tag)` names Chinese by its region: `zh`, `zh-Hans` and `zh-Hans-CN` are written `zh-CN`, `zh-Hant` `zh-TW`; another region is a language of its own (`zh-HK`, `zh-SG`), and a script its region does not imply is kept (`zh-Hans-HK`). `LangError` is `luna_app::lang::LangError(String)`; `luna_i18n` re-exports it.
- **Module tables**: `Module::strings() -> Vec<StringsFile>`, an enum: `Embedded(path, json)` for a static module (what `strings!` gives) and `File(path)` for a table read when needed (TOML, JSON when the name ends in `.json`), which is what a hot module gives: the `*.strings.toml` files of `strings/` beside its library and manifest. `ModuleExports.strings` carries them. Script modules' tables are L6's. `luna_data::build::json(path)` writes `OUT_DIR/<path>.json`, keeping the directories (F1 wrote `OUT_DIR/<file name>.json`), so `strings!("crates/luna-ui": "strings/en.strings.toml")` includes `OUT_DIR/strings/en.strings.toml.json`.
- **The project's tables** are the files directly in `strings/` that `luna_scene::project_files(registry, "strings/")` lists: `Vec<(path, bytes)>`, each path once, the newest mount's entry first, then the older mounts', then natively the files below that directory of the root (recursively, sorted). `strings/<module>/` is left to L6. `Pack::list(prefix)` is the prefix listing.
- **Ids**: a table is a message when `text` or a plural key holds a string; a reserved word naming a table is refused at the key (`[menu.source.code]` at `source`'s column). §2.2's and §13's `demo.text.rich` uses `text` as an id part, which §2.3 reserves, so the reader refuses it: L7 names it otherwise (`demo.rich_text`). The top-level `assets` table is skipped until L8. A message with a broken form (a placeholder in a tag, `{0}`, `{count, plural, …}`, a lone `{` or `}`) is refused whole; its position is the character in the string, counted from the opening quote (an escape or a multi-line string before it shifts it). A `source` that is not 16 lower-case hex digits counts as stale and fails `check_strings`.
- **Choosing the language**: at load and whenever a module's tables arrive (`on_module_enabled`, the project's when `luna.assets` is enabled), so a language whose table comes later is chosen then and `LanguageChanged` is sent; the first choice at load sends none. Without a project list the languages are English, then the tables' languages sorted by tag. A tag the settings hold that does not parse is logged once per write (`luna.i18n: I18nSettings.language: write the language as a BCP 47 tag: zh-CN`). `testing::set_system_languages(&[&str])` replaces the system's list for the calling thread.
- **Resolving**: a message argument resolves from the language the outer message was found in, down its chain, so an outer message shown in English takes its arguments in English. A string `count` that is a number (`"1.0"`) chooses its form by its digits and is inserted as written; a count that is no number logs `<key>: count "many" is no number; showing the form other`, and a missing one logs as a missing argument (`<key>: no argument count`). A key nothing has logs `no message "<key>"; nearest: <id>`, the nearest English id by edit distance. `ar` writes Latin digits (ICU4X 2.4's data). `en-XA` is built from the whole English table when it becomes active, not per message.
- **The watch** reads the project's tables and modules' table files again every `AssetSettings.watch_ms` (`AssetSettings::default()` without `luna.assets`) and compares their bytes, not their size and time; a change in any language of the active chain, English included, sends `LanguageChanged { from: L, to: L }` from the next `luna.i18n.switch`. Static modules' embedded tables are not read from the docs root.
- **Checks**: `check_strings(dir, prefix)` takes the ids' prefix with its dot (`ui.`, empty for a project) and names it in `this module's ids start with ui.; …`, since it is not given the module's name. Besides the slice's rules it fails on an id English lacks (with the nearest), `source` in English, a translation of another shape, a malformed `source`, a file name that is not canonical, and a plural message lacking a category its language selects. Placeholders and tags are compared as multisets, each as often as the form that holds it most. `StringsReport { languages: Vec<LanguageReport { module, language, missing, stale }> }`, each entry a `Behind { id, source }` with the `source` to write; `module` is the prefix without its dot, or `project`. `testing::report(&Registry)` gives the same report of the tables loaded, per module and language.
- **Crate**: features `contract` and default `module` as every module crate (`crates/luna/tests/paradigm.rs` lists it); `icu_decimal` with `alloc` and `icu_provider` with `sync`, so the cache is shared between threads. `LanguageChanged`'s channel keeps 64 events. Its docs directory, `crates/luna-i18n/docs`, holds the files of `I18nSettings`, `I18nState` and `LanguageChanged`, and its tests run `check_docs`; it runs no `check_module`.
- **luna-ui**: `UiTranslation`, `TRANSLATIONS_BLOB`, `spawn_translation`, `UiLabel::auto_translate`, the cache's catalogs, logs and locale symbol, the catalog lookup in `shown_text`, the translation test (`tests/text.rs`) and the doc entries are gone. `set_locale`, `UiSettings::locale`, `is_locale_rtl` (the list `luna_i18n::is_rtl` copies) and the three right-to-left layout tests (`tests/control.rs`, `tests/gpu.rs` Hebrew and Arabic) stay until L2 moves the locale to the active language: they test the locale's layout direction, not the catalogs.

## 6. The UI binding

### 6.1 `UiText` and its blobs

```rust
component! {
    /// The messages an element shows, by id; 0 leaves that text as written.
    pub struct UiText {
        #[symbol] pub key: u32,      // what the element shows (§6.2)
        #[symbol] pub tooltip: u32,  // its tooltip
        #[symbol] pub name: u32,     // its accessibility name
    }
}
```

- **`luna-ui::text_args`**: the arguments, a JSON object (`{"count": 3}`, `{"title": {"key": "demo.layout.physics"}}`), shared by the three messages. Once F2's codec v3 exists luna-ui gives the blob a codec, so an entity file writes it as a table; before, it is a text blob, written as a string (whichever lands later adds the codec).
- **`luna-ui::text_keys`**: for a tree item, the key of each column's `cell_text`, and for a tree, of each of its `column_titles` (`widgets/tree.rs:45-51`), separated by NUL as those blobs are; an empty key leaves that column as written.
- An entity file binds a HUD label as data (the form after F2):

```toml
[[entity]]
name = "hud/keys"
# … the label's UI components …
UiText = { key = "hud.keys" }
text_args = { count = 3 }
```

### 6.2 What `key` binds, per kind

| Element | `key` gives | As written today in |
|---|---|---|
| labels, buttons, check boxes and buttons, link buttons, menu items, tabs, foldable titles, item list items, dialog text | the shown text | blob `luna-ui::text` |
| line edits, text edits | the placeholder; the edited text is the player's | `luna-ui::placeholder` (`line_edit.rs:42-43`) |
| rich text labels | the BBCode | `luna-ui::text` |
| tab container pages | the tab's title | `luna-ui::name` (`tab_container.rs:34`) |
| tree items, trees | nothing: `text_keys` binds the columns | `cell_text`, `column_titles` |

`tooltip` replaces the `luna-ui::tooltip` blob (`input/tooltip.rs:21`) and `name` the `luna-ui::a11y_name` blob (`a11y/mod.rs:38`). A bound element's blob keeps what code wrote and is not shown while the key is set: the binding is the input, the resolved text is derived.

### 6.3 Resolving and relayout

- **The resolved text lives in luna-ui's text cache**, not the Registry: per bound entity its shown text, tooltip and name. `shown_text` (`text.rs:1131`) returns it, accessibility reads it (`text_of`, `a11y/roles.rs:276-278`; the name, `a11y/mod.rs:188`; the tooltip, `:147`; a placeholder, `roles.rs:372`), the tooltip window shows it (`input/tooltip.rs:37-55`), and `ui.find` matches it.
- **Resolved again** when `UiText` or `text_args` change (change logs), and for every bound entity on `LanguageChanged`. A result equal to the last marks nothing; a different one marks the node for measure and paint, as a text blob write does today (`ui.md` §3.4). The paragraph language becomes `I18nState.language` (`text.rs:697-699`, `:1198-1201`, `:1222`), and `UiRichText.language` 0 (`widgets/rich_text.rs:77`) means the active language.
- **Layout direction**: `UiSettings::root_layout_direction`'s `DIR_LOCALE` (`components.rs:24`) is renamed `DIR_LANGUAGE`, and right to left comes from `luna_i18n::is_rtl` of the active language (`layout/mod.rs:1094-1107`).
- **Player edits clear a key**: an editable tree cell the player edits loses its column's key, as it keeps no translation today (`tree_view.rs:1311`).
- **Cost**: TEXT §9.3 measured the demo panel switching with catalogs at 9.7–14.6 ms for the first switch (new glyphs rasterized) and 5.5–7.1 ms later; a binding redoes the same work, and resolving adds about 17 µs (§4.1).

### 6.4 Helpers

luna-ui's helpers that take text take `impl Into<luna_i18n::Text>`, so a `&str` call stays as it is and a `Message` binds: `set_text` (`text.rs:301`), `menu::add_item` (`widgets/menu.rs:415-427`), `option_add_item` and `menu_bar_add_menu` (`menu_button.rs:351-370`, `:457-472`), `add_tab` (`tabs.rs:801`), `tree::set_item_text` and `set_column_title` (`tree.rs:1231`, `:1630`), the tooltip setter and `add_dialog_cancel_button` (`dialog.rs:409-417`). A `Plain` writes the blob and clears the key; a `Message` writes the key and `text_args`.

### 6.5 What goes

No compatibility (decision 2): `UiTranslation` and blob `luna-ui::translations` (`text.rs:43-44`, `:264-297`), `spawn_translation` (`:428-442`), `set_locale` (`:444-450`), `UiLabel::auto_translate` (`:181-182`, `:214`), the cache's catalogs and locale (`:559-562`, `:575-646`, `:938-953`), the catalog lookup in `shown_text` (`:1131-1148`), `UiSettings::locale` (`components.rs:235`) and the `en` it interns at load (`lib.rs:298-302`), and the tests that used them (`tests/text.rs:90-113`, `tests/control.rs:319-327`, `tests/gpu.rs:1482`, `:1496`). The text cache, `text::UiText` (`text.rs:551`), is renamed `TextCache`, freeing the name for the component.

### 6.6 luna-ui's built-in strings

The 116 sites of TEXT §2.6 (90 drawn, 26 only announced) become messages in `crates/luna-ui/strings/en.strings.toml` and `zh-CN.strings.toml`, bound by the widgets that show them. Excerpt:

```toml
# luna-ui's built-in text in English. Every id starts with `ui.`.
[ui.dialog.ok]
text = "OK"
description = "A dialog's accept button."

[ui.dialog.cancel]
text = "Cancel"
description = "A dialog's cancel button."

[ui.edit.select_all]
text = "Select All"
description = "An item of the context menu of line edits, text edits and selectable rich text."

[ui.progress.percent]
text = "{value}%"
description = "A progress bar's label; value is the percentage, a whole number."

[ui.file_dialog.title.open_file]
text = "Open a File"
description = "The file dialog's title when it opens one file; the system's native dialog shows it too."

[ui.file_dialog.refresh]
text = "Refresh files."
description = "The tooltip of the file dialog's refresh button."

[ui.color_picker.channel.hue]
text = "Hue"
description = "The accessibility name of the colour picker's H slider."

[ui.key.ctrl]
text = "Ctrl"
description = "The Control key in a menu item's shortcut, as in Ctrl+S."
```

```toml
[ui.dialog.ok]
text = "确定"
source = "923910ae231f594f"

[ui.dialog.cancel]
text = "取消"
source = "19f374ec0d4e96ff"

[ui.edit.select_all]
text = "全选"
source = "7e893a0c52cff3ea"

[ui.progress.percent]
text = "{value}%"
source = "37a2bc9172b6fd67"

[ui.file_dialog.title.open_file]
text = "打开文件"
source = "a16e6779fe01dc4b"

[ui.file_dialog.refresh]
text = "刷新文件列表。"
source = "4249eddf7e883cdb"

[ui.color_picker.channel.hue]
text = "色相"
source = "29da9ceb26fd4a92"

[ui.key.ctrl]
text = "Ctrl"
source = "d9930099c8df8432"
```

- **The progress label** (`widgets/range/progress.rs:263`, `:314-318`) is `ui.progress.percent` with `value`, so the number is formatted for the language and a language that writes `%40` (Turkish) says so in its message.
- **Accelerator names** (`widgets/menu.rs:815-834`) are messages because some languages rename keys (German writes `Strg`); Chinese keeps `Ctrl`.
- **The native file dialog's title** (`widgets/file_dialog.rs:1966`) is resolved before it is handed to the system.
- Groups (by TEXT §2.6): `ui.file_dialog.*` 41, `ui.color_picker.*` 31 (with the accessibility names of the 19 announced-only sites they own), `ui.graph.*` 8, `ui.edit.*` 7 (one set for line edits, text edits and rich text, `rich_text_input.rs:420-431`), `ui.key.*` 5, `ui.dialog.*` 2, `ui.progress.*` 1, and the accessibility words `ui.a11y.*` (`folder`, `file`, ` connected to …`, the graph slot actions, `a11y/roles.rs:851-867`, `:938`, `:965-970`, `:1043`).

### 6.7 As built (L2)

`crates/luna-ui` (#449), where the text above is less precise or differs:

- **`UiText`** is §6.1's, documented in `docs/ui.luna` with `text_args` and `text_keys`. `text_args` is not shared: each binding keeps the arguments it was bound with. The key's sit at the top level, as §6.1's entity file writes them; the tooltip's, the name's and each tree column's under `@tooltip`, `@name` and `@<column>` (`{"count": 3, "@tooltip": {"count": 1}}`), names no argument can have, since an argument name is ASCII letters, digits and `_`. Binding a message without arguments drops only its own; the blob goes when no binding has any. The blob holds the JSON text of the object; `Args::from_json` and `Args::to_json` (luna-i18n, which gains `serde_json`) read and write it: an integral number below 2^53 is an integer, another number a number, a string a string, `{"key": id}` a message, anything else is skipped.
- **Helpers**: §6.4's list, plus `menu::add_check_item`, `add_separator` and `add_submenu_item`, and `a11y::set_name`. luna-ui had no tooltip setter (callers wrote the blob), so `input::set_tooltip(registry, e, text)` is new. `add_dialog_button` keeps `&str`; `add_dialog_cancel_button` binds. `Text` converts from `&T` for every `T: AsRef<str>`, so calls passing `&&str` or `&String` compile as before. A tree cell's `Plain` writes `cell_text` and clears that column's key; the blob `text_keys` is removed when no column keeps one. On a line edit or a text edit, `set_text` with plain text writes the field's text and keeps the placeholder's key.
- **What an element shows** is `text::shown(registry, e)`: its resolved key, else its `text` blob; a text field's is the player's text whatever its key. `text::text` stays the blob, what code wrote. `tab_title`, `item_text`, `item_texts`, `column_titles`, menu items' and option buttons' copies, a dialog's label and a foldable's title read the shown text.
- **Resolving** runs at the start of layout and again after each `text::sync`, so a binding a widget writes while it syncs resolves in the same frame. The cache keeps per bound entity its key, tooltip, name and tree columns. A result that differs from the last writes the entity's `UiText` again unchanged (a tree item without one, its `UiTreeItem`), and the trackers that take a text blob write take that: layout measures the node, drawing repaints it, accessibility sends it, a line edit shows it; the resolver skips its own writes. A switch from `en` to `zh-CN` of three labels, one reading `OK` in both, shapes one paragraph and measures what writing one label's text measures.
- **The paragraph language** is `luna_i18n::language`, English without `luna.i18n`. A label whose text a switch leaves alone keeps the paragraphs it shaped in the old language until it is measured again for another reason; TEXT §9.3's locale change reshaped all 175 paragraphs. Rich text lays out every frame, so `UiRichText.language` 0 follows a switch at once (`Paragraph::language` and `LaidPara::language` in luna-text expose it).
- **Right to left**: layout compares the active language's direction with the last run's, and a flip lays every root out again (a node whose own text did not change would otherwise keep its mirrored place).
- **Placeholders**: a line edit's key gives the placeholder it draws and announces. luna's text edits draw none and announced none; they now announce theirs (the `placeholder` blob or the resolved key), so a text edit's key gives the announced placeholder.
- **Tab container pages**: on each sync a tab takes its page's key and the key's arguments as its own binding, so it resolves and follows a switch as any label; its `text` blob keeps the page's `name` it was given, which shows again once the page's key goes.
- **The codec**: `luna.ui_import` provides `luna.ui_import.codec.v3` for `text_args` (a table value in, the JSON object out, and back), since luna.ui_import already works with luna.scene (its font importer) and luna.ui does not, so a UI without luna.scene still loads. `text_keys` stays a string, as `cell_text` is.
- **`luna.ui` and `luna.i18n`**: the module table adds `luna.i18n` before `luna.ui` when it is missing; luna.ui's manifest does not require it, since that would make every App and harness that adds `UiModule` add `I18nModule` first. Without `luna.i18n` (`UiTestApp`, the C API's `luna_ui_add_module`) a bound element shows its key, and the layout is left to right.
- **`ui.find`** (listed as not built in `ui.md` §11.1) is built here with the text filter only: `{"text": substring}` matches the visible nodes' shown text and returns `nodes` with `entity`, `text` and `rect`. The demo's catalog keeps it, since eval cannot read text that lives in the cache.
- **Tables that arrive or change while the language stays** (luna-i18n): replacing an owner's tables, whether the watch read them again or a module was enabled or reloaded, makes the next switch send `LanguageChanged` from and to the active language when a table of the active chain arrived, changed or went. L1 sent it only from the watch, so text bound to a module enabled later, or to a hot module reloaded with new tables, kept its key or its old text.
- **Gone**: `UiSettings::locale`, `set_locale`, the interned `en`, `is_locale_rtl` and `DIR_LOCALE` (now `DIR_LANGUAGE`). The right-to-left tests (`tests/control.rs`, the Hebrew and Arabic ones in `tests/gpu.rs`) choose Arabic through `luna.i18n`.

### 6.8 As built (L3)

`crates/luna-ui` (#450), where §6.6 is less precise or differs:

- **123 messages, not 116**: `ui.color_picker.*` 45, `ui.file_dialog.*` 41, `ui.a11y.*` 13, `ui.graph.*` 9, `ui.edit.*` 7, `ui.key.*` 5, `ui.dialog.*` 2, `ui.progress.*` 1; 90 drawn (tooltips and the native dialog's titles among them) and 33 only announced. TEXT §2.6 counted sites, and one message serves several (`ui.color_picker.plane.hs` names three shapes' square, `ui.edit.*` three widgets' menus). Messages for sites TEXT did not list: the graph edit's zoom label (`ui.graph.zoom`, `{value}%` as the progress bar's), the intensity slider's letter `I`, a swatch's and a colour picker button's name (`ui.color_picker.color`, `Color #{code}`), the picker square's spoken values with their units (`ui.color_picker.component.*`, `hue {value} degrees`), the pieces of a graph slot's description (`ui.a11y.graph.slot`, `.input`, `.output`; `connected to {nodes}` is TEXT's ` connected to …`) and a video player's state (`ui.a11y.video.*`). `ui.file_dialog.sort`, `ui.color_picker.mode` and `ui.color_picker.shape` are each a tooltip or a name and the parent of their menu's items (§2.2: a message may have messages below it). A swatch's tooltip is two whole messages (`ui.color_picker.swatch`, `.recent_swatch`), not TEXT's two parts joined, so a translation words the lines as one. 20 messages read the same in Chinese: the key names (`Command` included), `RGB`, `HSV`, `OKHSL`, `Hex`, the channel letters and the two percentages.
- **The Chinese wording** is written here: the wording §13 measured was never committed (TEXT §8). The table holds 183 distinct hanzi. The table is `zh-CN.strings.toml` (written as `zh-Hans` and renamed with #457).
- **Without `luna.i18n`, luna-ui's own text reads in English**, where §6.7 shows a bound element's key: `text::message` asks `luna.i18n`, and when it gives the key back, luna-ui fills its English message from its embedded table, inserting arguments as written (numbers without grouping). `UiTestApp`, the C API's `luna_ui_add_module`, raw Apps that add `UiModule` and their goldens draw what they drew before. Text bound to other modules' keys still shows its key there.
- **Resolved in code** where no binding fits, and so followed by the frame after a switch: shortcut texts (`Ctrl+Shift+S`, joined key names) when a menu syncs, and what a reader is told when it is described (a file dialog's title, `folder`/`file`, the picker's shapes and values, slot descriptions and actions, a video's state). When the language changes, every node a reader holds is described again and the reader is sent those whose description differs: the nodes with such words, beside the ones whose bound text changed. *Changed by #517*: a reader describes them again on every `LanguageChanged`, so also when the active language's tables were read again (an agent's saved translation), not only when the language's name changes.
- **Binding a message an element already binds with the same arguments writes nothing**, so widgets bind every frame (the progress percentage, the zoom label, the file dialog's accept button, the picker's letters and code label) without making layout or a reader take the element again.
- **Checks**: `check_strings` does not require an English `description`, so `luna_ui_tables_pass_check_strings` checks it; it also fails on an English message with plural forms, `{{` or `}}`, which the English luna-ui fills without `luna.i18n` does not read. `en_xa_reaches_every_built_in_string` also checks that the same widgets in English say every message (`ui.key.command` only on Apple), so no message is unbound and the sweep reaches every site; in `en-XA` every text it collects that has a Latin letter starts with `«`, apart from what the test wrote itself (file names, file types, titles, the fields' text, the code `Color(2, 0, 0)`).
- **Left in English on purpose**: the role in the focus announcement made without a reader (`OK, button`, from `ROLES`, which agents also read), key names other than the five modifiers in a shortcut (`Enter`, `F5`, `Delete`, as Godot writes them; Chinese UIs keep them), the expression form `Color(r, g, b)` and the hex prefix `#` (code), numbers in spin boxes (§18), and the punctuation joining parts (`{description} ({patterns})` in the file type list, `, ` between a description's parts).

## 7. Fonts

### 7.1 `[fonts]`

```toml
# luna.toml: the Chinese face for Simplified Chinese text, cut to the packed tables' characters.
[fonts]
zh-CN = ["@fonts/NotoSansSC-Regular.ttf"]

# A game where players type names in Chinese keeps the whole font instead.
# zh-CN = { fonts = ["@fonts/NotoSansSC-Regular.ttf"], full = true }
```

- **A key is a language tag or a four-letter ISO 15924 script** (`Hani`, `Arab`). A value is an array of font references, or a table with `fonts` and `full` (decision 6's `full = true`).
- **A package's `[fonts]`** replaces the project's entry for each key it names, so a desktop package can keep a font whole that the web package cuts.
- `luna::Project` loads each referenced font and writes the records of `luna-i18n::fonts` (§5.1); tests call `luna_i18n::set_fonts`. Until F4 the `.luna` project spells the same section.

### 7.2 At run time

- **Every listed language's fonts are held from the start**: `luna-i18n::fonts` is a declared entity blob, so the residency mark finds them in use and never unloads them. A switch therefore loads no font, and no frame stalls on one (decision 6; TEXT §9.3 measured up to 124 ms when a whole WOFF2 loads inside a frame). A cut font costs little to hold: the demo's Chinese font is about 110 KB as packed (§14).
- **luna-text tries the active language's fonts before the script fallbacks.** `FontDb` (`luna-text/src/fonts.rs:162-185`) gains `set_language_fallbacks(&[FontId])`, and `select` (`shape.rs:690-704`) tries the element's stack, then those fonts, then the script fallbacks. luna-ui sets them from `luna-i18n::fonts` and `I18nState` on every switch: the active language's fonts first, then the other listed languages' in list order, so a language menu's `简体中文` draws in an English game. Script keys join the script's fallbacks with the fonts whose `luna-ui::scripts` blob names it (`text.rs:321`, `:850-876`). Where Simplified and Traditional differ, the active language's face wins (decision 6).
- **The packed font is sfnt.** The cooker writes the cut font uncompressed (§7.3), so loading it is parsing it: 0.02 ms for a whole OpenType face against 117–124 ms to decode the same as WOFF2 (TEXT §9.3). In development the importer keeps the source file as today.

### 7.3 Cutting fonts in the cooker

- **What a font keeps**: the characters of every table the package carries (the project's and its script and hot modules' from their files, and the static modules' compiled in, which `luna.assets` keeps from `ModuleExports.strings` as `luna.i18n` does), in every packed language, plus a base set: ASCII `U+0020–007E`, CJK symbols and punctuation `U+3000–303F`, full-width forms `U+FF01–FF5E` and `‘’“”…·—` (260 characters). Every language's characters go into every cut font, so a language name or a quoted word in another script draws wherever the font has it.
- **How**: the cooker imports each font with blob `luna-scene::keep_chars` (UTF-8) on the import's settings entity (`api/luna.assets.importer.v2.luna`: entry 0 takes `luna-scene::Import { asset, source, settings }`). The font importer (`luna.ui_import.font`, `luna-ui/src/import.rs:62`) decodes WOFF and WOFF2 with `wuff` (in the lock), cuts with `luna_text::cut(bytes, face, &chars)` (native only), and stores the sfnt in `font_data`. It writes the requested characters the font lacks to `luna-scene::lacking_chars` on the asset. The import key hashes `keep_chars` with the settings, so each character set is a cache entry of its own.
- **The cutter is `skera` 0.4.0**, the fontations project's port of HarfBuzz's subsetter: it keeps `cmap`, `GSUB`, `GPOS`, `GDEF`, `glyf`, `gvar`, `hmtx`, `name`, `OS/2` and `post` and passes `fvar`, `avar` and `STAT` through, with HarfBuzz's default layout features, so the cut font shapes as the whole one. It depends on `skrifa` 0.44 and `write-fonts` 0.50, the fontations line luna-text already links (`skrifa` 0.44, `read-fonts` 0.41), so no second copy comes in. Decision 6's first candidate, `subsetter` (typst), writes fonts "most likely unusable in any other contexts than PDF writing" (its README); a shaper needs the layout tables it drops.
- **TrueType outlines only.** `skera` cuts CFF and CFF2 from 0.10.0, which is on fontations' `read-fonts` 0.47, ahead of the 0.41 that parley pins. A font with CFF outlines in a cut language fails the cook: `fonts/NotoSansCJK-Regular.otf: CFF outlines cannot be cut yet; use a TrueType build of the font or keep it whole (full = true)`. Noto Sans SC from Google Fonts is TrueType with a weight axis (`ofl/notosanssc/NotoSansSC[wght].ttf`).
- **Coverage**: for each cut language, the characters of its tables that none of its fonts has, from `lacking_chars`, are listed in the cook's result per language and message (`zh-CN: 渲 (demo.layout.rendering) is in no font`); `luna-asset pack` prints them. GB 2312's 3,755 most common hanzi lack `渲`, so a font cut to them before it reaches the project shows the check working on the demo's own text.
- **Whole fonts** (`full = true`): imported and packed as they are, for text players type (decision 6). A packaged whole font is held like a cut one (§19: holding only the active language's whole fonts).

### 7.4 As built (L4)

`luna-text`, `luna-i18n`, `luna-ui` and `luna` (#451), where the text above is less precise or differs:

- **`FontDb`** gains `set_language_fallbacks(&[FontId])` and `language_fallbacks()`; `select` tries a span's stack, then the language fallbacks, then the grapheme's script's. Setting either kind of fallback bumps one revision, so every paragraph reshapes (the paragraph's `script_revision` is now `fallback_revision`).
- **A key** is read by `luna_i18n::font_key(key, languages) -> Result<FontKey, LangError>`, which the project and `set_fonts` share; `FontKey` is `Language(String)` or `Script([u8; 4])`. Four ASCII letters are a script: a Unicode script value some character has, by the ISO 15924 code luna-text names it with (icu_properties' short names, `thai` is `Thai`), so text can be found in it. ICU's writing-system codes no character has are refused with what to write: `Hans` and `Hant` "the script `Hani`, or the language `zh-CN`" (or `zh-TW`), `Jpan` "the scripts `Hani`, `Hira` and `Kana`, or the language `ja`", `Kore` "the scripts `Hang` and `Hani`, or the language `ko`"; an alias (`Qaac`) names the code (`Copt`). Any other key is a language, parsed (`zh_CN` is refused as `set_language` refuses it) and kept canonical, and it must be one of the listed languages, so the list orders its fonts: `zh-Hans` against `[en, zh-CN, zh-TW]` is refused with "write `zh-CN`, which it falls back to", `fr` with the list.
- **`luna_i18n::set_fonts(&mut Registry, key, &[Entity]) -> Result<(), LangError>`** checks its key against the languages `set_languages` wrote, else those `languages` lists (English and the tables' languages). Naming a key again replaces its fonts; the other keys' records stay. Records of different keys carry no order between them.
- **The order luna-ui sets**: the active language's fonts, then the other listed languages' in list order, each face once; a language the list no longer holds serves nothing. A font entity that is not loaded yet (a stub) is skipped until it loads. Per script, the fonts `[fonts]` names for it come first, then the script's font packs (`luna-ui::scripts`), each face once: the project's explicit choice wins. luna-ui computes both after resolving bindings and writes the `FontDb` only when they differ; a frame where nothing names fonts and nothing is set returns at once, and the listed languages are read only when a language has fonts.
- **A change redraws every text** (the triage's addition, after §6.7's note that a label whose text a switch leaves alone keeps its old shaping): when the language or script fallbacks change, through a switch that reorders them or a write of `luna-i18n::fonts`, luna-ui writes one font entity's `UiFont` again unchanged, which layout, drawing and line edits take as a font change, as L2 writes `UiText` again; the text cache skips its own write. Every shown paragraph is then measured and shaped again in the new language's face, whether or not its text changed (`a_switch_redraws_text_that_stays_in_the_new_language_face`). A switch that leaves the order alone, because at most one listed language has fonts or none does, measures only the texts that changed, as in L2.
- **The gate's counter** is `luna_ui::text::font_loads(&Registry)`: the faces the `FontDb` loaded since the text cache was made (`FontDb::len`, which unloading does not lower). `a_switch_loads_no_font` switches four times across three languages, two with fonts, and finds it unchanged.
- **Held fonts**: L1 already declared `luna-i18n::fonts` an entity blob, so a font it names stays loaded past `idle_ms` with no label using it; the test passed once `set_fonts` existed.
- **The project** (`.luna` until F4): `[project] languages = [en, zh-CN]`, each tag parsed and kept canonical (`zh-cn` is `zh-CN`); a tag that does not parse, one `lang::spelling` writes otherwise (`zh-Hans`: `write the language as zh-CN`, since #457), or a list not starting with `en`, fails `Project::from_text` at the line of `languages`. Duplicates are not checked. `[fonts]` takes `key = [@fonts/a.ttf, …]` or `key = { fonts = [...], full = true }`, its lines merged with `[when]` sections as every section's are; any other value or table field fails at its line. `Project.languages: Vec<String>` and `Project.fonts: BTreeMap<String, Fonts { fonts, full }>` (`luna::Fonts`), keyed as `font_key` reads the key (`zh-cn` is `zh-CN`, `hani` is `Hani`), the references kept as written, as `main_scene` keeps its own. A key `font_key` refuses fails `Project::from_text` at its line, checked against `languages`, or against `en` alone when the project lists none (the tables' languages are known only to a running App).
- **Loading**: `Project::app` writes the languages and loads the fonts after the project's static modules are added and before the module directories and the main scene: `luna_scene::load_path` of each reference's path, or `load_asset` when it carries an id. A font is imported by `luna.ui_import`'s font importer, so a project naming fonts lists `luna.ui_import`; a font that does not load fails the App with `loading `@fonts/a.ttf` of `[fonts]` zh-CN: …`. `full` is read and kept for L5; at run time every named font, cut or whole, is held.
- **Left for L5**: the cooked `project.luna` keeps the `[project]` header, so `languages`, but not `[fonts]`, and a font that only `[fonts]` names is not a root of the pack. Packaged builds name no language fonts until L5 packs them.
- **A fixture**: `crates/luna-text/tests/fonts/cjk_sc_subset.otf` (4,404 bytes), `简体中文` cut from Noto Sans CJK SC (face 2 of the system's collection) by `make_fixtures.py`, for a language menu's name in an English game; the other tests use the existing `cjk_subset.ttf`, twice, one face spacing its glyphs 8 px apart so the face that drew a label shows in its width. The slice's `crates/luna-text/tests/fallbacks.rs` is the existing `tests/fallback.rs`, where the other fallback tests are.

### 7.5 As built (L5)

`luna-text`, `luna-ui`, `luna-scene`, `luna-i18n` and `luna` (#452), where §2.6, §7.3 and §12 are less precise or differ:

- **`luna_text::cut(bytes: &[u8], face: u32, chars: &str) -> Result<CutFont, CutError>`**, native only (`skera` is a dependency of `cfg(not(target_arch = "wasm32"))`, so the web tree holds neither it nor `write-fonts`). `CutFont { data, lacking }`: one face as an uncompressed font file, and the characters asked for that the font has no glyph for, each once in code point order; those the shaper never asks a font for (controls, joiners, isolates, variation selectors: its `ignorable`) are never among them. `CutError` is `Cff` (§7.3's message), `Lossy(String)` (the cut would not draw as the whole font; the message ends `keep the font whole (full = true)`) or `Malformed(String)`: bytes that are no font, a face the file does not hold, a table `skera` could not cut. `cut` decodes WOFF and WOFF2 itself, so the importer hands it the source as it is.
- **What a cut keeps** is HarfBuzz's default plan: `skera::DEFAULT_LAYOUT_FEATURES`, every script, `DEFAULT_DROP_TABLES`, name ids 0 to 6 in English, hinting kept, glyphs numbered anew, `.notdef` without its outline. So a feature a shaper applies only when asked (`zero`, `tnum`, `ss01`) is gone from a cut font, and with it what `FontSettings.features` or a span's features turned on; a `kern` table beside `GPOS` and EBDT bitmap strikes go too, while colour strikes (`CBDT`, `sbix`) and colour layers stay. On the stand-in of §14 the cut is byte for byte the size of `pyftsubset`'s with its default features, table by table.
- **Fonts `cut` refuses** (`Lossy`), since the default plan would drop what they draw with: kerning in `kern` or `kerx` with no `GPOS`, substitutions in `morx` or `mort` with no `GSUB` (``its kerning is in a `kern` table, which cutting drops; keep the font whole (full = true)``), and glyphs in an `SVG ` table. The cook fails on such a font in a cut language, naming the way out, as it does for CFF.
- **A `gvar` without shared tuples** is written by `skera` 0.4.0 with no offset to them, which `read-fonts` 0.41 refuses whole, so the cut font would stop varying. `cut` points that offset at the glyphs' data, where an empty list reads as one, and leaves the file's checksums as written (nothing that reads a pack checks them). Fonts whose glyphs share tuples, which is every variable font but a test font of one glyph, are not touched.
- **A `gvar` larger than two-byte offsets reach** is written wrong by `skera` 0.4.0: it chooses two-byte offsets from an estimate indexed by the new glyph ids, and past 0x1FFFE bytes of variation data they wrap, so glyphs vary as other glyphs do. Checked on the system's `Ubuntu[wdth,wght].ttf` cut to 623 Latin and Cyrillic characters: the cut `gvar` has two-byte offsets over 153,022 bytes of data; at the default instance all 623 outlines equal the whole font's, at `wght` 800 310 of them differ (the advances agree, since they come from `HVAR`). `cut` reads the `gvar` header it wrote and refuses such a font (`Lossy`: ``its variations are larger than the two-byte offsets the cut is written with reach, so glyphs would vary as other glyphs do``); a unit test builds the header. A font with less variation data, the fixtures among them, is cut as before.
- **The importer** reads blob `luna-scene::keep_chars` of the settings entity, which an import makes for it when the importer has no settings component, and cuts it. A collection of more than one face is refused (``a collection of 2 faces cannot be cut, which would keep one of them; keep it whole (full = true)``): a cut holds one face, and a font entity can name any. `luna-scene::lacking_chars` is written on the asset and stays in the packed font (a few bytes no game reads), since the cook reads it back from the import cache's entry too. A third blob is new, `luna-scene::import_error` on the asset: the reason an importer failed, which the import's error then gives after the source's path. That is how §7.3's CFF message and the other refusals reach the cook; an importer that writes none fails as before (`the importer … failed on …`). The three blobs are `luna.assets` contract blobs, described with `luna.assets.importer.v2`'s `register`.
- **The import cache holds two entries for a font a cook cut**: `.luna-cache/imports/<id>.scene`, the whole font a game in development loads, and `<id>.cut.scene`, the cut one. Each has its key in its header, and the cut one's hashes `keep_chars`: a cook with the same characters runs no importer, a cook with others replaces the cut entry, and neither a cook nor a development run imports for the other. A character set is still not "a cache entry of its own": two packages with different characters cooked in turn import the font each time.
- **`languages` of a package** is checked when the file is read: each tag spelled as the tables' file names spell it (`` `languages` lists `zh-Hans`: write `zh-CN` ``), English first and no language twice (`` `languages` lists `fr` twice ``). The cook fails on a language the project does not list (``package `languages` lists `fr`, which the project does not list; its languages are en, zh-CN``). A project that lists none takes any list from a package; when neither lists, every table found is packed and the packed project lists nothing, so the game's languages are English and its tables', as in development. Whenever languages are listed, by the package or else by the project for the package's tags, the packed `project.luna` loses `languages` from its header and the header's `[when]` sections and gets that list in the header, so no tag the packed game runs with changes what was cooked.
- **Tables packed**: the project's are the `<lang>.strings.toml` files directly in `strings/`; a module's are those in `strings/` beside its manifest below `module_dirs`, packed under the manifest's name (`strings/game.hud/en.strings.json`), whether the module is a script or a hot one. Entries have kind `strings`. A table that does not parse fails the cook with its `path:line:col`; ids, placeholders and `source` are not checked here (that is `i18n.check`'s, L6). Nothing reads `strings/<module>/` from a pack until L6 loads script modules' tables.
- **Static modules' tables**: `luna.assets` keeps the `StringsFile::Embedded` tables of every enabled module from `ModuleExports.strings`, replaced when a module is enabled again. What counts is therefore the App that cooks: `luna-asset pack` builds the project's, so the project's modules, luna.ui's 123 messages among them.
- **The characters kept** are, together:
  - those of every string under `text` and the six plural keys of the packed languages' tables, the project's, the modules' and the compiled-in ones;
  - every character of the packed scene and entity files, read as text (their keys and syntax are ASCII, which the base set holds anyway), so a label whose text is written in a scene draws. The fonts to cut are therefore cooked last, after every other root;
  - what modules draw in each packed language beside the tables: `luna_scene::keep_characters(registry, owner, of: fn(&str) -> String)` registers a function the cook calls per packed language (the package's or project's list; English and the tables' languages when nothing is listed). `luna.i18n` registers `luna_i18n::drawn_characters`: `-1234567890.5` formatted as a message formats a number, which gives every digit, the sign and the grouping and decimal separators (French U+202F, Swedish U+2212, Persian `۰`–`۹` `٫` `٬`; a message formats no percent), and for `en-XA` every character the pseudo-locale writes, its accented letters, `«»` and `~`, which holds the English table through that transformation and English built in code as well;
  - the capital of each of those (`char::to_uppercase`), which a label set to upper case shows;
  - the base set, `luna_scene::base_set()`, 263 characters: §7.3's 260 and what the engine draws by itself, `•` U+2022 (a password field's mask and a list's bullet), U+00AD (the soft hyphen shown where a line breaks at one) and `ـ` U+0640 (the tatweel justified Arabic is stretched with).

  Not among them: text a player types, file names in the file dialog, and text built in code that is in none of the above. A game that shows such text names a whole font for it (`full = true`, or a script key).
- **`[fonts]` in the cook**: a key of four ASCII letters is a script, packed with every package; any other is a language, packed when the package packs it. A package's entry replaces the project's for its key, fonts and `full` both; a package entry for a language it does not pack fails the cook (``package `[fonts]` names `zh-CN`, which is not one of the languages it packs: en, fr``). A font named whole under one key ships whole whatever another key says. An entry's table takes `fonts` and `full` only (`` project.luna:6:1: `zh-CN` takes `fonts` and `full`, not `ful` ``), and a font of `[fonts]` that `exclude_paths` leaves out fails the cook (`` `fonts/cjk.ttf` of `[fonts]` is left out by `exclude_paths`; the packed game could not load it ``). A reference without an id whose file has no import description yet is imported first, as its first use in a game would, so it has an id. Only sources are cut: a font that is an entity file ships as it is. The packed `project.luna` gets one `[fonts]` section holding the entries as cooked, each line as written, so a packaged game loads and holds exactly the packed fonts (L4 left it without the section). The cook then asks what reads a project at run time about the text it wrote, with the package's tags: `luna_scene::check_packed_project(registry, fn(&str, &[String]) -> Result<(), String>)`, which `Project::app` registers with `Project::from_text`, so `luna-asset pack` writes no pack whose project would not open (``the packed project.luna would not open: 6:1: …`` for a package's `Hans = [...]`, which the cook's own reading takes for a script).
- **The report**: `Cooked` gains `languages: Vec<(String, usize)>` (the messages of the packed tables, in the package's order), `fonts: Vec<PackedFont { key, font, whole, kept, lacking }>` (each font of `[fonts]` under each key naming it: whether it is packed whole and, when cut, the characters asked for that it has and lacks) and `lacking: Vec<Lacking { language, message, characters }>`. `asset.pack` returns the three, and `luna-asset pack` prints them: `zh-CN: 93 messages`, `zh-CN fonts/NotoSansSC-Regular.ttf: 601 characters kept, 3 lacking`, `ja fonts/NotoSansJP-Regular.ttf: whole`, `zh-CN: 渲 (demo.layout.rendering) is in no font`. Coverage is reported for a language key whose fonts were all cut, over all its messages, the compiled-in modules' too (`ui.dialog.ok`), on each message's text as a font draws it: without its `{name}` placeholders and markup tags, and without spaces; a script key's fonts are listed with their counts only. Lacking characters do not fail the cook: a fallback may draw them.
- **Tests**: `crates/luna-text/tests/cut.rs`, `crates/luna-scene/tests/cook_languages.rs` (luna-scene's tests now build luna-ui, luna-i18n and luna-text, to cook with the real importer), `crates/luna/tests/asset_tool.rs` for the printed report and for a game opened on the pack, which loads the cut font its project names. The slice's `tests/speed.rs` is `crates/luna-scene/tests/speed.rs`, where the cook's base set is, and its test is `cutting_a_chinese_font_to_a_game_s_characters_stays_within_its_gate`: the demo's font and Chinese table come with L7, so it cuts the machine's Droid Sans Fallback to luna-ui's Chinese and the demo panel's wording (§14), and fails naming that file on a machine without it. `cut.rs` covers composite glyphs, a character beyond the basic plane and colour bitmaps; no fixture has a `cmap` format 14 subtable, so no test cuts a font with variation sequences.

## 8. Per-language assets

```toml
# strings/zh-CN.strings.toml
[assets]
"@textures/title.png#7n6g68cgg2" = "@textures/title.zh-CN.png#4kq1v0d2xe"
```

- **A non-English table may hold `[assets]`**, from an asset reference to the one shown in that language (decision 7). Both are imports by the same importer (a texture for a texture, a video stream for a video stream); anything else, and an English `[assets]`, is a check failure. Only assets with baked text use it (decision 7).
- **The asset keeps its entity.** `luna.i18n` writes the active language's pairs, resolved to ids, to `luna-scene::asset_remaps` on every switch. `luna.assets` reads that blob when it loads or reloads an asset: asset `title.png` keeps its entity, `AssetId` and every field that names it, and gets `title.zh-CN.png`'s payload, from the pack entry or the import cache of that id, written with `load_into` (`luna-scene/src/database.rs:615-641`). Nothing that names the asset changes, so no scene, material or script needs to know.
- **A switch reloads what is in use.** When the blob changes, every resident asset whose remap changed goes on the residency reload list (`residency.rs:466-490`), bounded by `reload_mb` a frame like any reload (residency §5.2). The reload writes over the resident payload, as a reimport does, so the old language's picture shows until the new one lands, never a placeholder. A stub reloads with the new remap when it is next in use; a warm asset becomes a stub as it would.
- **The cooker packs each listed language's targets** as roots, so a remap never points outside the pack.
- **`asset.list`** shows a remapped asset's state with `remapped_from`, and `asset.stats` counts remap reloads among reloads.

### 8.1 As built (L8)

`luna-i18n` and `luna-scene` (#455), where the text above is less precise or differs:

- **Reading.** `[assets]` is read from every table, its pairs kept with the position of each key; a value that is not a string is left out with a problem at its key. The pairs written are those of the active language's chain (the active language, then its listed fallbacks), English's never: an English `[assets]` is ignored at run time and fails the checks. The first pair for an asset wins, the project's tables before the modules'. A reference resolves through `luna_scene::named_asset(registry, reference) -> Result<NamedAsset { id, path, kind }, String>`: an id names the asset over a path, a path-only reference (`@textures/logo.png`) is looked up in the index and the mounted packs, and an id the project does not know resolves to nothing. The blob, `luna_scene::REMAPS_BLOB`, is a `luna.assets` contract blob; `luna.i18n` writes it after each `apply` (each switch, each table reload, each list change, and each change of the project's index, which `luna_scene::index_revision` counts: a scan, a file a tool wrote, a pack mounted, a source imported without a description) when its bytes differ, and leaves it unwritten while it would be empty and is absent. So a target file added after start is shown once a scan (`asset.check`) has it.
- **What is written is what passes the check.** The run time leaves out, and logs with its position, every pair the check refuses: a reference that names nothing, an asset that is not an import, two importers, and a pair whose target the same language remaps too (A→B beside B→C: `textures/logo.png is remapped too, to textures/logo.zh-CN.png; name that asset here`), since a remapped asset loads its target's own payload. One validation serves both.
- **The checks.** `check_strings(dir, prefix)` fails an English `[assets]` per pair (`en.strings.toml:5:1: English shows its own assets; remap @textures/title.png#7n6g68cgg2 in a translation`). The checks that need the project are `luna_i18n::testing::check_remaps(&Registry) -> Vec<String>`, over every loaded table: a pair in English; a reference that names nothing (`@textures/gone.png names no asset of the project`) or that is no reference (`textures/logo.png is no asset reference; write @path#id`); an asset that is not an import, the shown one named first (`scenes/menu.scene.toml is no import but a scene; [assets] shows one import in place of another`); two importers, by `luna_scene::importer_name(registry, path)`: a source's description's importer, else the importer registered for its extension, which is also what a pack's asset gets, having no description (`sounds/theme.ogg is imported by game.sound, textures/title.png by game.image`); and the chain above. `i18n.check` reports them among its `problems`, each with its `at` (`path:line:col`), and so does `luna-asset check`, which runs it; `check_strings`' English problem comes through it once, from the table check. (Before L6 merged, a hook in `asset.check` reported them; with `i18n.check` in place it went.)
- **Loading.** `load_asset` and `load_path` of a remapped id load the target's payload into a new entity holding the asset's own `AssetId`: the target's pack entry, else the target's import (the import cache's entry under the target's key, or its importer run), with the target's `Asset` record, so a later import of the asset's own source is not taken for current. The target gets no entity of its own. The database keeps which loaded assets hold which remap's payload (`remapped`), which `asset.list` reads and the reload list compares; any load of an asset's own payload (an import, a pack entry, a reload) clears it.
- **Files watched.** While an asset shows its remap's payload, the files watched for it are the remap's (its source, description and dependencies): a change there writes the new payload over it, and residency counts it as readable back (`reloadable` asks about the remap's payload), so an asset first loaded under a remap unloads like any other. A change of the asset's own source is not acted on meanwhile; it shows when the asset loads its own payload again, which reads its files as they are then.
- **The reload list.** Each frame, the residency system compares the blob with the last frame's. When it changed, each loaded import that is `READY` (in use or warm) and whose payload is not its remap's now joins the reload list, marked to be written over in place; it keeps its old payload, and `asset.list` says what it said, until its turn under `reload_mb`. Its turn is bounded by the size of the payload it loads, not the one it holds: the pack entry's length, else the import cache entry's, else the source file's. When its turn comes it is written over only if the language still wants another payload than it shows (two switches before the list drains reload nothing back), keeping whether it was in use and when it was last used. An entry that became a stub meanwhile leaves the list: a switch rewrites resident imports only, and a stub loads with the remap of the moment it is next in use. A remap reload counts in `reloads`, `reload_bytes` and `reloads_deferred` as a stub's does, and in `remap_reloads` too. The list's turn comes even with `sweep_ms` 0, which turns unloading off but not a switch. Reverting to an asset's own payload goes through the usual reload, which restores its own import key.
- **`asset.list`**: `remapped_from` is the path of the asset whose payload a `ready` or `warm` import shows in place of its own; a stub has none. `asset.stats` gains `remap_reloads`, and `i18n.check`'s description names the remap checks. All three say so in English only: the docs store reads no translation of a capability yet (a table entry `["asset.list"]` fails `check_docs` with `documents no "asset.list"`), and `check_docs` reports none, so their Chinese waits for that.
- **The cook**: the targets of the `[assets]` of each packed non-English table are roots: the project's, those beside module manifests below `module_dirs`, and those compiled into static modules. A target that is no reference string, or that names no asset of the project (an id it lacks included), fails the cook with its `path:line:col` (a compiled-in table: its module and path). Sources stay where they are: the targets are packed as the imports they are, under their own ids and paths.
- **Tests**: `crates/luna-i18n/tests/remaps.rs` and `crates/luna-scene/tests/remaps.rs`, with the slice's names and those a review added. The luna-scene tests use a test importer for `.png` that keeps the source's bytes as the payload, since luna-scene does not build the renderer's image importer.

## 9. The window and page title

- `platform.title.set` takes `{ "title": "luna demo" }` as today, or `{ "key": "demo.title", "args": {…} }` (`luna-platform-module/src/lib.rs:219-231`, the descriptor at `:997-1015`); `platform.get` returns the shown title (`:206-217`).
- Rust: `luna_platform_module::set_title(&mut Registry, impl Into<luna_i18n::Text>)`. A message title is resolved again on `LanguageChanged`.
- In the browser `luna_platform::set_title` already sets `document.title` (`luna-platform/src/app.rs:24-32`), so the page title follows. The page's `<title>` in `examples/demo/web/index.html:6` shows until the module starts, and its help line (`:16`) is the page's, outside the game, and stays English.

## 10. Checks

`check_strings(dir, prefix)` (a test helper every module with tables runs on its `strings/`, the demo on its project's) and `i18n.check` (on everything the App has loaded) fail on:

| Fails | Example message |
|---|---|
| a table that does not parse | as every TOML file (luna-files §13) |
| a file name whose tag is not as `lang::spelling` writes it | `strings/zh-Hans.strings.toml: write the language as zh-CN` |
| a module id outside its prefix | `crates/luna-ui/strings/en.strings.toml:12:1: luna.ui's ids start with ui.; this one is dialog.ok` |
| a translated id English lacks | `zh-CN.strings.toml:41:1: English has no demo.layout.colums; nearest: demo.layout.columns` |
| placeholders or BBCode tags that differ from English's, compared as sets with counts, in a fresh translation | `zh-CN.strings.toml:44:1: demo.layout.row lacks {index}, which English has` |
| a placeholder in a tag, a brace form other than `{name}`, `{{` and `}}` | `en.strings.toml:7:12: {count, plural, …} is not a placeholder; write the forms as one, other` |
| a plural message without `other`, or lacking a category its language uses, or holding one it never selects | `zh-CN.strings.toml:20:1: zh-CN selects only other; remove one` |
| a translation of another shape than English's (`text` for a plural message) | names the keys English has |
| `description` in a translation, `source` in English, a translation without `source` | `…: source is missing; the English hashes to "90c472418f4eb77c"` |
| a reserved word as an id part, a quoted dotted header | names the reserved words or the header to write |
| `[assets]` in English, a reference that resolves to nothing, two importers, an asset that is not an import | `zh-CN.strings.toml:3:1: textures/title.zh-CN.png is imported by luna.ui_import.font, title.png by luna.render_import.image` |
| a bound key English lacks: `UiText`, `text_keys` and title keys in the Registry (the main scene's, every loaded scene's, what code built) | `entity hud/keys: no message "hud.key"; nearest: hud.keys` |
| a listed language without a table, a package language the project does not list | names the file to add |

- **Stale and missing are reported, not failures**: `StringsReport` lists per language and module the missing ids and the stale ones with the English view's hash now, as `check_docs` reports translations (luna-files §8.7.5), so an English change never fails a test.
- **Fresh translations only** are compared with their English: a stale one was made from text the tables no longer hold.
- **`luna-asset check`** runs `i18n.check` after `asset.check` (`luna/src/tool.rs:80-130`) when the project enables `luna.i18n`.
- **Keys in scenes that are not loaded** are checked when a test loads them; reading `UiText` keys from entity files without loading them waits for F2 (§19).

## 11. Agents: capabilities

| Id | Effects | Input | Output |
|---|---|---|---|
| `i18n.check` | read-only | `module`?, `language`? | `languages`, `language` (active), per module and language `messages`, `missing`, `stale`, `path`; `problems` with `at` (`path:line:col`) and `message`; `ok` |
| `i18n.missing.list` | read-only | `language` (required), `module`?, `stale`? (true lists only stale ones) | `entries`: `id`, `state` (`missing` or `stale`), `module`, `write_to` (the table to edit), `english` (the English view), `description`, `source` (to write), and for a stale one its current `translation`; `total` |
| `i18n.language.set` | mutating | `language` (a BCP 47 tag; empty for the system's) | `requested`, `language` (active), `from`; applied at once, so the next frame draws it; `INVALID` for `zh_CN` with the BCP 47 form |

After an agent adds a third foldable section, `Audio`, to the English table:

```json
{"id": "i18n.missing.list", "args": {"language": "zh-CN"}}
→ {"entries": [
    {"id": "demo.layout.audio", "state": "missing", "module": "project",
     "write_to": "strings/zh-CN.strings.toml", "english": {"text": "Audio"},
     "description": "A foldable section's title in the Layout tab, and the title of demo.layout.settings.",
     "source": "1dd4a494f1e87a0c"}],
   "total": 1}
```

- **Agents translate by writing files**: they list what is missing, write the tables with the given `source`, and the watch reloads them into the running game (§5.2); `i18n.language.set` then `platform.screenshot` shows the result.
- **Ids**: decision 10 named `i18n.status` and `i18n.missing`; neither `status` nor `missing` is a verb of `luna_app::testing::VERBS` (`luna-app/src/testing.rs:163-213`, paradigm §15.2), which every capability id ends with so agents can search by verb. They are `i18n.check` (validation without an effect, the verb `asset.check` uses) and `i18n.missing.list`.
- The active language is also Registry data: `I18nState` on the `luna.i18n` singleton, readable by any registry capability.

### 11.1 As built (L6)

`luna-script`, `luna-i18n`, `luna-platform-module`, `luna-ui`, `luna` and the demo's browser check (#453), where §5.5, §9, §10 and §11 are less precise or differ:

- **Scripts**: `i18n` is a frozen object of `luna.js` beside `math`, declared in `luna.d.ts` with the type `MessageArg` (`number | string | { key: string }`). `i18n.text` sends its arguments as JSON; the host refuses any value but a number, a string or an object holding only a string `key` with `INVALID`, naming the argument (`argument \`title\` is true; …`), and the module runs on. JSON has no `NaN`, `Infinity` or `-0`, so `luna.js` sends those tagged (`{ "#number": "NaN" }`, `"Infinity"`, `"-Infinity"`, `"-0"`) and the host reads them back as the number, so a script's text equals Rust's in every language; `undefined`, functions, symbols and bigints go as null, which the host refuses naming the argument. `i18n.languages` is JSON from the host. `i18n.setLanguage` writes `luna.i18n`'s settings, so it is checked as any write: while the module loads and in a capability through the module's boundary (`grants.registry_write` must list `luna.i18n`, else `DENIED`), in `script.eval` through the eval's policy, and in a system through its declared `writes` (`I18nSettings`). In a system it is deferred with the chunk's commands to the end of the stage (a request blob the next switch takes); everywhere it returns the language the tag reaches, and a tag that is not BCP 47 is `INVALID` at once. `i18n.text`, `language` and `languages` work in every call, chunks included. The raw functions sit at the end of the table (`i18n_text`, `i18n_language`, `i18n_languages`, `i18n_set_language`), so both backends bind them as they bind the others. `"luna.i18n"` needed nothing new: a script module that `[requires luna.i18n]` imports `LanguageChanged`, `I18nSettings` and `I18nState` from it like any contract module.
- **A script module's tables**: `ScriptModule::strings` gives the `*.strings.toml` files of `strings/` beside the manifest, natively, as a hot module does. The watch reads them again and lists the directories they are in, so a table added there (`ar.strings.toml`) or removed is read while the game runs; a module without any table yet has no directory watched until it is enabled again with one. A module enabled again without tables drops its old ones. A module read from a pack (`load_files`, the files of its directory in memory) gives none; `luna.i18n` then reads the pack's `strings/<module>/`, where L5's cook puts them, through `luna_scene::project_files`, which also lists the root's `strings/<module>/` natively.
- **`i18n.check`** returns `language`, `languages`, `tables` (one row per table: `module`, `language`, `messages`, `missing`, `stale`, `path`), `problems` (`at`, `message`) and `ok`. `at` is `path:line:col` for a table, `entity <Name>` (luna-scene's `Name`, else the entity's bits) for UI text, `window title`, or `project` for a listed language without a table (`the game lists fr, which no table has; write strings/fr.strings.toml`). `module` and `language` narrow the rows and the tables' problems; the bound keys and the listed languages are checked only without `module`. luna-i18n cannot read luna-ui's or luna.platform's data, so `luna_i18n::check_bound_keys(&Registry, owner, fn(&mut Registry) -> Vec<(String, String)>)` lets each give its keys for one App: it returns the handle the registering module holds, and the check ends when the module unloads and drops it. luna.ui gives its `UiText` keys, tooltips and names, the `text_keys` of trees and tree items and the `{ key }` arguments of their messages, querying only the components registered; luna.platform gives the title's key and its arguments' keys. Not checked here: `[assets]` (L8) and packages' languages (the cook's, L5).
- **`i18n.missing.list`** reads `language` with `lang::spelling` (`zh-Hans` lists `zh-CN`'s); English and `en-XA` list nothing. Entries come per owner in its English table's order, missing and stale mixed; a module with no table in the language lists all its English. `write_to` is the English table's directory with `<lang>.strings.toml`: the project's `strings/zh-CN.strings.toml`, a hot or script module's file beside its English, and for a static module its own table directory from the repository's root (`crates/luna-ui/strings/zh-CN.strings.toml`), since `strings!` takes the module's directory before its tables' paths. A script module read from a pack gets the pack's `strings/<module>/` path. `description` is null when English has none; `english` and `translation` hold `text` or the plural forms as written. Arguments of the wrong type (`stale` not a boolean, a `language` that is not a string) are `INVALID`.
- **`i18n.language.set`** writes `I18nSettings` and runs the switch at once, so `LanguageChanged` is sent within the call and the next frame draws the language; it returns `requested`, `language` and `from`.
- **Doc entries**: luna.i18n gets `crates/luna-i18n/docs` (its manifest's `docs`, embedded by `build.rs`): `component/I18nSettings.md`, `component/I18nState.md`, `channel/LanguageChanged.md`. *Revised at the merge of map-406:* the three capabilities' entries are generated from their descriptors and the singleton's is generated ("Singleton of `luna.i18n`."), as every module's are (luna-files §8.2), so `i18n.luna` went; `zh-CN.docs.toml` translates all seven, and `check_docs` reports nothing missing or stale. `check_module` found the watch's label missing from `provides.labels`; it is listed now.
- **The title**: `luna_platform_module::set_title(&Registry, impl Into<Text>)` (it needs no `&mut`) resolves and shows the title at once. The host keeps the message, not the Registry, so a snapshot does not carry it. `luna.platform.windows` (in `Last`) resolves a message title again only when it reads a `LanguageChanged` (a switch, or the active language's tables read again), not every frame. `platform.title.set` takes `title`, a string, or `key` with optional `args`, an object of numbers, strings and `{ key }`; both, neither, `title` with `args`, or `args` that are not such an object (a boolean, null, a nested object) are `INVALID`. It returns the title shown, which `platform.get` reads.
- **`luna-asset check`** prints `i18n.check`'s problems as `at: message` after `asset.check`'s errors and fails when it is not `ok`; it runs when the App has `i18n.check`, so a project listing `luna.ui`, which adds `luna.i18n`, is checked too.
- **Tests**: the slice's `crates/luna/tests/tool.rs` test is in `crates/luna/tests/asset_tool.rs`, beside the asset tool's other tests and their project helpers. Added: `a_script_module_s_tables_are_read_from_its_directory_of_the_pack` (luna-i18n `tests/tables.rs`), `i18n_check_names_a_bound_key_english_lacks` (luna-ui `tests/i18n.rs`), `i18n_check_names_a_title_key_english_lacks` (luna-platform-module `tests/title.rs`). The browser path: the demo's page function `script_i18n` runs a script module calling `i18n.text` on the browser backend and on QuickJS-NG, started in English and in Chinese, beside Rust's `text`; `browser_smoke.py` checks the four agree. `ui.stats` reports `a11y.described`, the nodes screen readers described in the last frame, which the reader test of #517 asserts is 0 on an unchanged frame.

## 12. Packages and packs

```toml
# packages/web.package.toml
[package]
platform = "web"
profile = "release"
include_paths = ["fonts/**", "video/**"]
languages = ["en", "zh-CN"]
docs = ["en"]
output = "../web/pkg/demo.lpk"
```

- **`languages`** lists the languages the pack carries, English first, a subset of the project's; left out, the project's (decision 11). The pack's project (`luna.json`, or `project.luna` before F4) lists the package's languages, so the packaged game offers exactly those.
- **The pack carries**, per listed language: the project's and script and hot modules' tables as JSON (§2.6), the fonts of `[fonts]` for those languages and scripts, cut or whole (§7.3), and the targets of their remaps (§8). `docs` is the docs' own list and independent (luna-files §8.7.8).
- **The cook's report** gains per language the messages packed and the characters each cut font kept and lacks.

## 13. The demo

The demo is the first game in two languages (decision 11). Its 99 sites (TEXT §8) become `demo.*` messages in `examples/demo/assets/strings/`; it starts in the player's language and gets a language menu.

| Site (`examples/demo/src/ui.rs`) | Today | Becomes |
|---|---|---|
| panel title `:196` | `add_text(…, "luna UI")` | `msg("demo.panel.title")` |
| 8 tab pages `:209-223` | `page(registry, tabs, "Controls")`, which writes `NAME_BLOB` | the page's `UiText.key` (`demo.tab.controls`, …) |
| confirmation dialog `:229` | `"Drop 20 more spheres into the scene?"` | `msg("demo.dialog.drop_spheres").with(args! { count: 20 })` |
| grid buttons `:418` | `format!("Grid {i}")` | `msg("demo.containers.grid_button").with(args! { index: i })` |
| flow words `:422` | 7 literals | `text(…, "demo.containers.flow", …)` split at spaces, rebuilt on `LanguageChanged` (code-built text, §5.4) |
| rows `:444` | `format!("Row {i} of a long list that scrolls")` | `demo.layout.row` with `index` |
| foldable bodies `:464` | `format!("{title} settings")` | `demo.layout.settings` with `title = msg("demo.layout.physics")` and the others |
| graph ports `:614` | `format!("{title} port")` | `demo.graph.port` with a message `title` |
| rich text `:542-545` | `format!` over `PICTURE` and `FONT` | `demo.text.rich`, the paths literal in the message |
| placeholder `:298`, tree items and columns `:506-521`, tooltips | literals | bound keys (`text_keys` for the tree) |
| the recent file `scene.json` `:320-332`, the editors' contents `:564`, `:593-596` | literals | stay as written: a file name and editable text |
| the window title | never set (`luna`) | `demo.title`: `luna demo` / `luna 演示`, and the page title with it |

- **The language menu**: an option button under the panel title (`demo.language.label`, `Language` / `语言`) listing each listed language by its own name (`demo.language.en` = `English`, `demo.language.zh-CN` = `简体中文`, kept in every table), writing `I18nSettings` when chosen.
- **The Chinese wording** of all 93 texts and luna-ui's drawn strings was written for this design's measurement (193 distinct hanzi for the demo, 273 with luna-ui's, §14); the tables take it.
- **The font**: `examples/demo/assets/fonts/NotoSansSC-Regular.ttf` (SIL OFL, with its licence file as Inter's): Noto Sans SC's Regular instance cut once, outside the repository, to GB 2312 and the base set, 2,174,412 bytes as TrueType (978,768 as WOFF2, which the importer also reads; §19 weighs the smaller cut). The packs cut it again to about 110 KB (§14). `[fonts] zh-CN` names it.
- **Screenshots**: the demo's tests take the panel in English, in Chinese and in `en-XA`, attached to the ticket of the slice that ships them.

### 13.1 As built (L7)

`examples/demo` (#454), where the text above is less precise or differs:

- **94 messages**: TEXT's 93 texts with the per-word flow buttons as one message (`demo.containers.flow`), plus the language menu's label (`demo.language`) and its two names, and the window title. `text` is reserved as an id part (§5.7), so the Text tab is `demo.tab.texts`, its sections `demo.texts.*`, and the rich texts `demo.rich_text` and `demo.rich_table` (the table and effects, whose words are translated and whose tags and numbers are kept). A section title is the parent of its section's messages where that reads well (`demo.containers` holds `demo.containers.flow`). Every English message has a `description`. Words a site shares with another (`Scene`, `Lights`, `Physics`) are a message per site, so a translator can word each for its place. The Chinese wording is written here, keeping §2.2's.
- **Shown as written**: the recent file `scene.json`, what the player types into the text fields and editors, the file dialog's file names, and the colour picker's hex code. In Chinese, only the two language names read as in English.
- **The language menu** is a row under the heading: the label and an option button with an item per language of the App's list (the project's, which `Project::app` writes after the modules load, so the system `demo.ui.language` fills the menu and fills it again whenever the list changes), each bound to `demo.language.<tag>`, and the active language by its tag when the list lacks it (`en-XA`). Choosing one calls `set_language` with that tag. The system (`Update`) reads the menu's `item_selected`, selects the active language in the menu, and on any `LanguageChanged`, and on its first run (a switch before it is not in the channel it starts reading), rebuilds the flow's buttons from `text`, so a switch by an agent or a script shows there too. `DemoUi` gains `language` and `flow`, documented with their Chinese; `demo.ui` requires `luna.platform`, whose title it sets.
- **The title** is `set_title(msg("demo.title"))` when `demo.ui` loads. The runner attaches the window's `PlatformHost` after the modules load, in place of the headless one `luna.platform` made, so a title set while loading was lost on the window and the page (the tests' Apps, which keep the headless host, showed it). `luna_platform_module::attach` now carries the replaced host's title and message over and shows the title, when `set_title` gave the replaced host one; a host replaced before any title was set leaves the new one's (on the web, the page's own `<title>`) as it is.
- **In the browser** (headless Chrome, which gives the page no WebGPU adapter, so the renderer runs on its null backend and no frame is drawn): a page whose `navigator.languages` is `["zh-CN"]` starts in Chinese with the page title `luna 演示`, one with `["en-US"]` in English with `luna demo`; `i18n.language.set` over the MCP bridge switches `document.title` and the panel's text (`ui.find`) between the two and to `en-XA`.
- **The font** is `examples/demo/assets/fonts/NotoSansCJKsc-Regular-subset.woff2`, named for its family, with `LICENSE.NotoSansCJK.txt` (Noto CJK's notice, `Copyright 2014-2021 Adobe (http://www.adobe.com/), with Reserved Font Name 'Source'.`, and the OFL 1.1) and its import description. No network was used, so it is made from the system's Noto Sans CJK SC (Noto CJK 2.004, face 2 of the collection in Debian's `fonts-noto-cjk` 1:20240730+repack1-1build1, CFF outlines) by `examples/demo/scripts/cut_chinese_font.py`: fontTools 4.65.0 cuts it to GB 2312, the cook's base set and every character of the demo's and luna-ui's tables, with the default layout features less `locl` (other regions' forms, which nearly doubled the glyphs) and the vertical ones, then converts the outlines to TrueType (`Cu2QuPen`, one unit), since `skera` cuts TrueType only (§19): 7,596 glyphs, 984,344 bytes as WOFF2. The script reads the tables, so it runs again whenever a table gains a character GB 2312 lacks, which the coverage test enforces. In development the font is imported once into the import cache; the web pack cuts it to the characters asked for, lacking one: the base set's tatweel, which no message holds.
- **L5's cut gate** (`crates/luna-scene/tests/speed.rs`) cuts the demo's font to the demo's and luna-ui's tables in both languages (577 characters, 313 hanzi): 30.6 ms a cut (the median of five runs' medians, 27.6 to 43.3 ms, at a load average of 14 to 25 from other agents' builds), nearly all of it decoding the WOFF2, and 105,460 bytes cut; gated at 61.2 ms and 210,920 bytes.
- **The panel in a longer language**: `en-XA`'s words make the panel's content wider than its 340 units; the panel grows leftward (`grow` begin), so it stays on the screen.
- **Tests**: `examples/demo/tests/i18n.rs` holds the slice's eight and those the review added (a switch before the first frame, the menu's list and unlisted language, the panel inside the window in `en-XA`, the module's requirement); `examples/demo/tests/gpu.rs`'s `the_panel_draws_in_english_chinese_and_en_xa` writes the three screenshots as `demo-panel-<language>.png` beside the tests' output, and fails when the Chinese heading draws as the same panel without its Chinese face draws it (missing-glyph boxes). The demo's docs test now requires an empty translation report.

## 14. Measurements and gates

The machine is the test machine's Intel Core i5-14490F. Nothing was built in the repository; the crates of this design that are not in the local cargo cache (`icu_plurals`, `icu_decimal`, their data crates, `fixed_decimal`, `skera`, `write-fonts`) could not be built here, so their numbers are published ones or estimates, as marked.

| What | Number | Source | Kind |
|---|---|---|---|
| plural rules in a wasm32 module (`icu_plurals`, cardinal, `en`) | 28,885 bytes | ICU4X's CI size benchmark, example `unread_emails`, commit 83cd889 (2026-10-27): `wasm32-unknown-unknown`, opt-level `s`, LTO, one codegen unit, `panic = abort`, `-Z build-std`, `wasm-opt -Os`, compiled data for every locale | published, not built here |
| ordinal plural rules | 27,656 bytes | `elevator_floors`, same | published |
| decimal formatting (`icu_decimal`, `bn`) | 37,948 bytes | `code_line_diff`, same | published |
| a language tag parsed (`icu_locale_core`) | 11,394 bytes | `filter_langids`, same | published |
| `fixed_decimal` alone | 7,169 bytes | `permyriad`, same | published |
| growth of luna's web module | 30–65 KB uncompressed, under 0.2% of the demo's 30.7 MB | the two examples above, less the locale and provider code luna links already (`icu_locale_core` and the fallback, +42.2 KB small, LOC §5.2) | estimate |
| a 10,000-string Chinese table | 428 KB as TOML, parsed in 5.7 ms by `toml` (1.2 ms as JSON) | LOC §5.3 | measured by #434 (not with `luna-data`) |
| a lookup with plural choice and substitution | 87.9 ns | LOC §5.3 | measured by #434, without number formatting |
| resolving the demo panel's bound text | about 17 µs | 190 labels × 90 ns | derived |
| a switch of the demo panel | first 9.7–14.6 ms, later 5.5–7.1 ms a frame | TEXT §9.3, with catalogs, null renderer | measured by #435; a binding does the same relayout, so not measured again |
| distinct hanzi in the Chinese text | demo 193; demo and luna-ui's drawn strings 273 | this design's Chinese wording | counted |

Cutting fonts, measured with fontTools 4.65.0 (`pyftsubset`'s library, every layout feature kept), on one P-core, median of 7, as a proxy for `skera`, whose speed is not measured here. The kept set is the hanzi plus the 260-character base set.

| Font | Whole | Cut to | Glyphs | sfnt | WOFF2 | Time |
|---|---|---|---|---|---|---|
| Noto Sans CJK SC (CFF, the system's TTC, face 2) | 16,437,340 | demo | 685 | 111,188 | 82,052 | 376 ms |
| | | demo + luna-ui | 821 | 142,208 | 105,776 | 507 ms |
| Noto Sans SC Regular (TrueType, instanced from Google Fonts' variable font: 5.6 s) | 10,595,892 | GB 2312 level 1 (3,755 hanzi) | 4,083 | 1,158,852 | 546,292 | 688 ms |
| | | GB 2312 (6,763 hanzi): the demo's source font | 7,091 | 2,174,412 | 978,768 | |
| | | demo | 521 | 88,448 | 45,124 | 175 ms |
| | | demo + luna-ui | 601 | 110,168 | 56,556 | 199 ms (90 ms from the GB 2312 level 1 cut) |
| the same, variable (weight axis kept) | 17,772,300 | demo + luna-ui | | 184,100 | 105,604 | |
| Droid Sans Fallback (TrueType) | 4,033,420 | demo + luna-ui | | 58,328 | 27,412 | about 730 ms |

- A whole Chinese face is 10.6–16.4 MB; the demo's cut is 110 KB packed (sfnt) and would be 57 KB as WOFF2: the cut is what makes Chinese fit a web pack (decision 6).
- **Gates**, each set by its slice at twice its measured number on the i5-14490F, and failing above the ceiling given here:
  - L1: `text` for a plain, a placeholder and a plural message (ceiling 1 µs each).
  - L2: the demo web module's growth from the binding, 430,598 bytes uncompressed: twice the 215,299 L2 measured at its end, the largest of its builds (As built (L2) below). The ceiling of 130 KB set here before L1, twice the estimate's top, is dropped: the estimate rests on numbers published with opt-level `s`, LTO and `wasm-opt`, and luna's web build runs with none of them, so L1 alone grew the module by 225,476 bytes. The switch frames of a panel built as the demo's in the null-renderer test: gated at 18.4 ms for the first and 10.7 ms for later ones, under ceilings of 29 ms and 14.2 ms (twice TEXT §9.3's worst).
  - L4: a switch frame loads no font (`FontDb` loads counted: 0). A switch that reorders the language fonts, so every shown paragraph is shaped again, is gated by the same rule against L2's ceilings: 27.6 ms for the first switch (twice 13.8, under 29 ms) and 14.2 ms for later ones (twice 7.96 is 15.9, over the 14.2 ms ceiling, so the ceiling). L2's own case keeps 18.4 and 10.7 ms.
  - L5: cutting the demo's Chinese font for one package (ceiling 400 ms, twice fontTools'); the cut sfnt (ceiling 220 KB). As set by L5, on the font this machine has: 0.57 ms and 127,192 bytes for Droid Sans Fallback cut to 309 hanzi and the base set (As built (L5) below); L7 sets the two again on the demo's own font when it commits it: 61.2 ms and 210,920 bytes (§13.1).

**As built (L1)**, measured on the i5-14490F:

| What | Number | How | Kind |
|---|---|---|---|
| `text`, a plain message | median 65 ns; gate 130 ns | `cargo test --release -p luna-i18n --test speed -- --ignored`: the median of 7 runs of 100,000 calls; no other test running, load average about 5 on its 16 threads | measured |
| `text`, one placeholder (`{index}`, an integer) | median 156 ns; gate 310 ns | same | measured |
| `text`, a plural with its count | median 140 ns; gate 280 ns | same | measured |
| growth of the demo's web module | +225,476 bytes uncompressed (+0.72%: 31,697,640 against 31,472,164), +67,904 bytes after `gzip -9` | `build_web.sh`'s first two steps (`cargo build --release`, opt-level 3, no LTO, no `wasm-opt`, the name section kept, then `wasm-bindgen --target web`), with and without `luna.i18n` in `luna::modules()` | measured |
| the same, by part | code +147,183: `luna_i18n` 49.8 KB, `icu_locale_core` 40.9 KB, `luna_data` 10.5 KB, `hashbrown` 10.0 KB, `luna_ecs` 7.3 KB, `icu_locale_fallback` 5.8 KB, `luna_app` 4.6 KB, `parking_lot` 3.4 KB, `icu_decimal` 3.0 KB, `icu_plurals` 1.4 KB, the rest under 1.2 KB each; data +29,152 (the compiled plural rules, decimal symbols and fallback of every locale); function names +44,603 | the raw module's sections, code attributed by each function's crate in the name section | measured |

- The web module grows in L1, not L2: `luna::modules()` lists `luna.i18n`, so every binary that reads a project links it, whether or not its project lists the module (the demo's does not until L7). The growth is 3.5 times the estimate's top: `luna_app::lang` and the fallback were not in the web module before, so `icu_locale_core` and `icu_locale_fallback` are new to it, and the published numbers are with opt-level `s`, LTO and `wasm-opt`, which luna's web build does not use. L2's ceiling of 130 KB for the whole growth is therefore exceeded before luna-ui links anything; L2 measures what the binding adds on top of these 225 KB and decides the ceiling again (a smaller web build profile is the lever, not the crates).

**As built (L2)**, measured on the i5-14490F:

| What | Number | How | Kind |
|---|---|---|---|
| growth of the demo's web module | +215,299 bytes uncompressed (+0.68%: 32,060,237 against 31,844,938), +52,623 bytes after `gzip -9`; gate 430,598 bytes. Builds of the branch with nearly the same code measured +135,197 and +141,428 (gzip +45,551 and +45,211): without LTO the code is split into several units, and where generic code and function names land moves the total by tens of KB | as L1's: `cargo build --release -p luna-demo --lib --target wasm32-unknown-unknown` (opt-level 3, no LTO, no `wasm-opt`, the name section kept), then `wasm-bindgen --target web`, on the branch before its first change and at its end; load average 8 to 12 from other agents' builds (sizes do not depend on load) | measured |
| the same, by part (the build at the end) | code +149,515: `luna_ui` 46.5 KB, `core` and `alloc` 53.5 KB (generic code built for the new types), `luna_ecs` 12.3 KB, `luna_i18n` 10.2 KB, `serde_json` 9.4 KB, `icu_plurals`, `fixed_decimal` and `icu_decimal` 8.0 KB (formatting the UI now calls, which the module dropped while nothing called `text`), `luna_app` 4.0 KB, `hashbrown` 3.9 KB; read-only data +18,048 (among it about 3 KB of new text: `UiText`'s doc entry, `ui.find`'s schema and descriptions); function names +47,430. The build of +135,197 had code +108,308 (`luna_ecs` −21.7 KB, `luna_demo` +13.3 KB) and names +11,408: the same code, placed otherwise | the raw module's sections, code attributed by each function's crate in the name section | measured |
| a switch of a panel built as the demo's, every text bound | first switch: medians 8.4–10.8 ms over four runs, gate 18.4 ms (twice 9.2); later switches: medians 4.3–5.5 ms, gate 10.7 ms (twice 5.3); TEXT §9.3's catalogs took 9.7–14.6 and 5.5–7.1 ms | `cargo test --release -p luna-ui --test i18n_speed -- --ignored` under `nice -n 10`: the demo panel's code with message keys and English and Chinese tables, Noto Sans CJK SC (face 2 of the system's collection) packed for Han, the null renderer; per run the first switch to `zh-CN` and nine each way, each one frame timed, five runs, medians; no other test running, load average 1.2–1.5 on its 16 threads | measured |

**As built (L4)**, measured on the i5-14490F:

| What | Number | How | Kind |
|---|---|---|---|
| fonts a switch loads | 0, the gate: `font_loads` unchanged over four switches across three languages, two with fonts | `a_switch_loads_no_font` (`crates/luna-ui/tests/i18n_fonts.rs`), every build | tested |
| L2's switch gate after L4 | first switch: medians 9.1–10.3 ms over four runs (gate 18.4 ms); later switches: medians 4.8–6.8 ms (gate 10.7 ms). Again after the review: 8.0–12.5 ms and 4.3–5.7 ms over thirteen runs | `a_panel_built_as_the_demo_s_switches_within_its_gate`, L2's case (the Chinese face a Han script fallback, so the fallback order never changes and a switch shapes only the texts that changed); no other test running; load average 5.7–6.1 decaying after this slice's own test runs for the first four, 2.9–4.0 for the later ones | measured |
| a switch that reorders the language fonts | first switch: medians 10.8–13.8 ms over thirteen runs, gate 27.6 ms (twice 13.8, under the 29 ms ceiling); later switches: medians 7.06–7.96 ms in twelve of them and 10.72 ms in one, gate 14.2 ms (the ceiling: twice 7.96 is 15.9); 180 paragraphs shaped on the first switch and 192–193 on each later one, against 0–5 in L2's case | `a_switch_that_reorders_the_language_fonts_stays_within_its_gate` (same test file, `--test-threads=1`, which the two timing tests need): Noto Sans CJK SC named for `zh-CN` and TC (face 3) for `en` with `set_fonts`, so each switch reorders the fallbacks and every shown paragraph is shaped again; the test checks that no later switch shapes fewer paragraphs than the first. The runs were made against L2's gates, which the 10.72 ms run failed by 0.02 ms: it had no other test or build running when sampled before and after it, and in the last five runs a sampler every 0.2 s found no other process above 30% CPU. One more run, discarded, overlapped another agent's test start (34.8 ms first switch). Load average 2.9–4.0 | measured |

**As built (L3)**, measured on the i5-14490F:

| What | Number | How | Kind |
|---|---|---|---|
| growth of the demo's web module | +151,646 bytes uncompressed (+0.47%: 32,338,238 against 32,186,592), +14,988 bytes after `gzip -9` | as L2's: `cargo build --release -p luna-demo --lib --target wasm32-unknown-unknown`, then `wasm-bindgen --target web`, on the branch before its first change and at its end | measured |
| the same, by part | read-only data +24,320: the two tables as JSON (English 16,712 bytes, embedded once though both the module and the English fallback include it; Chinese 8,307); code +119,357, of which `luna_ui` +97,284 is nearly all `style::default_theme::fill` (+97,198), a function this slice did not change: without LTO the crate's split into codegen units moved what is inlined there, the spread L2 recorded; `luna_app` +13,965 (its generic module caches built again for luna_ui's types, placed otherwise as well), `serde_json` +8,900 (another copy of the JSON reader, for the English fallback's `from_str`); function names +7,962 | the raw module's sections, code attributed by each function's crate in the name section | measured |
| the switch gates after L3 | L2's case: first switch medians 9.75–12.15 ms over three runs (gate 18.4 ms), later switches 4.75–5.72 ms (gate 10.7 ms); the reordering case: first 11.47–13.51 ms (gate 27.6 ms), later 7.16–9.25 ms (gate 14.2 ms). The panel's confirmation dialog, file dialog, colour picker, progress bars and graph edit now switch their built-in text too, so a switch shapes more than in L2 and L4 (8.4–10.8 and 4.3–5.5 ms, 10.8–13.8 and 7.06–7.96 ms) | `cargo test --release -p luna-ui --test i18n_speed -- --ignored --test-threads=1` under `nice -n 10`, three runs back to back with no other test running; load average 1.3–1.6 | measured |

**As built (L5)**, measured on the i5-14490F:

| What | Number | How | Kind |
|---|---|---|---|
| cutting a whole Chinese TrueType face to a game's characters | 0.286 ms a cut (seven runs' medians 0.284–0.287 ms); the cut font 63,596 bytes; gates 0.57 ms and 127,192 bytes | `taskset -c 0-11 cargo test --release -p luna-scene --test speed -- --ignored --nocapture`: Droid Sans Fallback (the system's `DroidSansFallbackFull.ttf`, 4,033,420 bytes, 49,382 glyphs) cut to luna-ui's Chinese table, the demo panel's Chinese wording as `crates/luna-ui/tests/i18n_speed.rs` holds it, and the cook's base set: 575 characters, 309 of them hanzi, of which the font lacks 134 (ASCII but the space, 28 of the CJK punctuation, `×`, the quotes, ellipsis, middle dot and dash, and the bullet, U+2027, soft hyphen and tatweel); the median of 7 runs of 250 cuts, a run about 72 ms; load average 6 from other agents' builds. With runs of 20 cuts (6 ms a run) sixteen of seventeen measured 0.282–0.289 ms and one, started while other agents' compilers held the same cores (load average 13), 0.521 ms, which is why a run is longer now | measured |
| the same on a stand-in for the demo's font | 0.9–1.0 ms a cut (three runs, the median of 7 cuts each); the cut font 171,408 bytes, 880 glyphs, lacking one of the 571 characters | Noto Sans CJK SC (face 2 of the system's collection) cut to GB 2312 and the base set with fontTools 4.65.0 and its outlines converted to TrueType (`Cu2QuPen`, 1 unit): 3,924,636 bytes and 13,175 glyphs, against the 2,174,412 bytes and 7,091 glyphs of the font §13 names, which is not in the repository before L7; made in a scratch directory and not committed | measured, one-off |
| fontTools on that stand-in and those characters | default layout features: 171,408 bytes and 880 glyphs, each table the size `skera` wrote, in 145 ms; every feature (what the table above measured): 216,072 bytes and 1,128 glyphs, in 171 ms | `fontTools.subset` 4.65.0, one run each | measured, one-off |

- `skera` cuts in about a hundred-and-fiftieth of fontTools' time, so the 400 ms ceiling, set from fontTools, is three orders above what a cook spends cutting: reading the source and hashing it for the import key cost more than the cut.
- The stand-in is heavier than the demo's font will be (nearly twice the glyphs, curves converted rather than drawn as TrueType), and its cut stays under the 220 KB ceiling. With HarfBuzz's default features the cut is a fifth smaller than with every feature kept, which is what the 110 KB above was measured with.

## 15. Dependencies

| Crate | Version, features | Used by | Status |
|---|---|---|---|
| `icu_plurals`, `icu_plurals_data` | 2.4.0, `compiled_data` (default) | `luna-i18n`, everywhere | in the lock (L1) |
| `icu_decimal`, `icu_decimal_data` | 2.4.0, `compiled_data` (default), `alloc` | `luna-i18n`, everywhere | in the lock (L1) |
| `fixed_decimal` | 0.7.3 | through both | in the lock (L1) |
| `icu_locale_core`, `icu_locale_fallback`, `icu_provider`, `zerovec`, `writeable`, `displaydoc`, `smallvec` | as in the lock | through both, and `luna_app::lang` | in the lock and the cache |
| `icu_properties` | 2.4.0 (`compiled_data`) | `luna-i18n` (bidi class, §4.4) | in the lock (`luna-text`) |
| `sys-locale` | 0.3.2, `js` on wasm32 | `luna-i18n` | in the cache; `js-sys`, `wasm-bindgen`, `web-sys` in the lock |
| `skera` | 0.4.0 | `luna-text` `cut`, native only | in the lock (L5) |
| `write-fonts` | 0.50.0 (`font-types`, `log`, `read-fonts` 0.41 as in the lock) | through `skera` | in the lock (L5) |
| `hashbrown` 0.17, `thiserror` | 0.17.1 and 2.0.21, as in the lock | through `skera` | in the lock |
| `wuff` | 0.2.10 | `luna-text`, the importer's decode | in the lock |

None of these reaches the web module except the ICU crates of `luna-i18n` (§14). `skera` and `write-fonts` are native only and link into the cooker.

## 16. What changes per crate

| Crate | Changes | Slices |
|---|---|---|
| `luna-i18n` (new) | the module `luna.i18n`: tables from modules, the project and packs; messages parsed; the chain; plurals; numbers; isolation; `en-XA`; `I18nSettings`, `I18nState`, `LanguageChanged`, blobs `languages` and `fonts`; the system language; switch and watch systems; `text`, `args!`, `msg`, `Text`, `strings!`; `testing::check_strings`; capabilities; the remap blob | L1, L4, L6, L8 |
| `luna-app` | `Module::strings()` beside `docs()` (`src/module.rs:396-399`); `ModuleExports.strings` (`:732-738`); `luna_app::lang` (`src/lang.rs`) and `luna-data`'s `Item::hash64`, written by F6, or by L1 to F6's own text (`luna-files-slices/F6.md` Contents) if L1 lands first | L1 |
| `luna-scene` | `project_files` and a prefix listing of `Pack` (`src/pack.rs:239`); cook: `languages`, tables as JSON, `ModuleExports.strings` kept by `luna.assets` for static modules' characters, `[fonts]` with `keep_chars` and `lacking_chars`, remap targets as roots, the report (`src/cook.rs:20-52`, `:175-336`); `asset_remaps` read on load and reload (`src/database.rs:406`, `:615-641`) and remapped assets queued for reload (`src/residency.rs:466-490`) | L1, L5, L8 |
| `luna-ui` | catalogs, `auto_translate` and the translation tests removed (§6.5); `UiText`, `text_args`, `text_keys`, the cache renamed and resolving, `shown_text`, accessibility, tooltips, placeholders, rich text, trees, helpers taking `Text`; `UiSettings::locale` and `DIR_LOCALE` replaced (`src/components.rs:24`, `:235`, `src/lib.rs:298-302`, `:479`, `src/layout/mod.rs:1094-1107`, `:1150-1156`); `strings/` with `ui.*` in `en` and `zh-CN` and the 116 sites; language fonts (`src/text.rs:850-876`); the font importer cuts (`src/import.rs:62`) | L1, L2, L3, L4, L5 |
| `luna-text` | `FontDb::set_language_fallbacks` (`src/fonts.rs:162-185`) and `select` (`src/shape.rs:690-704`); `cut` with `skera`, native only | L4, L5 |
| `luna-platform-module` | `platform.title.set` takes a key; `set_title` taking `Text`; the title resolved again on `LanguageChanged` (`src/lib.rs:219-231`, `:997-1015`) | L6 |
| `luna-script` | raw functions `i18n_*` (`src/raw.rs:1065`); `i18n` in `runtime/luna.js` and `runtime/luna.d.ts`; script modules' `strings/` read by the host | L6 |
| `luna` | `Project.languages` and `[fonts]` (`src/project.rs:90-117`, `:120-160`), written to `luna.i18n` by `Project::app` (`:206`); `modules()` gains `luna.i18n`, and `luna.ui` adds it when missing as `luna.physics` adds `luna.scene` (`:57-71`); `luna-asset check` runs `i18n.check` (`src/tool.rs:80-130`) | L1, L4, L6 |
| `examples/demo` | `src/ui.rs` on keys, the language menu, `assets/strings/`, the font, the project's `languages` and `[fonts]`, the web package's `languages`, the title | L7 |

## 17. Precisions and departures from #436

1. **Capability ids** (decision 10): `i18n.status` and `i18n.missing` become `i18n.check` and `i18n.missing.list`, because every capability id ends with a verb of `luna_app::testing::VERBS` (`luna-app/src/testing.rs:163-213`) and neither `status` nor `missing` is one (§11).
2. **The subsetter** (decision 6): `skera` 0.4.0 instead of `subsetter`, which writes fonts for PDF only. `skera` before 0.10 cuts TrueType outlines only, so decision 6's `.otf` example becomes the TrueType Noto Sans SC, and a CFF font in a cut language fails the cook (§7.3).
3. **Isolation** (decision 3 says "placeholders are wrapped in FSI/PDI"): only text whose direction differs from the message's is isolated, as MessageFormat 2's default strategy does, and numbers never are, so English and Chinese output holds no invisible characters (§4.4).
4. **`UiText` has `tooltip` and `name` beside `key`**, and tree columns bind through `text_keys`: luna-ui's built-in tooltips and accessibility names are messages too (decision 8 named `{ key, args }`; `args` is the blob `text_args`) (§6.1).
5. **The component's name** was taken by luna-ui's text cache (`text.rs:551`), which is renamed `TextCache`.
6. **Fonts are held from the start** rather than loaded when a switch asks (decision 6, "loads its fonts before it takes effect, off the frame"): with cut fonts packed as sfnt there is nothing to do off the frame, and no switch loads a font (§7.2). Whole fonts are held too (§19).
7. **Packs carry sfnt**, not WOFF2: no WOFF2 encoder is in the cache, and loading sfnt costs nothing (§7.2).
8. **A package's `[fonts]`** overrides the project's per key, which is where `full = true` differs between packages (§7.1).
9. **Static modules' tables are embedded as JSON** by `build.rs` through `luna_data::build::json`, so every target reads one form (§5.3).
10. **Message-valued arguments** (`{ key = "…" }`, one level) let built strings such as `{title} settings` translate their parts (§4.3).
11. **The compiled script form** runs `i18n.text` callers interpreted until strings compile, which keeps decision 8's equal results (§5.5).
12. **The channel is `luna-i18n::LanguageChanged`**, crate-named as every channel is (decision 8 wrote `luna.i18n::`).
13. **`luna_app::lang` and `Item::hash64` are F6's** (luna-files §8.7.11); L1 writes them to F6's text if it lands first, and depends on F1 only, as decision 12 says.
14. **Before F4** the project and packages are `.luna` files; slices that add `languages` and `[fonts]` spell them there, and whichever of F4 and the slice lands later converts the other's lines (§3.1).
15. **Packages' `languages` comes with the cooker slice (L5)**, before the demo (decision 12 put it with the demo): the cook needs it to choose tables and fonts.
16. **No new measurement of Chinese relayout** (decision 12 asked for one): #435 measured the switch on the demo panel (§14), and a binding redoes that work.

## 18. What this design does not do

- No dates, times, currencies, units or lists (decision 4), and no select or gender forms (decision 3).
- No localized number entry: spin boxes and other number widgets keep `.` and no grouping (`widgets/spin_box.rs:241-258`); their text is edited by players, and reading localized numbers is input work for later.
- No right-to-left pseudo-locale (`ar-XB`); `en-XA` only.
- No exchange formats (`.po`, XLIFF); an exporter can come when a human translator needs one (decision 1).
- No translation of engine docs: that is luna-files §8.7's.
- No voice or subtitle timing; a voice line with baked speech is remapped like a picture (§8).
- No font fetched on demand from a second pack; a whole font is in the pack.
- No string-returning call for C and hot modules (§19).

## 19. Open questions

1. **CFF fonts.** `skera` 0.10 cuts CFF and CFF2, on fontations' `read-fonts` 0.47. luna can move when parley's line reaches it, or pin a second fontations copy for the cooker only (native, so the web module would not grow). Until then OpenType-CFF fonts (Noto Sans CJK, Source Han) are cut only after conversion, or kept whole.
2. **Holding whole fonts.** A game with whole fonts for several CJK languages (about 10–16 MB each) holds them all. Holding only the active language's whole fonts, with a switch that waits a frame for the target's to load, can come with a game that ships more than one.
3. **`UiText` keys in entity files that are not loaded**: after F2 the index reads entity files as the model, so `i18n.check` can read their `UiText` keys without loading them.
4. **C and hot modules' text**: a host function returning a string into a caller's buffer (`luna_i18n_text`), or an API table entry writing to a blob. Neither has a caller yet.
5. **`skera`'s speed** on the demo's font is unmeasured (§14); L5 measures it and sets its gate. *Measured by L5* on the fonts this machine has (0.28 ms and 1.0 ms a cut, §14); the demo's own font arrives with L7, which sets the gate on it.
6. **A disabled module's tables** stay until it is enabled again (§5.3); a disable hook in `luna-app` would drop them, if one is wanted for anything else.
7. **The demo's source font**: all of GB 2312 (979 KB as WOFF2 in git, more than the demo's other assets, 268 KB) covers any Chinese the demo is likely to add; the level-1 cut (546 KB) lacks `渲`, used by the demo today. Decided by the lead: L7 commits the GB 2312 cut (979 KB); the cooker cuts every package's copy to its tables anyway, so the repository's size is the only cost, and the demo's Chinese can grow without a font change.
8. **Characters a cut font needs that no table holds** (found by L5): a number formatted for a language whose symbols are not ASCII (French groups thousands with U+202F, others with U+00A0), and `en-XA`'s accented letters. *Closed in L5:* the cook takes them from `luna.i18n`'s own formatting for each packed language, through a function the module registers with `luna.assets`, and `en-XA`'s from the pseudo-locale's own letters (§7.5). Text a player types, file names and text built in code remain a game's to cover with a whole font.

## 20. Slices

In decision 12's order, its steps split where one agent's work would be too wide. Every slice fetches only what its row names into the cargo cache, once, before its build.

| Slice | What | Depends on | Fetches |
|---|---|---|---|
| [L1](localization-slices/L1.md) | `luna-i18n` core: tables from modules and the project, ids, messages, chain, plurals, numbers, isolation, `en-XA`, settings, state, `LanguageChanged`, the system language, the watch, `check_strings`; luna-ui's catalogs removed | F1 (and F6's `lang` and `hash64`, or writes them) | `icu_plurals`, `icu_plurals_data`, `icu_decimal`, `icu_decimal_data` 2.4.0, `fixed_decimal` 0.7.3 |
| [L2](localization-slices/L2.md) | UI binding: `UiText`, `text_args`, `text_keys`, resolving and relayout, accessibility, tooltips, placeholders, rich text, trees, helpers taking `Text`; `UiSettings::locale` replaced | L1 | — |
| [L3](localization-slices/L3.md) | luna-ui's 116 built-in strings as `ui.*` in English and Chinese | L2 | — |
| [L4](localization-slices/L4.md) | Fonts at run time: `[fonts]` and `languages` in the project, held fonts, language fallbacks in luna-text | L2 | — |
| [L5](localization-slices/L5.md) | The cooker: packages' `languages`, tables in packs, fonts cut with `skera`, whole fonts, coverage | L4 | `skera` 0.4.0, `write-fonts` 0.50.0 |
| [L6](localization-slices/L6.md) | Scripts (`luna.i18n` in TypeScript), the three capabilities, `luna-asset check`, the window title | L2 | — |
| [L7](localization-slices/L7.md) | The demo in English and Chinese with a language menu, its font, packages and titles, screenshots | L3, L5, L6 | — |
| [L8](localization-slices/L8.md) | Per-language asset remaps | L1, L5 | — |
