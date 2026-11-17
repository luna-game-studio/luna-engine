+++
id = "op.script.format"
summary = "Format numbers, dates, lists and other locale-aware text in a script in the game's language with Intl."
keywords = ["intl", "locale", "format", "number", "date", "toLocaleString", "language"]
refs = ["script.eval"]
+++

Write a number, a date, a list or a relative time in the language the player chose, from a
script module or `script.eval`.

1. Make `Intl.NumberFormat`, `Intl.DateTimeFormat`, `Intl.ListFormat` and the other
   formatters without a locale, or call `toLocaleString()`, `toLocaleUpperCase()` and
   `localeCompare` without one: in a sandboxed module and in `script.eval` the locale is the
   active language of `luna.i18n` (`i18n.language()`), and `en` in an App without that module.
   A trusted module on the web runs on the browser's engine, whose default is the browser's
   language: pass `i18n.language()` as the locale to format alike on every engine.
2. A language switch changes the default of objects made after it; an object keeps the locale
   it was made with. Make the formatters again when `LanguageChanged` comes, as text built in
   code is rebuilt.
3. Give dates and times explicitly: scripts have no clock (`Date` is pruned, and
   `DateTimeFormat.format()` without a date throws a `TypeError`), and the time zone is UTC
   unless `timeZone` names another.
4. Natively every locale has its data. A web build carries the data of its package's
   `languages` and English, which `asset.pack` writes into the pack; a locale outside them falls
   back to one it has (`en-GB`, when the package lists `en` alone, formats as `en`), and
   `supportedLocalesOf` lists only those and their regions. Number and plural formats keep
   every locale's data in a web build too. On the web `Intl.Segmenter` finds words by rules
   alone: text without spaces between words (Chinese, Japanese, Thai) splits otherwise than
   natively.

## Example

```invoke
[{"id": "script.eval", "args": {"code": "return [new Intl.NumberFormat().resolvedOptions().locale, (1234.5).toLocaleString(), new Intl.DateTimeFormat(undefined, { dateStyle: \"long\", timeZone: \"UTC\" }).format(0)];"}}]
```
