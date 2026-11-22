# Where player-visible text lives in luna, and what a language switch must redo

Research for issue #435 (map #433). Games made with luna should ship in several languages, English by default and Chinese provided, switchable while the game runs. This document inventories, from the code and the files, where the text a player sees lives today (§1), luna-ui's text machinery: fonts, shaping, the translation catalogs that already exist and what a text change triggers (§2), the paths text takes from source to screen (§3), strings in Rust and TypeScript (§4), text in assets (§5), what a project or package can select per language (§6), what agents reach over MCP (§7), the demo's strings, counted (§8), and what a language switch at run time redoes, with measured costs (§9). Formats and other engines are #434's; decisions are the map's.

Notes: researched 2026-11-14 at `04541d1f` (branch `t435`) by reading code and files. A path that starts with a crate name (`luna-ui/src/text.rs:1131`) is under `crates/`; `examples/…`, `docs/…` are from the repository root. Counts of string literals come from a scratch scan of the sources plus reading each hit (scripts not committed). Font sizes and coverage were measured with fontTools 4.65 on the shipped fonts and on the system's Noto Sans CJK (§9.4). Costs were measured once, by a throwaway release test of `luna-ui` that builds the demo's UI panel (not committed; §9.3), on this machine (Intel Core i5-14490F, 16 threads). "Derived" marks a conclusion drawn from cited code rather than run.

---

## TL;DR

- **luna already has a translation layer, unused.** `luna-ui` copies Godot's TranslationServer: `UiTranslation { locale }` entities hold a catalog blob of `message\0translation\0` pairs, a label with `auto_translate` (default on) shows the translation of its exact text for `UiSettings::locale` (default `en`), trying the exact locale, then any catalog of the same language, else the text itself; a right-to-left locale mirrors the layout (`luna-ui/src/text.rs:12-14`, `:428-450`, `:1131-1148`; `luna-ui/src/layout/mod.rs:1152-1155`). Only tests use it (`luna-ui/tests/text.rs:90-113`, `tests/control.rs:319-327`, `tests/gpu.rs:1482`, `:1496`). There is no readable file form for catalogs (a scene would save one as base64), no capability, no context, plurals or number formatting, no tooling for missing strings, and the locale fields are bare interned integers that a scene or project file cannot name (§2.4, §6).
- **Every glyph luna draws goes through `luna-ui`**, the only crate that uses `luna-text`. Text lives in blobs on UI entities: `luna-ui::text` and nine other text-bearing blobs (§1). Outside `luna-ui` a player also sees the OS window title (`luna` until set), native file dialog titles, and the web page's HTML.
- **No shipped font has a Chinese character.** `luna-ui` compiles in Open Sans SemiBold (64,100 bytes WOFF2, 1,010 code points); the demo adds Inter Regular (111,268 bytes, 2,852 code points); each covers 0 of the 6,763 GB 2312 hanzi, so Chinese draws as hex boxes until a font marked as the `Hani` script fallback (a "font pack") is loaded. System and browser fonts exist in `luna-text` but nothing calls them. Noto Sans CJK SC weighs 16.4 MB as OTF and 11.4 MB as WOFF2; a GB 2312 subset 2.4 MB WOFF2; the demo's own 193 hanzi 105 KB (§2.2, §9.4).
- **The demo shows 99 string sites** in `examples/fps-and-replay/src/ui.rs` (93 distinct texts, 119 shown labels, 4 `format!` templates), plus the window title and two strings of its web page; it can also show 75 of `luna-ui`'s 116 built-in English strings (colour picker, dialog buttons, file dialog, edit menus, the progress percentage). Catalogs reach 87 of the 99 sites; the other 12 are a placeholder, 7 editable tree items, 2 rich texts and 2 editors' contents (§8).
- **Gaps a catalog does not reach**: rich text (BBCode in its `text` blob, never looked up), placeholders and editable fields, accessibility names (they read the untranslated blob), numbers (`"{}%"`, spin boxes, all with `.` decimals), strings built by `format!` before they reach a label (one catalog key per shown value), window titles, and assets per language (feature tags resolve when a file is read or cooked, never at run time; "no localization remaps" is a stated non-goal) (§2.6, §5, §6).
- **A switch is cheap; loading the CJK font is not.** On the demo panel (576 nodes, 272 labels), switching `en` ↔ `zh_CN` with a catalog takes 5.5–7.1 ms a frame (the first switch 9.7–14.6 ms, rasterizing the new glyphs); a locale change alone reshapes every paragraph (175) in 6.0–9.2 ms. Loading the CJK font happens inside the frame that sees it: `FontDb::load` takes 1.2–1.9 ms for the demo subset, 25 ms for the GB 2312 subset and 117–124 ms for the full WOFF2 (0.02 ms for the uncompressed OTF), and adding the font pack reshapes all 262 paragraphs, so that frame takes 8, 33, 128 and 12 ms (§9.3).

---

## 1. Where text lives

Every store of text a player can see, what writes it, and whether today's catalogs translate it.

| Store | Shown by | Written by | Through a catalog? | Evidence |
|---|---|---|---|---|
| blob `luna-ui::text` (UTF-8) | labels and every kind that carries a `UiLabel`: buttons, check boxes, link, menu and option buttons, tabs, menu items, list items, foldables, graph nodes and frames, a dialog's message, a tooltip's label | Rust `text::set_text`, widget helpers (`menu::add_item`, `tabs::add_tab`, …), scripts' `setBlob`, scene files, `script.eval` | yes, when the label's `auto_translate` is on (the default) | `luna-ui/src/text.rs:31`, `:166-202`, `:300-304`; `widgets/button.rs:108-111`; `input/tooltip.rs:57-71` |
| blob `luna-ui::text` of a `rich_text_label` | rich text, BBCode with `bbcode` | as above | no: rich text is parsed from the blob as written | `luna-ui/src/widgets/rich_text.rs:590-618` |
| blob `luna-ui::rich_append` | text `append_text` adds to rich text | the `luna.ui.rich_text.v1` API | no | `widgets/rich_text.rs:54-55` |
| blob `luna-ui::tooltip` | tooltip popups | code, widgets | yes (a plain label shows it) | `input/tooltip.rs:21`, `:57-71` |
| blob `luna-ui::placeholder` | an empty line edit | code | no: the line edit's text part has `auto_translate` off | `widgets/line_edit.rs:42-43`, `:540-546`, `:1355-1363` |
| line and text edit contents | `UiTextFields` buffers shown by the field's label part | the player, code | no (`auto_translate: false`) | `widgets/line_edit.rs:1274`, `widgets/text_edit/view.rs:1322-1324` |
| blobs `luna-ui::prefix`, `luna-ui::suffix` | a spin box's value text | code | no (shown in the line edit) | `widgets/spin_box.rs:30-33`, `:443-472` |
| blob `luna-ui::name` | a tab container page's tab title; a file dialog option's name | code | yes for tabs (the tab's label) | `widgets/tab_container.rs:34`, `widgets/file_dialog.rs:74-75`, `examples/fps-and-replay/src/ui.rs:156-160` |
| blobs `luna-ui::cell_text`, `luna-ui::column_titles` | tree cells and column titles | `set_item_text`, `set_column_title` | titles yes; cells unless they are editable strings | `widgets/tree.rs:47-51`; `widgets/tree_view.rs:1311`, `:1341` |
| blob `luna-ui::graph_type_names` | a graph's port type names (announced) | code | no | `widgets/graph_connect.rs:32`, `a11y/roles.rs:185-196` |
| blob `luna-ui::translations` | nothing directly: the catalog | `text::spawn_translation`, blob writes | is the catalog | `luna-ui/src/text.rs:44`, `:428-442` |
| literals in `luna-ui` | built-in widget text: OK, Cancel, Cut, Copy, file dialog labels, colour picker modes, … (116 sites, §2.6) | `luna-ui` itself | the drawn ones yes, if a catalog has them; accessibility names no | §2.6 |
| accessibility tree | screen readers (AccessKit) | built from the raw `text` blob and literals | no | `a11y/roles.rs:270-290` |
| OS window title | the title bar; `document.title` on the web | `platform.title.set`; default `"luna"` | no | `luna-platform/src/app.rs:24-32`, `luna-platform-module/src/lib.rs:219-231` |
| native file dialog title | the OS dialog | `luna-ui` file dialog (`TITLES`) | no (luna draws no window titles) | `widgets/file_dialog.rs:88-95`, `:1966` |
| the web page | `<title>` and a help line | `examples/fps-and-replay/web/index.html` | no | `examples/fps-and-replay/web/index.html:6`, `:16` |

Only `luna-ui` depends on `luna-text` (`luna-ui/Cargo.toml:28`; no other crate or example imports `luna_text`), so no other module draws text: the renderer, physics and video draw none.

---

## 2. Text in `luna-ui`

### 2.1 Components and blobs

- **`UiLabel`** (`luna-ui/src/text.rs:166-202`): alignment, `autowrap`, `overrun`, `text_direction`, `clip_text`, **`auto_translate`** (default `true`, `:214`), `uppercase`, justification, visible characters, ellipsis. Its text is the `text` blob, split into paragraphs at `\n` (`:9-11`). `UiLabelSettings` holds font, size, colours, spacing, outline and shadow (`:229-262`); without settings the theme's items apply (`:992-1081`).
- **`UiFont`** (`:114-163`): a font resource entity; its file is the `font_data` blob, or it varies a `base` font; blobs `fallbacks` (font entities tried after it), `scripts` (ISO 15924 tags it is the fallback for), `variations`, `features`.
- **`UiTranslation { locale }`** (`:264-268`) with blob `translations`; **`UiSettings::locale`** (`luna-ui/src/components.rs:224-243`), an interned name, `en` when `luna.ui` loads (`luna-ui/src/lib.rs:298-302`).
- **`UiRichText`** (`widgets/rich_text.rs:62-125`): the `text` blob as plain text or BBCode; `language` is a symbol, 0 meaning the locale.
- `luna-ui/src` declares 80 `*_BLOB` name constants; the ten named in §1 besides the catalog hold text a player sees.

### 2.2 Fonts and fallback

- **`FontDb`** (`luna-text/src/fonts.rs:162-171`) loads TTF, OTF, TTC/OTC, WOFF, WOFF2 (decompressed at load) and BMFont (`:309-342`). Each face has an ordered `fallbacks` list (cycles refused, `:383-392`) and the database has **script fallbacks**, a list of faces per ISO 15924 script tried for graphemes no face of a span's stack has (`:166-167`, `:178-184`). Setting script fallbacks makes every paragraph reshape (`:178-180`). A grapheme no face covers draws as Godot's hex code box (`luna-text/src/shape.rs:688-704`, `:719-731`).
- **Selection order** for each grapheme: the span's font, its fallbacks depth first, then the script's fallbacks (`shape.rs:688-704`). Script fallbacks are keyed by script only, so `zh-Hans`, `zh-Hant` and `ja` share one list for `Hani` (derived, `fonts.rs:166-167`).
- **In the UI** (`luna-ui/src/text.rs:4-8`, `:766-875`): `text::sync` loads font entities into the module's `FontDb` when they change; a font entity without a file is the compiled-in Open Sans; a font entity with a `scripts` blob becomes that script's fallback, a "font pack" (`set_scripts`, `:320-324`; `:864-875`). The default theme uses one font, synthesizing bold and italic as variations of it (`luna-ui/src/style/default_theme.rs:193-215`); `UiSettings::default_font` replaces it.
- **Importing**: `luna.ui_import.font` imports `.ttf .otf .ttc .otc .woff .woff2` without settings, checks the file by loading it into a scratch `FontDb`, and stores the source bytes in `font_data` (`luna-ui/src/import.rs:46-58`, `:62-87`). It sets no `scripts`, so a font pack is made by code (derived). Rich text names fonts by asset path (`widgets/rich_text_assets.rs:1-4`).
- **System and browser fonts**: `FontDb::load_system_font` and `add_system_fallback` (behind the `system-fonts` feature, off by default and enabled by no crate, `luna-text/Cargo.toml:44`) and `query_local_font` on the web (`luna-text/src/web.rs:17-27`) have no caller outside `luna-text`; neither has the dictionary pack loader (`luna-text/src/dictionary.rs:33-55`).

**Fonts in the repository** (fontTools; "code points" from the best cmap):

| File | Ships in | Bytes | Code points | Latin, Greek, Cyrillic | CJK ideographs (of 20,992) | GB 2312 hanzi (of 6,763) |
|---|---|---|---|---|---|---|
| `luna-ui/assets/fonts/OpenSans_SemiBold.woff2` | every build, `include_bytes!` (`luna-ui/src/text.rs:274`) | 64,100 (151,400 decompressed) | 1,010 | Basic and Latin-1 complete, Ext-A complete, Greek 75, Cyrillic 255, Hebrew 45 | 0 | 0 |
| `examples/fps-and-replay/assets/fonts/Inter_Regular.woff2` | the demo, imported; in its web pack (`examples/fps-and-replay/assets/packages/web.luna:7`) | 111,268 | 2,852 | Latin nearly complete (Ext-B 207 of 208), Greek 105, Cyrillic 248 | 0 | 0 |
| `luna-text/src/placeholder.ttf` | every build (`shape.rs:30-31`), glyphs that draw nothing for unloaded faces | 608 | – | – | – | – |
| `luna-text/tests/fonts/*` (19 fixtures: Inter subsets, Noto Thai and Hebrew, Vazirmatn, colour and bitmap formats, `cjk_subset.ttf` with 4 ideographs of Droid Sans Fallback) | tests only | 153 to 111,268 | – | – | 4 in `cjk_subset.ttf` | 4 |

### 2.3 Shaping and layout

- `luna-text` shapes with `parley_engine` 0.12 (HarfRust shaping, `skrifa` outlines, ICU4X 2.4 segmentation, properties, normalization and case mapping; `luna-text/Cargo.toml:8-27`). A span's `TextStyle::language` (BCP-47) drives shaping and line breaking (`shape.rs:217-229`, `:497-515`, `:667`). Bidi with isolates and overrides, vertical text with UAX #50 orientation (`shape.rs:153-160`, `:316-320`), hyphenation, and dictionary word and line breaking for Thai, Lao, Khmer, Burmese, Chinese and Japanese, compiled in by the default feature `icu-dictionary` (`luna-text/Cargo.toml:40-42`, `luna-text/src/unicode.rs:31-36`). `luna-ui` depends on `luna-text` with default features, so the web build carries them too (derived).
- In a label, the language of every paragraph is the locale's name (`luna-ui/src/text.rs:1198-1201`, `:1222`); `uppercase` maps case for that language (Turkish dotted i, Greek accents; `:1188-1190`, `luna-text/src/strings.rs:20-32`). Rich text takes a paragraph's `[lang=…]`, `[p lang=…]` or the label's `language`, else the locale (`luna-text/src/rich/bbcode.rs:563-566`, `:617`; `rich/layout.rs:850-858`).
- A paragraph is shaped once and kept while its text, font, size, language and direction stay; paragraphs with the same text and style are shared between nodes (64 shards of at most 256; `luna-ui/src/text.rs:528-549`, `:1209-1243`). `Paragraph::is_stale` also follows font revisions, script fallbacks and dictionary packs (`luna-text/src/shape.rs:322-359`).
- Glyphs rasterize into a `GlyphAtlas` of 1024 × 1024 pages, 8 per kind before the least recently used is cleared, and a cleared page repaints every label (`luna-ui/src/draw/glyphs.rs:22-24`; `docs/design/ui.md:643`).

### 2.4 Translation catalogs and the locale, as built

- `spawn_translation(registry, locale, pairs)` interns the locale and writes the pairs as `message\0translation\0` (`luna-ui/src/text.rs:428-442`); `set_locale` writes `UiSettings::locale` (`:444-450`). `text::sync` rereads every catalog when any catalog component or blob changed (`:728-730`, `:751-752`, `:938-953`).
- Lookup (`shown_text`, `:1131-1148`): with `auto_translate` on and any catalog loaded, the label's **exact** text is looked up in the catalog of the locale, then in a catalog whose locale has the same language (`fr_CA` → `fr`), else the text shows. Keys are the source text itself; there is no context, plural or placeholder handling, and the source text is the only default (English in the demo).
- Derived from that code: the same-language step iterates a `HashMap`, so with two catalogs of one language (`zh_CN`, `zh_TW`) and a third locale of it (`zh_HK`), which one answers can differ from run to run (`:1137-1142`); a string built with `format!` needs one key per value it shows.
- Locales are written Godot's way (`ar`, `pt_BR`, `fr_CA`, `:444`); seven languages (`ar dv he fa ff ku ur`) make the layout right to left unless `root_layout_direction` fixes it (`luna-ui/src/layout/mod.rs:1096-1106`, `:1152-1155`).
- `UiSettings::locale`, `UiTranslation::locale` and `UiRichText::language` are plain `u32` fields without the `#[symbol]` hint (`luna-ui/src/components.rs:235`, `text.rs:267`, `widgets/rich_text.rs:77`), and no `luna-ui` field has the hint. Scene text reads a word into a `u32` only through that hint (`luna-scene/src/text.rs:1013`), so a scene or a project `[singleton luna.ui]` line cannot write `locale = zh_CN` (derived); code interns the name (`set_locale`, or `luna.registry.symbol` in a script).
- Docs: `UiLabel.auto_translate` and `UiTranslation` have doc entries (`luna-ui/docs/ui.luna:454-493`); the blobs have none, and `docs/design/ui.md:186` (the planning table) calls the catalog blob `table` where the code and the as-built text call it `translations` (`docs/design/ui.md:643`).

### 2.5 What a text change triggers

| Change | Layout | Shaping | Drawing | Evidence |
|---|---|---|---|---|
| a node's `text` blob or `UiLabel` | that node measured again (`Source::Kind`), its ancestors if its size changes | only the paragraphs whose text changed; others reused, or taken from the shared cache | that label repaints | `layout/mod.rs:362`, `:382`; `text.rs:1209-1243`; `draw/mod.rs:293-298` |
| `UiFont`, its blobs, `UiLabelSettings`, `UiTranslation`, `translations`, `UiSettings` (the locale) | every node (`Source::Everything`) | paragraphs whose key (font, size, language, direction, text) changed; all of them when the language changes | every label repaints | `layout/mod.rs:361`, `:383-393`; `draw/mod.rs:512-531` |
| a font's settings or fallbacks | as above | that font's paragraphs (revision) | as above | `luna-text/src/fonts.rs:425-434`, `shape.rs:354-359` |
| a script fallback (a font pack added or removed) | as above | every paragraph | as above | `fonts.rs:178-184` |
| a rich text's `text` blob | that node | its document is parsed again (the blob is compared with the parsed text every frame) | that node | `widgets/rich_text.rs:590-618`, `:675-677` |
| the locale, for rich text | every node | every paragraph of every rich text (its layout environment holds the locale) | as above | `widgets/rich_text.rs:545-548`; `luna-text/src/rich/layout.rs:304-307` |

`text::sync` runs at the start of each layout frame, before measuring, and loads changed fonts there (`layout/mod.rs:412-431`; `text.rs:711-764`, `:808-836`): a font file is decompressed on the frame that first sees it (derived).

### 2.6 Built-in English strings in `luna-ui`

116 literal sites in `luna-ui/src` show or announce English text (a scratch scan for string literals, each hit read; theme type names, kind names, key names in input handling, log and error messages excluded):

| Widget | Sites | Examples | Evidence |
|---|---|---|---|
| file dialog | 41 | 6 sort orders, 5 titles (passed to the native dialog), 18 labels and tooltips (`Path:`, `Favorites:`, `Refresh files.`), 2 accessibility names, 2 filter names, 4 messages, 4 accept-button texts | `widgets/file_dialog.rs:80-94`, `:694-830`, `:1051-1061`, `:1110`, `:1403`, `:1891-1894` |
| colour picker | 31 | modes `RGB HSV Linear OKHSL`, 6 shape names, channel letters `R G B H S V L A`, `Hex`/`Expr`, `Swatches`, `Recent Colors`, `Colorized Sliders`, a placeholder, a preset tooltip in two parts, 5 accessibility names | `widgets/color_picker.rs:53-67`, `:486-608`, `:916`, `:1106-1108` |
| accessibility only | 19 | colour picker shape and channel names, 4 graph slot actions, `folder`/`file`, ` connected to …` | `a11y/roles.rs:851-867`, `:938`, `:965-970`, `:1043` |
| graph edit | 8 | `Zoom Out`, `Toggle snapping to the grid.` | `widgets/graph.rs:55-91` |
| line and text edit context menu | 7 | `Cut Copy Paste Select All Clear Undo Redo` | `widgets/line_edit.rs:68-79`, `widgets/text_edit/mouse.rs:713` |
| menu accelerators | 5 | `Ctrl Shift Alt Meta Command` | `widgets/menu.rs:815-834` |
| dialogs | 2 | `OK`, `Cancel` | `widgets/dialog.rs:332`, `:409-417` |
| rich text context menu | 2 | `Copy`, `Select All` | `widgets/rich_text_input.rs:420-431` |
| progress bar | 1 | `"{}%"` | `widgets/range/progress.rs:263` |

90 are drawn and 26 only announced (the 19 above plus 7 accessibility names set in the colour picker and file dialog). Drawn ones sit in labels, so a catalog holding their exact text translates them; the progress label (`progress.rs:314-318`) has `auto_translate` off, and numbers are formatted with `.` decimals and no locale (`widgets/spin_box.rs:241-258`, `progress.rs:263`; no ICU decimal, plural or date crate in `Cargo.lock`).

---

## 3. From source to screen

```
source                       store                               each layout frame                                   screen
Rust literal / format!  ─┐
TS utf8() + setBlob      ├─> blob `luna-ui::text` ─> text::sync (fonts, catalogs, locale) ─> shown_text: catalog lookup
scene file blob string   │   on a UiLabel node       ─> uppercase for the locale ─> split at \n ─> Paragraph per line,
script.eval (MCP)        ┘                              keyed by font, size, language, direction, text (shared cache)
                                                     ─> luna-text shape: span font, its fallbacks, script fallbacks, else hex box
                                                     ─> measure, arrange ─> draw::glyphs: line layout, atlas raster ─> renderer
BBCode string ────────────> `text` blob of a rich_text_label ─> parse (no lookup) ─> RichLayout (locale in its environment) ─> draw
widget literal ───────────> label part's `text` blob (as above) or an accessibility name (raw, never looked up)
platform.title.set ───────> OS window title / document.title
TITLES ───────────────────> native file dialog title
index.html ───────────────> the page around the canvas
```

Evidence: `luna-ui/src/text.rs:1131-1243`, `layout/mod.rs:412-499`, `draw/mod.rs:293-298`, `luna-text/src/shape.rs:322-359`, `:688-704`, `widgets/rich_text.rs:497-618`, `a11y/roles.rs:270-290`, `luna-platform/src/app.rs:24-32`, `widgets/file_dialog.rs:1966`.

---

## 4. Strings in Rust and TypeScript

- **The demo** builds its whole UI in Rust (`examples/fps-and-replay/src/ui.rs:187-670`): 99 string sites (§8), 4 of them `format!` templates that interpolate a number or another translated word (`"Grid {i}"`, `"Row {i} of a long list that scrolls"`, `"{title} settings"`, `"{title} port"`, `:418`, `:444`, `:464`, `:614`), and one BBCode string interpolating asset paths (`:542-545`). Agents find the demo's widgets through the `DemoUi` component's fields, not by their text (`:2-5`, `:50-93`); no test or smoke script matches a demo string.
- **Other examples** (`examples/gameplay`, `hot-*`, `luna-script/examples`) write no player-visible text: no `set_text`, no `luna-ui::text` write, no catalog in any of them (grep). The strings they hold are names, capability descriptions and errors for agents (`examples/hot-ui/src/lib.rs:79-101`, `examples/fps-and-replay/assets/modules/counter/counter.ts:52-78`).
- **TypeScript**: none of the 12 `.ts` files outside `research/` (the declarations, 7 scripts, 4 tests) writes player-visible text; their two `setBlob` calls write a physics shape and test results (`examples/fps-and-replay/scripts/advanced_scene.ts:33`, `luna-script/tests/fixtures/mathbits/mathbits.ts:87`). A script can: `blob("luna-ui::text")`, `utf8(text)`, `setBlob`, `symbol(name)` and `set` are in the declarations every script and `script.eval` get (`luna-script/src/runtime/luna.d.ts:199-214`, `:217-227`, `:349-366`). `script.eval` runs on QuickJS-NG (`luna-script/src/eval.rs:1-5`); script modules run on QuickJS natively (V8 optional, off by default) and on the page's engine in the browser (`luna-script/Cargo.toml:13-16`, `:32-42`). No script calls `Intl` or `toLocaleString`.
- **Numbers** reach the screen through Rust `format!` (`"{}%"`, spin box decimals, `"Grid {i}"`) or JavaScript string conversion; none is locale-aware (§2.6).

---

## 5. Text in assets

- **Images, video, audio.** Five media files are tracked outside tests: `checker.png` (a checkerboard), `clip.ogv` (3 s of a test pattern, `examples/fps-and-replay/src/ui.rs:46-48`), the two fonts and `placeholder.ttf`. None holds text; the 98 SVG icons in `luna-ui/assets/icons` have no `<text>` element. `luna-video` has no subtitle or caption track (no `subtitle`, `caption`, Kate or WebVTT in its sources).
- **Scenes.** The demo scene holds no strings (no quoted value in `examples/fps-and-replay/assets/scene.luna`, 99 entities); its UI is built by code. A scene can hold text: a blob without a codec is written as a string when it is UTF-8 without control characters other than newline and tab, else as `base64` bytes (`luna-scene/src/text.rs:1304-1315`; read back at `:788`). So a label's text saves readably, while a catalog blob, whose pairs are separated by NUL, saves as base64 (derived). The redesigned files keep blob strings as strings (`docs/design/luna-files.md:326-328`).
- **Import descriptions** hold ids, importers and settings, no player text; the font importer has no settings at all (`examples/fps-and-replay/assets/fonts/Inter_Regular.woff2.luna`, `luna-ui/src/import.rs:46-58`).
- **Engine docs** are text for agents (map #406), not for players.

---

## 6. What a project or package can select per language

- **Feature tags.** `[when <tags>]` sections (redesigned as `when` sub-tables, `docs/design/luna-files.md:119-136`) override sections of the project, packages, module manifests, import descriptions and presets; built-in tags are `native`/`web`, the OS and `debug`/`release`, custom tags come from the project's and the package's `tags` (`docs/design/assets.md:452-461`; `luna/src/project.rs:104-158`; `luna-scene/src/cook.rs:104-113`). Tags are resolved **when a file is read**, at load in development or when cooking, and the Registry holds only resolved values (`docs/design/assets.md:461`); entity files refuse `when` (`luna-files.md:135`). The App keeps its tags in blob `luna-app::tags`, readable at run time (`luna-app/src/module.rs:318-346`). Derived: a tag can choose a language per build (a `zh` package), not switch it while the game runs.
- **Packages** choose files by path: `include_paths` and `exclude_paths` globs (`docs/design/assets.md:440-447`; the demo ships `fonts/**`, `examples/fps-and-replay/assets/packages/web.luna:7`). A package could include one language's fonts and assets; a pack is one file per package, uncompressed (`docs/design/assets.md:894`).
- **Importer settings per tag** exist for images (`examples/fps-and-replay/assets/project.luna:29-34`); fonts have none to vary (§5).
- **Remaps.** Godot-style localization remaps are listed as a non-goal (`docs/design/assets.md:897`); nothing maps an asset to a per-locale variant.
- **Singletons.** `[singleton <module>]` lines write a module's singleton at load (`docs/design/assets.md:348`), but `UiSettings.locale` cannot be named there (§2.4), and whether the line would land before or after `luna.ui` writes `en` (`luna-ui/src/lib.rs:298-302`) was not checked.

---

## 7. Agents and MCP

The MCP bridge has four tools; capabilities run through `luna_invoke` (`luna-mcp/src/server.rs:1-2`, `:19-25`). No capability is about text: none lists strings or catalogs, finds untranslated text or sets the locale; an agent does all of that in `script.eval`.

| Capability | Player-visible text it reads or writes | Evidence |
|---|---|---|
| `script.eval` | everything: a label's `text` blob, catalogs (`luna-ui::translations`), `UiSettings.locale` through `symbol` and `set`, font entities; the UI guide builds UIs this way | `luna-script/src/eval.rs:1-5`, `luna.d.ts:349-366`, `luna-ui/docs/ui.luna:4-33` |
| `script.describe` | TypeScript declarations of `UiLabel`, `UiTranslation`, `UiSettings` | `luna-script/src/lib.rs:239-279` |
| `scene.load`, `scene.save` | entity trees with text blobs as strings (catalogs as base64) | `luna-scene/src/api.rs:233`, `:331`; §5 |
| `asset.get`, `asset.save`, `asset.check`, `asset.create`, `asset.import` | project files as text; imports a font | `luna-scene/src/assets.rs:970`, `:1039`, `:1092`, `:1375` |
| `ui.screenshot`, `render.screenshot` | text as pixels, the only view of the shaped, translated result | `luna-ui/src/caps/draw.rs:93-105`, `luna-renderer/src/caps.rs:137` |
| `ui.layout.explain`, `ui.stats` | sizes text produced, paragraphs shaped (no text) | `luna-ui/src/caps/layout.rs:60-96`, `:138-158` |
| `ui.input.click`, `platform.input.simulate`, `platform.ime.get`/`set` | typing text, IME composition | `luna-ui/src/caps/input.rs:60-76`; `luna-platform-module/src/lib.rs:244`, `:738`, `:826`, `:862` |
| `platform.clipboard.get`/`set` | copied text | `luna-platform-module/src/lib.rs:763`, `:786` |
| `platform.title.set`, `platform.get` | the window title | `luna-platform-module/src/lib.rs:206-231`, `:1012` |
| `ecs.symbol.list` | interned names, locales included | `luna-app/src/core_module.rs:297` |

`ui.stats` reports the last layout run of a frame, and a frame runs layout up to three times (`luna-ui/src/layout/mod.rs:433-447`, `:499`), so its `shaped_paragraphs` can read 0 on a frame that reshaped everything in an earlier run (seen in §9.3).

---

## 8. The demo's player-visible strings

`examples/fps-and-replay/src/ui.rs` builds the panel (8 tab pages) and two hidden dialogs. Every site that puts text on screen:

| What | Sites | Lines |
|---|---|---|
| panel title `luna UI` | 1 | 196 |
| tab pages (`Controls` … `Colour`) | 8 | 209-223 |
| section titles (`Buttons`, `Sub-viewport: a second camera`, …) | 19 | 243-665 |
| buttons and check boxes (`Press me`, `Check box`, `Check button`, `A link button`, `Low`/`Mid`/`High`, 7 flow words) | 14 | 245-252, 422 |
| button template `Grid {i}` (6 shown) | 1 | 418 |
| menu bar menus and items (`Scene`: `New Open Save`; `View`: `Wireframe Lights Physics`) | 8 | 305-306 |
| option button items `Small Medium Large` | 3 | 316 |
| menu button, its items, separator and submenu (`Drop a box`, `Show grid`, `Quality`, `Fast`, `Fine`, `scene.json`, `Recent`) | 8 | 320-332 |
| line edit placeholder `Type here` | 1 | 298 |
| labels: two sentences, two split panes | 4 | 386, 402, 453 |
| label templates `Row {i} of a long list that scrolls` (12 shown), `{title} settings` (3) | 2 | 444, 464 |
| foldable titles, tab bar tabs | 6 | 462, 472 |
| item list items `Sphere Box Capsule Cloth Hair` | 5 | 489 |
| tree column titles and items (`Node`, `Visible`; `Scene Bodies Ground Pyramid Lights Sun Lamps`) | 9 | 506-521 |
| rich texts (BBCode, one with asset paths) | 2 | 542-557 |
| text edit and code edit contents | 2 | 564, 593-596 |
| graph node titles, port template `{title} port` (3 shown), frame `Sources` | 5 | 608-625 |
| confirmation dialog message | 1 | 229 |
| **total** | **99** (93 distinct; 119 shown) | |

- `Scene`, `Lights` and `Physics` appear three times each. The 4 templates show 24 strings; a catalog keyed by shown text needs 24 keys for them, and `"{title} settings"` and `"{title} port"` fix the English word order.
- **Reached by today's catalogs: 87 of 99** (derived from §1). Not reached: the placeholder (`line_edit.rs:1355-1363`), the 7 tree items, which the demo makes editable (`ui.rs:513-515`; editable string cells do not translate, `tree_view.rs:1311`), both rich texts and both editors' contents.
- **Outside `ui.rs`**: the window title (`luna`, never set by the demo), and the web page's `<title>luna demo</title>` and help line (`examples/fps-and-replay/web/index.html:6`, `:16`). The project's `name = "Luna demo"` is not shown (`examples/fps-and-replay/assets/project.luna:4`).
- **Built-in strings the demo can show**: 75 drawn `luna-ui` strings: the colour picker on the `Colour` tab and in the colour button's popup (26 drawn), the confirmation dialog's `OK`/`Cancel`, the file dialog (39 drawn), the edit context menu (7) and the progress bar's `40%` (§2.6). The dialogs start hidden (`ui.rs:228-233`).
- For the measurement, the 93 texts were rendered into Chinese by this research (not committed): 193 distinct hanzi.

---

## 9. A language switch at run time

### 9.1 What luna redoes today

Setting `UiSettings::locale` (with catalogs loaded):

1. `text::sync` reads the new locale (`text.rs:757-761`); the layout's `UiSettings` log marks every node dirty (`layout/mod.rs:361`), and the draw system's marks every label for repainting (`draw/mod.rs:512-531`).
2. Every label looks up its text again (`text.rs:1131-1148`) and, since the language is part of every paragraph's key, gets new paragraphs: from the shared cache when another node or an earlier switch shaped the same text and style, else shaped again (`text.rs:1196-1243`). Every rich text is laid out again (`rich/layout.rs:304-307`).
3. A right-to-left locale mirrors the layout (`layout/mod.rs:1096-1106`).
4. Every node is measured and arranged; changed sizes move their containers.
5. Every label is repainted: glyphs not in the atlas are rasterized (new script, new glyphs) and uploaded (`draw/glyphs.rs`).

### 9.2 What it does not redo

- Fonts per language: script fallbacks are global (§2.2); nothing loads or unloads a font pack when the locale changes, and a font load happens on the frame that first sees the entity.
- Rich text, placeholders, editable contents, spin box prefixes and suffixes, number formats, accessibility names, window and native dialog titles (§1, §2.6).
- Strings the game built before the switch: `format!` results and texts written into blobs keep their language until the game writes them again.
- Assets per language (§6).

### 9.3 Measured

A throwaway test (not committed) copied the demo panel's code from `examples/fps-and-replay/src/ui.rs` into a `luna-ui` integration test, without the sub-viewport camera, whose rich text images and fonts by path find no asset; it ran `UiTestApp` with the null renderer, as `luna-ui/benches/ui_bench.rs` does, in release on this machine (i5-14490F), with load averages below 3. The panel had 576 layout nodes and 272 labels, 190 of them with text. A font entity holding Noto Sans CJK SC with `scripts = Hani` was added, then a `zh` catalog of the demo's strings, then the locale switched. Each number is one frame (`App::update`), timed around the call; ranges are over six runs (four font variants and two repeats).

| Step | Time | What happened |
|---|---|---|
| cold build of the panel and its first frame | 21.6–27.3 ms | 527 nodes painted |
| unchanged frame | 1.5–1.6 ms | 17 nodes repainted every frame (animated widgets such as the indeterminate progress bar and the rich text effects) |
| font pack added | see below | all 262 paragraphs reshaped, 576 nodes measured, 277 repainted |
| `zh` catalog added, locale still `en` | 4.1–5.0 ms | full relayout and repaint, nothing reshaped |
| first switch `en` → `zh_CN` | 9.7–14.6 ms | 422 nodes repainted, the new glyphs rasterized; the `Press me` button's content minimum went from 78.2 × 31 to 40 × 32 |
| later switches `en` → `zh_CN` / `zh_CN` → `en` (9 each) | medians 5.5–7.1 / 5.6–7.1 ms | |
| `en` → `en_GB`, no catalog | 6.0–9.2 ms | 175 paragraphs reshaped: same text, new language |
| the game rewrites 117 text blobs in Chinese instead | 4.3–6.0 ms | 251 nodes repainted |

Loading the font, by variant:

| Font file | `FontDb::load` (median of 5) | Frame that adds the font pack | Font bytes held by `FontDb` |
|---|---|---|---|
| demo's 193 hanzi + ASCII + CJK punctuation, WOFF2 (105,280 bytes) | 1.2–1.9 ms | 7.5–8.8 ms | 299,124 |
| GB 2312 hanzi + the same, WOFF2 (2,419,644) | 25.4 ms | 33.4 ms | 3,515,828 |
| full SC face, WOFF2 (11,426,788) | 117–124 ms | 128.2–128.4 ms | 16,588,696 |
| full SC face, OTF (16,437,296) | 0.02 ms | 11.8 ms | 16,588,696 |

`FontDb` keeps fonts decompressed (`fonts.rs:324-330`, `:359-368`), Open Sans included (151,400 bytes). The UI copies the `font_data` blob before loading (`text.rs:811`), and the importer loads every font once more to check it (`import.rs:78`), so a WOFF2 is decompressed twice when it is imported and loaded in one session (derived). The layout counters printed with each step are those of the frame's last layout run (§7), which is why the switch frames report no shaping.

### 9.4 Font sizes

Noto Sans CJK SC Regular from the system's `NotoSansCJK-Regular.ttc` (19,484,784 bytes, 10 faces): the SC face has 44,810 code points and 65,535 CFF glyphs. Subsets were cut with fontTools keeping every layout feature and name (so not minimal), with ASCII, CJK punctuation (U+3000–303F) and full-width forms (U+FF00–FF5E):

| Set | Hanzi | OTF | WOFF2 |
|---|---|---|---|
| the SC face | all | 16,437,296 | 11,426,788 |
| GB 2312 | 6,763 | 3,364,428 | 2,419,644 |
| GB 2312 level 1 | 3,755 | 1,834,356 | 1,335,840 |
| the demo's Chinese rendering | 193 | 147,724 | 105,280 |

---

## 10. Not confirmed

- **Shaping language of underscore locales.** Labels pass the locale's name (`zh_CN`) as the BCP-47 shaping language (`text.rs:1222`, `shape.rs:507`, `:667`); whether `parley_engine` parses `zh_CN` (underscore) as a language, and so applies `locl` forms and Chinese line breaking rules, was not tested.
- **The web.** Nothing was measured in a browser: WOFF2 decompression in wasm, the pack fetch of a CJK font, the size the compiled ICU dictionaries add to the wasm module.
- **The full demo.** The measurement used a copy of the panel without the sub-viewport camera and without the imported assets, on the null renderer; GPU upload of new atlas pages and the 3D scene's frame are not in the numbers.
- **The translations** used for measuring were written by this research for timing only; their glyph count (193) stands in for a real translation's.
- **QuickJS and `Intl`.** Whether the native script runtimes format numbers per locale was not checked; no script uses `Intl`.
- **A project singleton line for the locale** (§6): not tried.
- **Catalog scale.** The lookup is a hash map per locale; catalogs of thousands of strings, and the full reread on any catalog change, were not measured.
