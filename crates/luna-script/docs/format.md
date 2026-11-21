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
   `localeCompare` without one. Natively the default is the active language of `luna.i18n`
   (`i18n.language()`), or `en` in an App without that module. Web scripts use the browser's
   default locale. Pass `i18n.language()` explicitly to use the game's language on either target.
2. A language switch changes the default of objects made after it; an object keeps the locale
   it was made with. Make the formatters again when `LanguageChanged` comes, as text built in
   code is rebuilt.
3. Give dates and times explicitly. Native `DateTimeFormat.format()` requires a date and
   defaults to UTC. Pass a `timeZone` explicitly to control it on either target.
4. `supportedLocalesOf` reports the locales provided by V8 or the browser. Use
   `luna.i18n` for the game's packed message tables.

## Example

```invoke
[{"id": "script.eval", "args": {"code": "return [new Intl.NumberFormat().resolvedOptions().locale, (1234.5).toLocaleString(), new Intl.DateTimeFormat(undefined, { dateStyle: \"long\", timeZone: \"UTC\" }).format(0)];"}}]
```
