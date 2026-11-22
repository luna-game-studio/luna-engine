# Engine docs in two languages: where translations live, how staleness is found, how the language is served and searched

Research ticket #438 of map #406. The human asked for internationalized docs, Chinese provided and English the default ("应该是提供国际化的，提供中文默认英文"), and named the engine docs as what it covers ("引擎文档"; game localization is map #433). luna's engine docs are what MCP's `luna_search` and `luna_read_doc` (over `docs.search` and `docs.get`) and the HTTP browser `luna.docs_http` serve, and #410 redesigned where they come from ([`luna-files.md`](../design/luna-files.md) §8, "DESIGN §n"): operations become Markdown files with TOML front matter, reference entries (components, channels, API entries, capabilities, singletons, host and C functions) are generated from `///` doc comments, JSDoc and descriptors, and search stays BM25 with CJK bigrams ([`mcp.md`](../design/mcp.md) "Docs", [`modules.md`](../design/modules.md) "Structured docs", `luna-app/src/docs.rs`).

Question: how do documentation projects keep a translation next to a source language, find when it goes stale, fall back when a piece is untranslated, choose the reader's language and search across both, and what does that mean for luna's docs as #410 redesigned them? This document gathers evidence and options; the design ticket #439 makes the decisions.

Notes: researched 2026-11-14. Sources are primary: repositories at the commits named (shallow clones), official documentation, specifications, issue and pull-request threads of the projects themselves, and HTTP responses observed on 2026-11-14. Measurements on luna's files were taken at `04541d1f` with throwaway Python scripts (not committed) that parse today's `docs/*.luna` files; nothing was built and cargo was not run. "Derived" marks a conclusion drawn from cited facts or measurements; "unconfirmed" marks a claim no primary source confirmed. A path that starts with a crate name is under `crates/`.

---

## TL;DR

- **Every project keeps the source language whole and the translation beside it, never inside the source.** Prose sites keep a parallel file per page in a per-language tree (MDN `files/zh-cn/…/index.md`, Kubernetes `content/zh-cn/…`, Vue and React in per-language repositories forked from the English one). Projects whose text is short entries keep gettext catalogs keyed by the English text itself (Godot's class reference: 24,693 messages, `.po` per language through Weblate; mdBook books through `mdbook-i18n-helpers`). Microsoft Learn translates centrally (machine and human) and stamps each page.
- **Staleness is tracked by a source marker or by the key itself.** MDN puts the English commit in a translated page's front matter (`l10n.sourceCommit`, on 57% of the Chinese pages), but at the commits read nothing in its build or site reads it: in a sample of 40 Simplified Chinese pages that carry it, 32 have English commits after it (the latest a median 600 days after). Kubernetes compares git dates and shows a banner when the English page is newer. gettext needs no marker: a changed English sentence is a new key, `msgmerge` carries the old translation over as "fuzzy", and fuzzy entries are not shipped (Godot's Simplified Chinese class reference: 23,547 translated, 781 fuzzy, 365 untranslated). Vue and React find stale paragraphs as git merge conflicts when the English repository is merged into the translated fork.
- **Fallback is always to English, at the grain of the store.** Godot and mdBook fall back per sentence or paragraph (untranslated or fuzzy shows the English); MDN per page (a missing page is a 404 that offers the English page; a translated page carries a "View in English" button); Kubernetes lists untranslated English pages in the localized sidebar marked "(EN)"; Comprehensive Rust builds each translation against the English as it was at its catalog's `POT-Creation-Date`, so a translation never mixes in newer English.
- **Docs generated from code comments are translated outside the code, if at all.** Godot's class reference is hand-edited XML (not C++ comments) whose sentences are gettext keys; GDScript doc comments of user scripts are shown untranslated. Kubernetes' Chinese API reference is a hand-translated copy of pages generated from Go comments, with the English kept in HTML comments. rustdoc has no localization; TypeScript localizes compiler messages, not the JSDoc of its lib files; the .NET API page read on Learn is machine-translated, and Microsoft stopped localizing IntelliSense after .NET 5 ("we will no longer be localizing IntelliSense", 2021).
- **The language is chosen by the URL; headers only pick a default.** MDN (by cookie, then `Accept-Language`) and Microsoft Learn (by `Accept-Language`, observed) redirect a URL without a locale; Kubernetes, Vue, React and Godot's docs do not negotiate. The HTTP clients agents run send no `Accept-Language` (curl, wget, Python's urllib) or `*` (Node's fetch), measured. MCP has no language field in its 2026-07-28 schema; SEP-2792 (open) proposes `_meta["io.modelcontextprotocol/acceptLanguage"]`, with explicit tool arguments taking precedence and a warning that translating model-facing text can change model behavior. luna's MCP bridge runs over stdio, so no HTTP header reaches it.
- **Search is per language in every project read**; none searches both languages at once. MDN builds a `search-index.json` per locale, Vue's Chinese site has its own Algolia index, and Godot's editor help search matches English names and English keywords whatever the editor language.
- **luna today**: 718 entries in 34 files (708 distinct ids), all prose English. Chinese appears only as 41 search keywords (35 distinct) on 27 entries (25 distinct: 20 operations, 4 UI components, `script.eval`), 106 CJK characters in all; they are what makes the golden query `延迟渲染` reach `op.render.deferred`.
- **A full Chinese set is small**: the 708 entries hold 297,185 characters of English prose in 1,997 segments (1,456 distinct), 92% in reference entries and 8% in the 26 operations; 21% of those characters are inside code spans. Two parallel corpora (Godot's class reference and Comprehensive Rust) put Chinese at 0.51–0.54 of the English characters and 0.94–0.99 of its UTF-8 bytes: about 150,000–160,000 characters, about 280–295 KB (derived). Godot's Chinese class reference is 15 times that.
- **Search across both languages, simulated** (derived, filler Chinese, not real translations): putting both languages in one BM25 document per entry is neutral when every entry is translated (known-item MRR 0.904 against 0.908), but with partial coverage translated entries lose rank on English queries (MRR 0.80–0.82 against 0.91–0.95 for untranslated ones; `spawn entity` → `op.ecs.edit_entities` falls from 6th to 11th when only operations are translated). One document per entry and language, hits merged by entry, keeps English ranks unchanged (MRR 0.909–0.914).
- **Who translates is changing.** MDN's community locales forbid machine translation, but its German locale (14,748 pages, as many as English) is machine-translated, launched with `gpt-4o-2024-08-06`, and its bot commits the translated diff of each English commit. Vue's Chinese repository has AI (Copilot or Claude) translate the paragraphs an upstream merge conflicts on and opens a PR for human review, and on 2026-04-30 Vue stopped accepting new translations because "AI-assisted translation quality is now high enough".

---

## 1. luna's docs today

### 1.1 What the docs hold

Today's doc files (`git ls-files '*/docs/*.luna'`, 34 files, 524 KB) hold 718 entries. The combat module's five entries appear three times (`examples/gameplay`, `examples/hot-gameplay` and the design example `docs/design/assets-examples/modules/combat`), so there are 708 distinct ids; the ticket's 714 is the count of the #407 inventory at an earlier commit. Numbers below are for the 708 distinct entries, excluding the design example.

| Kind | Entries | English prose (characters) | After #410 the text comes from (DESIGN §8.2) |
|---|---|---|---|
| component | 268 | 137,787 | the `component!` struct's `///` (a script's JSDoc on `component()`) |
| api | 132 | 61,162 | the `api!` entry's `///` (JSDoc on `api()`) |
| c_function | 143 | 37,219 | the function's `///` in `luna-capi` (copied into `abi.json`) |
| operation | 26 | 23,167 | `docs/<name>.md`, Markdown with TOML front matter |
| capability | 81 | 20,024 | `CapabilityDesc.summary`, `description` |
| host_function | 32 | 10,387 | `abi.json`'s `doc` |
| singleton | 12 | 4,571 | generated; today's prose moves to components and capabilities |
| channel | 14 | 2,868 | the channel record's `///` |
| **total** | **708** | **297,185** (297,246 bytes, 47,282 words) | |

By field: `details` 189,277 characters (422 entries), `summary` 67,730 (708), `steps` 17,297 (103 steps), parameter summaries 15,230 (644), example titles 4,744 (76), `goal` 2,275 (26), `errors.when` 456, `deprecated` 90, sentence `returns` 86. No `fields` entry has a summary today (F7 adds them from field `///`, so the set grows). 151 of the 422 `details` start with their entry's own summary. The 82 examples (11 `invoke`, 71 `eval`, 23,509 characters of code) contain no comment lines and no prose. 1,997 prose segments (a summary, a details text, a step, a parameter summary…) hold 1,456 distinct texts (282,927 characters): identical sentences repeat across C functions and parameters. 63,056 prose characters (21%) are inside backtick code spans: identifiers, values and calls that a translation keeps as they are.

### 1.2 Chinese in the docs today

- **Keywords only.** Of the 718 entries, 34 have `keywords` and 27 carry Chinese ones: 41 keywords, 35 distinct (`延迟渲染`, `热重载`, `刚体`, `场景`, `预制体`, `输入法`, …), 106 CJK characters in the whole doc set. The 27 entries are 22 operation entries (20 distinct operations of 26), four UI components (`UiTextEdit`, `UiLineEdit`, `UiSpinBox`, `UiTextArea`) and the capability `script.eval`. No summary, details, goal, step or example title contains Chinese.
- **Search.** `docs.rs:417-468` lowercases, splits at camelCase and turns CJK runs into overlapping bigrams, so `延迟渲染` becomes `延迟 迟渲 渲染` and matches the keyword of `op.render.deferred`; that is the golden query in `mcp.md` "Docs" (`examples/fps-and-replay/tests/demo.rs`). `luna_search`'s schema offers `'延迟渲染'` as an example query (`luna-mcp/src/server.rs:72`). A Chinese query reaches only the 25 entries with Chinese keywords, plus entries whose ids or code spans it names.
- **Serving.** `DocEntry` (`docs.rs:17-68`) has no language, nor do `docs.search`/`docs.get` arguments, the four MCP tools, `luna_docs_get` (`luna-capi/src/module.rs:498`) or `luna.docs_http`'s routes (`luna-docs-http/src/pages.rs:39-60`); its pages declare `<html lang="en">` (`pages.rs:239`). The MCP bridge serves over stdio (`luna-mcp/src/main.rs:48`).
- **Other places the same text reaches agents** after #410: `script.describe` (TypeScript declarations with each item's doc summary, `mcp.md`), `luna.h` (cbindgen copies the `///`), contract files (`.luna-cache/contracts/<module>.json`, which F9 makes carry doc entries for modules that are not loaded, DESIGN §8.3, §10.1), and the pack's `docs/<module>.json` for the web (DESIGN §8.4).

### 1.3 Size of a full Chinese set

Measured on two parallel corpora (translated, non-fuzzy entries; characters counted as Unicode code points, code and markup included on both sides):

| Corpus | Entries | English | Chinese | Chinese / English characters | Chinese characters per English word | Chinese / English UTF-8 bytes |
|---|---|---|---|---|---|---|
| Godot class reference, `classes/zh_Hans.po` at godot-editor-l10n `8d45a20` (API reference, BBCode markup) | 23,547 | 4,386,613 chars, 630,789 words | 2,252,519 chars | 0.513 | 3.57 | 0.938 |
| Comprehensive Rust, `po/zh-CN.po` at `5f00db9` (course text) | 2,677 | 208,610 chars, 31,205 words | 113,343 chars | 0.543 | 3.63 | 0.988 |

Applied to luna (derived): 297,185 English characters become about 152,000–161,000 Chinese characters, or 145,000–154,000 if identical segments are translated once; about 279–294 KB of UTF-8 against today's 297 KB of English prose. Godot's Chinese class reference alone is about 15 times that. The text enters native builds wherever the English does (embedded operation files, `include_str!`) and the web only through packs (DESIGN §8.4).

## 2. How projects store, track and serve translations

### 2.1 MDN Web Docs

Read: `mdn/translated-content` `4abbd1d0`, `mdn/translated-content-de` `4f20be2`, `mdn/content` `deca95e`, `mdn/rari` (the build) `831b17b`, `mdn/fred` (the front end) `75f6aee`, `mdn/dex` (the edge function) `bd71209`.

| Aspect | What MDN does |
|---|---|
| Storage | English in `mdn/content` (`files/en-us/<slug>/index.md`, 14,748 pages); community translations in `mdn/translated-content` with "exactly the same folder structure" (`CONTRIBUTING.md`), one directory per locale: `es`, `fr`, `ja`, `ko`, `pt-br`, `ru`, `zh-cn` (7,630 pages), `zh-tw`. Machine-translated locales live in their own repositories: `translated-content-de` holds 14,748 pages, as many as English ("Machine-translated locales", `files/en-us/mdn/community/translated_content/index.md:57-72`). |
| Unit | A whole page. "Do not partially translate a document" (`docs/README.md:28`). A translated page's front matter keeps only `title`, `short-title`, `slug` and `l10n.sourceCommit`; the build merges the English page's other front matter in (`docs/README.md:17-26`; `rari-doc/src/pages/types/doc.rs:152-160` copies tags, page type, status, compat and sidebar from the English page). |
| Staleness | `l10n.sourceCommit`: "the commit hash of the upstream commit the translation is synchronized with" (`docs/README.md:24`), added by hand from `git log` (`CONTRIBUTING.md:98`). 4,384 of the 7,630 zh-cn pages carry it (counted). The guide's sections on updating a page with or without it read "XXX Write me..." (`CONTRIBUTING.md:118-126`); issue [#16027](https://github.com/mdn/translated-content/issues/16027) (2023, open) asks for it on every page "so that we can … programmatically determine which translations are most outdated". No code in rari, fred or dex at the commits read mentions `sourceCommit` (searched). Sample: of 40 random zh-cn pages that carry it, 8 name the English file's latest commit and 32 have later English commits, the latest a median 600 days after the recorded one (GitHub API, 2026-11-14; a later commit may be trivial). Structure is synced daily by a workflow that moves pages the English moved and puts orphaned and conflicting pages in `files/<locale>/orphaned` and `conflicting`, as a PR per locale (`.github/workflows/sync-translated-content.yml`, `docs/orphaned_and_conflicting.md`). |
| Fallback | Per page. The build falls back to the English page when asked to (`doc.rs:131-142`); a missing translated URL is a 404 whose page fetches the English document and links it (`fred/components/not-found/utils.js:4-11`, `element.js:15-16`). Translated doc pages (the reference layout) show a banner ("此页面由社区从英文翻译而来。") with "View in English" and "Always switch to English" (`fred/components/translation-banner/server.js`). |
| Choosing the language | The locale is in the URL (`/zh-CN/docs/…`). A URL without one is redirected to the `preferredlocale` cookie's locale, else the best `Accept-Language` match (strict, then loose; `zh-Hans*` rewritten to `zh-CN`, `zh-Hant*` to `zh-TW`), among the locales the page exists in, else `en-US` (`dex/cloud-function/src/internal/locale-utils/index.js:95-126`, `middlewares/redirect-locale.js:16-51`). A preferred locale also redirects a page that exists in it (`redirect-preferred-locale.js`). Observed: `GET /docs/Web/API/Fetch_API` with `Accept-Language: zh-CN` → 302 to `/zh-CN/docs/Web/API/Fetch_API`. |
| Search | Per locale: `search-index.json` per locale, titles and URLs of that locale's pages (`rari-doc/src/search_index.rs:28-70`). |
| Contributions | GitHub PRs reviewed by per-locale teams (`.github/CODEOWNERS`: `/files/zh-cn/ @mdn/zh-content`; `PEERS_GUIDELINES.md`). Community locales: "Do not use machine translations to localize content; only use them as a reference" (`docs/README.md:38-40`). The German locale is translated by a bot: commits "chore(de): translate diff [<content commit>]" follow the English commits (the eight latest name `mdn/content` commits of 2026-11-10 to 2026-11-14, the newest `deca95e`, its head that day, and carry their timestamps), a daily workflow at launch (discussion below), and `/translate` comments dispatch a private translator (`.github/workflows/slash-commands.yml`); it launched on 2024-10-02 with OpenAI's `gpt-4o-2024-08-06` ([discussion 741](https://github.com/orgs/mdn/discussions/741)); its pages keep `l10n.sourceCommit`. |

### 2.2 Godot

Read: `godotengine/godot` `960f4db`, `godotengine/godot-editor-l10n` `8d45a20`, `godotengine/godot-docs` `87b7d13`, `godotengine/godot-docs-l10n` `bc8793e`.

| Aspect | Class reference (in the editor and online) | Manual (online) |
|---|---|---|
| Source | Hand-edited XML per class (`doc/classes/*.xml`, 833 files, plus 279 under `modules/*/doc_classes`); "Godot generates and updates the XML automatically" with `--doctool` for the members, people write the descriptions (`godot-docs/engine_details/class_reference/index.rst:88-97`) | reStructuredText in `godot-docs` |
| Storage | gettext: `classes/classes.pot` (24,693 messages) and one `.po` per language (54) in `godot-editor-l10n`, translated on Hosted Weblate's `godot-class-reference` project (`README.md`). `scripts/extract_classes.py` makes one message per `description`, `brief_description`, `member`, `constant`, `theme_item` and `link` text and per `deprecated`/`experimental` attribute (`:9-10`), the English text itself as `msgid`, identical texts merged with every file listed in `#:` (`:201-268`); no `msgctxt` | Sphinx gettext: one monolithic `.po` per language for Weblate, split into per-page `.po` for Sphinx (`godot-docs-l10n/README.md`, `update.sh`) |
| Staleness | `make merge` runs `msgmerge` against the new template (`classes/Makefile`): a changed English text is a new message, and gettext pairs it with the old translation as a fuzzy entry "when this tool hypothesises that some new `msgid` has been modified only slightly" ([GNU gettext manual](https://www.gnu.org/software/gettext/manual/html_node/Fuzzy-Entries.html)). zh_Hans: 23,547 translated, 781 fuzzy, 365 untranslated (`msgfmt --statistics`) | the same, per paragraph |
| Shipping | `make export` copies a language into the engine's `doc/translations/` only above 10% completion, stripped of fuzzy, untranslated and location lines (`msgattrib --translated --no-fuzzy --no-location`); 15 languages are in the engine tree. The editor embeds them zstd-compressed, and "translations incur a significant size cost for the editor binary", hence the threshold (`editor/SCsub:53-62`). Online, `classref-export.sh` runs `godot --doctool -l <lang>` and `make rst` per language into `godot-docs-l10n/classes/<lang>` | 13 languages listed in `build_langs.txt`, one Read the Docs build each (`conf.py:117-128`, `locale_dirs = ["../sphinx/po/"]`, `:268-269`); the translated class reference is linked in (`:303-311`) |
| Fallback | Per message: `DTR()` looks the English text up in the `godot.documentation` domain (`core/string/ustring.cpp:5757-5766`, `translation_server.cpp:783`); a miss tries the fallback locale, then returns the English (`translation_domain.cpp:352-369`) | Per paragraph (Sphinx shows the msgid when there is no msgstr) |
| Choosing the language | The editor's language (`interface/editor/localization/editor_language`, default `auto`) loads both the editor and the doc translations (`editor_settings.cpp:463`, `:1535-1536`); `--doctool` translates only with `-l` (`main/main.cpp:4234-4237`) | URL `/<lang>/<version>/`; the root redirects to `/en/stable/` even with `Accept-Language: zh-CN` (observed, with `Vary: Accept-Language`) |
| Search | Editor help search matches class and member names and each class's English `keywords` attribute (`editor/doc/editor_help_search.cpp:502`, `:733`); `keywords` is not extracted for translation | per language (one site per language) |
| Contributions | Weblate; maintainers pull its files into the repositories, locking Weblate meanwhile (`godot-docs-l10n/README.md`) | Weblate |

GDScript doc comments of a user's scripts are shown as written: the help formats native docs with `DTR` and script docs without it (`HANDLE_DOC`, `editor/doc/editor_help.cpp:827`).

### 2.3 Rust: the book, Comprehensive Rust (mdbook-i18n-helpers), rustdoc and rustc

| Project | Storage | Staleness | Fallback | Language and contributions |
|---|---|---|---|---|
| The Rust Programming Language (`rust-lang/book` `2771df1`) | Not in the repository: "We're waiting on mdbook support for multiple languages before we merge any in" (`README.md:90-98`); that mdBook issue, [#5](https://github.com/rust-lang/mdBook/issues/5) "Add multilingual support", is open since 2015-07-29. Appendix F links 29 community translation repositories (25 entries), two for Simplified Chinese (`src/appendix-06-translation.md`) | KaiserY/trpl-zh-cn (`db594d9`) heads each chapter with a link to the English file at a commit ("每章翻译开头都带有官方链接和 commit hash"; `src/ch04-01-what-is-ownership.md` links `rust-lang/book` at `05d1142`) | none: a separate site | community repositories; trpl-zh-cn proofreads some chapters with Codex ("部分章节采用 Codex 辅助校对", README) |
| `mdbook-i18n-helpers` (`google/mdbook-i18n-helpers` `037be4d`), used by Comprehensive Rust (`5f00db9`) | gettext: `mdbook-xgettext` extracts one message per block (paragraph, list item, heading; only comments and string literals of code blocks, `USAGE.md:252-253`) into `messages.pot`; `po/<lang>.po` per language; `<!-- i18n:skip -->` and `<!-- i18n:comment: … -->` mark blocks | `msgmerge`: "updated messages are marked 'fuzzy'" (`USAGE.md:116-129`). Comprehensive Rust builds each translation from the English as it was at the `.po`'s `POT-Creation-Date`: "A translation does not degrade when the English text is changed" and "will not receive the latest fixes" (`TRANSLATIONS.md:253-270`), and publishes two status reports, as checked in and after `msgmerge` with the latest source (`:280-288`). zh-CN: 2,677 translated, 694 fuzzy, 412 untranslated, `POT-Creation-Date` 2024-04-15 | per message: fuzzy and untranslated messages show the English (`USAGE.md:136-141`); no `.po` for the language gives the untranslated book (`:166-170`) | `book.language` selects the catalog, one build per language; contributors edit `.po` files with a PO editor; machine translation (`cloud-translate`) produces fuzzy entries that are not published until reviewed (`USAGE.md:100-113`, `TRANSLATIONS.md:113-115`) |
| rustdoc (`rust-lang/rust` `5f4effd57`) | none: the rustdoc book's command-line options, unstable features and `#[doc]` attribute pages have no language, locale or translation option (searched) | – | – | – |
| rustc diagnostics | Fluent messages (`messages.ftl`) with English as the only shipped bundle; "the current infrastructure is mostly pending a redesign" and "there is no current active redesign proposals" (`rustc-dev-guide` `13085df`, `src/diagnostics/translation.md:1-22`; tracking issue [#132181](https://github.com/rust-lang/rust/issues/132181), open) | – | – | – |

### 2.4 Kubernetes

Read: `kubernetes/website` `1bee6f0`; `kubernetes-sigs/reference-docs` at the website's submodule commit `096a94d`; `kubernetes/kube-openapi` `5bee61fc5`.

| Aspect | What Kubernetes does |
|---|---|
| Storage | Hugo multilingual, one content directory per language (`hugo.toml:324-335`: `[languages.zh-cn]`, `contentDir = "content/zh-cn"`, `language_alternatives = ["en"]`); 17 content directories, English included. zh-cn has 1,695 docs pages against 1,723 English ones. "Translated documents must reside in their own `content/**/` subdirectory, but otherwise, follow the same URL path as the English source" (`content/en/docs/contribute/localization.md:347-349`). |
| Unit | A page; the Chinese team keeps the English paragraph in an HTML comment before each translated paragraph ("所有中文本地化 Markdown 文件中都应使用 HTML 注释 … 将英文原文逐段注释起来，后跟对应中文译文", `content/zh-cn/docs/contribute/localization_zh.md:19-22`). |
| Staleness | Git dates. A localized page older than its English page (Hugo `.Lastmod` from git, `enableGitInfo = true`) shows an "outdated" notice linking the English page (`layouts/partials/docs/outdated_content.html`). `scripts/lsync.sh` lists English changes since a localized file's last commit; `upstream_changes.py` and `diff_l10n_branches.py` compare branches (`localization.md:547-556`); `l10n-outdatedness-triage.py` (2026) classifies pages without git history by structure (headings, code blocks, feature-state and API-kind tokens, version numbers, length ratio, calibrated per script) into strong, moderate or no signal (`:17-20`, `:586-600`). Localizations target a release branch of their choice (`localization.md:412-414`). |
| Fallback | The localized sidebar merges in English pages that have no translation, marked with the language ("(EN)"), through `lang.Merge` over `language_alternatives` (`layouts/partials/sidebar-tree.html:51-58`, `:64-70`). A new localization must translate a minimum set first (`localization.md:335-345`). |
| Choosing the language | URL prefix (`/zh-cn/`) and a language menu; no negotiation: `/docs/concepts/` with `Accept-Language: zh-CN` returns 200 English (observed). |
| Contributions | PRs to `kubernetes/website`, approvers per localization; "Machine-generated translation is insufficient on its own. Localization requires extensive human review" (`localization.md:361-366`). |

### 2.5 Vue and React

| Aspect | Vue (`vuejs-translations/docs-zh-cn` `5c743ae`, `vuejs-translations/guidelines` `23e2acc`) | React (`reactjs/zh-hans.react.dev` `983d22b`, `reactjs/translations.react.dev` `8486d30`) |
|---|---|---|
| Storage | A full copy of the English repository translated in place; "我们仅对原文进行内容同步与翻译，**不包含**基于英文原版的扩展、删减" (README); served at `cn.vuejs.org` | A fork of `react.dev` per language (`reactjs/<lang>.react.dev`), served at `<lang>.react.dev` once "sustained progress" is shown (`translations.react.dev` README) |
| Staleness | Git merges. A daily workflow mirrors `vuejs/docs` into an `upstream` branch; a pipeline merges it into a `sync` branch; paragraphs whose English changed conflict with their Chinese, and new English files are split into paragraphs (`.github/scripts/auto-pr/README.md` §架构总览, §三阶段流水线). Paragraphs not yet translated are marked `<!-- TODO: translation -->` (README). | Git merges. A weekly bot pulls `react.dev` into each fork; without conflicts it merges, with conflicts it commits the conflict markers and opens "Sync with react.dev @ <hash>" listing the conflicting files (`scripts/README.md`; `scripts/sync-translations.js:272-310`) |
| Fallback | By construction: text not yet translated is the English text the fork started from (derived) | the same (derived) |
| Choosing the language | separate domain; `vuejs.org` does not negotiate (observed) | separate domain; `react.dev` does not negotiate (observed) |
| Search | the Chinese site's own Algolia index (`.vitepress/config.ts:756-757`, `indexName: 'vuejs_cn2'`) | per site (unconfirmed) |
| Contributions | The conflict blocks are translated by AI, `copilot` in CI by default or `claude` locally, 20 per batch, with a prompt that translates prose and comments, keeps URLs, anchors and code, and edits the previous translation locally when the English changed slightly (`prompts/translation.md`, `autopr.yml`); a PR labelled "从英文版同步" requests human review. Policy since 2026-04-30: no new translations of the core docs, and unmaintained ones lose their official domain, because "AI-assisted translation quality is now high enough", maintaining one "becomes ongoing operational work", and "once an official translation falls behind, users may reasonably assume it is current" (`guidelines/README.md:7-23`) | PRs reviewed by the language's maintainers, two approvals for zh-hans (`TRANSLATION.md`) |

### 2.6 Microsoft Learn and .NET

| Aspect | What Microsoft does |
|---|---|
| Storage and translation | Authored in English on GitHub; translated by Microsoft into per-locale URLs. A page's metadata says how: both pages fetched carry `ms.translationtype` `MT` (machine translation) and a `loc_version` timestamp (`/zh-cn/dotnet/csharp/tour-of-csharp/`: `loc_version` 2026-11-12T13:25, `updated_at` 2026-11-12T14:26; `/zh-cn/dotnet/api/system.string`: `loc_version` 2026-08-03, with `original_content_git_url` pointing at the API's ECMA XML in `dotnet-api-docs`), observed 2026-11-14. |
| Staleness | `loc_version` per page (observed); how it is compared with the source is unconfirmed. |
| Fallback and reading | A "language toggle" read-in-English link on localized pages (observed in the page markup); `:::no-loc text="…":::` marks strings that stay untranslated (`MicrosoftDocs/Contribute` `366a1c9`, `Contribute/content/markdown-reference.md:499-508`). Writers are asked to write for translation and machine translation: short sentences, "small words" kept (`style-quick-start.md:29-37`). |
| Choosing the language | A URL without a locale is redirected by `Accept-Language`: `/dotnet/api/system.string` with `zh-CN` → 302 `/zh-cn/…`, with none → `/en-us/…` (observed). |
| Contributions | "Contributions for Machine Translated (MT) content are currently not accepted … We accept and encourage contributions for Human Translated (HT) content, which is used to train the Neural MT engine"; MT pages show a disclaimer and no Edit button (`Contribute/content/dotnet/dotnet-contribute.md:246-248`); readers report "Translation quality" through feedback (`how-to-write-quick-edits.md:65`). |
| Docs from code | .NET's IntelliSense XML (the IDE's API docs) was localized into ten languages up to .NET 5 (the download page offers 5.0, 3.1 and 3.0 only, [dotnet.microsoft.com/download/intellisense](https://dotnet.microsoft.com/download/intellisense)); "Yes, unfortunately, we will no longer be localizing IntelliSense" (Microsoft, 2021-12-03, [dotnet/docs#27283](https://github.com/dotnet/docs/issues/27283)). The API reference on Learn stays translated, by machine (above). |

### 2.7 Side by side

| | Unit of translation | Where it lives | Staleness signal | Fallback grain | Language chosen by | Search |
|---|---|---|---|---|---|---|
| MDN | page | parallel tree, separate repo | `l10n.sourceCommit` (not read by tools) | page | URL; cookie, `Accept-Language` for locale-less URLs | per locale |
| Godot class reference | XML text element | `.po` keyed by English text | the key itself; fuzzy | message | editor language setting | English names and keywords |
| Godot manual, mdBook books | paragraph | `.po` | fuzzy | paragraph | URL, one build per language | per language |
| Kubernetes | page, paragraph pairs in comments | parallel tree, same repo | git dates; banner | page (sidebar) | URL | its own (`customSearch = true`, `hugo.toml:157`); scope unconfirmed |
| Vue, React | file, edited in place | forked repo | git merge conflicts | none needed (English stays) | domain | per site |
| Microsoft Learn | page | central pipeline | `loc_version` | page (toggle) | URL; `Accept-Language` for locale-less URLs | per locale (unconfirmed) |

## 3. Docs that come from code comments

- **No project translates inside the code.** Godot's descriptions are XML beside the code, not C++ comments, and translations key on their English text in `.po` files (§2.2). Kubernetes' API reference is generated from the OpenAPI spec, whose descriptions `openapi-gen` takes from the Go types' comments (`generateDescription(t.CommentLines)`, kube-openapi `pkg/generators/openapi.go:627-701`), into Markdown by `reference-docs/gen-resourcesdocs` (README); the Chinese site holds hand-translated copies of the generated pages, 143 against 162 English, each English paragraph and the English front matter (with `auto_generated: true`) kept in HTML comments (`content/zh-cn/docs/reference/kubernetes-api/workload-resources/pod-v1.md`). .NET's API reference source is ECMA XML in `dotnet-api-docs`, machine-translated on Learn (§2.6).
- **Doc comments users write are not translated.** Godot shows GDScript `##` docs as written (§2.2); rustdoc has no option for it (§2.3); TypeScript localizes compiler messages (`tsc --locale`, "Set the language of the messaging from TypeScript", [tsconfig reference](https://www.typescriptlang.org/tsconfig/#locale)), and its npm package 5.9.3 holds per-locale directories with only `diagnosticMessages.generated.json` (`lib/zh-cn/`), one set of `lib.*.d.ts` with English JSDoc (unpkg listing, 2026-11-14).
- **The key decides what staleness costs.** Godot's English-text key turns any edit of a sentence into a new message (fuzzy, then English at run time until reviewed), so translators see exactly what changed and nothing stale ships; Kubernetes' copies of generated pages go stale by whole page on each regeneration and are found by git dates and the triage script (§2.4). Microsoft dropped the translation nearest the code (IntelliSense) and kept the web one (derived from §2.6).

## 4. Choosing the reader's language

### 4.1 HTTP

- **The standard.** `Accept-Language` lists preferred languages with weights ([RFC 9110 §12.5.4](https://www.rfc-editor.org/rfc/rfc9110#section-12.5.4)); matching schemes are RFC 4647's: lookup returns the single best tag and "If no language tag matches the request, the 'default' value is returned" ([RFC 4647 §3.4](https://www.rfc-editor.org/rfc/rfc4647#section-3.4)). The response names its language with `Content-Language` (§8.5) and a negotiated response varies by it (`Vary`, §12.5.5). "A user agent that does not provide such control to the user MUST NOT send an Accept-Language header field" (§12.5.4). Tags are BCP 47: `zh-Hans` (script) and `zh-CN` (region) both name Simplified Chinese in practice, and MDN rewrites the first to the second (§2.1); Godot uses `zh_Hans` on Weblate and `zh_CN` on Read the Docs (`classref-export.sh`).
- **What the projects do** (observed 2026-11-14 with `Accept-Language: zh-CN,zh;q=0.9,en;q=0.8`):

| URL | Response |
|---|---|
| `developer.mozilla.org/docs/Web/API/Fetch_API` | 302 → `/zh-CN/docs/Web/API/Fetch_API` |
| `learn.microsoft.com/dotnet/api/system.string` | 302 → `/zh-cn/…` (with `en-US` or no header: `/en-us/…`) |
| `docs.godotengine.org/` | 302 → `/en/stable/` |
| `kubernetes.io/docs/concepts/`, `react.dev/learn`, `vuejs.org/guide/introduction.html`, `doc.rust-lang.org/book/` | 200, English |

  Every project keeps the language in the URL, so a link names one language; negotiation, where it exists, only redirects URLs without a locale.
- **What agents' HTTP clients send** (measured against a local echo server): curl 8.18.0, wget 1.25.0 and Python 3.14's `urllib` send no `Accept-Language`; Node 24.20's `fetch` sends `accept-language: *`. A browser sends its user's preference. An agent reading `luna.docs_http` through a shell tool therefore asks for no language (derived).

### 4.2 MCP

- **The specification has no language.** The 2026-07-28 schema (and the draft) has no locale or language field (`schema/2026-07-28/schema.ts`, `modelcontextprotocol/modelcontextprotocol` `0175d20`, searched). Issue [#86](https://github.com/modelcontextprotocol/modelcontextprotocol/issues/86) ("Internationalization (i18n) / multilingualism for some text fields ?") was closed in favour of SEP-2792 (2026-06-26); SEP-1809 (client time zone and locale on tool calls) was closed when proposals moved to pull requests, with a pointer to SEP-2792.
- **SEP-2792** ([PR 2792](https://github.com/modelcontextprotocol/modelcontextprotocol/pull/2792), "Per-Request User Language Preference", open since 2026-05-26): `params._meta["io.modelcontextprotocol/acceptLanguage"]` with `Accept-Language` grammar and RFC 4647 matching on every request, the language used reported in `_meta["io.modelcontextprotocol/contentLanguage"]`, fallback "without error when no language matches"; on Streamable HTTP mirrored in `Accept-Language` and `Content-Language`. Display text (titles, elicitation and progress messages) **SHOULD** be translated; "natural-language/model-facing/returned content are **MAY**, with an explicit warning that translation can change model behavior"; identifiers, schema keys and enum values stay stable; "Explicit method or tool language arguments **SHOULD** take precedence for the content they control".
- **luna.** The bridge is stdio (§1.2), so the HTTP mirror never applies; only an argument, `_meta` once a client sends it, or the server's own configuration can carry a language (derived).

### 4.3 Settings

Godot ties the doc language to the editor language setting (§2.2); TypeScript takes `--locale` or the host environment; MDN keeps an explicit choice in a cookie for three years (`fred/components/preferred-locale/utils.js`) and offers "Always switch to English" (§2.1).

## 5. Searching across two languages

- **Projects search one language at a time.** MDN's quick search index is per locale (§2.1); Vue's Chinese site has its own index (§2.5); Godot's editor matches English names and keywords whatever its language (§2.2). None of the projects read indexes both languages in one search.
- **luna's store is one index** over every module's entries and capability descriptors (`docs.rs:515-546`), and its tokenizer already handles CJK (§1.2), so either shape is open to it.
- **A simulation of the two shapes** (derived). Method: a Python copy of `docs.rs`'s tokenizer and BM25 (k1 = 1.2, b = 0.75, field boosts id 3, keywords 2, summary 2, parameters 1.5, details, goal and steps 1) over the 708 distinct entries, without capability descriptors, the exact-match rule or deprecation ranking. A "translated" entry gets, per prose field, random Chinese text from Godot's zh_Hans catalog at 0.51 of the field's characters outside code spans, plus the field's code spans: the length and identifiers a translation would add, not its meaning. Queries: the five golden queries of `mcp.md` and 703 known-item queries (three random content words of an entry's summary; the target is that entry), scored by mean reciprocal rank (MRR).

| Index | Entries translated | Golden ranks (`spawn entity`, `debug view`, `hot reload module`, `延迟渲染`, `drop a rigid body`) | Known-item MRR | MRR, translated targets / others | Mean document length (boosted terms) |
|---|---|---|---|---|---|
| one document per entry | none | 6, 1, 1, 1, 1 | 0.908 | – | 114 |
| one document per entry, both languages | all | 5, 1, 1, 1, 1 | 0.904 | – | 274 |
| | the 26 operations | 11, 1, 3, 1, 1 | 0.906 | 0.803 / 0.910 | 125 |
| | a random half | 1, 1, 1, 1, 1 | 0.882 | 0.820 / 0.945 | 192 |
| one document per entry and language, hits merged by entry | all | 5, 1, 1, 1, 1 | 0.914 | – | 143 |
| | the 26 operations | 6, 1, 1, 1, 1 | 0.909 | 0.962 / 0.907 | 121 |
| | a random half | 6, 1, 1, 1, 1 | 0.913 | 0.904 / 0.923 | 132 |

  Reading: the simulated store ranks `op.ecs.edit_entities` 6th where the real one (with capability descriptors) has it in the top three, so only the changes between rows mean anything. Chinese bigrams make a translated entry about 2.4 times as long in index terms (274 against 114), and BM25's length normalization then lowers that entry for English queries when other entries are not translated; a document per language keeps each language's lengths apart. Chinese queries were not simulated (they need real translations); with Chinese keywords they reach 25 entries today (§1.2). A real translation also repeats English identifiers in code spans (kept here) and would make Chinese queries match their translated entries (not measured).

## 6. Checking translations

What tools check, as candidates for `check_docs` (luna's checks: DESIGN §8.5, `luna-app/src/testing/docs.rs`):

| Check | Where | Applies to luna as (derived) |
|---|---|---|
| Catalog parses | `make check`: `msgfmt -c` per `.po` (Godot `classes/Makefile`) | a translation file parses, with positions (as every TOML file, DESIGN §13) |
| Front matter limited to known keys | MDN: translated pages keep four keys, "enforced by a linter" (`docs/README.md:17-26`) | a translated operation's front matter holds only translated keys and the source marker |
| Orphans and moves | MDN's daily sync moves orphaned and conflicting pages aside (§2.1) | every translated id names a loaded entry (today's `see_also`/`refs` check, extended) |
| Staleness | fuzzy entries (gettext); git dates (Kubernetes); `sourceCommit` (MDN, unused) | the source marker matches the current English, else the translation is stale (fail, warn or report: #439) |
| Coverage | Godot ships a language only above 10%; Comprehensive Rust's two reports (§2.2, §2.3) | percentage per module and language, reported rather than failed |
| Markup matches the source | Weblate: "Markdown links do not match source", "Markdown syntax does not match source", placeholders, "Source and translation are identical", maximum length (`docs/snippets/checks-autogenerated.rst` at `e2c9543`, 91 checks) | same code spans (identifiers), same links, same number of steps, examples not translated except their titles, a summary within a length limit (160 characters is about twice as much text in Chinese, §1.3) |
| Structure | Kubernetes' triage: headings, code blocks, feature states, API kinds, version numbers, length ratio (§2.4) | same as above for operations |

## 7. Who translates

| Project | People | Machines and agents |
|---|---|---|
| MDN | community locales: reviewed PRs, no machine translation (§2.1) | `de` (and `it`, listed but not yet among the edge function's locales): GPT-4o at launch, the diff of each English commit translated |
| Godot | Weblate | Weblate has built-in machine translation services (`docs/admin/machine.rst`); Godot's use of them unconfirmed |
| Comprehensive Rust | PO editors, PRs | `cloud-translate` output enters as fuzzy and is not published until reviewed |
| Kubernetes | PRs, approvers | allowed as a tool, never alone |
| Vue (Chinese) | reviews the sync PR | Copilot or Claude translate the conflicting paragraphs; new translations closed because AI translation is good enough |
| React | maintainers resolve the bot's conflicts | – |
| Microsoft Learn | HT content, used to train MT | neural MT for MT pages, not editable |
| Rust book (Chinese) | the translator | Codex proofreading |

## 8. What fits luna (derived)

No decisions; the options and what the evidence says about each.

### 8.1 Where translations could live

luna's docs come in two halves after #410, and the projects split the same way:

- **Operations (26, Markdown, 8% of the text)** are pages, like MDN's and Kubernetes': a parallel file per language with the same `id`, the front matter holding translated `summary` and `keywords` and a source marker, the body translated, examples kept (their titles translated). Placement follows the module, since hot and script modules carry their own docs directory: a language directory (`docs/zh/damage_zone.md`, MDN's and Kubernetes' tree shape, Hugo's "translation by content directory") or a suffix (`docs/damage_zone.zh.md`, Hugo's "translation by file name", [Hugo docs](https://gohugo.io/content-management/multilingual/)). Paragraph pairs in one file (Kubernetes' comments, Vue's in-place copy) suit git-merge workflows, not a store that serves either language.
- **Reference entries (682, from declarations, 92% of the text)** have no file to copy: their English is in `///`, JSDoc, `CapabilityDesc` and `abi.json`. No project puts a translation in the code (§3). The options are a per-module, per-language table keyed by entry id and field (`summary`, `details`, each parameter's and field's summary, example titles) with a source marker per entry, in one of luna's formats (TOML for files people and agents edit, JSON for generated ones, ADR 0045); or gettext catalogs keyed by the English text (Godot), which dedups the 541 repeated segments and needs no marker, but adds a syntax luna does not use, and gettext tools (`msgmerge`, `msgfmt`) or a Rust reader. A copy of generated entries translated by hand (Kubernetes) goes stale by whole entry on each English change.
- **Where the store reads them.** Natively from the module's docs directory like operations; for modules not loaded, from contract files, which then carry the Chinese too or point at the files (DESIGN §8.3, §10.1); in the browser from the pack (`docs/<module>.json`), only when the package asks for docs (DESIGN §8.4).

### 8.2 Staleness markers

| Marker | Who uses it | Readable at run time in luna | Cost |
|---|---|---|---|
| Source commit per file | MDN, trpl-zh-cn | no: shipped engines, packs and the web have no git; `check_docs` could run `git log` | per file, not per entry; MDN's goes unread and 32 of 40 sampled pages are behind |
| Git dates | Kubernetes | no | per file; any English commit marks it |
| Hash of the English text per entry or field | no project read (derived) | yes: the store computes the English text's hash and compares | one string per translated entry or field; a typo fix in the English makes it stale |
| English text as the key | Godot, mdBook (gettext) | yes, a lookup | no marker; any change is a miss, fuzzy matching only in tools |
| Timestamp per page | Microsoft Learn | yes | needs the English's own timestamp |
| Merge conflicts | Vue, React | no | only for whole-repository forks |

### 8.3 Fallback

Godot, mdBook and gettext fall back per sentence or paragraph, MDN and Kubernetes per page, Comprehensive Rust to a pinned English (§2). For luna the grain could be the field (a Chinese summary with English details), the entry (all fields of one language), or a pinned English (not available: the store has only the current English). MDN calls partly translated pages bad for readers (`docs/README.md:28-36`); an agent reads mixed text without trouble (unconfirmed). A stale translation can be served with a mark (Kubernetes' banner), or replaced by the English (gettext drops fuzzy entries). Whatever falls back, the response can say which language each part is in, as SEP-2792's `contentLanguage` and HTTP's `Content-Language` do.

### 8.4 Choosing the language

- **Default English** everywhere a language is not asked for, which is what agents' clients ask for today (§4.1, §4.2).
- **MCP**: an explicit `lang` argument on `luna_search` and `luna_read_doc` (passed to `docs.search` and `docs.get`), which SEP-2792 says takes precedence; a bridge or engine setting (the MCP client's server configuration can set an environment variable; a project setting); `_meta` acceptLanguage if SEP-2792 lands and clients send it. Whether agents should read Chinese at all is a separate question: SEP-2792 warns that translating model-facing text can change model behavior, and the human may want Chinese to read in the browser rather than in the agent's context (unconfirmed which).
- **`luna.docs_http`**: a language in the URL (`/zh/entry/…`), as every project does, with `Accept-Language` or a cookie only choosing where a locale-less URL goes (MDN, Learn), `<html lang>` and `Content-Language` on each page, and a link to the other language. JSON endpoints follow the same argument as `docs.search`.
- **Tags**: one tag for the Chinese set (`zh-Hans` or `zh-CN`), with the other accepted, as MDN does (§4.1).

### 8.5 Search

- **Shapes**: per-language indexes (every project); one index with both languages per entry document (neutral at full coverage, penalizes translated entries at partial coverage, §5); one index with a document per entry and language, hits merged by entry (English ranks unchanged at any coverage, §5); today's Chinese keywords on English entries (cheap, 25 entries).
- **What a Chinese query should return** (English entries matched through Chinese keywords or translations, Chinese text in hits when the reader asked for Chinese) and whether the language filter of a search follows the reader's language are #439's questions.
- **Cost.** Index terms grow about 2.4 times with every entry translated (simulated); today's store builds in about 5 ms native, gated at 10 ms (`modules.md`); the build time with a Chinese set is unmeasured.

### 8.6 What `check_docs` could check

From §6: translation files parse with positions; every translated id names a loaded entry; front matter keys are known; the source marker matches (stale entries reported, failed or warned as #439 decides); code spans, links and step counts match the English; examples are not translated except titles; summaries keep a limit suited to Chinese; a coverage report per module. The translated keywords keep feeding search.

### 8.7 Questions for #439

1. Where the Chinese of reference entries lives (a per-module table by id, gettext, or other) and of operations (directory or suffix).
2. The staleness marker (hash, English key, commit) and what `check_docs` does with a stale translation.
3. Fallback grain (field, entry) and how a response marks the language of each part.
4. How MCP and `luna.docs_http` choose the language; the tag; whether `script.describe`, `luna.h` and contract files carry Chinese.
5. Search shape (§5) and how Chinese keywords on English entries continue.
6. Who writes the translations (the agents converting docs in F6–F9, a later slice, or a pipeline like Vue's), and who reviews them.
7. Whether the web pack carries Chinese.

## 9. Unconfirmed

- MDN: whether any tool, public or private, reads `l10n.sourceCommit` (none in rari, fred or dex at the commits read); which model translates the German locale today (launched with `gpt-4o-2024-08-06`); whether the 32 sampled pages behind their English differ in content or only in trivial commits.
- Microsoft Learn: how `loc_version` is compared with the source and what triggers re-translation; whether its search is per locale.
- React and Kubernetes: whether each language's site searches only its own pages; fallback "by construction" is derived from the sync flow, not stated.
- Godot: whether Weblate's machine suggestions are used for the class reference.
- Kubernetes: how the Chinese API reference is re-synced when the English is regenerated (only the commented-English rule is documented).
- rustdoc and TypeScript: the absence of doc-comment localization is from searching their docs and package, not from a statement.
- The search simulation's filler is not a translation: Chinese queries, real term overlap and the real store's capability descriptors were not measured; the index-time cost of a Chinese set was not measured.
- Whether agents read or answer better from Chinese or English docs, and token counts per language: not researched.

## 10. Sources

- MDN: `mdn/translated-content` at `4abbd1d0` (`README.md`, `CONTRIBUTING.md`, `PEERS_GUIDELINES.md`, `docs/README.md`, `docs/orphaned_and_conflicting.md`, `docs/zh-cn/translation-guide.md`, `.github/CODEOWNERS`, `.github/workflows/sync-translated-content.yml`, `files/zh-cn/`); `mdn/translated-content-de` at `4f20be2` (`README.md`, `.github/workflows/slash-commands.yml`, `files/de/web/api/fetch_api/index.md`, commit list); `mdn/content` at `deca95e` (`files/en-us/mdn/community/translated_content/index.md`); `mdn/rari` at `831b17b` (`crates/rari-doc/src/pages/types/doc.rs`, `search_index.rs`); `mdn/fred` at `75f6aee` (`components/translation-banner/server.js`, `not-found/`, `preferred-locale/utils.js`); `mdn/dex` at `bd71209` (`cloud-function/src/internal/locale-utils/index.js`, `internal/constants/index.js`, `middlewares/redirect-locale.js`, `redirect-preferred-locale.js`); [translated-content#16027](https://github.com/mdn/translated-content/issues/16027); [discussion 741](https://github.com/orgs/mdn/discussions/741).
- Godot: `godotengine/godot` at `960f4db` (`editor/SCsub`, `editor/translations/editor_translation.cpp`, `editor/doc/editor_help.cpp`, `editor_help_search.cpp`, `editor/settings/editor_settings.cpp`, `main/main.cpp`, `core/string/ustring.cpp`, `translation_server.cpp`, `translation_domain.cpp`, `doc/Makefile`, `doc/translations/zh_Hans.po`, `doc/classes/`); `godotengine/godot-editor-l10n` at `8d45a20` (`README.md`, `classes/Makefile`, `classes/classes.pot`, `classes/zh_Hans.po`, `scripts/extract_classes.py`); `godotengine/godot-docs` at `87b7d13` (`conf.py`, `engine_details/class_reference/index.rst`); `godotengine/godot-docs-l10n` at `bc8793e` (`README.md`, `build_langs.txt`, `classref-export.sh`, `check-completion-ratio.py`).
- Rust: `rust-lang/book` at `2771df1` (`README.md`, `CONTRIBUTING.md`, `src/appendix-06-translation.md`); [mdBook#5](https://github.com/rust-lang/mdBook/issues/5); KaiserY/trpl-zh-cn at `db594d9` (README, `src/ch04-01-what-is-ownership.md`); `google/mdbook-i18n-helpers` at `037be4d` (`i18n-helpers/USAGE.md`, `i18n-helpers/src/lib.rs`); `google/comprehensive-rust` at `5f00db9` (`TRANSLATIONS.md`, `po/zh-CN.po`); `rust-lang/rustc-dev-guide` at `13085df` (`src/diagnostics/translation.md`); [rust#132181](https://github.com/rust-lang/rust/issues/132181); `rust-lang/rust` at `5f4effd57` (`src/doc/rustdoc/src/command-line-arguments.md`, `unstable-features.md`, `write-documentation/the-doc-attribute.md`).
- Kubernetes: `kubernetes/website` at `1bee6f0` (`hugo.toml`, `layouts/partials/docs/outdated_content.html`, `layouts/partials/sidebar-tree.html`, `scripts/lsync.sh`, `scripts/l10n-outdatedness-triage.py`, `content/en/docs/contribute/localization.md`, `content/zh-cn/docs/contribute/localization_zh.md`, `content/zh-cn/docs/reference/kubernetes-api/`); `kubernetes-sigs/reference-docs` at `096a94d` (`gen-resourcesdocs/README.md`); `kubernetes/kube-openapi` at `5bee61fc5` (`pkg/generators/openapi.go`); [Hugo multilingual mode](https://gohugo.io/content-management/multilingual/).
- Vue and React: `vuejs-translations/docs-zh-cn` at `5c743ae` (README, `.github/scripts/auto-pr/README.md`, `prompts/translation.md`, `.github/workflows/autopr.yml`, `.vitepress/config.ts`); `vuejs-translations/guidelines` at `23e2acc` (README); [ryu-cho](https://github.com/vuejs-translations/ryu-cho); `reactjs/zh-hans.react.dev` at `983d22b` (README, `TRANSLATION.md`); `reactjs/translations.react.dev` at `8486d30` (README, `scripts/README.md`, `scripts/sync-translations.js`); [react.dev#4135](https://github.com/reactjs/react.dev/issues/4135).
- Microsoft: `MicrosoftDocs/Contribute` at `366a1c9` (`Contribute/content/dotnet/dotnet-contribute.md`, `markdown-reference.md`, `style-quick-start.md`, `how-to-write-quick-edits.md`); pages `learn.microsoft.com/zh-cn/dotnet/api/system.string` and `/zh-cn/dotnet/csharp/tour-of-csharp/` (metadata, 2026-11-14); [dotnet/docs#27283](https://github.com/dotnet/docs/issues/27283); [IntelliSense downloads](https://dotnet.microsoft.com/download/intellisense); TypeScript [`locale` option](https://www.typescriptlang.org/tsconfig/#locale) and the `typescript@5.9.3` package listing on unpkg.
- Protocols and standards: [RFC 9110](https://www.rfc-editor.org/rfc/rfc9110) §8.5, §12.5.4, §12.5.5; [RFC 4647](https://www.rfc-editor.org/rfc/rfc4647) §3.4; `modelcontextprotocol/modelcontextprotocol` at `0175d20` (`schema/2026-07-28/schema.ts`, `schema/draft/schema.ts`); [MCP#86](https://github.com/modelcontextprotocol/modelcontextprotocol/issues/86), [SEP-1809](https://github.com/modelcontextprotocol/modelcontextprotocol/issues/1809), [SEP-2792](https://github.com/modelcontextprotocol/modelcontextprotocol/pull/2792); [GNU gettext manual, fuzzy entries](https://www.gnu.org/software/gettext/manual/html_node/Fuzzy-Entries.html), `msgfmt --help` (0.23.2: fuzzy entries only with `--use-fuzzy`); Weblate at `e2c9543` (`docs/snippets/checks-autogenerated.rst`, `docs/admin/machine.rst`).
- luna at `04541d1f`: the 34 `docs/*.luna` files; `crates/luna-app/src/docs.rs`; `crates/luna-mcp/src/server.rs`, `main.rs`; `crates/luna-docs-http/src/pages.rs`; `crates/luna-capi/src/module.rs`; [`luna-files.md`](../design/luna-files.md) §8, §10.1; [`mcp.md`](../design/mcp.md); [`modules.md`](../design/modules.md); [`luna-files-inventory.md`](luna-files-inventory.md).
