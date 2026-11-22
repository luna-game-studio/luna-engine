# Localization in engines and well-known formats, measured for luna

Research ticket #434 of map #433. The human wants luna's games to be localizable, English by default and Chinese provided ("应该是提供国际化的，提供中文默认英文"); asked what this covers, they chose the engine docs (map #406) and "游戏的本地化功能", the game feature this document is for. Agent-facing choices must be ones agents already know (as for maps #396 and #406), and luna stores, selects and displays translations; it calls no translation service.

Question: how do engines and well-known localization systems store, select, format and display translated text, and which of them fit luna, whose files are TOML on disk and JSON on the wire over one data model (ADR 0045, [`luna-files.md`](../design/luna-files.md)), whose UI draws its own text ([`ui.md`](../design/ui.md)) and whose scripts are TypeScript ([`compiled-scripts.md`](../design/compiled-scripts.md))?

Builds on [`luna-files-formats.md`](luna-files-formats.md) (#408), whose agent-familiarity evidence for JSON, TOML and Markdown is cited, not repeated. The decisions belong to the grilling #436; §7 lists options and their evidence only.

Notes: researched 2026-11-14. Sources are primary: specifications, the standards' repositories, official documentation, and engine and crate sources at the commits named; Unity's through its manuals, its source being closed. Measurements (§5, §6.2) were taken on an Intel Core i5-14490F, Linux 7.0, rustc 1.99.1, in a throwaway workspace built offline from the local cargo cache; what the cache lacked could not be measured (§8.2). "Derived" marks a conclusion drawn from cited facts or measurements; "unconfirmed" marks a claim no primary source confirmed.

---

## TL;DR

- **Engines split into two families** (§2). Source text as key with gettext tooling (Godot's `.po`, Unreal's "author at source" with a `.po` round trip, Flax's `.po` import) and ids in tables (Unity's string and asset tables with an immutable 64-bit id per key, Unreal's String Tables, Godot's CSV, Flax, O3DE). Unity (Smart Strings) and Unreal (ICU) select plurals by CLDR category and offer gender or select; Godot uses gettext's numbered forms and has no select; Flax, O3DE and Defold have no plural rules, and Defold and Bevy have no localization system at all (bevy_fluent is third-party Fluent). Every engine with run-time switching broadcasts a change and resolves text again; Unreal needs a restart for localized assets.
- **No engine writes ICU MessageFormat or MessageFormat 2 as such**; each has its own message syntax or adopts gettext or Fluent whole. MessageFormat 2 has been a stable Unicode standard since CLDR 47 (2025), but its implementations are in technology preview (ICU 79.1, the npm `messageformat` 4.1), `Intl.MessageFormat` is TC39 Stage 1, no Rust crate implements it beyond ICU4X's private simple-message parser on `main`, and it has no file format (§3.5).
- **Formats** (§3, §4): gettext PO has the largest training share of any localization format (7.76 GB, 0.54% of The Stack v1; Fluent is not among its 358 languages) and the best tool support (plurals, context and comments in Weblate, Crowdin, Transifex, Lokalise, Poedit); Weblate and Crowdin keep Fluent's plural syntax as opaque text, and Weblate ICU's. i18next JSON (34.7 M npm downloads a week) and ICU MF1 (`intl-messageformat` 30.8 M) dominate JavaScript. A TOML shape already exists: go-i18n and Hugo write one table per key with `description`, a staleness `hash` and CLDR category keys, which Weblate reads with plurals. No benchmark measures how well models keep placeholders and plural syntax intact; Apple documents agents translating its `.xcstrings`.
- **Plurals for luna's two languages are small** (§3.1, CLDR 49): English `one`/`other`, Chinese `other` only. ICU4X's plural data for every locale are about 3.5 KB; `fluent-bundle` ships CLDR 37 rules and formats numbers without locale grouping (§5.1).
- **luna today** (§1) has Godot's model: catalogs keyed by English text, auto-translated labels, exact locale then any catalog of the same language; no context, plurals, placeholders or formatting. Its text layer already does what engines use HarfBuzz and ICU for (shaping, BiDi, UAX #14 line breaking, right-to-left mirroring, vertical text), and ICU4X 2.4 is already in its tree, CLDR fallback data included. The platform reads no locale; scripts have no `Intl` on QuickJS-NG but full `Intl` in the browser.
- **Measured** (§5): a table of 10,000 Chinese strings parses in 1.2 ms (i18next JSON) to 18 ms (xcstrings), 5.7 ms as TOML; a lookup takes 20 ns, with plural choice and substitution 88 ns. Zh-only files are 428–718 KB (43–62 KB gzipped); bilingual exchange files with comments 1.6–4.0 MB. In a wasm32 module (opt-level `s`, LTO): `quick-xml` +28 KB, `roxmltree` +56, `toml` +158, `icu_locale_core` with CLDR fallback +42; `fluent-bundle`, `icu_plurals` and the gettext crates were not in the cache.
- **Fallback** (§5.4): CLDR, through `icu_locale_fallback`, sends `zh-TW` to `zh-Hant` and then the root, never to Simplified; `zh-Hans` is `zh`; POSIX names such as `zh_CN` (Godot's and luna's `set_locale` comment) are not BCP 47 and fail to parse. Unreal's subtag dropping (`zh-Hant` → `zh`) and luna's same-language rule can both show Simplified Chinese to a Traditional reader.
- **Chinese is a font problem** (§6): Noto Sans CJK SC is 11.4 MB as WOFF2, 1.33 MB cut to GB 2312's 3,755 common ideographs, and 62 KB cut to the 66 ideographs of the sample table with ASCII and punctuation; Google Fonts serves it as 101 `unicode-range` slices totalling 2.41 MB (median 25.8 KB). Cutting fonts to a game's tables at build time (as Unity's character sets and Defold's static glyphs do) is the lever for fixed text; text players type needs a pack, slices or system fonts, and Godot's web export has no system fallback.

---

## 1. What luna has today

| Part | Today | Source |
|---|---|---|
| Catalogs | `UiTranslation { locale }` entities, each with a `translations` blob of `message\0translation\0` pairs (`spawn_translation`); the key is the English text itself, as Godot's `tr()` | `crates/luna-ui/src/text.rs:12-14`, `:264-268`, `:429` |
| Lookup | a label with `auto_translate` (default on) shows the translation from the catalog of the exact locale, else of any catalog with the same language (split at `_` or `-`), else its own text; no context, plurals, placeholders or formatting | `text.rs:1131-1147` |
| Locale | `UiSettings::locale` (`text::set_locale`) is every paragraph's shaping language, picks the catalog and makes layout right to left for ar, dv, he, fa, ff, ku and ur (Godot's list); a change relayouts every label, reshaping only paragraphs whose text changed | `ui.md` §3.4 (dirty sources), §3.7, §8.2 "Text in the UI" |
| Text stack | parley 0.12 (HarfRust shaping, ICU4X segmentation and BiDi, fontique fallback), skrifa outlines, vertical text (UAX #50), kashida, structured BiDi overrides | ADR 0007; `ui.md` §8.1-8.2 |
| Fonts | Open Sans SemiBold (WOFF2, 64 KB, 1,010 characters: Latin, Greek, Cyrillic, Hebrew) compiled into `luna-ui`; font entities with `fallbacks` and `scripts` (a font pack is the fallback for ISO 15924 scripts such as `Hani`); `ShapedText::missing_scripts()` names scripts drawn as hex boxes; native system fallback through fontique (feature `system-fonts`); on the web `query_local_font` through the browser's Local Font Access API. Fallback packs fetched on demand (`fonts/fallback/manifest.json`, optional `noto-cjk`) are designed but no pack or manifest is in the repository; the only CJK font is a four-ideograph test subset (2.6 KB) | `crates/luna-ui/src/text.rs:4-8`, `:320`; `crates/luna-text/src/line.rs:73`; `ui.md` §8.2 "Fonts on each target"; `crates/luna-text/tests/fonts/` |
| ICU4X | 2.4.0 in `Cargo.lock`: `icu_locale_core`, `icu_segmenter` (with `compiled_data`, which pulls `icu_locale_fallback` and its CLDR data), `icu_properties`, `icu_normalizer`, `icu_casemap`, `icu_provider_blob`; not `icu_plurals`, `icu_decimal` or `icu_datetime`. Dictionary line breaking for CJK and Thai is off on the web (3.1 MB) and loadable as a pack | `crates/luna-text/Cargo.toml`; `Cargo.lock`; `ui.md` §8.2 "wasm size" |
| Platform | `luna-platform` reads no OS or browser locale (no match for `locale` or `language` in `crates/luna-platform/src`) | – |
| Scripts | QuickJS-NG has no `Intl` (no occurrence in `quickjs.c` at `947ffe4`); luna's declarations prune `Date`; on the web scripts run on the browser's engine, which has `Intl` (ECMA-402), so the same script would format differently per target; compiled scripts (ADR 0042) must equal the interpreter | `docs/design/compiled-scripts.md` §7.6 "The `lib` setting"; QuickJS-NG `quickjs.c` |
| Files | map #406: TOML on disk, JSON on the wire and in packs, one data model (ADR 0045); `when` feature overrides in the project, packages, manifests, import descriptions and presets, not in entity files; the assets design lists "No localization remaps" | `docs/design/luna-files.md` §0, §2.6; `docs/design/assets.md` §14 |

What the map leaves open (#433, "Not yet specified") and therefore what this document collects evidence for: the table format, keys (ids or source text) and translator context; plurals, gender, numbers and dates; placeholders and markup; locale names, the fallback chain and the default; fonts per locale and on the web; shaping and right to left; per-locale assets; switching at run time; the API for Rust and TypeScript and UI bindings; tools (missing and stale strings, pseudo-localisation, checks, MCP); which languages a pack carries.

## 2. Engines

Commits and documents read: Godot `960f4db` and godot-docs `c5b3485`; Unreal Engine `release` at `f45729c` (5.8.4) and the Epic documentation pages (labelled 5.9); the Unity Localization package 2.0.0 manual, the Unity 6.7 (6000.7, beta) manual's built-in "Localization Runtime" pages and the UI Toolkit pages of 6000.0 and 6000.6; Bevy `7ea4827`, bevy_fluent `74205eb`, es-fluent `77071a1`; Defold `2b0e9ed` and its manual `72bbfd5`; Flax `533d933` and FlaxDocs `401d5cf`; O3DE `32d6edd` and o3de.org `9486d79`. Paths are from each repository's root.

### 2.1 Godot 4

- **Storage and keys.** A `Translation` maps `{msgctxt, msgid}` to one string per plural form (`core/string/translation.h:48-61`). Sources: gettext `.po` and `.mo` loaded directly (the loader reads `msgctxt`, `msgid_plural` and `Plural-Forms`, and skips `fuzzy` entries, `core/io/translation_loader_po.cpp:47`, `:113`, `:182`, `:201`, `:261`), or a CSV whose first column is the key and whose other headers are locales, with `?context`, `?plural` and `?pluralrule` columns (`doc/classes/ResourceImporterCSVTranslation.xml`). A CSV without context or plurals imports as an `OptimizedTranslation`: a perfect hash with smaz-compressed strings and no source text (`core/string/optimized_translation.cpp:38`, `:49`, `:66`). Keys are source text (gettext) or ids (CSV). The project lists its translations in `internationalization/locale/translations` (`core/string/translation_server.cpp:758-774`); named `TranslationDomain`s are inherited by nodes (`scene/main/node.cpp:1383-1421`).
- **Plurals and formatting.** `tr_n(singular, plural, n, context)` with gettext `Plural-Forms` expressions; built-in rules are a table made from gettext's `plural-table.c` and CLDR release 47's `plurals.xml` (`zh`, `ja`, `ko` `nplurals=1`; `en` `n != 1`; `ru` three forms; `core/string/locales.h:1821-1850`), documented for non-negative integers (`tutorials/i18n/internationalizing_games.rst:248`). No gender or select. Number "localization" only swaps the numeral system (digits, percent sign, exponent; `locales.h:1859-1869`, `TextServer.format_number`); no CLDR grouping or dates were found.
- **Placeholders and markup.** GDScript `%s`/`%d` or `String.format("{name}")`, named placeholders recommended so translators can reorder them (`internationalizing_games.rst:176-204`). RichTextLabel translates the raw BBCode (`parse_bbcode(atr(text))`, `scene/gui/rich_text_label.cpp:7904`), so translators see `[b]…[/b]`; a `[lang=…]` tag sets the language of a span (`:6098`).
- **Locales and fallback.** Codes are `language_Script_COUNTRY_VARIANT` (`tutorials/i18n/locales.rst`), with defaults filled in (`zh` + `CN` → `Hans`, `TW`/`HK`/`MO` → `Hant`, `locales.h:72-73`). Matching scores loaded locales (exact 10; same language 5, ±1 each for script, country, variant; `translation_server.cpp:321-376`); lookup tries the best match, then `internationalization/locale/fallback` (default `en`), then returns the source string (`core/string/translation_domain.cpp:352-368`). The OS locale is used at start unless `internationalization/locale/test` is set (`translation_server.cpp:595-603`).
- **Per-locale assets.** `internationalization/locale/translation_remaps` maps a path to `["res://x-ru.png:ru", …]`, chosen by the same score (`core/io/resource_loader.cpp:1442-1470`); fonts are not remapped, the docs point to font fallbacks (`internationalizing_games.rst:51-60`).
- **Switching.** `TranslationServer.set_locale` reloads remapped resources and sends `NOTIFICATION_TRANSLATION_CHANGED` (`translation_server.cpp:481-494`, `resource_loader.cpp:1542-1556`); each node's `auto_translate_mode` (inherit, always, disabled, `node.cpp:1346-1376`); a Label re-runs `atr(text)` (`scene/gui/label.cpp:797-808`); a Control re-evaluates RTL, its theme cache and minimum size (`scene/gui/control.cpp:4948-4958`).
- **Tools.** The editor writes a POT template from scenes (the `text`, `*_text`, `title`, `tooltip` properties of auto-translated nodes) and from GDScript (`tr`, `tr_n`, `atr` calls), honouring `# TRANSLATORS:` and `# NO_TRANSLATE` comments (`tutorials/i18n/localization_using_gettext.rst`; `editor/translations/template_generator.cpp`, `packed_scene_translation_parser_plugin.cpp`); then `msginit`, `msgmerge` (marks fuzzy) and `msgfmt --check`. Pseudolocalization (`internationalization/pseudolocalization/*`): accents, doubled vowels, fake BiDi, override (every character `*`), an expansion ratio, prefix and suffix, placeholders skipped (`translation_server.cpp:604-612`, `translation_domain.cpp:101-177`), with an editor preview.
- **Fonts and shaping.** `Font.fallbacks` (`doc/classes/Font.xml:367`) with per-language and per-script support overrides on FontFile; `SystemFont` and system fallback by text, locale and script (`modules/text_server_adv/text_server_adv.cpp:6060-6091`) on iOS, Linux, macOS and Windows only; on the web `OS::get_system_font_path_for_text` returns nothing (`core/os/os.h:217`, no override under `platform/web`), so CJK text needs a bundled font (derived). TextServerAdvanced: HarfBuzz 15.0.0, ICU 79.1 (BiDi, breaks) and Graphite (`thirdparty/README.md`); TextServerFallback has "No RTL support" (`modules/text_server_fb/text_server_fb.cpp:173`). The web build keeps TextServerAdvanced (`platform/web/detect.py:78-94`). ICU break data (`icudt_godot.dat`, 4,400,192 B: Burmese, Chinese, Japanese, Khmer, Lao and Thai dictionaries plus UAX #29 and #14 rules) ships only with `internationalization/locale/include_text_server_data` ("about 4 MB", `doc/classes/ProjectSettings.xml:1759`); without it soft breaks fall back to whitespace (`text_server_adv.cpp:6612-6625`), so unspaced Chinese needs the data to wrap (derived). Right-to-left locales mirror anchors, alignment and container order (`scene/gui/control.cpp:4486-4540`).

### 2.2 Unity (Localization package 2.0; built-in Localization Runtime in 6.7)

- **Package and built-in.** Unity 6.7 ships "Localization Runtime" as a built-in package, on by default; package 2.0 adds Addressables loading, CSV and XLIFF export and Google Sheets, and its upgrade wizard converts collections (package `upgrade-guide`; 6000.7 `localization`).
- **Storage and keys.** A String Table Collection (editor-only) is one String Table per locale plus one Shared Table Data asset with key names, ids and shared metadata (`StringTables`); Asset Tables have the same shape and reference assets (by Addressables GUID in the package, `AssetTables`; Direct or Resources entries built in). A key is a renamable **Key Name** and an immutable **64-bit Key Id** from a distributed generator (timestamp, a machine id from the MAC address, a sequence number) so merges stay safe (`TableEntryKeys`). Translator comments are metadata, shared or per locale. 6.7 can ship tables as **JSON data files** `[collection]_[locale].json` in `StreamingAssets/LocalizationTables`, generated at build time; on desktop a dropped-in file adds a language (not on Android or the web, where StreamingAssets is a URL); custom formats plug in through `ITableFileReader` (6000.7 `data-file-tables`, `add-a-language-to-a-built-player`, `example-text-file-table-provider`).
- **Plurals and formatting.** Entries are plain, `String.Format` or **Smart Strings** (a port of SmartFormat): `{selector:formatter(options):format}`. The plural formatter uses CLDR cardinal categories for the table's locale (`{0:plural:an apple|{} apples}`, `Smart/Plural-Formatter`); `choose` covers gender and select (`{0:choose(Male|Female):is he|is she|are they}`, `Smart/Choose-Formatter`); also conditional, list, time and template formatters. Numbers, dates and currency through .NET `CultureInfo` (`Locale`).
- **Markup.** Rich-text tags (`<b>`) stay in the string; Smart braces escape as `\{`; the pseudo-locale's Preserve Tags method protects `<…>` (`Pseudo-Localization-Methods`).
- **Locales and fallback.** A Locale wraps `CultureInfo`, code `[language]-[region]`; fallback is per-locale "Fallback Locale" metadata, chainable (fr-CA → fr → en) (`Locale`, 6000.7 `locales`). Startup selectors in order: command line (`-language=`), system, player prefs, specific (`LocaleSelector`).
- **Per-locale assets.** Asset Tables with `LocalizedTexture`, `Sprite`, `AudioClip`, `Font`, `Material` and `Localize…Event` components; Localized Property Variants record per-locale component overrides (`LocalizedPropertyVariants`).
- **Switching.** `LocalizationSettings.SelectedLocaleChanged`, and each `LocalizedString` raises `StringChanged`; tables load asynchronously unless preloaded (none, selected, selected and fallbacks, all); synchronous initialisation uses `WaitForCompletion`, "not supported on WebGL" (`LocalizationSettings`).
- **Tools.** CSV (with comment columns), XLIFF 1.2 and 2.0 (notes from metadata), Google Sheets; in 6.7 JSON and a Character Set export; imports merge or replace; exports differ in what they carry (JSON no comments, CSV no variants, XLIFF no Smart flags; 6000.7 `import-export-table-collections`). Pseudo-locales: Preserve Tags, Character Substitutor, Accenter, Encapsulator, Expander, Mirror. Search filters find empty or untranslated entries.
- **Fonts and shaping.** UI Toolkit's TextCore fallback chain: local list, global list, default sprite asset, dynamic OS fallback, missing-glyph character, recommended "with languages that have large alphabets, such as Chinese, Korean, and Japanese" (6000.6 `uie-fallback-font`); the Character Sets export feeds font atlases: "Most games use about 1,000 characters at most" (`StringTables`). The **Advanced Text Generator** (HarfBuzz, ICU, FreeType) adds right to left and complex scripts for dynamic fonts and ships `icudt73l` at 4.8 MB (6000.0 `uie-advanced-text-generator`). TextMeshPro's right-to-left and shaping: unconfirmed.

### 2.3 Unreal Engine

- **Storage and keys.** `FText` has an identity, **namespace + key**, and a **source string** that detects stale translations. "Author at source": a gather step collects text from C++ (`LOCTEXT`, `NSLOCTEXT`), INI files and assets into a JSON `.manifest`; translations live per culture in JSON `.archive` files; translators get `.po` files by export and import; compiling makes binary `.locres` (per culture) and `.locmeta`, the only files read at run time (docs "Localization overview"; `TextLocalizationResourceVersion.h:41-54`). In the PO export `msgctxt` holds namespace and key, `msgid` the source, `msgstr` the translation, and a Crowdin variant puts the identity in `msgid` (`Engine/Source/Developer/Localization/Public/PortableObjectPipeline.h:30-60`); source locations and metadata become extracted comments (`PortableObjectPipeline.cpp:372-395`). **String Tables** ("author once and reference") come from C++, CSV (`Key,SourceString`, extra columns become metadata such as `Comment`) or assets.
- **Plurals and formatting.** `FText::Format` with `{0}` or `{Name}` and argument modifiers: `|plural(one=…,other=…)` (CLDR categories), `|ordinal(…)`, `|gender(masc,fem[,neuter])`, `|hpp(은,는)` for Korean particles; a backtick escapes (`TextFormatter.cpp:995-998`). Plural categories from ICU `PluralRules::forLocale` (`ICUCulture.cpp:184-224`); numbers, percentages, currency, dates and times through ICU (`FText::AsNumber`, `AsDate`).
- **Markup.** Rich text decorators `<Style Attr="v">…</>` inside the localized string (`Slate/Private/Framework/Text/RichTextMarkupProcessing.cpp:92`).
- **Cultures and fallback.** IETF tags; lookup runs from most to least specific by dropping subtags, `zh-Hans-CN` → `zh-CN` → `zh-Hans` → `zh` (`Engine/Source/Runtime/Core/Private/Internationalization/Culture.cpp:142-164`), so `zh-Hant-TW` reaches `zh`, which a project may have filled with Simplified Chinese (derived; CLDR does not do this, §5.4). `+CultureMappings="es-MX;es-419"` remaps; `+EnabledCultures` restricts per build configuration; the default comes from the platform, else the native culture. Language, locale (formatting) and asset-group cultures can differ (Japanese voice with French text).
- **Per-locale assets.** `/Game/L10N/<culture>/<same path>`; **not reloaded on a culture change** (restart needed); assets with bytecode cannot be localized; Dialogue Waves carry per-culture audio (docs "Asset localization").
- **Switching.** `FText` keeps its history, so formatted text is rebuilt; `FTextLocalizationManager::OnCultureChanged` refreshes resources and bumps a text revision, loading synchronously by default (`TextLocalizationManager.cpp:1399-1432`); font caches flush, and a source comment notes composite fonts can briefly show the wrong Han glyphs when switching ja → zh-Hans (`:52-62`).
- **Tools.** The Localization Dashboard (gather, export, import, compile; experimental), a Translation Editor (Untranslated, Needs Review, Completed), the Translation Picker, the `Localize` automation script with OneSky and XLOC providers; pseudolocalization through the debug cultures `LEET` (text in `‡`, arguments in `«»`) and "keys" (`Cultures/LeetCulture.cpp:14`, `Internationalization.cpp:305-310`); an editor "Preview Game Language".
- **Fonts and shaping.** **Composite fonts**: a default typeface, sub-fonts with character ranges and an optional `Cultures` list ("favored by those cultures and ignored by others"), and a fallback typeface (`SlateCore/Public/Fonts/CompositeFont.h:402-417`, `FontCacheCompositeFont.cpp:223-256`); the default is Roboto with `DroidSansFallback.ttf` and `NotoNaskhArabicUI`, with editor-only `ja` and `zh-Hans` sub-fonts (`LegacySlateFontInfoCache.cpp:111-191`). The docs prefer composite fonts over per-culture font assets when the culture changes at run time or players type text. Slate shapes with HarfBuzz and does BiDi and line breaking with ICU (`SlateTextShaper.cpp:121-160`, `ICULineBreakIterator.cpp`); staged ICU data sets are English about 1.77 MB, EFIGS 2.38, CJK 5.16, EFIGSCJK 5.99, all 15.3 MB (docs overview).

### 2.4 Bevy and its Fluent crates

- **Bevy** has no localization: issue #461 "Localisation Plugin" was closed on 2022-03-21, "Seeing how there is a 3rd party crate for this right now". `bevy_text` uses parley 0.11 and swash, with fallback "automatically handled by `parley::fontique`" (system fonts behind `parley/system`) and a compiled-in `FiraMono-subset.ttf` (`crates/bevy_text/Cargo.toml`, `src/text.rs:268-295`); Bevy UI has `InlineDirection { Ltr, Rtl }` (`crates/bevy_ui/src/ui_node.rs:868-882`); no locale or language field on text was found, so language-specific shaping and line breaking are not exposed.
- **bevy_fluent** 0.16.0 (2026-10-26, Bevy 0.20): `.ftl` resources as assets, a per-locale `*.ftl.ron` bundle listing them (`src/assets/bundle.rs:69-77`), and a `Localization` that is a chain of bundles from `fluent_langneg::negotiate_languages` (filtering) over requested, available and default locales (`src/resources/locale.rs:26-45`); plurals, select and numbers are Fluent's; no fonts, asset variants or pseudolocalization. A user on #461 (2022-10-13) asked how to render several languages, "it's currently not possible to use multiple fonts on a single text section".
- **es-fluent** 0.21.2: message ids and arguments derived from Rust structs and enums, a `cargo es-fluent` CLI that generates, validates and syncs `.ftl` files, run-time managers for Bevy, Dioxus and embedded use (README at `77071a1`).

### 2.5 Defold, Flax, O3DE

- **Defold has no localization system.** The manual mentions only porting advice (translate text, offer a language switch, list `Localizations` for iOS; `docs/en/manuals/porting-guidelines.md:17-20`); `sys.get_sys_info()` returns `language` (ISO 639), `device_language` and `territory` (`engine/script/src/script_sys.cpp:108-110`, `:849-855`). Fonts: a `.fontc` is a font collection; glyphs are baked at build time (Static: the *Characters* list or *All Chars*) or generated at run time from the bundled `.ttf`/`.otf` (Dynamic, with `font.prewarm_text()`), which "can reduce bundle size… particularly for fonts with large character sets"; fonts can be added to or removed from a collection at run time, for "a large font … split up into multiple files for different character sets (e.g. CJK)" (`font.md:24-37`, `:129-137`, `:271-302`). "Full text layout" (HarfBuzz, SheenBidi, libunibreak) brings right to left, opt-in through the app manifest (`font.md:39-46`, `app-manifest.md:138`).
- **Flax.** A `LocalizedStringTable` is a JSON asset: `Locale`, an optional `FallbackTable`, `Entries: Dictionary<String, Array<String>>` (the array holds plural forms) (`Source/Engine/Localization/LocalizedStringTable.h:14-31`); `LocalizationSettings` lists the tables and a `DefaultFallbackLanguage` (`LocalizationSettings.h:20-26`); keys are string ids, and `LocalizedString` is `{Id, Value}`. Dropping a `.po` into the content window builds a table, `msgctxt` joined into the id (`ContentImporters/CreateJson.cpp:111-240`). Plurals: `GetPluralString(id, n)` takes entry `n-1` (`Localization.cpp:394-399`), no CLDR or gettext rules; the POT export always writes `plural=(n != 1)` (`Source/Editor/CustomEditors/Dedicated/LocalizationSettingsEditor.cs:250-288`). Fallback: language, parent culture, `DefaultFallbackLanguage`, `en`, then the table's `FallbackTable` (`Localization.cpp:216-276`); `LocalizationChanged` on a switch; `Label.Text` is a `LocalizedString`. Tools: progress per language, add a locale, export a `.pot`, find localized strings in code and content, missing entries outlined in red. Fonts: one global `Font::FallbackFonts` list searched per character (`Render2D/Font.cpp:54-85`); FreeType and msdfgen, no HarfBuzz or ICU in `Source/ThirdParty`, so no shaping or BiDi (inferred).
- **O3DE** keeps CryEngine's `CLocalizedStringsManager`: Excel 2003 XML spreadsheets or `.agsxml` per language pak (`Code/Legacy/CrySystem/LocalizedStringManager.cpp:747`, `:888-1300`); keys are `@labels` replaced inside strings (`:1787-1840`); placeholders `%1`…`%4` (`:201-206`); no plurals or gender; languages are a fixed enum of 24 (`Chinese_T`, `Chinese_S`, `Arabic_SA`, …, `CryCommon/ILocalizationManager.h:101-129`). LyShine's text component re-runs on `LanguageChanged()` (`Gems/LyShine/Code/Source/UiTextComponent.cpp:4964-4968`). Fonts are XML with a fixed glyph-slot texture (128 slots by default, "might not be adequate" for CJK; o3de.org `fonts/rendering.md:44-106`); no HarfBuzz found, shaping and BiDi probably absent (unconfirmed).

### 2.6 Side by side

| | Godot 4 | Unity | Unreal | Bevy + bevy_fluent | Defold | Flax | O3DE |
|---|---|---|---|---|---|---|---|
| Stored as | `.po`/`.mo` as is; CSV imported | String and Asset Tables + Shared Table Data; 6.7: JSON per collection and locale | `.manifest`/`.archive` JSON, `.po` to translators, binary `.locres`; String Table CSV | `.ftl` + `.ftl.ron` | – | JSON table asset; `.po` import | Excel XML |
| Key | `msgctxt` + `msgid` (source text or id) | name + immutable 64-bit id | namespace + key, source string for staleness | message id | – | string id | `@label` |
| Plurals, select | gettext `Plural-Forms` (gettext + CLDR 47 table); no select | Smart Strings: CLDR plural, `choose` | `\|plural`, `\|ordinal`, `\|gender`, `\|hpp`; ICU | Fluent selectors | – | entry `n-1` | – |
| Numbers, dates | numeral system only | .NET `CultureInfo` | ICU | Fluent `NUMBER` (§5.1) | – | culture | – |
| Markup in strings | BBCode | `<b>` rich-text tags | `<Style>…</>` | – | – | – | – |
| Fallback | best-scoring locale → `fallback` (en) → source | per-locale fallback metadata | drop subtags (`zh-Hant` → `zh`), mappings, native culture | `fluent-langneg` + default | – | parent → default → en | – |
| Per-locale assets | path remaps | Asset Tables, property variants | `L10N/<culture>/` (restart) | – | add fonts at run time | – | language paks |
| Run-time switch | notification, auto-translate, remaps reloaded | events, async tables | text history rebuilt, font caches flushed | user code | – | event | event |
| Translator tools | POT from scenes and scripts, gettext tools | CSV, XLIFF 1.2/2.0, Sheets, JSON, character sets | dashboard, Translation Editor, PO round trip | `cargo es-fluent` (third party) | – | POT export, code and content scan | – |
| Pseudo-localization | yes (six options) | yes (six methods) | `LEET`, keys | – | – | – | – |
| CJK fonts | fallbacks; system fallback except on the web | fallback chain, OS fallback, character-set atlases | composite fonts with per-culture sub-fonts | fontique | collections, run-time glyphs | global fallback list | raise glyph slots |
| Shaping, right to left | HarfBuzz + ICU; 4.4 MB break data opt-in | HarfBuzz + ICU (UI Toolkit; 4.8 MB) | HarfBuzz + ICU (1.8–15.3 MB) | parley | HarfBuzz, SheenBidi (opt-in) | none | none found |

What the engines show (derived):

- **Two families.** Source text as key with gettext tooling (Godot's `.po`, Unreal's "author at source" with a `.po` round trip, Flax's `.po` import) and ids in tables (Unity, Unreal's String Tables, Godot's CSV, Flax, O3DE, Fluent). The engines that key by source text can add a context or namespace beside it; Unreal adds the source string to an id key to detect stale translations, and Unity adds an immutable numeric id to a renamable name.
- **CLDR plural categories** are what Unity (Smart Strings), Unreal (ICU) and Fluent select on; Godot's gettext expressions number the forms instead; Flax and O3DE have no rules.
- **The message syntax is each engine's own** (Smart Strings, Unreal's `|plural(…)`, Godot's printf or `format`) except where an external format is adopted whole (gettext in Godot, Fluent in Bevy's crates); none uses ICU MessageFormat or MessageFormat 2 as written.
- **Run-time switching** is a broadcast plus re-resolution in every engine that has it; only Unreal documents that asset variants need a restart.
- **CJK is a font problem first.** Godot, Unity and Unreal shape with HarfBuzz and break lines with ICU, paying 1.8–15.3 MB of ICU data (Godot's 4.4 MB is opt-in); Defold uses HarfBuzz, SheenBidi and libunibreak; Unity and Defold point users to cutting fonts to the characters used, Unreal to composite fonts with per-culture sub-fonts, Godot to fallbacks, and Godot's web export has no system fallback at all.

## 3. Formats

Sources: specifications, the standards' own repositories and the tools' official pages, read on 2026-11-14 (§10). A file format (where messages live) and a message syntax (what one message can say) are separate choices: PO, XLIFF, JSON, Android XML, xcstrings and TOML are containers; ICU MessageFormat 1, MessageFormat 2 and Fluent are syntaxes, and only Fluent defines both.

### 3.1 CLDR plural categories

CLDR 49 (cldr-json `49.0.0`, released 2026-10-22, `cldr-core/supplemental/plurals.json` and `ordinals.json`):

| Locale | Cardinal | Ordinal |
|---|---|---|
| en | one, other (`i = 1 and v = 0`) | one, two, few, other (1st, 2nd, 3rd, 4th) |
| zh, ja, ko, yue | other | other |
| fr | one (`i = 0..1`), many, other | one, other |
| de | one, other | other |
| es | one, many, other | one, other (other only in CLDR 48) |
| pt | one, many, other | other |
| ru, pl | one, few, many, other | other |
| ar | zero, one, two, few, many, other | other |
| he | one, two, other | other |

- **Chinese has one category, `other`**, for cardinals and ordinals: a Chinese table never needs plural variants ("some languages (such as Chinese) … you'll always get the other string", Android's string-resource page). English needs `one` and `other`.
- Of 225 cardinal entries, 33 locales have one category, 139 two, 33 three, 11 four, 5 five, 4 six.
- **Rules change between CLDR releases**: from 48 to 49 Vietnamese cardinals went from `other` to `one`/`other`, French `one` was respelled, ordinals changed for af, bg, es and tg. A runtime ships the rules of one CLDR version (derived).
- **Rules see visible decimals** (operand `v`): English `1` is `one`, `1.0` is `other`. Fluent and MessageFormat 2 therefore select on the formatted number.

### 3.2 gettext `.po`

GNU gettext manual (`PO Files`, `Entries with Context`, `Plural forms`, `Workflow flags`); the latest release, 1.0, is dated 2026-01-28 in `ftp.gnu.org/gnu/gettext/`.

- **Entry**: `# translator comment`, `#. extracted comment` (from the programmer, by `xgettext`), `#: file:line`, `#, flags`, `#| msgid previous` (by `msgmerge`), then `msgctxt`, `msgid`, `msgstr`. The English text is the key; `msgctxt` tells identical texts apart ("an empty context string and an absent msgctxt line do not mean the same thing"). The empty `msgid` is the header.
- **Plurals**: `msgid_plural` and `msgstr[0..N]`, the form chosen by the header's `Plural-Forms: nplurals=2; plural=n != 1;`, a C expression over the integer `n`; one-form languages use `nplurals=1; plural=0;`. Forms are numbered, not named, and decimals are invisible to the expression; gettext still lists Vietnamese with one form where CLDR 49 has two (derived from the two sources).
- **Flags**: `fuzzy` ("might not be a correct translation (anymore)") is set by `msgmerge` after the source changed; `c-format`, `python-brace-format` and the other `*-format` flags make `msgfmt` check placeholders. No select and no markup: placeholders are the host language's format strings. Strings use C escapes (`\"`, `\n`; no `\u`), long strings split over quoted lines. `msgfmt` compiles a binary `.mo`.
- **Pitfalls for an agent**: escapes; a `msgstr[N]` count that disagrees with `nplurals`; editing a `msgid` re-keys the entry, which `msgmerge` then marks fuzzy.

### 3.3 Fluent `.ftl`

projectfluent/fluent at `3dbb402`, fluent.js at `9a925d2`, fluent-rs at `0f87afb`.

- **Status**: Syntax 1.0 (2019-04-17), "no breaking changes to the syntax and to the AST during the 1.x lifetime"; no release since.
- **Shape**: `id = pattern`, attributes (`.placeholder = …`), terms (`-brand-name`) referenced from messages, select expressions `{ $n -> [one] … *[other] … }` on CLDR categories or exact numbers with a required `*` default; ordinals through `NUMBER($n, type: "ordinal")`; built-ins `NUMBER` and `DATETIME` with `Intl` options (`guide/selectors.md`, `guide/builtins.md`). `#` comments bind to the next message, `##` to a group, `###` to the file (`guide/comments.md`).
- **Markup**: none in the syntax; Firefox's fluent-dom overlays HTML text-level elements (`fluent-dom/src/overlay.js:8-16`).
- **BiDi**: fluent.js wraps every interpolated value in FSI/PDI (U+2068, U+2069) by default (`fluent-bundle/src/bundle.ts:55-61`, `resolver.ts:316-345`), as fluent-rs does (§5.1).
- **Pitfalls**: braces must be written `{"{"}`; leading blanks, `.`, `*` or `[` need quoted text; multi-line values depend on indentation (`guide/special.md`).
- **Tools** treat select expressions as raw text: Weblate's Fluent support has plurals "No" (`docs/snippets/format-features/fluent-features.rst` at `4405ff7e00`), Crowdin's FTL support "Supports pluralization: No".

### 3.4 ICU MessageFormat 1

ICU User Guide, "Formatting Messages".

- **Syntax**: `{n, plural, offset:1 =0 {…} one {…} other {… # …}}`, `select`, `selectordinal`; `#` is the number less the offset. ICU advises complex arguments at the outermost level with whole sentences in each branch.
- **Quoting**: a pair of apostrophes is one apostrophe and `'{…}'` quotes syntax; "since ICU 4.8, an ASCII apostrophe only starts quoted text if it immediately precedes a character that requires quoting"; ICU recommends U+2019 in human text. `'{name}'` prints `{name}` literally, an easy slip for an agent or a translator.
- **No file format**: messages sit in JSON (FormatJS `{id: {defaultMessage, description}}`), `.properties` or XLIFF. Tools: Crowdin's editor has an ICU mode; Transifex reads "JSON with ICU plurals"; Weblate's FormatJS support keeps ICU text without plural handling; Android has `MessageFormat` from API 24.

### 3.5 Unicode MessageFormat 2

LDML (UTS #35) Part 9; message-format-wg at `16372a6`; CLDR release notes 47–49; ICU releases.

- **Status**: "MessageFormat has advanced from Final Candidate to Stable" (CLDR 47, 2025-03-13); CLDR 48 (2025-10-29) made the default BiDi strategy required and `:offset` stable; CLDR 49 (2026-10-22, Part 9 tr35-79) made `:currency` and `:percent` stable; the editor's copy still marks the date and time functions and `:unit` Draft (`spec/functions/datetime.md:6`, `number.md:529`).
- **Syntax**: a simple message is its text (`Hello {$user}!`); a complex one declares and matches: `.input {$count :number}` `.match $count` `one {{…}}` `* {{…}}`; a selector without a function is an error (`spec/errors.md:126-138`). Markup `{#b}…{/b}` and `{#img … /}`, unpaired allowed (`syntax.md:605-652`). Escapes `\\`, `\{`, `\}`, `\|`. Placeholders are isolated by default (`formatting.md:828-847`). A data model lets other syntaxes (MF1) map onto it.
- **No file format**: "a standard message resource format, i.e. a new file format for bundles or collections of messages" is listed as future work (`docs/goals.md:56-57`).
- **Implementations**: ICU 79.1 (2026-10-22) in Java and C++, "Some of the API remains in technology preview"; npm `messageformat` 4.1.0 (2026-10-12), "Intl.MessageFormat / Unicode MessageFormat 2 parser, runtime and polyfill"; TC39's `Intl.MessageFormat` is at Stage 1; in Rust, §5.1.

### 3.6 XLIFF

OASIS (docs.oasis-open.org): 1.2 OASIS Standard 2008-02-01; 2.0 2014-08-05; 2.1 2018-02-13; 2.2 Committee Specification 01, 2025-03-13 (no OASIS Standard published under `v2.2/os/`, unconfirmed whether one is coming).

- **2.x**: `<file>/<unit>/<segment>` with `<source>` and `<target>`, `<notes>/<note>`, segment `state` (initial, translated, reviewed, final) and `subState`; inline codes `<ph/>` (standalone), `<pc>` (paired), `<sc/>`/`<ec/>`, `<mrk>`. 2.2 adds a "Plural, Gender, and Select Module". **1.2**: `trans-unit`, `note`, `<g>`, `<x/>`, `<bpt>`/`<ept>`, `state` (`new`, `needs-translation`, `translated`, `signed-off`, `final`); no plurals in the core (the PO profile maps them to `<group restype="x-gettext-plurals">`).
- **An exchange file, not a run-time table**: Xcode exports `.xcloc` catalogs holding XLIFF; Unity exports 1.2 and 2.0 (§2.2). Weblate supports XLIFF 1.2 and 2 with plurals, descriptions, context, locations and flags; Crowdin XLIFF 1.2 with plurals; Transifex keeps notes, character limits, context, occurrences.

### 3.7 i18next JSON v4

i18next-gitbook at `db37885`; i18next 27.1.1 (2026-11-10).

- Nested keys joined by `.`; plurals as key suffixes `_zero`, `_one`, `_two`, `_few`, `_many`, `_other` "streamlined with" `Intl.PluralRules`, ordinals `key_ordinal_one`, and the count variable must be `count`; since v24 no fallback without `Intl.PluralRules`; since 27.1.0 a missing form falls back to `_other` in the same language. `_male`-style suffixes select variants (not translator context). Interpolation `{{value}}` (HTML-escaped by default), `{{- value}}`, `{{value, format}}`; nesting `$t(key)`. No comments (JSON); no markup in the format.
- Tools: Weblate (plurals yes, descriptions no), Crowdin native with plurals; ICU syntax through the i18next-icu plugin.

### 3.8 Android `strings.xml`

developer.android.com, string resources (updated 2026-10-23) and localization (2026-11-10).

- `<string name>`, `<string-array>`, `<plurals name>` with `<item quantity="zero|one|two|few|many|other">`, chosen "based on grammatical necessity". Placeholders `%1$s`. A fixed HTML subset (`<b>`, `<i>`, `<u>`, `<font>`, `<span style>`, `<p dir="rtl">`), and `<annotation>` spans translators can move. `<xliff:g id="time" example="5 days">%1$s</xliff:g>` marks what not to translate; `translatable="false"`; notes are XML comments.
- **Escaping** is the trap: XML escaping, then `\'`, `\"`, `\@`, `\?`, `\n`, `\uXXXX`; whitespace collapses unless the text is in double quotes ("surrounding the string with single quotes does not work"); styled strings used as format strings must be HTML-escaped.
- Tools: Weblate (plurals, descriptions, flags; no context), Crowdin, Transifex, Lokalise.

### 3.9 Apple `.xcstrings`

Apple's "Localizing and varying text with a string catalog", "Localizing your app using agents", "Exporting localizations"; WWDC23 session 10155; apple/sample-backyard-birds at `1843d56`.

- Xcode 15 (2023) string catalogs: "As JSON files under the hood, they should also be easily diffable in source control", compiled to `.strings` and `.stringsdict` at build time. Shape: `{"sourceLanguage": "en", "version": "1.0", "strings": {"<source text as key>": {"comment", "extractionState", "localizations": {"zh-Hans": {"stringUnit": {"state": "translated", "value"}}}}}}`; "Vary by Plural" adds each language's CLDR categories, "Vary by Device" per-device text; printf placeholders (`%lld`, `%@`). No published schema for `variations` and `substitutions` was found (unconfirmed).
- **Agents**: Apple documents agents translating string catalogs, reading guidance from "`AGENTS.md` or `CLAUDE.md`", marking results `machine_translated` (exported to XLIFF as `state-qualifier="leveraged-mt"`).
- Tools: a Crowdin exporter, Lokalise; no Weblate format at `4405ff7e00`.

### 3.10 TOML string tables: go-i18n and Hugo

- **go-i18n** (nicksnyder/go-i18n at `93061b1f8a`): one table per message, `[PersonCats]` with `description = "…"`, `one = "…"`, `other = "…"`: CLDR category names as keys, rules generated from CLDR; `goi18n merge` adds `hash = "sha1-…"` of the source to find stale translations. **Hugo** uses the same shape for `i18n/<lang>.toml` named by RFC 5646 tags, reserving `id`, `description` and `hash` (gohugo.io, `lang.Translate`).
- Weblate reads TOML since 5.15 (plain TOML without plurals, and a "go-i18n TOML file" with plurals, `formats/toml.rst`); Crowdin reads TOML without plurals.

### 3.11 Side by side

| | gettext PO | Fluent | ICU MF1 | MF2 | XLIFF 2.x | i18next JSON | Android XML | xcstrings | go-i18n TOML |
|---|---|---|---|---|---|---|---|---|---|
| Owner, status | GNU; 1.0 (2026) | Mozilla; Syntax 1.0 (2019) | ICU; long stable | Unicode; stable since CLDR 47 (2025), some functions draft, implementations in preview | OASIS; 2.1 (2018), 2.2 CS01 (2025) | i18next; v4 | Google | Apple; Xcode 15 (2023) | go-i18n, Hugo |
| Container | text entries | indented text | none (in JSON etc.) | none | XML | JSON | XML | JSON, written by Xcode | TOML |
| Key | source text + `msgctxt` | id | host's | host's | unit id + source | id | `name` | source text by default | id |
| Plurals, select | `msgstr[n]` by a C expression on integer `n`; no select | select on CLDR names, `*` default | `plural`, `select`, `selectordinal`, `#` | `.match` with annotated selectors | 2.2 module; 1.2 groups | `_one` … suffixes, context suffixes | `<plurals>` CLDR names | plural and device variations | `one`, `other` … keys |
| Placeholders | host printf or braces, checked by `*-format` flags | `{ $var }`, `NUMBER()`, `DATETIME()` | `{n, number}` | `{$x :number}` | `<ph/>` | `{{x}}` | `%1$s` | `%@`, `%lld` | Go templates |
| Markup | none | none | none | `{#b}…{/b}` | `<pc>`, `<sc/>`/`<ec/>` | none | HTML subset | unconfirmed | none |
| BiDi isolation | – | FSI/PDI by default | – | by default | – | – | `<p dir>` | – | – |
| Translator context | `#.`, `#`, `#:`, flags, `#\|` previous | bound `#` comments | `description` (FormatJS JSON) | none in syntax | notes, state | none | comments, `xliff:g`, `translatable` | `comment`, `extractionState`, `state` | `description`, `hash` |
| Tools with plurals | Weblate, Crowdin, Transifex, Lokalise, Poedit | none (raw text) | Crowdin ICU mode, Transifex | few (unconfirmed) | Weblate, Crowdin (1.2), Transifex, Lokalise | Weblate, Crowdin | Weblate, Crowdin, Transifex, Lokalise | Crowdin exporter, Lokalise | Weblate (go-i18n TOML) |
| Agent pitfalls | escapes, `nplurals` count, editing `msgid` re-keys | `{"{"}`, indentation, required `*` | apostrophes, nested braces | selector annotations, `\{` | verbosity, inline code ids | fixed `count`, key separator, no comments | `\'`, whitespace, HTML escaping | Xcode rewrites state (unconfirmed for hand edits) | quotes; plain TOML tools lack plurals |

### 3.12 Translation tools

Weblate's format feature tables (WeblateOrg/weblate `4405ff7e00`, `docs/snippets/format-features/`):

| Format | Linguality | Plurals | Descriptions | Context | Location | Flags |
|---|---|---|---|---|---|---|
| PO | bilingual | yes | yes | yes | yes | yes |
| XLIFF 2 | bilingual | yes | yes | yes | yes | yes |
| Android | monolingual | yes | yes | no | – | yes |
| i18next v4 | – | yes | no | – | – | – |
| FormatJS (ICU) | – | no (kept as text) | yes | – | – | – |
| Fluent | – | no | yes | – | – | – |
| plain JSON | – | no | no | – | – | – |
| TOML | – | no | no | – | – | – |

Crowdin's store pages: FTL and TOML without plurals, with text comments as context; i18next JSON, Android and XLIFF 1.2 with plurals; an xcstrings exporter. Transifex ("Introduction to file formats"): plurals for Android, Apple strings and stringsdict, PO, Java properties, "JSON with ICU plurals", structured JSON, XLIFF and YAML; Fluent and xcstrings not listed. Lokalise lists Android, Apple strings, stringsdict and xcstrings, XLIFF, XCLOC, ARB, PO, JSON (flat, nested, structured) and YAML; Fluent and TOML not listed. Poedit: "gettext/PO, XLIFF, JSON, Qt or Flutter" (poedit.net/features).

What the formats show (derived):

- **CLDR category names are the shared vocabulary** of Fluent, MF1, MF2, i18next, Android, Apple and go-i18n; gettext alone numbers its forms with a per-file expression.
- **Tools round-trip plurals in PO, XLIFF, Android, i18next and go-i18n's TOML**; Weblate and Crowdin keep Fluent messages as opaque text and Weblate ICU ones (Crowdin's ICU mode and Transifex's "JSON with ICU plurals" read them), so translators often edit select syntax by hand.
- **Translator context** travels in PO, XLIFF, Android, xcstrings, Fluent and go-i18n's TOML; i18next JSON has nowhere to put it.
- **MessageFormat 2 is the standard without a container**; go-i18n and Hugo show a TOML container with CLDR keys, a description and a staleness hash that tools already read.

## 4. Agents' familiarity

| Evidence | Gettext PO | Fluent | XML (XLIFF, Android) | JSON (i18next, ICU, xcstrings) | TOML | Source |
|---|---|---|---|---|---|---|
| The Stack v1, compressed parquet bytes (of 1,428.8 GB, as #408 summed them) | "Gettext Catalog" 7.76 GB (0.543%) | not among its 358 languages | 46.20 GB (3.23%); linguist counts `.xlf`, `.xliff` as XML | 252.86 GB (17.70%) | 0.55 GB (0.039%) | HF dataset listing; linguist `languages.yml` at `d456527fe9` |
| GitHub code search, approximate totals (REST, 2026-11-14) | `msgid` in `.po` 23.6 M; `msgid_plural` 6.9 M | `.ftl` 0.95 M (shared with FreeMarker) | `strings.xml` with `resources` 3.9 M; `trans-unit` in `.xlf` 0.50 M, in `.xliff` 21.3 K | `sourceLanguage` in `.xcstrings` 23.8 K | – | api.github.com |
| npm downloads, week 2026-11-07 to 11-13 | gettext-parser 1.68 M; po2json 0.08 M | @fluent/syntax 0.64 M; @fluent/bundle 0.09 M | xliff 0.21 M | i18next 34.7 M; react-i18next 25.8 M; intl-messageformat 30.8 M and its parser 36.9 M (MF1); @messageformat/core 0.96 M (MF1); messageformat 0.73 M (4.x is MF2) | – | api.npmjs.org |
| Rust crates, all-time downloads (§5.1) | gettext 1.6 M, gettext-rs 5.2 M, polib 2.0 M | fluent-bundle 24.4 M | quick-xml 548 M | serde_json 1.6 B | toml 1.1 B | crates.io |

- **No benchmark** of models keeping placeholders, plural or ICU/MF2 syntax and markup intact while translating software strings was found. Nearest (abstracts read): arXiv 2508.02497 (models "can provide accurate semantic translations but may struggle preserving structure and technical content" in documentation); arXiv 2609.29131 ("Current LLM-based translation systems struggle to balance translation fluency with tag fidelity", en → zh, ja, de, fr, ru); arXiv 2512.05100 (structure-aware training on XML software documentation). First-party, not a benchmark: Apple ships agent translation of `.xcstrings` in Xcode (§3.9).
- **JavaScript's `Intl`** (ECMA-402) is what TypeScript authors know: `PluralRules` (2018), `Locale` and `RelativeTimeFormat` (2020), `ListFormat` and `DisplayNames` (2021), `Segmenter` (2022), `DurationFormat` (2025), with `NumberFormat` and `DateTimeFormat` older (tc39/proposals `ecma402/finished-proposals.md`); `Intl.MessageFormat` is Stage 1; i18next's plurals depend on `Intl.PluralRules`.
- **Derived.** Among localization formats, PO has the clearest training share (7.76 GB in The Stack, 23.6 M files with `msgid`) and the best tool support; i18next and ICU MF1 dominate JavaScript usage; Fluent is absent from The Stack and rare in use; MF2 and xcstrings are newer than most training data. JSON and TOML as containers inherit #408's evidence ([`luna-files-formats.md`](luna-files-formats.md) §2): JSON strongest, TOML weakest but shallow and Cargo-shaped, and a string table is the shallowest TOML there is (a key and a string, or a table of CLDR names).

## 5. Rust crates and the web module

### 5.1 The crates

Versions, dates and all-time downloads from `https://crates.io/api/v1/crates/<name>` on 2026-11-14; dependencies from the same API for the version named.

| Crate | Version (date) | Downloads | What it is | Plurals and data | In the local cache |
|---|---|---|---|---|---|
| `fluent-bundle` (+ `fluent-syntax`, `fluent-langneg`, `intl-memoizer`) | 0.16.0 (2025-05-22) | 24.4 M | Mozilla's Fluent runtime: parse `.ftl`, resolve messages with arguments, selectors, terms, functions | `intl_pluralrules` 7.0.2 (2022-10-19), generated from **CLDR 37** (`intl_pluralrules/src/rules.rs:10` at `d0715d5`); locales are `unic-langid` 0.9; `NUMBER` is the only built-in function (`bundle.rs:600`), and a number prints with Rust's `to_string` plus `minimumFractionDigits`, no locale grouping or decimal sign (`fluent-bundle/src/types/number.rs:148-160` at `0f87afb`); placeables are wrapped in U+2068/U+2069 isolates by default (`resolver/pattern.rs:50-67`) | no |
| `fluent-templates`, `i18n-embed` (+ `i18n-embed-fl`) | 0.15.1 (2026-08-05); 0.16.0 (2025-07-09) | 1.4 M; 9.8 M | loaders and macros over `fluent-bundle` (`i18n-embed` also over `gettext`), embedding files at compile time | as `fluent-bundle` | no |
| `fluent-pseudo` | in `fluent-rs` | – | pseudo-localisation: accented or flipped Latin, elongation, markers (`fluent-pseudo/src/lib.rs` at `0f87afb`) | – | no |
| `icu_plurals` (+ `icu_plurals_data`) | 2.4.0 (2026-10-22) | 16.6 M | ICU4X plural rules: cardinal, ordinal, ranges | CLDR **49.0.0** (`provider/data/plurals/README.md` at `d1e6fb0`); the compiled data for every locale are 2,972 B of unique cardinal payloads plus a 492 B lookup for 120 locale ids, 1,888 + 212 B ordinal, 64 + 141 B ranges (`provider/data/plurals/fingerprints.csv`) | no |
| `icu_decimal`, `icu_datetime`, `icu_list` | 2.4.0 | 18.2 M, 11.5 M, 7.5 M | ICU4X number, date and list formatting | CLDR 49 | no |
| `icu_locale_core`, `icu_locale_fallback` | 2.4.0 | 578 M, 14.6 M | BCP 47 parsing; CLDR fallback chains | CLDR 49 | **yes**, and already in luna's `Cargo.lock` |
| `icu_experimental` | 0.7.0 (2026-10-22) | 3.9 M | units, relative time, display names, person names, transliteration | 0.7.0 has no MessageFormat module (its `lib.rs` on docs.rs); on `main` at `d1e6fb0` a private `messageformat` module parses "MF2 simple messages" (text and `{$name}`) "following `spec/message.abnf` of LDML 48.2" (`components/experimental/src/messageformat/parser.rs:5`) | no |
| `mf2`, `mf2_parser` | 3.0.0 (2026-10-08), 0.1.1 (2024-10-13) | 164; 7.8 K | third-party MessageFormat 2 crates | – | no |
| `rust-i18n` | 4.2.4 (2026-09-29) | 4.9 M | YAML, JSON or TOML files compiled into the binary by a `t!` macro, `%{name}` placeholders, fallback locales, `zh-CN` → `zh`; a `_version: 2` file holds every language per key "easy to translate quickly by AI" (README at `5f3ea5b`) | **no plurals** (no occurrence of "plural" in the repository at `5f3ea5b`) | no |
| `gettext` | 0.4.0 (2019-06-04) | 1.6 M | reads `.mo` files and their plural expression, pure Rust (README) | gettext `Plural-Forms` | no |
| `gettext-rs` | 0.8.0 (2026-08-05) | 5.2 M | bindings to GNU gettext's C library (`gettext-sys`) | gettext | no |
| `polib`, `rspolib` | 0.3.0 (2025-12-13), 0.1.2 (2026-01-07) | 2.0 M, 1.6 M | read, change and write `.po` files | – | no |
| `unic-langid` | 0.9.6 (2025-05-09) | 31.0 M | BCP 47 language identifiers (Fluent's) | – | no |
| `sys-locale` | 0.3.2 (2024-11-01) | 43.9 M | the OS's (and browser's) preferred locales | – | yes |
| `bevy_fluent` | 0.16.0 (2026-10-26) | 54 K | Fluent for Bevy 0.20 (§2.4) | as `fluent` 0.16 | no |
| `quick-xml`, `roxmltree` | 0.42.0 (0.41.0 measured); 0.21.2 | 548 M; 106 M | XML readers for XLIFF and Android `strings.xml` | – | yes, and in luna's `Cargo.lock` |
| `subsetter`, `allsorts`, `fontcull` | 0.2.6 (2026-06-04), 0.17.0 (2026-05-13), 2.0.1 (2026-01-23) | 10.2 M, 1.3 M, 111 K | font subsetting in Rust (typst's, YesLogic's, bearcove's) | – | no |

Derived:

- **Fluent in Rust carries an older locale stack beside luna's.** `fluent-bundle` brings `unic-langid` and CLDR 37 plural rules (2020) while luna already links ICU4X 2.4 with CLDR 49; its numbers are not formatted per locale, so a game would format them itself or through ICU4X.
- **ICU4X is the Rust implementation of CLDR**, already in luna's tree for text; its plural data for every locale are about 3.5 KB of payloads. No released Rust crate implements MessageFormat 2 beyond ICU4X's private simple-message parser and small third-party crates.
- **Every container but Fluent's can be read with crates luna already has**: TOML and JSON (`luna-data`, map #406), XML (`quick-xml` 0.41.0 and `roxmltree` 0.21.2 are in luna's `Cargo.lock`), and `.po` with a short reader (§5.3) or `polib`.

### 5.2 Measured: size in a wasm32 module

One `cdylib` per crate that parses its input (a string table, an XML document or a language tag), built for `wasm32-unknown-unknown`; deltas over a baseline that formats a string (17.3 KB small). "release" is luna's profile (opt-level 3, no LTO); "small" is opt-level `s`, LTO, one codegen unit, `panic = abort`, stripped (as in [`luna-files-formats.md`](luna-files-formats.md) §5.2). KB = 1,000 bytes.

| Crate, what it does | release | small | small, gzip -9 |
|---|---|---|---|
| `serde_json` 1.0.154, JSON to `HashMap<String, String>` | +93.0 KB | +38.2 | +17.6 |
| `toml` 1.1.4 (`parse`, `serde`), TOML to a table | +229.3 | +157.5 | +65.9 |
| `quick-xml` 0.41.0, events with text decoded | +34.2 | +27.7 | +10.8 |
| `roxmltree` 0.21.2, a DOM | +79.7 | +56.3 | +22.6 |
| `icu_locale_core` 2.4.0, parse and print a BCP 47 tag | +41.2 | +26.1 | +10.0 |
| `icu_locale_core` + `icu_locale_fallback` 2.4.0 with compiled CLDR data, a whole fallback chain | +66.9 | +42.2 | +16.2 |

luna's demo web module is 30.7 MB (10.5 MB gzipped) and already contains `serde_json`, `icu_locale_core` and the ICU4X segmenter, whose `compiled_data` feature pulls `icu_locale_fallback` with its data (whether its code is linked into the module is unconfirmed). Under map #406 the browser reads the JSON model from packs, so a string table in TOML on disk costs the web module nothing more than JSON (derived).

### 5.3 Measured: one table of 10,000 strings in each format

A generated table of 10,000 Chinese strings for a game (500 of them plural, one in five with a `{name}` placeholder; 66 distinct ideographs), written in each format as its tools would write it. "zh only" files hold the Chinese table; "bilingual" files hold the English source and the Chinese target with a translator comment per message, as interchange files do.

| File | Holds | Bytes | Lines | gzip -9 |
|---|---|---|---|---|
| `zh.toml`, one `[section]` per 100 keys, plurals as `{ other = "…" }` | zh only | 427,792 | 10,200 | 42,915 |
| `zh.toml` with MessageFormat 2 strings (plurals as `.input`/`.match` in `'''` strings) | zh only | 449,292 | 11,700 | 43,442 |
| `zh.json`, i18next v4 (flat keys as with `keySeparator: false`, `{{name}}`, `_other` suffix) | zh only | 509,095 | 10,002 | 58,766 |
| `zh.json`, ICU MessageFormat 1 strings (`{count, plural, other {…}}`) | zh only | 510,595 | 10,002 | 58,981 |
| `zh.ftl`, Fluent, without comments | zh only | 467,592 | 11,500 | 58,321 |
| `values-zh/strings.xml`, Android (`%1$s`, `<plurals>`) | zh only | 717,656 | 11,003 | 61,887 |
| `zh.ftl`, Fluent, with a `#` comment per message | zh, comments | 946,482 | 21,500 | 75,931 |
| `zh.po`, `#.` comment, `msgctxt` key, `msgid` English | bilingual | 1,613,347 | 51,005 | 172,305 |
| `en-zh.xlf`, XLIFF 2.0 (`<notes>`, `<ph disp="{name}"/>`) | bilingual | 2,824,896 | 70,005 | 209,543 |
| `Localizable.xcstrings`, Apple (`en` and `zh-Hans`, Xcode's layout) | bilingual | 3,977,295 | 80,006 | 218,469 |

Parse into a `HashMap` of key (with the plural category) to string, x86-64 native, release, pinned to one P-core; minimum and median of 15 runs after 3 warm-ups. Every reader's table was checked equal to the i18next table after mapping placeholder spellings.

| Format, reader | Min, ms | Median, ms |
|---|---|---|
| i18next JSON, `serde_json` | 1.16 | 1.18 |
| PO, a minimal reader written for this measurement (no PO crate in the cache) | 1.96 | 1.97 |
| Android XML, `quick-xml` events | 2.35 | 2.36 |
| XLIFF 2.0, `quick-xml` events | 4.86 | 4.94 |
| TOML, `toml` 1.1.4 (`Table`, then flattened) | 5.72 | 5.77 |
| XLIFF 2.0, `roxmltree` DOM | 13.76 | 13.89 |
| xcstrings, `serde_json::Value` | 17.88 | 18.09 |

Use at run time: a lookup in a `HashMap<String, String>` takes 19.7 ns; lookup and substituting `{name}` 60.5 ns; choosing the plural category, looking up `key_other` and substituting a count 87.9 ns. Parsing a BCP 47 tag with `icu_locale_core` takes 40 ns and walking a whole CLDR fallback chain 247 ns. Derived: loading a language's whole table costs a few milliseconds in any format, and per-string cost is far below shaping the string, so speed does not separate the candidates; size on disk does only between zh-only and bilingual files.

### 5.4 Measured: CLDR fallback chains

`icu_locale_fallback` 2.4.0 with its compiled data (CLDR 49), default configuration (language priority), each chain ending at `und` (the root, where a game puts its default language):

| Requested | Chain |
|---|---|
| `zh-CN`, `zh-Hans-CN` | `zh-CN` → `zh` → `und` (`zh-Hans` is normalised to `zh`: Hans is the default script of `zh`) |
| `zh-SG` | `zh-SG` → `zh` → `und` |
| `zh-TW`, `zh-HK`, `zh-MO` | `zh-TW` (`zh-HK`, `zh-MO`) → `zh-Hant` → `und` |
| `zh-Hant` | `zh-Hant` → `und` |
| `en-GB`, `en-AU` | `en-GB` (`en-AU`) → `en-001` → `en` → `und` |
| `en-US` | `en-US` → `en` → `und` |
| `es-MX` | `es-MX` → `es-419` → `es` → `und` |
| `pt-BR`, `pt-PT` | `pt-BR` (`pt-PT`) → `pt` → `und` |
| `sr-Latn-RS` | `sr-Latn-RS` → `sr-Latn` → `und` |
| `zh_CN` | not a BCP 47 tag: `InvalidLanguage` |

Derived: Traditional Chinese never falls back to Simplified (CLDR makes the root the parent of `zh-Hant`, so a game without `zh-Hant` shows its default, English); `zh-Hans` and `zh` name the same table; POSIX-style names (`zh_CN`, which luna's `set_locale` documents and Godot uses) need converting before ICU4X reads them.

## 6. Fonts, shaping and right to left

### 6.1 What the text layer must do for Chinese and right-to-left languages

| Need | Engines | luna today |
|---|---|---|
| Shaping | HarfBuzz in Godot (TextServerAdvanced), Unity (Advanced Text Generator), Unreal (Slate), Defold (opt-in); none in Flax and O3DE (§2) | HarfRust through parley (ADR 0007) |
| BiDi, right-to-left layout | ICU in Godot, Unity, Unreal; Godot and luna mirror the UI for right-to-left locales | ICU4X BiDi; UI mirrored per node from the locale (`ui.md` §3.7); structured-text isolates; kashida |
| Line breaking of unspaced scripts | ICU break iterators with dictionaries: 4.4 MB opt-in in Godot (else whitespace only), `icudt73l` 4.8 MB in Unity, 1.8–15.3 MB staged in Unreal | ICU4X segmenter: UAX #14 between ideographs everywhere; dictionaries (Chinese and Japanese words, Thai, Lao, Khmer, Burmese) native, a loadable pack on the web (`thaidict` alone 179 KB) |
| Missing glyphs | font fallback lists (Godot, Flax), composite fonts with per-culture sub-fonts (Unreal), TextCore chains with OS fallback (Unity), font collections changed at run time (Defold); OS fallback only natively (Godot's web export has none) | font stacks, script fallbacks (font packs), fontique system fallback natively, Local Font Access on the web (a WICG Draft Community Group Report, 7 June 2024), hex boxes and `missing_scripts()` |
| Locale-specific glyph forms (Han unification: one code point, different Simplified, Traditional, Japanese and Korean shapes) | Unreal composite fonts favour sub-fonts by culture and flush font caches on a switch; Godot FontFile per-language support overrides | the locale is every paragraph's shaping language (`UiSettings::locale`), so a pan-CJK font's `locl` forms follow it; Noto Sans CJK ships one face per region (§6.2) |

Derived: luna's text layer already covers what the engines' HarfBuzz + ICU stacks do; for Chinese the open part is the font (§6.2), and for right-to-left languages the strings (isolates around placeholders, mirrored UI), not the shaping.

### 6.2 Measured: a Chinese font for a game

Noto Sans CJK SC Regular (version 2.004), taken from the system's `NotoSansCJK-Regular.ttc` (10 faces, 65,535 glyphs each), saved alone and subset with fontTools 4.65.0 (all layout features kept, so `vert`, `locl` and other alternates add glyphs beyond the characters asked for); WOFF2 with Brotli.

| Coverage | Characters | Glyphs | OTF | WOFF2 | WOFF2 per glyph |
|---|---|---|---|---|---|
| the whole SC face (44,810 mapped characters) | – | 65,535 | 16,437,300 B | 11,428,052 B | 174 B |
| GB 2312, all 6,763 ideographs and its symbols, with ASCII | 7,540 | 14,003 | 3,511,648 | 2,513,648 | 180 B |
| GB 2312 level 1 (its 3,755 commonly used ideographs), ASCII, CJK and full-width punctuation | 4,008 | 7,589 | 1,831,820 | 1,333,900 | 176 B |
| 500 ideographs, ASCII, punctuation | 753 | 1,503 | 320,336 | 236,324 | 157 B |
| the 66 ideographs of §5.3's table, ASCII, punctuation | 317 | 670 | 90,736 | 61,900 | 92 B |

For scale: luna's Open Sans SemiBold is 64 KB of WOFF2 for 1,010 characters (Latin, Greek, Cyrillic, Hebrew), and Droid Sans Fallback Full (Android's former CJK fallback) is a 4.0 MB TTF of 49,382 glyphs.

Google Fonts serves Noto Sans SC (version `v41`, weight 400, requested 2026-11-14 with a desktop Chrome user agent) as **101 WOFF2 slices** chosen by CSS `unicode-range`, covering 15,609 code points of which 12,333 are ideographs; the slices total 2,410,448 B (smallest 1,412 B, median 25,788 B, largest 41,288 B; sizes from each file's `Content-Length`). A page downloads only the slices its text uses. The W3C's Incremental Font Transfer, which patches a font as text needs more glyphs, is a Candidate Recommendation Draft (13 October 2026, [IFT](https://www.w3.org/TR/IFT/)).

Derived: a Chinese UI for a fixed set of strings costs tens to a few hundred KB of font when the font is cut to the characters the game's tables use, which a build can do because the tables are known; a font for any Chinese text (player names, chat, user content) is megabytes, served whole, as a pack fetched on demand (luna's design), sliced by `unicode-range` as Google does, or from the system (native fontique, the web's Local Font Access with permission).

## 7. What fits luna (derived)

Options and the evidence behind them for the grilling (#436), grouped by the map's open questions. Nothing here is decided.

### 7.1 Container and message syntax

| Option | For | Against |
|---|---|---|
| **A luna kind in TOML, JSON in packs** (the go-i18n and Hugo shape: a table per key with `description`, `hash`, and the text or `one`/`other`…) | ADR 0045's one data model, `toml_edit` edits that keep comments, the JSON form on the wire and in packs (no TOML parser in the browser); a shape tools already read (Weblate's go-i18n TOML has plurals); 428 KB for 10,000 Chinese strings, the smallest file measured | TOML's thin training share (§4); Crowdin's TOML has no plurals; luna would write its own exporter for translators who use PO or XLIFF |
| **gettext `.po`** as the table | the largest training share among localization formats, every tool with plurals and context, Godot's and Unreal's interchange; `msgctxt` + `msgid` already match luna's source-text catalog | outside #406's TOML/JSON (the map asks the format to fit it "or say why not"); numbered plural forms and a C expression instead of CLDR names; no select; a bilingual file with comments is 3.8 times the zh-only TOML (§5.3) |
| **Fluent `.ftl`** | the richest syntax (select, terms, attributes), Bevy's ecosystem | absent from The Stack, tools keep its plurals as raw text, Rust crates on CLDR 37 without locale number formatting (§5.1), its own container outside #406 |
| **i18next-style JSON** | JSON's agent evidence; 34.7 M weekly downloads; CLDR suffix plurals | no comments for translators; `{{x}}` and key-suffix conventions specific to one library |
| **Apple `.xcstrings`-style JSON** (all languages per key with state and comment) | per-key state (`new`, `translated`, `machine_translated`) and comments; Apple's agent workflow targets it | Xcode-managed, no published schema for variations; 4.0 MB for 10,000 bilingual strings |
| **XLIFF** | the exchange standard with notes and states; Unity exports it | XML for a run-time table; verbose (2.8 MB bilingual) |

Message syntax inside the container: plain `{name}` placeholders with CLDR-keyed variants (go-i18n, i18next, Android, xcstrings), ICU MF1 strings (most used in JavaScript, 30.8 M weekly downloads of `intl-messageformat`), MF2 (the Unicode standard, stable syntax, implementations in preview, nothing released in Rust beyond ICU4X's private simple-message parser), or Fluent. For English and Chinese, plurals are `one`/`other` and `other`; select and gender matter only if a game's text needs them (Unreal and Unity offer them, Godot does not). An MF2 simple message (`你找到了 {$count} 把钥匙。`) is also a valid plain string in any container; a `.match` message needs a TOML multi-line string (§5.3's MF2 file).

### 7.2 Keys and translator context

- **Source text as key** (luna's catalog today, Godot's gettext, xcstrings by default): the English table is implicit and a label translates without code, but identical English needs context, and editing English orphans every translation until a merge marks them fuzzy. **Ids** (Unity, Unreal's String Tables, Fluent, i18next, Android, go-i18n): stable and searchable by agents, but need an English table and a staleness check (Unreal keeps the source string, go-i18n a hash, Unity an immutable numeric id under a renamable name).
- **Built strings**: the demo builds visible text with `format!` (`examples/fps-and-replay/src/ui.rs:418`, `:444`, `:464`, `:614`), which a source-text catalog cannot match; placeholders must be inside the message for any table to translate them.
- **Context for translators** (a description per message, PO `#.`, go-i18n `description`, xcstrings `comment`, XLIFF notes) is where agents and translators learn what a string is for; i18next JSON has no place for it.

### 7.3 Plurals, numbers and dates

- **CLDR category names** are what Fluent, ICU MF1, MF2, i18next, Android, Apple, go-i18n, Unity and Unreal select on; gettext, and Godot through it, number the forms instead. `icu_plurals` 2.4 is the same ICU4X release luna links, with about 3.5 KB of cardinal data for every locale (its code size was not measured); for English and Chinese alone, English's rule is one line (`i = 1 and v = 0`) and Chinese has none.
- **Numbers and dates**: scripts have no `Intl` on QuickJS-NG and full `Intl` in the browser, so script formatting would differ per target, and compiled scripts must equal the interpreter (ADR 0042); engines format through ICU (Unreal), .NET (Unity) or not at all (Godot: numeral systems only). Formatting through luna (ICU4X `icu_decimal`, `icu_datetime`, not measured) or digits only are the options. `fluent-bundle` does not group digits per locale.

### 7.4 Placeholders and markup

- luna's `RichTextLabel` already parses Godot's BBCode, and Godot's translators see `[b]…[/b]` in the string; MF2 markup (`{#b}…{/b}`), XLIFF `<pc>` and Android's HTML would be mapped to it. Pseudo-localization must keep placeholders and tags (Godot skips placeholders, Unity has Preserve Tags).
- Fluent and MF2 wrap placeables in FSI/PDI by default. luna-text treats U+2066–U+2069 as ignorable when it picks a face and gives them no advance (`crates/luna-text/src/shape.rs:712-714`, `:824`), inserts the same isolates for structured text (`ui.md` §8.2) and has `[lri]`, `[fsi]`, `[pdi]` BBCode tags (`rich/bbcode.rs:922-926`), so isolated placeholders need no glyphs and lay out as UAX #9 says (derived).

### 7.5 Locale names, fallback and the default

- **Names**: BCP 47 (`en`, `zh-Hans`, `zh-Hant`) as Unity, Unreal, Hugo and Apple use, or POSIX (`zh_CN`, `pt_BR`) as Godot and luna's `set_locale` comment do; `icu_locale_core` rejects `zh_CN` (§5.4).
- **Fallback**: CLDR's chain (`icu_locale_fallback`, already in luna's tree): `zh-TW` → `zh-Hant` → root, `zh-CN` → `zh` → root, `es-MX` → `es-419` → `es`. Unreal drops subtags (`zh-Hant` → `zh`), and luna's catalog falls back to any catalog of the same language (`text.rs:1131-1147`); both can show Simplified Chinese to a reader who asked for Traditional (derived). The root is where the default, English, goes.
- **Detection**: `luna-platform` reads no OS or browser locale; `sys-locale` (cached) reads both; Godot, Unity, Unreal and Flax pick the OS locale at start, and Defold reports it to scripts.

### 7.6 Fonts

- English is covered by the compiled-in Open Sans; Chinese needs a CJK face, at 11.4 MB WOFF2 whole, 1.33 MB for GB 2312's 3,755 common ideographs, or tens of KB cut to a game's tables (§6.2). Cutting at build time from the tables (Unity's Character Sets, Defold's static glyphs) suits fixed text; text players type needs a whole or sliced font from a pack (luna's design, Defold's run-time fonts, Google's 101 slices) or the system.
- Simplified and Traditional Chinese, Japanese and Korean need different faces or a pan-CJK face with `locl` driven by the locale (§6.1); Unreal favours sub-fonts by culture.

### 7.7 Per-locale assets

Godot remaps paths per locale, Unity has Asset Tables, Unreal mirrors `L10N/<culture>/` (restart needed). luna has none ("No localization remaps", assets design §14); `when` feature overrides exist for settings files but not entity files (`luna-files.md` §2.6). Options: a locale as a feature tag, a per-locale remap table, or asset references inside string tables (Unity's model).

### 7.8 Switching at run time

luna-ui already relayouts every label when the locale changes and reshapes only paragraphs whose text changed; catalogs are entities. Loading a 10,000-string table costs 1–18 ms in any format, a lookup 20–90 ns (§5.3); the cost of reshaping the visible text in Chinese was not measured. Text built once in code (`format!`, a script's string) does not follow a switch: Unreal keeps each text's history, Unity binds `LocalizedString`s, Godot re-resolves auto-translated properties; luna's equivalent would be UI components holding a key and arguments, resolved again on a change (derived).

### 7.9 Tools, agents and packs

- **Stale and missing**: gettext's `fuzzy`, Unreal's source string, go-i18n's hash, XLIFF's and xcstrings' `state`. **Pseudo-localization**: Godot, Unity, Unreal, and `fluent-pseudo` in Rust. **Extraction**: Godot's POT from scenes and scripts, Unreal's gather, Flax's code and content scan; luna's declarations in code (ADR 0046) and scene files are the places strings would be gathered from.
- **Agents**: Apple's agent workflow marks results `machine_translated` and reads `AGENTS.md`; `rust-i18n`'s every-language-per-key file is "easy to translate quickly by AI". With no benchmark of placeholder fidelity (§4), luna's own checks (placeholders and tags equal between source and translation, every CLDR category present, pseudo-locale layout) are what would catch an agent's slip; MCP capabilities for missing and stale strings fit "agents add, find and translate strings through files and MCP" (#433).
- **Packs**: Unreal stages ICU data and cultures per build (`+EnabledCultures`), Unity preloads tables per locale, Godot makes ICU data opt-in; luna's packs could carry tables and font subsets per language and fetch the rest on demand, as font packs already are designed to be.

## 8. Method and what was not measured

### 8.1 Method

- **Machine.** Intel Core i5-14490F, Linux 7.0, rustc 1.99.1; native timings pinned to one P-core (`taskset -c 2`), minimum and median of 15 runs after 3 warm-ups.
- **Workspace.** A throwaway Cargo workspace under `/tmp` with its own target directory, built with `CARGO_NET_OFFLINE=true` from the crates in `~/.cargo/registry/cache`, deleted afterwards. One binary generated the 10,000-string table, wrote every format of §5.3, read each back with the readers named there, checked every table equal to the i18next one after mapping key and placeholder spellings (`{{name}}`, `%1$s`, `%@`, `%lld`, `%d`, `{name}`), timed lookups and formatting, and printed and timed the fallback chains of §5.4. The size probes of §5.2 are one `cdylib` per crate, each built alone for `wasm32-unknown-unknown` so that features do not unify.
- **Fonts.** fontTools 4.65.0 with Brotli, on `/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc` (face 2, "Noto Sans CJK SC"); GB 2312 sets decoded from rows 0xB0–0xD7 (level 1, 3,755) and 0xD8–0xF7 (level 2, 3,008) with Python's `gb2312` codec. Google Fonts' CSS was requested from `fonts.googleapis.com/css2?family=Noto+Sans+SC:wght@400`, and each slice's size read from a `HEAD` request.

### 8.2 Not measured

- **Fluent** (`fluent-bundle`), **ICU4X plurals and number formatting** (`icu_plurals`, `icu_decimal`), **gettext** (`gettext`, `polib`, `rspolib`), **`rust-i18n`**, **`unic-langid`**, MessageFormat 2 crates and the Rust **font subsetters** (`subsetter`, `allsorts`, `fontcull`): not in the local cache. §5.1 gives what their sources and the ICU4X data fingerprints say instead. A `.po` file was read with a reader written for the measurement, not a crate.
- **ICU MessageFormat 1 and 2 parsing**: no parser in the cache; only file sizes (§5.3).
- **sys-locale** on wasm32: in the cache, not built (it needs the `js` feature and wasm-bindgen; luna's module already has wasm-bindgen).
- **Agents writing or translating each format**: no benchmark measures it for these formats beyond what §4 cites.
- **Text layout of Chinese in `luna-ui`** (shaping, line breaking and drawing cost per frame): measured nowhere for this document; the lookup and formatting numbers of §5.3 are below a microsecond.

## 9. Unconfirmed

- **Engines**: TextMeshPro's right-to-left and shaping (its manual pages did not resolve); whether O3DE has any HarfBuzz or BiDi path; Unreal's web support; Godot's per-locale date formatting (none found); a community localization extension for Defold (only the official organisation was searched); Flax's behaviour when `n-1` exceeds its plural entries (inferred from code).
- **Formats**: XLIFF 2.2's status after Committee Specification 01; Apple's schema for `variations` and `substitutions` and how Xcode treats hand edits; markup in xcstrings; Fluent and xcstrings at Transifex, Fluent and TOML at Lokalise; which translation tools implement MessageFormat 2.
- **Agents**: any quantitative benchmark of models keeping placeholders, plural or ICU/MF2 syntax and markup intact.
- **luna**: whether `icu_locale_fallback`'s code is already linked into the web module (it is in the dependency graph); the code size of `icu_plurals`, `icu_decimal` and `fluent-bundle` in wasm32; the cost of reshaping a screen of Chinese text on a locale switch.

## 10. Sources

- **Standards and specifications**: Unicode CLDR 47–49 release notes and [cldr-json 49.0.0](https://github.com/unicode-org/cldr-json/tree/49.0.0) (`plurals.json`, `ordinals.json`); [UTS #35 Part 9, MessageFormat](https://www.unicode.org/reports/tr35/tr35-messageFormat.html) and [message-format-wg](https://github.com/unicode-org/message-format-wg) at `16372a6` (`spec/`, `docs/goals.md`); [ICU User Guide, Formatting Messages](https://unicode-org.github.io/icu/userguide/format_parse/messages/) and ICU 78.1 and 79.1 release notes; [GNU gettext manual](https://www.gnu.org/software/gettext/manual/) (PO files, context, plural forms, flags); [Project Fluent](https://github.com/projectfluent/fluent) at `3dbb402` (spec CHANGELOG, `guide/`); [XLIFF 1.2](https://docs.oasis-open.org/xliff/v1.2/os/xliff-core.html), [2.0](https://docs.oasis-open.org/xliff/xliff-core/v2.0/os/xliff-core-v2.0-os.html), [2.1](https://docs.oasis-open.org/xliff/xliff-core/v2.1/os/xliff-core-v2.1-os.html), [2.2 CS01](https://docs.oasis-open.org/xliff/xliff-core/v2.2/) and the XLIFF 1.2 PO profile; ECMA-402 and [tc39/proposals](https://github.com/tc39/proposals) (`ecma402/finished-proposals.md`), [proposal-intl-messageformat](https://github.com/tc39/proposal-intl-messageformat); W3C [Incremental Font Transfer](https://www.w3.org/TR/IFT/) (CRD, 13 October 2026), [WOFF 2.0](https://www.w3.org/TR/WOFF2/); WICG [Local Font Access](https://wicg.github.io/local-font-access/).
- **Format owners' documentation**: i18next-gitbook at `db37885` (JSON v4, plurals, interpolation, nesting); Android developers, [string resources](https://developer.android.com/guide/topics/resources/string-resource) and [localization](https://developer.android.com/guide/topics/resources/localization); Apple, "Localizing and varying text with a string catalog", "Localizing your app using agents", "Exporting localizations", WWDC23 session 10155 "Discover String Catalogs", [sample-backyard-birds](https://github.com/apple/sample-backyard-birds) at `1843d56`; [go-i18n](https://github.com/nicksnyder/go-i18n) at `93061b1f8a`; [Hugo `lang.Translate`](https://gohugo.io/functions/lang/translate/).
- **Tools**: Weblate at `4405ff7e00` (`docs/formats/`, `docs/snippets/format-features/`); Crowdin store pages for FTL, TOML, i18next JSON, Android XML, XLIFF and xcstrings; Transifex "Introduction to file formats"; Lokalise supported formats; [Poedit features](https://poedit.net/features).
- **Agents' familiarity**: [The Stack v1 listing](https://huggingface.co/datasets/bigcode/the-stack) (summed as in #408); [GitHub linguist](https://github.com/github-linguist/linguist) `languages.yml` at `d456527fe9`; GitHub code search REST API; api.npmjs.org weekly downloads; arXiv [2508.02497](https://arxiv.org/abs/2508.02497), [2609.29131](https://arxiv.org/abs/2609.29131), [2512.05100](https://arxiv.org/abs/2512.05100) (abstracts).
- **Engines**: Godot `960f4db` (`core/string/translation*.cpp`, `locales.h`, `optimized_translation.cpp`, `core/io/translation_loader_po.cpp`, `resource_loader.cpp`, `scene/gui/label.cpp`, `rich_text_label.cpp`, `control.cpp`, `modules/text_server_adv`, `modules/text_server_fb`, `editor/translations/`, `platform/web/detect.py`, `doc/classes/`) and godot-docs `c5b3485` (`tutorials/i18n/`); Unreal Engine `release` at `f45729c` (5.8.4; `Core/Private/Internationalization/Culture.cpp`, `ICUCulture.cpp`, `TextFormatter.cpp`, `TextLocalizationManager.cpp`, `LeetCulture.cpp`, `Developer/Localization/…/PortableObjectPipeline.*`, `SlateCore/Public/Fonts/CompositeFont.h`, `SlateTextShaper.cpp`, `RichTextMarkupProcessing.cpp`) and Epic's documentation (localization overview, text localization, string tables, asset localization, managing the active culture, localization tools); Unity Localization package 2.0.0 manual, Unity 6000.7 manual (Localization Runtime), Unity 6000.0 and 6000.6 UI Toolkit text pages; Bevy `7ea4827` (`bevy_text`, `bevy_ui`), [issue #461](https://github.com/bevyengine/bevy/issues/461), [bevy_fluent](https://github.com/kgv/bevy_fluent) at `74205eb`, [es-fluent](https://github.com/stayhydated/es-fluent) at `77071a1`; Defold `2b0e9ed` (`engine/script/src/script_sys.cpp`) and its manual `72bbfd5` (`font.md`, `app-manifest.md`, `porting-guidelines.md`); Flax `533d933` (`Source/Engine/Localization/`, `ContentImporters/CreateJson.cpp`, `Render2D/Font.cpp`, `LocalizationSettingsEditor.cs`) and FlaxDocs `401d5cf`; O3DE `32d6edd` (`CrySystem/LocalizedStringManager.cpp`, `ILocalizationManager.h`, `UiTextComponent.cpp`) and o3de.org `9486d79` (fonts).
- **Crates** (versions, dates, downloads and dependencies from `https://crates.io/api/v1/crates/<name>`): fluent-rs at `0f87afb` (`fluent-bundle`, `fluent-pseudo`), pluralrules at `d0715d5` (`intl_pluralrules`), ICU4X at `d1e6fb0` (`provider/data/plurals`, `components/experimental`) and the 2.4.0 crates in the local cache (`icu_locale_core`, `icu_locale_fallback`, `icu_locale_fallback_data`, `icu_segmenter`), `icu_experimental` 0.7.0 on docs.rs, rust-i18n at `5f3ea5b`, [gettext](https://github.com/justinas/gettext) and [polib](https://github.com/BrettDong/polib) READMEs; `serde_json` 1.0.154, `toml` 1.1.4, `quick-xml` 0.41.0, `roxmltree` 0.21.2 (measured).
- **Fonts**: Noto Sans CJK 2.004 (`/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc`), Droid Sans Fallback Full, fontTools 4.65.0; Google Fonts CSS API for Noto Sans SC `v41`.
- **luna**: `crates/luna-ui/src/text.rs`; `crates/luna-text/src/shape.rs`, `line.rs`, `rich/bbcode.rs`, `Cargo.toml`; `Cargo.lock`; `examples/fps-and-replay/src/ui.rs`; [`ui.md`](../design/ui.md) §3.7, §8; [`luna-files.md`](../design/luna-files.md); [`assets.md`](../design/assets.md) §14; [`compiled-scripts.md`](../design/compiled-scripts.md); ADR 0007, 0042, 0045, 0046; QuickJS-NG at `947ffe4`.
